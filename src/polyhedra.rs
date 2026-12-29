use glam::{Vec2, Vec3};
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI};

use crate::model::{sanitize_any_dx_sides, sanitize_dx_sides, DiceConfig, DiceType};

/// A half-space plane `normal · x <= dist` defining a face of a convex polyhedron.
#[derive(Debug, Clone)]
pub struct HalfSpacePlane {
    pub normal: Vec3,
    pub dist: f32,
    /// `Some(i)` for editable numbered faces; `None` for structural/chamfer facets.
    pub label_index: Option<usize>,
    pub preferred_up: Option<Vec3>,
}

/// A single planar face of a convex polyhedral die.
#[derive(Debug, Clone)]
pub struct PolyhedronFace {
    /// Editable face index (`Some(0..N)`), or `None` for unnumbered cap/chamfer facets.
    pub label_index: Option<usize>,
    /// 3D polygon vertices in CCW order when viewed from outside.
    pub vertices_3d: Vec<Vec3>,
    /// Outward unit normal.
    pub normal: Vec3,
    /// Face centroid in 3D.
    pub center: Vec3,
    /// Orthonormal 2D right axis on the face plane.
    pub tangent_u: Vec3,
    /// Orthonormal 2D up axis on the face plane.
    pub tangent_v: Vec3,
    /// 2D polygon vertices in (tangent_u, tangent_v) coordinates centered at `center`.
    pub vertices_2d: Vec<Vec2>,
    /// Distance from `center` to the closest edge of `vertices_2d`.
    pub inradius: f32,
}

impl PolyhedronFace {
    pub fn from_vertices(
        label_index: Option<usize>,
        mut verts: Vec<Vec3>,
        preferred_up: Option<Vec3>,
    ) -> Self {
        let n = verts.len();
        assert!(n >= 3, "Polyhedron face must have at least 3 vertices");

        let center = verts.iter().copied().sum::<Vec3>() / (n as f32);
        let mut normal = (verts[1] - verts[0]).cross(verts[2] - verts[0]).normalize();

        // Ensure outward normal (convex polyhedron centered at origin).
        if normal.dot(center) < 0.0 {
            verts.reverse();
            normal = -normal;
        }

        // Choose a clean "up" direction on the face plane so numerals orient naturally.
        let up_hint = if let Some(hint) = preferred_up {
            hint
        } else if n == 3 {
            let best_v = verts
                .iter()
                .copied()
                .max_by(|a, b| a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap();
            (best_v - center).normalize()
        } else if normal.y.abs() < 0.92 {
            Vec3::Y
        } else {
            Vec3::Z
        };

        let mut tangent_v = up_hint - normal * up_hint.dot(normal);
        if tangent_v.length_squared() < 1e-6 {
            let fallback = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
            tangent_v = fallback - normal * fallback.dot(normal);
        }
        tangent_v = tangent_v.normalize();
        // Right-handed basis: tangent_u x tangent_v = normal => tangent_u = tangent_v x normal
        let tangent_u = tangent_v.cross(normal).normalize();
        let tangent_v = normal.cross(tangent_u).normalize();

        let vertices_2d: Vec<Vec2> = verts
            .iter()
            .map(|&v| {
                let d = v - center;
                Vec2::new(d.dot(tangent_u), d.dot(tangent_v))
            })
            .collect();

        // Compute inradius = min distance from origin (0,0) to each polygon edge.
        let mut inradius = f32::MAX;
        for i in 0..n {
            let a = vertices_2d[i];
            let b = vertices_2d[(i + 1) % n];
            let ab = b - a;
            let len = ab.length();
            if len > 1e-6 {
                let dist = (a.x * b.y - a.y * b.x).abs() / len;
                if dist < inradius {
                    inradius = dist;
                }
            }
        }

        Self {
            label_index,
            vertices_3d: verts,
            normal,
            center,
            tangent_u,
            tangent_v,
            vertices_2d,
            inradius,
        }
    }

    #[inline]
    pub fn local_to_world(&self, p: Vec2, z: f32) -> Vec3 {
        self.center + self.tangent_u * p.x + self.tangent_v * p.y + self.normal * z
    }
}

/// An edge of the shrunk inner core polyhedron to be swept into a cylindrical fillet.
#[derive(Debug, Clone)]
pub struct FilletEdge {
    pub a: Vec3,
    pub b: Vec3,
    pub normal_a: Vec3,
    pub normal_b: Vec3,
}

/// A vertex of the shrunk inner core polyhedron to be capped with a spherical corner patch.
#[derive(Debug, Clone)]
pub struct FilletCorner {
    pub center: Vec3,
    /// Incident face normals in CCW cyclic order around `center.normalize()`.
    pub cyclic_normals: Vec<Vec3>,
}

/// Complete geometric representation of a convex polyhedral die (sharp, chamfered, and/or filleted).
#[derive(Debug, Clone)]
pub struct PolyhedronSolid {
    pub faces: Vec<PolyhedronFace>,
    pub fillet_radius: f32,
    pub fillet_edges: Vec<FilletEdge>,
    pub fillet_corners: Vec<FilletCorner>,
}

fn build_chamfered_planes(config: &DiceConfig) -> Vec<HalfSpacePlane> {
    let mut planes = base_planes(config);
    let chamfer_mm = config.chamfer_mm;

    // Optional Vertex Chamfering: chop each unique vertex evenly toward the centroid.
    if chamfer_mm > 1e-4 {
        let base_faces = build_faces_from_planes(&planes);
        let unique_verts = collect_unique_vertices(&base_faces);
        if let Some(min_r) = unique_verts
            .iter()
            .map(|v| v.length())
            .reduce(f32::min)
        {
            let clamped = chamfer_mm.min(min_r * 0.34);
            for v in unique_verts {
                let len = v.length();
                if len > clamped + 1e-3 {
                    planes.push(HalfSpacePlane {
                        normal: v / len,
                        dist: len - clamped,
                        label_index: None,
                        preferred_up: None,
                    });
                }
            }
        }
    }

    planes
}

/// Build a complete convex polyhedron solid (supports chamfering, filleting, DX, and custom dimensions).
/// Note: `DiceType::D2` (Coin) is handled directly in `mesh_gen.rs` as an extruded 2D shape.
pub fn generate_polyhedron_solid(config: &DiceConfig) -> PolyhedronSolid {
    let planes = build_chamfered_planes(config);
    let fillet_radius_mm = config.fillet_radius_mm;

    // 2. Optional Edge Filleting via Minkowski sum: P_core ⊕ B(0, r).
    let min_dist = planes
        .iter()
        .map(|p| p.dist)
        .reduce(f32::min)
        .unwrap_or(1.0);
    let r = if fillet_radius_mm > 1e-4 {
        fillet_radius_mm.min(min_dist * 0.34)
    } else {
        0.0
    };

    if r <= 1e-4 {
        let mut faces = build_faces_from_planes(&planes);
        if config.dice_type == DiceType::ArchD4 {
            for f in &mut faces {
                if f.label_index.is_some() {
                    recenter_face_to_bbox_midpoint(f);
                }
            }
        }
        return PolyhedronSolid {
            faces,
            fillet_radius: 0.0,
            fillet_edges: Vec::new(),
            fillet_corners: Vec::new(),
        };
    }

    // Shrink every half-space inward by `r` to obtain the inner core polyhedron.
    let core_planes: Vec<HalfSpacePlane> = planes
        .iter()
        .map(|p| HalfSpacePlane {
            normal: p.normal,
            dist: (p.dist - r).max(0.05),
            label_index: p.label_index,
            preferred_up: p.preferred_up,
        })
        .collect();

    let core_faces = build_faces_from_planes(&core_planes);
    let (fillet_edges, fillet_corners) = extract_fillet_topology(&core_faces);

    // Translate each core face outward by `+r * normal` so it lies on its exact original plane!
    let mut offset_faces: Vec<PolyhedronFace> = core_faces
        .iter()
        .map(|cf| {
            let shifted: Vec<Vec3> = cf.vertices_3d.iter().map(|&v| v + cf.normal * r).collect();
            let up = Some(cf.tangent_v);
            PolyhedronFace::from_vertices(cf.label_index, shifted, up)
        })
        .collect();
    if config.dice_type == DiceType::ArchD4 {
        for f in &mut offset_faces {
            if f.label_index.is_some() {
                recenter_face_to_bbox_midpoint(f);
            }
        }
    }

    PolyhedronSolid {
        faces: offset_faces,
        fillet_radius: r,
        fillet_edges,
        fillet_corners,
    }
}

/// Convenience helper returning just the faces of a sharp polyhedron for a `DiceConfig`.
#[cfg(test)]
pub fn generate_polyhedron(config: &DiceConfig) -> Vec<PolyhedronFace> {
    generate_polyhedron_solid(config).faces
}

/// Extract all undirected outer edges `(a, b, normal_a, normal_b)` for a polyhedral die,
/// accounting for chamfering and optional edge fillet ridge offset.
pub(crate) fn extract_base_edges(config: &DiceConfig) -> Vec<(Vec3, Vec3, Vec3, Vec3)> {
    let solid = generate_polyhedron_solid(config);
    if solid.fillet_radius > 1e-4 && !solid.fillet_edges.is_empty() {
        let r = solid.fillet_radius;
        return solid
            .fillet_edges
            .into_iter()
            .map(|e| {
                let ridge_dir = (e.normal_a + e.normal_b).normalize_or_zero();
                (
                    e.a + ridge_dir * r,
                    e.b + ridge_dir * r,
                    e.normal_a,
                    e.normal_b,
                )
            })
            .collect();
    }

    let (edges, _) = extract_fillet_topology(&solid.faces);
    edges
        .into_iter()
        .map(|e| (e.a, e.b, e.normal_a, e.normal_b))
        .collect()
}

fn base_planes(config: &DiceConfig) -> Vec<HalfSpacePlane> {
    let size_mm = config.size_mm;
    let height_mm = config.height_mm;
    match config.dice_type {
        DiceType::D2 => Vec::new(),
        DiceType::D4 => planes_d4(size_mm),
        DiceType::CrystalD4 => planes_crystal_d4(size_mm, height_mm, config.crystal_tip_mm),
        DiceType::ArchD4 => planes_arch_d4(size_mm, height_mm),
        DiceType::WedgeD4 => planes_wedge_d4(size_mm, height_mm),
        DiceType::D6 => planes_d6(size_mm),
        DiceType::D8 => planes_d8(size_mm),
        DiceType::D10 | DiceType::D100 => planes_trapezohedron(5, size_mm, height_mm),
        DiceType::D12 => planes_d12(size_mm),
        DiceType::RhombicD12 => planes_rhombic_d12(size_mm, height_mm),
        DiceType::D20 => planes_d20(size_mm),
        DiceType::DX => {
            let n_half = (sanitize_dx_sides(config.dx_sides) / 2) as usize;
            planes_trapezohedron(n_half, size_mm, height_mm)
        }
        DiceType::CrystalDX => {
            planes_crystal_dx(config.dx_sides, size_mm, height_mm, config.crystal_tip_mm)
        }
        DiceType::TopDX => {
            planes_top_dx(config.dx_sides, size_mm, height_mm, config.crystal_tip_mm)
        }
        DiceType::GyroDX => {
            let n_half = (sanitize_dx_sides(config.dx_sides) / 2) as usize;
            planes_gyro_dx(n_half, size_mm, height_mm, config.crystal_tip_mm)
        }
    }
}

fn plane_from_verts(
    verts: &[Vec3],
    label_index: Option<usize>,
    preferred_up: Option<Vec3>,
) -> HalfSpacePlane {
    let center = verts.iter().copied().sum::<Vec3>() / (verts.len() as f32);
    let mut normal = (verts[1] - verts[0]).cross(verts[2] - verts[0]).normalize();
    if normal.dot(center) < 0.0 {
        normal = -normal;
    }
    let dist = normal.dot(verts[0]);
    HalfSpacePlane {
        normal,
        dist,
        label_index,
        preferred_up,
    }
}

/// Canonical 3D vertex directions of the standard D4 tetrahedron.
/// Vertex `k` corresponds to roll value `config.faces[k]` ("1".."4").
pub const D4_VERTEX_DIRS: [Vec3; 4] = [
    Vec3::new(1.0, 1.0, 1.0),
    Vec3::new(1.0, -1.0, -1.0),
    Vec3::new(-1.0, 1.0, -1.0),
    Vec3::new(-1.0, -1.0, 1.0),
];

fn planes_d4(size_mm: f32) -> Vec<HalfSpacePlane> {
    let scale = size_mm / (4.0 / 3.0_f32.sqrt());
    let v = D4_VERTEX_DIRS.map(|d| d * scale);
    let tris = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    tris.iter()
        .enumerate()
        .map(|(i, idx)| plane_from_verts(&[v[idx[0]], v[idx[1]], v[idx[2]]], Some(i), None))
        .collect()
}

fn planes_crystal_d4(width_mm: f32, body_length_mm: f32, tip_height_mm: f32) -> Vec<HalfSpacePlane> {
    // Elongated square prism (4 numbered rectangular side faces) capped by two square pyramids.
    let h = width_mm.max(4.0) * 0.5;
    let body_half_y = body_length_mm.max(4.0) * 0.5;
    let apex_y = body_half_y + tip_height_mm.max(1.5);

    let mut planes = Vec::with_capacity(12);

    // 4 numbered vertical side faces in opposite pairs (+Z, -Z, +X, -X) -> labels (1,4), (2,3).
    let side_normals = [Vec3::Z, -Vec3::Z, Vec3::X, -Vec3::X];
    for (i, n) in side_normals.into_iter().enumerate() {
        planes.push(HalfSpacePlane {
            normal: n,
            dist: h,
            label_index: Some(i),
            preferred_up: Some(Vec3::Y),
        });
    }

    // 4 upper pyramid cap triangles & 4 lower pyramid cap triangles (unnumbered structural facets).
    let top_apex = Vec3::new(0.0, apex_y, 0.0);
    let bot_apex = Vec3::new(0.0, -apex_y, 0.0);
    let top_ring = [
        Vec3::new(-h, body_half_y, h),
        Vec3::new(h, body_half_y, h),
        Vec3::new(h, body_half_y, -h),
        Vec3::new(-h, body_half_y, -h),
    ];
    let bot_ring = [
        Vec3::new(-h, -body_half_y, h),
        Vec3::new(h, -body_half_y, h),
        Vec3::new(h, -body_half_y, -h),
        Vec3::new(-h, -body_half_y, -h),
    ];

    for i in 0..4 {
        let j = (i + 1) % 4;
        planes.push(plane_from_verts(&[top_apex, top_ring[i], top_ring[j]], None, None));
        planes.push(plane_from_verts(&[bot_apex, bot_ring[j], bot_ring[i]], None, None));
    }

    planes
}

/// Recenter a face's local 2D origin to the midpoint of its 2D bounding box and recompute `inradius`.
/// Keeps 3D vertex world positions identical while avoiding vertex-density centroid bias on curved caps.
fn recenter_face_to_bbox_midpoint(face: &mut PolyhedronFace) {
    if face.vertices_2d.is_empty() {
        return;
    }
    let mut min_p = face.vertices_2d[0];
    let mut max_p = min_p;
    for &p in &face.vertices_2d[1..] {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let shift = (min_p + max_p) * 0.5;
    face.center += face.tangent_u * shift.x + face.tangent_v * shift.y;
    for p in &mut face.vertices_2d {
        *p -= shift;
    }

    let n = face.vertices_2d.len();
    let mut inradius = f32::MAX;
    for i in 0..n {
        let a = face.vertices_2d[i];
        let b = face.vertices_2d[(i + 1) % n];
        let ab = b - a;
        let len = ab.length();
        if len > 1e-6 {
            let dist = (a.x * b.y - a.y * b.x).abs() / len;
            if dist < inradius {
                inradius = dist;
            }
        }
    }
    if inradius.is_finite() {
        face.inradius = inradius;
    }
}

fn planes_arch_d4(width_mm: f32, length_mm: f32) -> Vec<HalfSpacePlane> {
    // Orthogonal double-arch ("curvy infinity") D4:
    // 4 congruent flat tombstone/arch faces with opposing semicircular rolling ends.
    let h = width_mm.max(6.0) * 0.5;
    let total_len = length_mm.max(width_mm.max(6.0) + 2.0);
    let a = (total_len * 0.5 - h).max(1.0);

    const N_ARC: usize = 20;
    let mut planes = Vec::with_capacity(4 + N_ARC * 2);

    // 4 numbered flat faces in opposite pairs: (-Y,+Y) -> (1,4), (-Z,+Z) -> (2,3).
    // Upright (+Y) points toward each face's rounded arch end.
    let flat_defs = [
        (-Vec3::Y, -Vec3::X),
        (Vec3::Y, -Vec3::X),
        (-Vec3::Z, Vec3::X),
        (Vec3::Z, Vec3::X),
    ];
    for (i, (normal, up)) in flat_defs.into_iter().enumerate() {
        planes.push(HalfSpacePlane {
            normal,
            dist: h,
            label_index: Some(i),
            preferred_up: Some(up),
        });
    }

    // Two orthogonal semicircular cylindrical rolling ends.
    for k in 1..=N_ARC {
        let theta = -FRAC_PI_2 + (k as f32) * (PI / ((N_ARC + 1) as f32));
        let (sin_t, cos_t) = theta.sin_cos();
        let dist = a * cos_t + h;

        // -X arch (curves across X-Z plane)
        planes.push(HalfSpacePlane {
            normal: Vec3::new(-cos_t, 0.0, sin_t),
            dist,
            label_index: None,
            preferred_up: None,
        });
        // +X arch (curves across X-Y plane)
        planes.push(HalfSpacePlane {
            normal: Vec3::new(cos_t, sin_t, 0.0),
            dist,
            label_index: None,
            preferred_up: None,
        });
    }

    planes
}

fn planes_wedge_d4(width_mm: f32, length_mm: f32) -> Vec<HalfSpacePlane> {
    // Tetragonal disphenoid ("wedge D4"):
    // 4 congruent isosceles triangle faces in opposite resting pairs (1,4) and (2,3).
    let a = width_mm.max(6.0) * 0.5;
    let c = length_mm.max(width_mm.max(6.0) * 0.85) * 0.5;

    let v = [
        Vec3::new(a, c, 0.0),
        Vec3::new(-a, c, 0.0),
        Vec3::new(0.0, -c, a),
        Vec3::new(0.0, -c, -a),
    ];

    let base_01 = (v[0] + v[1]) * 0.5;
    let base_23 = (v[2] + v[3]) * 0.5;

    vec![
        plane_from_verts(&[v[0], v[1], v[2]], Some(0), Some((v[2] - base_01).normalize())),
        plane_from_verts(&[v[0], v[3], v[1]], Some(1), Some((v[3] - base_01).normalize())),
        plane_from_verts(&[v[2], v[3], v[0]], Some(2), Some((v[0] - base_23).normalize())),
        plane_from_verts(&[v[2], v[1], v[3]], Some(3), Some((v[1] - base_23).normalize())),
    ]
}

fn planes_d6(size_mm: f32) -> Vec<HalfSpacePlane> {
    let h = size_mm * 0.5;
    // Opposite pairs: (+Z, -Z), (+X, -X), (+Y, -Y)
    let defs = [
        (Vec3::Z, Vec3::Y),
        (-Vec3::Z, Vec3::Y),
        (Vec3::X, Vec3::Y),
        (-Vec3::X, Vec3::Y),
        (Vec3::Y, -Vec3::Z),
        (-Vec3::Y, Vec3::Z),
    ];
    defs.into_iter()
        .enumerate()
        .map(|(i, (normal, up))| HalfSpacePlane {
            normal,
            dist: h,
            label_index: Some(i),
            preferred_up: Some(up),
        })
        .collect()
}

fn planes_d8(size_mm: f32) -> Vec<HalfSpacePlane> {
    let d = size_mm * 0.5;
    let s = 1.0 / 3.0_f32.sqrt();
    // 8 octahedral face normals in opposite pairs
    let defs = [
        (Vec3::new(s, s, s), Vec3::Y),
        (Vec3::new(-s, -s, -s), -Vec3::Y),
        (Vec3::new(s, s, -s), Vec3::Y),
        (Vec3::new(-s, -s, s), -Vec3::Y),
        (Vec3::new(-s, s, -s), Vec3::Y),
        (Vec3::new(s, -s, s), -Vec3::Y),
        (Vec3::new(-s, s, s), Vec3::Y),
        (Vec3::new(s, -s, -s), -Vec3::Y),
    ];
    defs.into_iter()
        .enumerate()
        .map(|(i, (normal, up))| HalfSpacePlane {
            normal,
            dist: d,
            label_index: Some(i),
            preferred_up: Some(up),
        })
        .collect()
}

fn planes_trapezohedron(n_half: usize, width_mm: f32, height_mm: f32) -> Vec<HalfSpacePlane> {
    // Generalized n-gonal trapezohedron (2 * n_half congruent planar 4-sided kite faces).
    // Works for D10/D100 (n_half = 5) and DX (n_half = 3..=50, i.e. 6..=100 even faces).
    let n = n_half.clamp(3, 50);
    let alpha = PI / (n as f32);
    let cos_a = alpha.cos();
    let k = (1.0 - cos_a) / (1.0 + cos_a); // Exact planarity ratio: h_ring / H = tan²(pi / 2n)

    let r = width_mm.max(4.0) * 0.5;
    let half_h = height_mm.max(4.0) * 0.5;
    let h_ring = half_h * k;

    let top = Vec3::new(0.0, half_h, 0.0);
    let bot = Vec3::new(0.0, -half_h, 0.0);

    let mut upper = Vec::with_capacity(n);
    let mut lower = Vec::with_capacity(n);
    for i in 0..n {
        let a_up = (i as f32) * (2.0 * PI / (n as f32));
        upper.push(Vec3::new(r * a_up.cos(), h_ring, r * a_up.sin()));
        let a_lo = a_up + alpha;
        lower.push(Vec3::new(r * a_lo.cos(), -h_ring, r * a_lo.sin()));
    }

    let mut planes = Vec::with_capacity(n * 2);
    // Upper ring: faces 0..n
    for i in 0..n {
        let u0 = upper[i];
        let l0 = lower[i];
        let u1 = upper[(i + 1) % n];
        let center = (top + u1 + l0 + u0) * 0.25;
        planes.push(plane_from_verts(
            &[top, u1, l0, u0],
            Some(i),
            Some((top - center).normalize()),
        ));
    }
    // Lower ring: faces n..2n, shifted by n/2 so face (n + i) sits opposite face i
    let opp_shift = n / 2;
    for i in 0..n {
        let j = (i + opp_shift) % n;
        let l0 = lower[j];
        let u1 = upper[(j + 1) % n];
        let l1 = lower[(j + 1) % n];
        let center = (bot + l0 + u1 + l1) * 0.25;
        planes.push(plane_from_verts(
            &[bot, l0, u1, l1],
            Some(n + i),
            Some((bot - center).normalize()),
        ));
    }
    planes
}

fn planes_crystal_dx(
    sides: u32,
    width_mm: f32,
    body_length_mm: f32,
    tip_height_mm: f32,
) -> Vec<HalfSpacePlane> {
    // Elongated n-sided prism (n numbered rectangular side faces) capped by two n-sided pyramids.
    let n = sanitize_any_dx_sides(sides) as usize;
    let r_in = width_mm.max(4.0) * 0.5;
    let body_half_y = body_length_mm.max(4.0) * 0.5;
    let apex_y = body_half_y + tip_height_mm.max(1.0);
    let alpha = PI / (n as f32);
    let r_circ = r_in / alpha.cos();

    let mut planes = Vec::with_capacity(n * 3);

    // n numbered vertical side faces
    for i in 0..n {
        let theta = (i as f32) * (2.0 * PI / (n as f32));
        planes.push(HalfSpacePlane {
            normal: Vec3::new(theta.cos(), 0.0, theta.sin()),
            dist: r_in,
            label_index: Some(i),
            preferred_up: Some(Vec3::Y),
        });
    }

    // Top and bottom n-sided pyramid cap triangles (unnumbered)
    let top_apex = Vec3::new(0.0, apex_y, 0.0);
    let bot_apex = Vec3::new(0.0, -apex_y, 0.0);
    let mut top_ring = Vec::with_capacity(n);
    let mut bot_ring = Vec::with_capacity(n);
    for k in 0..n {
        let angle = (k as f32) * (2.0 * PI / (n as f32)) - alpha;
        let x = r_circ * angle.cos();
        let z = r_circ * angle.sin();
        top_ring.push(Vec3::new(x, body_half_y, z));
        bot_ring.push(Vec3::new(x, -body_half_y, z));
    }

    for i in 0..n {
        let j = (i + 1) % n;
        planes.push(plane_from_verts(
            &[top_apex, top_ring[i], top_ring[j]],
            None,
            None,
        ));
        planes.push(plane_from_verts(
            &[bot_apex, bot_ring[j], bot_ring[i]],
            None,
            None,
        ));
    }

    planes
}

fn planes_top_dx(
    sides: u32,
    width_mm: f32,
    top_height_mm: f32,
    bot_height_mm: f32,
) -> Vec<HalfSpacePlane> {
    // Asymmetric n-gonal bipyramid ("spinning top"):
    // n numbered triangular faces on top (+Y), n unnumbered triangular faces on bottom (-Y)
    // with independently scalable top and bottom heights.
    let n = sanitize_any_dx_sides(sides) as usize;
    let r = width_mm.max(4.0) * 0.5;
    let top_h = top_height_mm.max(2.0);
    let bot_h = bot_height_mm.max(2.0);

    let top_apex = Vec3::new(0.0, top_h, 0.0);
    let bot_apex = Vec3::new(0.0, -bot_h, 0.0);
    let mut ring = Vec::with_capacity(n);
    for i in 0..n {
        let angle = (i as f32) * (2.0 * PI / (n as f32));
        ring.push(Vec3::new(r * angle.cos(), 0.0, r * angle.sin()));
    }

    let mut planes = Vec::with_capacity(n * 2);
    for i in 0..n {
        let j = (i + 1) % n;
        let v0 = ring[i];
        let v1 = ring[j];
        let edge_mid = (v0 + v1) * 0.5;
        planes.push(plane_from_verts(
            &[top_apex, v0, v1],
            Some(i),
            Some((top_apex - edge_mid).normalize()),
        ));
        planes.push(plane_from_verts(&[bot_apex, v1, v0], None, None));
    }

    planes
}

fn planes_gyro_dx(
    n_half: usize,
    width_mm: f32,
    body_length_mm: f32,
    tip_height_mm: f32,
) -> Vec<HalfSpacePlane> {
    // Gyroelongated m-gonal bipyramid (fusion of Crystal D4 and DX):
    // Middle antiprism belt of 2*m alternating numbered triangular faces,
    // capped by unnumbered m-sided pyramids on top and bottom.
    let m = n_half.clamp(3, 50);
    let alpha = PI / (m as f32);
    let cos_a = alpha.cos();
    let r = width_mm.max(4.0) * 0.5;
    let body_half_y = body_length_mm.max(4.0) * 0.5;

    // Enforce strict convexity so the pyramid caps never bevel away the alternating belt faces.
    let max_convex_tip = (2.0 * body_half_y * cos_a / (1.0 - cos_a).max(1e-5)).max(1.5);
    let tip_h = tip_height_mm.max(1.0).min(max_convex_tip * 0.85);
    let apex_y = body_half_y + tip_h;

    let mut upper = Vec::with_capacity(m);
    let mut lower = Vec::with_capacity(m);
    for i in 0..m {
        let a_up = (i as f32) * (2.0 * PI / (m as f32));
        upper.push(Vec3::new(r * a_up.cos(), body_half_y, r * a_up.sin()));
        let a_lo = a_up + alpha;
        lower.push(Vec3::new(r * a_lo.cos(), -body_half_y, r * a_lo.sin()));
    }

    let mut planes = Vec::with_capacity(m * 4);

    // Downward-pointing belt triangles: faces 0..m (labels 1, 3, ..., 2m-1)
    for i in 0..m {
        let u0 = upper[i];
        let u1 = upper[(i + 1) % m];
        let l0 = lower[i];
        let top_mid = (u0 + u1) * 0.5;
        planes.push(plane_from_verts(
            &[u0, u1, l0],
            Some(i),
            Some((top_mid - l0).normalize()),
        ));
    }

    // Upward-pointing belt triangles: faces m..2m (opposite-paired labels 2m, 2m-2, ..., 2)
    let opp_shift = m / 2;
    for i in 0..m {
        let j = (i + opp_shift) % m;
        let l0 = lower[j];
        let l1 = lower[(j + 1) % m];
        let u1 = upper[(j + 1) % m];
        let bot_mid = (l0 + l1) * 0.5;
        planes.push(plane_from_verts(
            &[l0, l1, u1],
            Some(m + i),
            Some((u1 - bot_mid).normalize()),
        ));
    }

    // Top and bottom unnumbered m-sided pyramid caps
    let top_apex = Vec3::new(0.0, apex_y, 0.0);
    let bot_apex = Vec3::new(0.0, -apex_y, 0.0);
    for i in 0..m {
        let j = (i + 1) % m;
        planes.push(plane_from_verts(&[top_apex, upper[i], upper[j]], None, None));
        planes.push(plane_from_verts(&[bot_apex, lower[j], lower[i]], None, None));
    }

    planes
}

fn planes_d12(size_mm: f32) -> Vec<HalfSpacePlane> {
    let phi = (1.0 + 5.0_f32.sqrt()) * 0.5;
    let r_in = size_mm * 0.5;
    let normals = [
        Vec3::new(0.0, 1.0, phi),
        Vec3::new(0.0, -1.0, -phi),
        Vec3::new(0.0, -1.0, phi),
        Vec3::new(0.0, 1.0, -phi),
        Vec3::new(1.0, phi, 0.0),
        Vec3::new(-1.0, -phi, 0.0),
        Vec3::new(-1.0, phi, 0.0),
        Vec3::new(1.0, -phi, 0.0),
        Vec3::new(phi, 0.0, 1.0),
        Vec3::new(-phi, 0.0, -1.0),
        Vec3::new(-phi, 0.0, 1.0),
        Vec3::new(phi, 0.0, -1.0),
    ];
    normals
        .into_iter()
        .enumerate()
        .map(|(i, n)| HalfSpacePlane {
            normal: n.normalize(),
            dist: r_in,
            label_index: Some(i),
            preferred_up: None,
        })
        .collect()
}

fn planes_rhombic_d12(width_mm: f32, height_mm: f32) -> Vec<HalfSpacePlane> {
    // Rhombic dodecahedron with independent horizontal width and vertical height scaling.
    // Affine scaling keeps all 12 faces 100% planar rhombi!
    let r_in = width_mm.max(4.0) * 0.5;
    let y_scale = (height_mm / width_mm.max(1.0)).clamp(0.35, 3.0);
    let inv_scale = Vec3::new(1.0, 1.0 / y_scale, 1.0);

    let normals = [
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(-1.0, -1.0, 0.0),
        Vec3::new(1.0, -1.0, 0.0),
        Vec3::new(-1.0, 1.0, 0.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(-1.0, 0.0, -1.0),
        Vec3::new(1.0, 0.0, -1.0),
        Vec3::new(-1.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 1.0),
        Vec3::new(0.0, -1.0, -1.0),
        Vec3::new(0.0, 1.0, -1.0),
        Vec3::new(0.0, -1.0, 1.0),
    ];
    normals
        .into_iter()
        .enumerate()
        .map(|(i, n)| {
            let n0 = n.normalize();
            let scaled_n = n0 * inv_scale;
            let len = scaled_n.length();
            HalfSpacePlane {
                normal: scaled_n / len,
                dist: r_in / len,
                label_index: Some(i),
                preferred_up: Some(Vec3::Y),
            }
        })
        .collect()
}

fn planes_d20(size_mm: f32) -> Vec<HalfSpacePlane> {
    let phi = (1.0 + 5.0_f32.sqrt()) * 0.5;
    let r_in_unit = (phi * phi) / 3.0_f32.sqrt();
    let scale = (size_mm * 0.5) / r_in_unit;

    let verts = [
        Vec3::new(-1.0, phi, 0.0) * scale,
        Vec3::new(1.0, phi, 0.0) * scale,
        Vec3::new(-1.0, -phi, 0.0) * scale,
        Vec3::new(1.0, -phi, 0.0) * scale,
        Vec3::new(0.0, -1.0, phi) * scale,
        Vec3::new(0.0, 1.0, phi) * scale,
        Vec3::new(0.0, -1.0, -phi) * scale,
        Vec3::new(0.0, 1.0, -phi) * scale,
        Vec3::new(phi, 0.0, -1.0) * scale,
        Vec3::new(phi, 0.0, 1.0) * scale,
        Vec3::new(-phi, 0.0, -1.0) * scale,
        Vec3::new(-phi, 0.0, 1.0) * scale,
    ];

    let raw_tris = [
        [0, 11, 5],
        [3, 8, 6],
        [0, 5, 1],
        [3, 6, 2],
        [0, 1, 7],
        [3, 2, 4],
        [0, 7, 10],
        [3, 4, 9],
        [0, 10, 11],
        [3, 9, 8],
        [1, 5, 9],
        [2, 6, 10],
        [5, 11, 4],
        [6, 8, 7],
        [11, 10, 2],
        [8, 9, 1],
        [10, 7, 6],
        [9, 4, 5],
        [7, 1, 8],
        [4, 2, 11],
    ];

    raw_tris
        .iter()
        .enumerate()
        .map(|(i, idx)| plane_from_verts(&[verts[idx[0]], verts[idx[1]], verts[idx[2]]], Some(i), None))
        .collect()
}

// ---------------------------------------------------------------------------
// 3D Half-Space Intersection & Fillet Topology Extraction
// ---------------------------------------------------------------------------

fn build_faces_from_planes(planes: &[HalfSpacePlane]) -> Vec<PolyhedronFace> {
    let mut faces = Vec::with_capacity(planes.len());
    let max_dist = planes
        .iter()
        .map(|p| p.dist.abs())
        .fold(1.0_f32, f32::max);
    let big = (max_dist * 12.0).max(50.0);

    for (i, pi) in planes.iter().enumerate() {
        let n = pi.normal;
        let p0 = n * pi.dist;
        let u = if n.y.abs() < 0.9 {
            Vec3::Y.cross(n).normalize()
        } else {
            Vec3::X.cross(n).normalize()
        };
        let v = n.cross(u).normalize();

        let mut poly = vec![
            p0 - u * big - v * big,
            p0 + u * big - v * big,
            p0 + u * big + v * big,
            p0 - u * big + v * big,
        ];

        for (j, pj) in planes.iter().enumerate() {
            if i == j {
                continue;
            }
            poly = clip_polygon_3d_halfspace(&poly, pj.normal, pj.dist);
            if poly.len() < 3 {
                break;
            }
        }

        // Deduplicate near-identical consecutive vertices (collapses floating-point micro-edges at high-degree poles)
        let mut cleaned: Vec<Vec3> = Vec::with_capacity(poly.len());
        for pt in poly {
            if cleaned
                .last()
                .map_or(true, |last| last.distance_squared(pt) > 1e-5)
            {
                cleaned.push(pt);
            }
        }
        if cleaned.len() >= 2
            && cleaned
                .first()
                .unwrap()
                .distance_squared(*cleaned.last().unwrap())
                < 1e-5
        {
            cleaned.pop();
        }

        if cleaned.len() >= 3 {
            // Check non-degenerate area
            let area2 = (cleaned[1] - cleaned[0])
                .cross(cleaned[2] - cleaned[0])
                .length();
            if area2 > 1e-6 {
                faces.push(PolyhedronFace::from_vertices(
                    pi.label_index,
                    cleaned,
                    pi.preferred_up,
                ));
            }
        }
    }

    faces
}

fn clip_polygon_3d_halfspace(poly: &[Vec3], plane_n: Vec3, plane_d: f32) -> Vec<Vec3> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    if poly.is_empty() {
        return out;
    }
    let eps = 1e-5;
    let mut prev = *poly.last().unwrap();
    let mut prev_dist = plane_n.dot(prev) - plane_d;

    for &curr in poly {
        let curr_dist = plane_n.dot(curr) - plane_d;
        let prev_in = prev_dist <= eps;
        let curr_in = curr_dist <= eps;

        if curr_in {
            if !prev_in {
                let denom = prev_dist - curr_dist;
                if denom.abs() > 1e-9 {
                    let t = (prev_dist / denom).clamp(0.0, 1.0);
                    out.push(prev.lerp(curr, t));
                }
            }
            out.push(curr);
        } else if prev_in {
            let denom = prev_dist - curr_dist;
            if denom.abs() > 1e-9 {
                let t = (prev_dist / denom).clamp(0.0, 1.0);
                out.push(prev.lerp(curr, t));
            }
        }

        prev = curr;
        prev_dist = curr_dist;
    }

    out
}

const WELD_EPS_SQ: f32 = 0.02 * 0.02;

fn collect_unique_vertices(faces: &[PolyhedronFace]) -> Vec<Vec3> {
    let mut unique: Vec<Vec3> = Vec::new();
    for f in faces {
        for &v in &f.vertices_3d {
            if !unique.iter().any(|u| u.distance_squared(v) < WELD_EPS_SQ) {
                unique.push(v);
            }
        }
    }
    unique
}

fn extract_fillet_topology(core_faces: &[PolyhedronFace]) -> (Vec<FilletEdge>, Vec<FilletCorner>) {
    // Assign canonical IDs to unique core vertices using Euclidean distance clustering
    // (immune to fixed-grid rounding boundary splits across scales).
    let mut verts: Vec<Vec3> = Vec::new();
    let mut vert_incident_normals: Vec<Vec<Vec3>> = Vec::new();

    // Map undirected edge (min_id, max_id) -> list of (directed_a, directed_b, face_normal)
    let mut edge_map: HashMap<(usize, usize), Vec<(usize, usize, Vec3)>> = HashMap::new();

    for face in core_faces {
        let m = face.vertices_3d.len();
        let mut vids: Vec<usize> = Vec::with_capacity(m);
        for &v in &face.vertices_3d {
            let id = if let Some(existing_id) = verts
                .iter()
                .position(|existing| existing.distance_squared(v) < WELD_EPS_SQ)
            {
                existing_id
            } else {
                let id = verts.len();
                verts.push(v);
                vert_incident_normals.push(Vec::new());
                id
            };
            vids.push(id);
            vert_incident_normals[id].push(face.normal);
        }
        for i in 0..m {
            let a = vids[i];
            let b = vids[(i + 1) % m];
            if a == b {
                continue;
            }
            let key = if a < b { (a, b) } else { (b, a) };
            edge_map.entry(key).or_default().push((a, b, face.normal));
        }
    }

    let mut fillet_edges = Vec::new();
    for list in edge_map.values() {
        if list.len() == 2 {
            let (a0, b0, n0) = list[0];
            let (_, _, n1) = list[1];
            fillet_edges.push(FilletEdge {
                a: verts[a0],
                b: verts[b0],
                normal_a: n0,
                normal_b: n1,
            });
        }
    }

    let mut fillet_corners = Vec::new();
    for (vid, normals) in vert_incident_normals.into_iter().enumerate() {
        if normals.len() < 3 {
            continue;
        }
        let center = verts[vid];
        let avg_n = normals.iter().copied().sum::<Vec3>().normalize_or_zero();
        if avg_n.length_squared() < 0.5 {
            continue;
        }
        let u = if avg_n.y.abs() < 0.9 {
            Vec3::Y.cross(avg_n).normalize()
        } else {
            Vec3::X.cross(avg_n).normalize()
        };
        let v = avg_n.cross(u).normalize();

        let mut sorted = normals;
        sorted.sort_by(|a, b| {
            let ang_a = a.dot(v).atan2(a.dot(u));
            let ang_b = b.dot(v).atan2(b.dot(u));
            ang_a.partial_cmp(&ang_b).unwrap_or(std::cmp::Ordering::Equal)
        });

        fillet_corners.push(FilletCorner {
            center,
            cyclic_normals: sorted,
        });
    }

    (fillet_edges, fillet_corners)
}
