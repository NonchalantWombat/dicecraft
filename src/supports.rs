use glam::{Quat, Vec3};
use std::f32::consts::FRAC_PI_2;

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

    // Collect edges to support with vertical fin walls.
    let support_edges = if config.dice_type == DiceType::D2 {
        select_coin_support_edges(config, rot, min_y, max_y)
    } else {
        select_polyhedron_support_edges(&base_edges, rot, min_y, max_y)
    };

    for (a, b) in support_edges {
        emit_fin_solid(
            a,
            b,
            y_plate,
            &params,
            &mut mesh.vertices,
            &mut mesh.indices,
        );
    }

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

fn emit_fin_solid(
    a: Vec3,
    b: Vec3,
    y_plate: f32,
    params: &SupportParams,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    let dx = b.x - a.x;
    let dz = b.z - a.z;
    let horiz_len = dx.hypot(dz);
    if horiz_len < 0.05 {
        return;
    }

    // Horizontal perpendicular unit normal to the projected line in XZ.
    let side_n = Vec3::new(-dz / horiz_len, 0.0, dx / horiz_len);
    let end_dir = (b - a).normalize_or_zero();
    if end_dir.length_squared() < 0.5 {
        return;
    }

    let prof_a = build_fin_profile(a, side_n, y_plate, params);
    let prof_b = build_fin_profile(b, side_n, y_plate, params);
    let fin_center = (a + b) * 0.5;
    let fin_mid = Vec3::new(fin_center.x, y_plate + params.lift_mm * 0.5, fin_center.z);

    // 8 side quads connecting prof_a[k] -> prof_b[k] around the perimeter
    for k in 0..8 {
        let kn = (k + 1) % 8;
        let p00 = prof_a[k];
        let p10 = prof_a[kn];
        let p11 = prof_b[kn];
        let p01 = prof_b[k];

        let q_center = (p00 + p10 + p11 + p01) * 0.25;
        let outward_hint = (q_center - fin_mid).normalize_or_zero();
        emit_support_quad(p00, p10, p11, p01, outward_hint, vertices, indices);
    }

    // End-caps at A (facing -end_dir) and B (facing +end_dir)
    emit_profile_cap(&prof_a, -end_dir, vertices, indices);
    emit_profile_cap(&prof_b, end_dir, vertices, indices);
}

fn build_fin_profile(p: Vec3, side_n: Vec3, y_plate: f32, params: &SupportParams) -> [Vec3; 8] {
    let tip_half = params.tip_thickness_mm * 0.5;
    let body_half = params.body_thickness_mm * 0.5;
    let flange_half = params.base_flange_width_mm * 0.5;

    let y_top = p.y + params.penetration_mm;
    let y_flange_top = y_plate + params.base_flange_height_mm;
    let y_shoulder = (p.y - params.taper_height_mm)
        .max(y_flange_top + 0.05)
        .min(y_top - 0.05);

    [
        Vec3::new(p.x, y_top, p.z) + side_n * tip_half,
        Vec3::new(p.x, y_top, p.z) - side_n * tip_half,
        Vec3::new(p.x, y_shoulder, p.z) - side_n * body_half,
        Vec3::new(p.x, y_flange_top, p.z) - side_n * body_half,
        Vec3::new(p.x, y_plate, p.z) - side_n * flange_half,
        Vec3::new(p.x, y_plate, p.z) + side_n * flange_half,
        Vec3::new(p.x, y_flange_top, p.z) + side_n * body_half,
        Vec3::new(p.x, y_shoulder, p.z) + side_n * body_half,
    ]
}

fn emit_support_quad(
    p00: Vec3,
    p10: Vec3,
    p11: Vec3,
    p01: Vec3,
    outward_hint: Vec3,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    let raw_n = (p10 - p00).cross(p11 - p00).normalize_or_zero();
    if raw_n.length_squared() < 0.25 {
        return;
    }
    let flip = raw_n.dot(outward_hint) < 0.0;
    let n = if flip { -raw_n } else { raw_n }.to_array();

    let base = vertices.len() as u32;
    for p in [p00, p10, p11, p01] {
        vertices.push(MeshVertex {
            position: p.to_array(),
            normal: n,
            is_ink: 2.0,
            face_index: -1.0,
        });
    }

    if !flip {
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    } else {
        indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
    }
}

fn emit_profile_cap(
    prof: &[Vec3; 8],
    outward_normal: Vec3,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    let n = outward_normal.normalize_or_zero();
    let n_arr = n.to_array();
    let base = vertices.len() as u32;
    for &p in prof {
        vertices.push(MeshVertex {
            position: p.to_array(),
            normal: n_arr,
            is_ink: 2.0,
            face_index: -1.0,
        });
    }

    // Triangulate the 3 horizontal trapezoid/rectangle rungs:
    // (0,1,2,7), (2,3,6,7), (3,4,5,6)
    let tris = [
        [0u32, 1, 2],
        [0, 2, 7],
        [2, 3, 6],
        [2, 6, 7],
        [3, 4, 5],
        [3, 5, 6],
    ];
    for [a, b, c] in tris {
        let pa = prof[a as usize];
        let pb = prof[b as usize];
        let pc = prof[c as usize];
        let tri_n = (pb - pa).cross(pc - pa);
        if tri_n.dot(n) >= 0.0 {
            indices.extend_from_slice(&[base + a, base + b, base + c]);
        } else {
            indices.extend_from_slice(&[base + a, base + c, base + b]);
        }
    }
}
