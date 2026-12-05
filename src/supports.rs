use glam::{Quat, Vec3};
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI};

use crate::mesh_gen::{build_dice_mesh, make_circle_contour, DiceMesh, MeshVertex};
use crate::model::{DiceConfig, DiceType};
use crate::polyhedra::extract_base_edges;
use crate::vector_2d::{normalize_winding_by_nesting, svg_to_contours};

/// Scale-independent resin fin support parameters (in millimeters).
#[derive(Debug, Clone, Copy)]
pub struct SupportParams {
    /// Distance between the lowest die vertex and the build plate.
    pub lift_mm: f32,
    /// Constant fin wall thickness in the vertical body (snaps off cleanly).
    pub body_thickness_mm: f32,
    /// Tapered contact knife-edge thickness where the fin meets the die edge.
    pub tip_thickness_mm: f32,
    /// Vertical taper distance below the die edge from `body_thickness_mm` to `tip_thickness_mm`.
    pub taper_height_mm: f32,
    /// Upward overlap into the die edge so the die and fins merge without a gap.
    pub penetration_mm: f32,
    /// Height of the flared adhesion foot on the build plate.
    pub base_flange_height_mm: f32,
    /// Width of the flared adhesion foot on the build plate.
    pub base_flange_width_mm: f32,
    /// Height of the base drainage vent archway from the build plate (prevents resin cup suction).
    pub vent_height_mm: f32,
    /// Minimum horizontal span between mitered flange corners required to cut a vent notch.
    pub min_vent_span_mm: f32,
}

impl Default for SupportParams {
    fn default() -> Self {
        Self {
            lift_mm: 4.0,
            body_thickness_mm: 0.55,
            tip_thickness_mm: 0.12,
            taper_height_mm: 1.2,
            penetration_mm: 0.20,
            base_flange_height_mm: 0.60,
            base_flange_width_mm: 1.40,
            vent_height_mm: 1.60,
            min_vent_span_mm: 1.20,
        }
    }
}

/// Build the die mesh oriented vertex-down with resin 3D-printing fin supports projected to the build plate.
///
/// - When `for_slicer_z_up` is `false` (3D viewport), the mesh stays Y-up with the build plate at `y_plate`.
/// - When `for_slicer_z_up` is `true` (STL export), the mesh is rotated to Z-up with the build plate flush at `z = 0`.
pub fn build_supported_dice_mesh(
    config: &DiceConfig,
    font_bytes: &[u8],
    for_slicer_z_up: bool,
) -> DiceMesh {
    let params = SupportParams::default();
    let mut mesh = build_dice_mesh(config, font_bytes);
    if mesh.vertices.is_empty() {
        return mesh;
    }

    let base_edges = if config.dice_type != DiceType::D2 {
        extract_base_edges(config)
    } else {
        Vec::new()
    };

    let rot = compute_vertex_down_rotation(config.dice_type, &mesh, &base_edges);

    // Rotate die vertices, normals, and editable face descriptors into vertex-down Y-up orientation.
    for v in &mut mesh.vertices {
        let p = rot * Vec3::from_array(v.position);
        let n = (rot * Vec3::from_array(v.normal)).normalize_or_zero();
        v.position = p.to_array();
        v.normal = n.to_array();
    }
    for f in &mut mesh.faces {
        f.center = rot * f.center;
        f.normal = (rot * f.normal).normalize_or_zero();
        f.tangent_u = (rot * f.tangent_u).normalize_or_zero();
        f.tangent_v = (rot * f.tangent_v).normalize_or_zero();
    }

    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for v in &mesh.vertices {
        min_y = min_y.min(v.position[1]);
        max_y = max_y.max(v.position[1]);
    }
    let y_plate = min_y - params.lift_mm;

    // Collect edges to support with unified mitered fin walls.
    let support_edges = if config.dice_type == DiceType::D2 {
        select_coin_support_edges(config, rot, min_y, max_y)
    } else {
        select_polyhedron_support_edges(&base_edges, rot, min_y, max_y)
    };

    emit_mitered_fin_network(
        &support_edges,
        y_plate,
        &params,
        &mut mesh.vertices,
        &mut mesh.indices,
    );

    if for_slicer_z_up {
        // Proper +90° X rotation (det = +1) mapping Y-up (plate at y_plate) to Z-up (plate at z = 0).
        for v in &mut mesh.vertices {
            let [x, y, z] = v.position;
            v.position = [x, -z, y - y_plate];
            let [nx, ny, nz] = v.normal;
            v.normal = [nx, -nz, ny];
        }
    }

    mesh
}

fn compute_vertex_down_rotation(
    dice_type: DiceType,
    mesh: &DiceMesh,
    base_edges: &[(Vec3, Vec3, Vec3, Vec3)],
) -> Quat {
    if dice_type == DiceType::D2 {
        return Quat::from_rotation_x(FRAC_PI_2);
    }

    let mut best_v: Option<Vec3> = None;
    let mut best_r2 = -1.0_f32;
    let mut best_y = f32::MAX;

    let mut consider = |p: Vec3| {
        let r2 = p.length_squared();
        if r2 > best_r2 + 1e-2 || ((r2 - best_r2).abs() <= 1e-2 && p.y < best_y) {
            best_r2 = r2;
            best_y = p.y;
            best_v = Some(p);
        }
    };

    for &(a, b, _, _) in base_edges {
        consider(a);
        consider(b);
    }
    if base_edges.is_empty() {
        for v in &mesh.vertices {
            consider(Vec3::from_array(v.position));
        }
    }
    drop(consider);

    if let Some(v_down) = best_v {
        let dir = v_down.normalize_or_zero();
        if dir.length_squared() > 0.5 {
            return Quat::from_rotation_arc(dir, -Vec3::Y);
        }
    }
    Quat::IDENTITY
}

fn select_polyhedron_support_edges(
    base_edges: &[(Vec3, Vec3, Vec3, Vec3)],
    rot: Quat,
    min_y: f32,
    max_y: f32,
) -> Vec<(Vec3, Vec3)> {
    let mid_y = (min_y + max_y) * 0.5;
    let mut selected = Vec::new();

    for &(a_raw, b_raw, n0_raw, n1_raw) in base_edges {
        let a = rot * a_raw;
        let b = rot * b_raw;
        let n0 = (rot * n0_raw).normalize_or_zero();
        let n1 = (rot * n1_raw).normalize_or_zero();

        let touches_bottom = a.y <= min_y + 0.5 || b.y <= min_y + 0.5;
        let bisector = (n0 + n1).normalize_or_zero();
        let lower_overhang = bisector.y < -0.25 && a.y < mid_y + 0.5 && b.y < mid_y + 0.5;

        if touches_bottom || lower_overhang {
            selected.push((a, b));
        }
    }

    selected
}

fn select_coin_support_edges(
    config: &DiceConfig,
    rot: Quat,
    min_y: f32,
    max_y: f32,
) -> Vec<(Vec3, Vec3)> {
    let radius = config.size_mm * 0.5;
    let mut outline_contours = if let Some(svg_src) = &config.coin_outline_svg {
        match svg_to_contours(svg_src, config.curve_tolerance) {
            Ok(mut cs) if !cs.is_empty() => {
                for c in &mut cs {
                    for p in c {
                        *p *= config.size_mm;
                    }
                }
                normalize_winding_by_nesting(&mut cs);
                cs
            }
            _ => vec![make_circle_contour(radius, config.curve_tolerance)],
        }
    } else {
        vec![make_circle_contour(radius, config.curve_tolerance)]
    };
    normalize_winding_by_nesting(&mut outline_contours);

    let y_cutoff = min_y + (max_y - min_y) * 0.35;
    let mut selected = Vec::new();

    if let Some(outer) = outline_contours.first() {
        let m = outer.len();
        for i in 0..m {
            let a2 = outer[i];
            let b2 = outer[(i + 1) % m];
            // Top-face local basis places coin outline at (a2.x, 0, -a2.y) before rotation.
            let a = rot * Vec3::new(a2.x, 0.0, -a2.y);
            let b = rot * Vec3::new(b2.x, 0.0, -b2.y);
            let mid = (a + b) * 0.5;
            if mid.y <= y_cutoff {
                selected.push((a, b));
            }
        }
    }

    selected
}

// ---------------------------------------------------------------------------
// Unified Mitered 2-Manifold Fin Network
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct IncidentEdge {
    to: usize,
    dir_xz: Vec3,
    len_xz: f32,
    angle: f32,
}

#[derive(Clone)]
struct NodeCorners {
    /// For each sorted incident edge `j`, `[left_pt_tier0..4]`.
    left_pts: Vec<[Vec3; 5]>,
    /// For each sorted incident edge `j`, `[right_pt_tier0..4]`.
    right_pts: Vec<[Vec3; 5]>,
    /// Whether sector `j` (from `e_j` CCW to `e_{j+1}`) uses a 2-point bevel instead of a single miter.
    sector_has_bevel: Vec<bool>,
    /// Lookup `(neighbor_id) -> sorted incident index j`.
    edge_lookup: HashMap<usize, usize>,
}

fn quantize_node(p: Vec3) -> (i64, i64, i64) {
    // 0.01 mm node welding precision
    (
        (p.x * 100.0).round() as i64,
        (p.y * 100.0).round() as i64,
        (p.z * 100.0).round() as i64,
    )
}

fn tier_ys(v: Vec3, y_plate: f32, params: &SupportParams) -> [f32; 5] {
    let y_top = v.y + params.penetration_mm;
    let y_flange_top = y_plate + params.base_flange_height_mm;
    let y_vent = y_plate + params.vent_height_mm;
    let y_shoulder = (v.y - params.taper_height_mm)
        .max(y_vent + 0.30)
        .min(y_top - 0.05);
    [y_top, y_shoulder, y_vent, y_flange_top, y_plate]
}

fn emit_mitered_fin_network(
    raw_edges: &[(Vec3, Vec3)],
    y_plate: f32,
    params: &SupportParams,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    if raw_edges.is_empty() {
        return;
    }

    // 1. Weld unique nodes and deduplicate undirected edges.
    let mut node_map: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut nodes: Vec<Vec3> = Vec::new();
    let mut edge_set: HashSet<(usize, usize)> = HashSet::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();

    let mut get_node = |p: Vec3| -> usize {
        let key = quantize_node(p);
        if let Some(&id) = node_map.get(&key) {
            id
        } else {
            let id = nodes.len();
            node_map.insert(key, id);
            nodes.push(p);
            id
        }
    };

    for &(pa, pb) in raw_edges {
        if (pb.x - pa.x).hypot(pb.z - pa.z) < 0.05 {
            continue;
        }
        let u = get_node(pa);
        let v = get_node(pb);
        if u == v {
            continue;
        }
        let key = if u < v { (u, v) } else { (v, u) };
        if edge_set.insert(key) {
            edges.push(key);
        }
    }
    drop(get_node);
    // Filter out any edge whose welded endpoints became closer than 0.05 mm in XZ
    edges.retain(|&(u, v)| (nodes[v].x - nodes[u].x).hypot(nodes[v].z - nodes[u].z) >= 0.05);

    if edges.is_empty() {
        return;
    }

    // 2. Build sorted CCW adjacency in XZ (viewed from +Y above) for every node.
    let mut adj: Vec<Vec<IncidentEdge>> = vec![Vec::new(); nodes.len()];
    for &(u, v) in &edges {
        for (src, dst) in [(u, v), (v, u)] {
            let d_raw = Vec3::new(
                nodes[dst].x - nodes[src].x,
                0.0,
                nodes[dst].z - nodes[src].z,
            );
            let len_xz = d_raw.length();
            let dir_xz = d_raw / len_xz;
            // CCW angle around +Y looking down: +X = 0, -Z = +PI/2, -X = PI, +Z = -PI/2
            let angle = (-dir_xz.z).atan2(dir_xz.x);
            adj[src].push(IncidentEdge {
                to: dst,
                dir_xz,
                len_xz,
                angle,
            });
        }
    }
    for list in &mut adj {
        list.sort_by(|a, b| {
            a.angle
                .partial_cmp(&b.angle)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    // 3. Compute exact 5-tier mitered/beveled corners around every node.
    let half_widths = [
        params.tip_thickness_mm * 0.5,
        params.body_thickness_mm * 0.5,
        params.body_thickness_mm * 0.5,
        params.body_thickness_mm * 0.5,
        params.base_flange_width_mm * 0.5,
    ];

    let mut node_corners: Vec<NodeCorners> = Vec::with_capacity(nodes.len());
    for (nid, list) in adj.iter().enumerate() {
        let v = nodes[nid];
        let ys = tier_ys(v, y_plate, params);
        let k = list.len();
        let mut left_pts = vec![[Vec3::ZERO; 5]; k];
        let mut right_pts = vec![[Vec3::ZERO; 5]; k];
        let mut sector_has_bevel = vec![false; k];
        let mut edge_lookup = HashMap::with_capacity(k);
        for (j, ie) in list.iter().enumerate() {
            edge_lookup.insert(ie.to, j);
        }

        if k == 1 {
            let d = list[0].dir_xz;
            let l_n = Vec3::new(d.z, 0.0, -d.x); // Y x d
            let r_n = -l_n;
            for t in 0..5 {
                left_pts[0][t] = Vec3::new(v.x, ys[t], v.z) + l_n * half_widths[t];
                right_pts[0][t] = Vec3::new(v.x, ys[t], v.z) + r_n * half_widths[t];
            }
        } else if k >= 2 {
            for j in 0..k {
                let j_next = (j + 1) % k;
                let ej = list[j];
                let en = list[j_next];

                let mut delta = en.angle - ej.angle;
                if delta <= 0.0 {
                    delta += std::f32::consts::TAU;
                }

                let u_n = Vec3::new(ej.dir_xz.z, 0.0, -ej.dir_xz.x); // left(ej)
                let w_n = Vec3::new(-en.dir_xz.z, 0.0, en.dir_xz.x); // right(en)

                if delta > 1.35 * PI {
                    sector_has_bevel[j] = true;
                    for t in 0..5 {
                        left_pts[j][t] = Vec3::new(v.x, ys[t], v.z) + u_n * half_widths[t];
                        right_pts[j_next][t] = Vec3::new(v.x, ys[t], v.z) + w_n * half_widths[t];
                    }
                } else {
                    let denom = 1.0 + u_n.dot(w_n);
                    let unit_miter = if denom > 1e-4 {
                        (u_n + w_n) / denom
                    } else {
                        (ej.dir_xz + en.dir_xz).normalize_or_zero() * 2.5
                    };

                    for t in 0..5 {
                        let hw = half_widths[t];
                        let mut rel = unit_miter * hw;
                        let max_len = 2.5 * hw;
                        let mut scale = 1.0_f32;

                        let r_len = rel.length();
                        if r_len > max_len && r_len > 1e-6 {
                            scale = scale.min(max_len / r_len);
                        }
                        let proj_j = rel.dot(ej.dir_xz);
                        let limit_j = 0.42 * ej.len_xz;
                        if proj_j > limit_j && proj_j > 1e-6 {
                            scale = scale.min(limit_j / proj_j);
                        }
                        let proj_n = rel.dot(en.dir_xz);
                        let limit_n = 0.42 * en.len_xz;
                        if proj_n > limit_n && proj_n > 1e-6 {
                            scale = scale.min(limit_n / proj_n);
                        }

                        rel *= scale;
                        let pt = Vec3::new(v.x + rel.x, ys[t], v.z + rel.z);
                        left_pts[j][t] = pt;
                        right_pts[j_next][t] = pt;
                    }
                }
            }
        }

        node_corners.push(NodeCorners {
            left_pts,
            right_pts,
            sector_has_bevel,
            edge_lookup,
        });
    }

    // 4. Emit deterministic, outward-wound 2-manifold geometry.

    // 4a & 4b. Emit walls, top ridge, bottom flange, and base drainage vent notches per undirected edge.
    for &(u, v) in &edges {
        let ju = node_corners[u].edge_lookup[&v];
        let jv = node_corners[v].edge_lookup[&u];

        let u_l = node_corners[u].left_pts[ju];
        let u_r = node_corners[u].right_pts[ju];
        let v_l = node_corners[v].left_pts[jv];
        let v_r = node_corners[v].right_pts[jv];

        // Top ridge (Tier 0, +Y) is always continuous along the die edge.
        emit_support_quad_exact(u_l[0], u_r[0], v_l[0], v_r[0], vertices, indices);

        let span_l = (v_r[4] - u_l[4]).length();
        let span_r = (v_l[4] - u_r[4]).length();
        let min_span = span_l.min(span_r);

        if min_span < params.min_vent_span_mm {
            // Short segment: emit full solid walls (t = 0..4) and unbroken bottom flange (Tier 4).
            for t in 0..4 {
                emit_support_quad_exact(
                    u_l[t],
                    v_r[t],
                    v_r[t + 1],
                    u_l[t + 1],
                    vertices,
                    indices,
                );
                emit_support_quad_exact(
                    v_l[t],
                    u_r[t],
                    u_r[t + 1],
                    v_l[t + 1],
                    vertices,
                    indices,
                );
            }
            emit_support_quad_exact(u_r[4], u_l[4], v_r[4], v_l[4], vertices, indices);
        } else {
            // Cut a self-supporting triangular (A-frame) drainage notch through Tiers 2..4
            // to prevent resin cup suction without creating flat horizontal overhangs.
            let vent_w = (0.38 * min_span).clamp(0.45, 1.80);
            let half_f = (0.5 * vent_w / min_span).min(0.28);
            let sa = 0.5 - half_f;
            let sb = 0.5 + half_f;

            let f3 = (params.base_flange_height_mm / params.vent_height_mm).clamp(0.05, 0.95);
            let sa3 = sa + (0.5 - sa) * f3;
            let sb3 = sb - (sb - 0.5) * f3;

            // Taper walls (t = 0: Tier 0 -> Tier 1)
            emit_support_quad_exact(u_l[0], v_r[0], v_r[1], u_l[1], vertices, indices);
            emit_support_quad_exact(v_l[0], u_r[0], u_r[1], v_l[1], vertices, indices);

            // Triangular apex points at Tier 2 (s = 0.5)
            let m_l = u_l[2].lerp(v_r[2], 0.5);
            let m_r = u_r[2].lerp(v_l[2], 0.5);

            // Ramp boundary points at Tier 3 (flange top) & Tier 4 (build plate)
            let a_l3 = u_l[3].lerp(v_r[3], sa3);
            let a_l4 = u_l[4].lerp(v_r[4], sa);
            let b_l3 = u_l[3].lerp(v_r[3], sb3);
            let b_l4 = u_l[4].lerp(v_r[4], sb);

            let a_r3 = u_r[3].lerp(v_l[3], sa3);
            let a_r4 = u_r[4].lerp(v_l[4], sa);
            let b_r3 = u_r[3].lerp(v_l[3], sb3);
            let b_r4 = u_r[4].lerp(v_l[4], sb);

            // Upper body walls (Tier 1 -> Tier 2) with zero T-junctions
            emit_support_tri_exact(u_l[1], v_r[1], m_l, vertices, indices);
            emit_support_tri_exact(u_l[1], m_l, u_l[2], vertices, indices);
            emit_support_tri_exact(v_r[1], v_r[2], m_l, vertices, indices);

            emit_support_tri_exact(v_l[1], u_r[1], m_r, vertices, indices);
            emit_support_tri_exact(v_l[1], m_r, v_l[2], vertices, indices);
            emit_support_tri_exact(u_r[1], u_r[2], m_r, vertices, indices);

            // Lower body walls (Tier 2 -> Tier 3)
            emit_support_quad_exact(u_l[2], m_l, a_l3, u_l[3], vertices, indices);
            emit_support_quad_exact(m_r, u_r[2], u_r[3], a_r3, vertices, indices);
            emit_support_quad_exact(m_l, v_r[2], v_r[3], b_l3, vertices, indices);
            emit_support_quad_exact(v_l[2], m_r, b_r3, v_l[3], vertices, indices);

            // Flange walls (Tier 3 -> Tier 4)
            emit_support_quad_exact(u_l[3], a_l3, a_l4, u_l[4], vertices, indices);
            emit_support_quad_exact(a_r3, u_r[3], u_r[4], a_r4, vertices, indices);
            emit_support_quad_exact(b_l3, v_r[3], v_r[4], b_l4, vertices, indices);
            emit_support_quad_exact(v_l[3], b_r3, b_r4, v_l[4], vertices, indices);

            // Two sloped triangular inner ramp walls meeting at the apex m_l -- m_r
            emit_support_quad_exact(m_l, m_r, a_r3, a_l3, vertices, indices);
            emit_support_quad_exact(a_l3, a_r3, a_r4, a_l4, vertices, indices);
            emit_support_quad_exact(m_r, m_l, b_l3, b_r3, vertices, indices);
            emit_support_quad_exact(b_r3, b_l3, b_l4, b_r4, vertices, indices);

            // Bottom flange quads for left and right pillars (Tier 4, -Y)
            emit_support_quad_exact(u_r[4], u_l[4], a_l4, a_r4, vertices, indices);
            emit_support_quad_exact(b_r4, b_l4, v_r[4], v_l[4], vertices, indices);
        }
    }

    // 4c. End-caps, reflex bevel walls, and junction hub caps per node.
    for (nid, list) in adj.iter().enumerate() {
        let k = list.len();
        if k == 0 {
            continue;
        }
        let nc = &node_corners[nid];

        if k == 1 {
            // Free fin tip end-cap
            let l = nc.left_pts[0];
            let r = nc.right_pts[0];
            for t in 0..4 {
                emit_support_quad_exact(r[t], l[t], l[t + 1], r[t + 1], vertices, indices);
            }
            continue;
        }

        // Reflex bevel wall strips
        for j in 0..k {
            if nc.sector_has_bevel[j] {
                let j_next = (j + 1) % k;
                let ba = nc.left_pts[j];
                let bb = nc.right_pts[j_next];
                for t in 0..4 {
                    emit_support_quad_exact(bb[t], ba[t], ba[t + 1], bb[t + 1], vertices, indices);
                }
            }
        }

        // Build CCW perimeter rings for Tier 0 (Top) and Tier 4 (Bottom).
        // When k == 2 and neither sector has a bevel, ring.len() == 2 and top/bottom edges
        // already meet directly along the shared crease.
        let mut top_ring: Vec<Vec3> = Vec::with_capacity(k * 2);
        let mut bot_ring: Vec<Vec3> = Vec::with_capacity(k * 2);
        for j in 0..k {
            top_ring.push(nc.right_pts[j][0]);
            bot_ring.push(nc.right_pts[j][4]);
            if nc.sector_has_bevel[j] {
                top_ring.push(nc.left_pts[j][0]);
                bot_ring.push(nc.left_pts[j][4]);
            }
        }

        let m = top_ring.len();
        if m == 3 {
            emit_support_tri_exact(top_ring[0], top_ring[1], top_ring[2], vertices, indices);
            emit_support_tri_exact(bot_ring[0], bot_ring[2], bot_ring[1], vertices, indices);
        } else if m >= 4 {
            let ys = tier_ys(nodes[nid], y_plate, params);
            let c_top = Vec3::new(nodes[nid].x, ys[0], nodes[nid].z);
            let c_bot = Vec3::new(nodes[nid].x, ys[4], nodes[nid].z);
            for i in 0..m {
                let inx = (i + 1) % m;
                emit_support_tri_exact(c_top, top_ring[i], top_ring[inx], vertices, indices);
                emit_support_tri_exact(c_bot, bot_ring[inx], bot_ring[i], vertices, indices);
            }
        }
    }
}

fn emit_support_quad_exact(
    p0: Vec3,
    p1: Vec3,
    p2: Vec3,
    p3: Vec3,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    emit_support_tri_exact(p0, p1, p2, vertices, indices);
    emit_support_tri_exact(p0, p2, p3, vertices, indices);
}

fn emit_support_tri_exact(
    p0: Vec3,
    p1: Vec3,
    p2: Vec3,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
    let n_arr = if n.length_squared() > 1e-6 {
        n.to_array()
    } else {
        [0.0, 1.0, 0.0]
    };
    let base = vertices.len() as u32;
    for p in [p0, p1, p2] {
        vertices.push(MeshVertex {
            position: p.to_array(),
            normal: n_arr,
            is_ink: 2.0,
            face_index: -1.0,
        });
    }
    indices.extend_from_slice(&[base, base + 1, base + 2]);
}
