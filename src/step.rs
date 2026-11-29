use glam::{Vec2, Vec3};
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::fmt::Write as _;

use crate::mesh_gen::{
    extract_coin_face_glyph_contours, extract_face_glyph_contours, make_circle_contour,
};
use crate::model::{DiceConfig, DiceType, EngraveMode, FaceConfig};
use crate::polyhedra::{generate_polyhedron_solid, FilletCorner, FilletEdge, PolyhedronFace};
use crate::vector_2d::{
    normalize_winding_by_nesting, point_in_polygon, signed_area, svg_to_contours, Contour,
};

/// Serialize a `DiceConfig` into a **true analytic ISO 10303-21 STEP (AP214)**
/// `MANIFOLD_SOLID_BREP` (`ADVANCED_BREP_SHAPE_REPRESENTATION`) in millimeter units.
///
/// - Planar die faces, recessed floors, and raised caps are single `PLANE` `ADVANCED_FACE`s
///   with exact inner `FACE_BOUND` cutouts (zero interior triangulation).
/// - Filleted edges are true analytic `CYLINDRICAL_SURFACE`s bounded by `CIRCLE` arcs.
/// - Filleted corners are true analytic `SPHERICAL_SURFACE`s bounded by shared `CIRCLE` arcs.
/// - Circular D2 coins use true `PLANE` + `CYLINDRICAL_SURFACE` + `CIRCLE` geometry.
pub fn to_step(config: &DiceConfig, font_bytes: &[u8], part_name: &str) -> String {
    let mut b = StepBrepBuilder::new(part_name);

    if config.dice_type == DiceType::D2 {
        build_coin_brep(&mut b, config, font_bytes);
    } else {
        build_polyhedron_brep(&mut b, config, font_bytes);
    }

    b.finish()
}

// ---------------------------------------------------------------------------
// Polyhedron Analytic B-Rep Construction
// ---------------------------------------------------------------------------

fn build_polyhedron_brep(b: &mut StepBrepBuilder, config: &DiceConfig, font_bytes: &[u8]) {
    let solid = generate_polyhedron_solid(config);
    let depth = config.depth_mm.clamp(0.05, config.size_mm * 0.25);
    let mut warnings = Vec::new();

    for face in &solid.faces {
        if let Some(label_idx) = face.label_index {
            let face_cfg = config
                .faces
                .get(label_idx)
                .cloned()
                .unwrap_or_else(|| FaceConfig::new(""));

            let glyph_contours = extract_face_glyph_contours(
                face,
                label_idx,
                &face_cfg,
                config,
                font_bytes,
                &mut warnings,
            );

            emit_engraved_or_embossed_planar_brep(
                b,
                face,
                std::slice::from_ref(&face.vertices_2d),
                &glyph_contours,
                depth,
                config.engrave_mode,
            );
        } else {
            // Single planar face (Crystal D4 pyramid caps or vertex chamfer facets)
            let pts: Vec<Vec3> = face
                .vertices_2d
                .iter()
                .map(|&p| face.local_to_world(p, 0.0))
                .collect();
            b.add_planar_face(face.center, face.normal, face.tangent_u, &pts, &[]);
        }
    }

    // True analytic cylindrical edge fillets and spherical corner patches
    if solid.fillet_radius > 1e-4 {
        for edge in &solid.fillet_edges {
            emit_analytic_fillet_edge(b, edge, solid.fillet_radius);
        }
        for corner in &solid.fillet_corners {
            emit_analytic_fillet_corner(b, corner, solid.fillet_radius);
        }
    }
}

fn emit_analytic_fillet_edge(b: &mut StepBrepBuilder, edge: &FilletEdge, r: f32) {
    let e_vec = edge.b - edge.a;
    let len = e_vec.length();
    if len < 1e-5 {
        return;
    }
    let e_dir = e_vec / len;

    // Orient (n_a, n_b) so that (n_a × n_b) aligns with +e_dir.
    let (n_a, n_b) = if edge.normal_a.cross(edge.normal_b).dot(e_dir) >= 0.0 {
        (edge.normal_a, edge.normal_b)
    } else {
        (edge.normal_b, edge.normal_a)
    };

    let va_na = b.vertex(edge.a + n_a * r);
    let va_nb = b.vertex(edge.a + n_b * r);
    let vb_nb = b.vertex(edge.b + n_b * r);
    let vb_na = b.vertex(edge.b + n_a * r);

    // CCW loop viewed from outside the cylinder:
    // 1. arc at a: va_na -> va_nb (around +e_dir)
    // 2. line along n_b: va_nb -> vb_nb
    // 3. arc at b: vb_nb -> vb_na (around -e_dir, i.e. reverse of +e_dir)
    // 4. line along n_a: vb_na -> va_na
    let e0 = b.circle_edge(va_na, va_nb, edge.a, e_dir, r);
    let e1 = b.line_edge(va_nb, vb_nb);
    let e2 = b.circle_edge(vb_nb, vb_na, edge.b, -e_dir, r);
    let e3 = b.line_edge(vb_na, va_na);

    let cyl_id = b.add_cylindrical_surface(edge.a, e_dir, n_a, r);
    b.add_advanced_face_with_edges(cyl_id, &[e0, e1, e2, e3], &[]);
}

fn emit_analytic_fillet_corner(b: &mut StepBrepBuilder, corner: &FilletCorner, r: f32) {
    let m = corner.cyclic_normals.len();
    if m < 3 {
        return;
    }
    let avg_n = corner
        .cyclic_normals
        .iter()
        .copied()
        .sum::<Vec3>()
        .normalize_or_zero();
    if avg_n.length_squared() < 0.5 {
        return;
    }

    let mut edges = Vec::with_capacity(m);
    for i in 0..m {
        let n0 = corner.cyclic_normals[i];
        let n1 = corner.cyclic_normals[(i + 1) % m];
        let axis = n0.cross(n1).normalize_or_zero();
        if axis.length_squared() < 0.5 {
            continue;
        }
        let v0 = b.vertex(corner.center + n0 * r);
        let v1 = b.vertex(corner.center + n1 * r);
        edges.push(b.circle_edge(v0, v1, corner.center, axis, r));
    }

    if edges.len() >= 3 {
        let ref_u = (corner.cyclic_normals[0] - avg_n * corner.cyclic_normals[0].dot(avg_n))
            .normalize_or_zero();
        let ref_u = if ref_u.length_squared() > 0.25 {
            ref_u
        } else {
            any_perp(avg_n)
        };
        let sph_id = b.add_spherical_surface(corner.center, avg_n, ref_u, r);
        b.add_advanced_face_with_edges(sph_id, &edges, &[]);
    }
}

// ---------------------------------------------------------------------------
// Coin (D2) Analytic B-Rep Construction
// ---------------------------------------------------------------------------

fn build_coin_brep(b: &mut StepBrepBuilder, config: &DiceConfig, font_bytes: &[u8]) {
    let radius = config.size_mm * 0.5;
    let thickness = config.coin_thickness_mm.clamp(1.0, config.size_mm * 0.6);
    let half_t = thickness * 0.5;
    let depth = config.depth_mm.clamp(0.05, half_t * 0.65);
    let mut warnings = Vec::new();

    let rim_r = if config.fillet_radius_mm > 1e-4 {
        config.fillet_radius_mm.min(half_t * 0.48).min(radius * 0.25)
    } else {
        0.0
    };

    // Pure analytic circular cylinder coin when no custom SVG outline and no rim fillet.
    if config.coin_outline_svg.is_none() && rim_r <= 1e-4 {
        let top_face = PolyhedronFace {
            label_index: Some(0),
            vertices_3d: Vec::new(),
            normal: Vec3::Y,
            center: Vec3::new(0.0, half_t, 0.0),
            tangent_u: Vec3::X,
            tangent_v: -Vec3::Z,
            vertices_2d: Vec::new(),
            inradius: radius * 0.88,
        };
        let bot_face = PolyhedronFace {
            label_index: Some(1),
            vertices_3d: Vec::new(),
            normal: -Vec3::Y,
            center: Vec3::new(0.0, -half_t, 0.0),
            tangent_u: Vec3::X,
            tangent_v: Vec3::Z,
            vertices_2d: Vec::new(),
            inradius: radius * 0.88,
        };

        // 4 seam vertices on the top & bottom circles at X = +R and X = -R
        let top_px = b.vertex(Vec3::new(radius, half_t, 0.0));
        let top_nx = b.vertex(Vec3::new(-radius, half_t, 0.0));
        let bot_px = b.vertex(Vec3::new(radius, -half_t, 0.0));
        let bot_nx = b.vertex(Vec3::new(-radius, -half_t, 0.0));

        // Top circle CCW around +Y: (+R,0) -> (-R,0) via -Z, then (-R,0) -> (+R,0) via +Z
        let top_arc1 = b.semicircle_edge(
            top_px,
            top_nx,
            Vec3::new(0.0, half_t, 0.0),
            Vec3::Y,
            Vec3::X,
            radius,
        );
        let top_arc2 = b.semicircle_edge(
            top_nx,
            top_px,
            Vec3::new(0.0, half_t, 0.0),
            Vec3::Y,
            -Vec3::X,
            radius,
        );

        // Bottom circle CCW around -Y: (+R,0) -> (-R,0) via +Z, then (-R,0) -> (+R,0) via -Z
        let bot_arc1 = b.semicircle_edge(
            bot_px,
            bot_nx,
            Vec3::new(0.0, -half_t, 0.0),
            -Vec3::Y,
            Vec3::X,
            radius,
        );
        let bot_arc2 = b.semicircle_edge(
            bot_nx,
            bot_px,
            Vec3::new(0.0, -half_t, 0.0),
            -Vec3::Y,
            -Vec3::X,
            radius,
        );

        // Vertical seam lines
        let seam_px_up = b.line_edge(bot_px, top_px);
        let seam_nx_up = b.line_edge(bot_nx, top_nx);

        // Emit top & bottom analytic planes with any engraved/embossed glyph cutouts
        for (idx, (face, outer_edges)) in [
            (&top_face, [top_arc1, top_arc2]),
            (&bot_face, [bot_arc1, bot_arc2]),
        ]
        .into_iter()
        .enumerate()
        {
            let face_cfg = config
                .faces
                .get(idx)
                .cloned()
                .unwrap_or_else(|| FaceConfig::new(""));
            let glyphs = extract_coin_face_glyph_contours(
                face,
                idx,
                &face_cfg,
                config,
                font_bytes,
                &mut warnings,
            );
            emit_engraved_or_embossed_custom_outer_brep(
                b,
                face,
                &outer_edges,
                &glyphs,
                depth,
                config.engrave_mode,
            );
        }

        // Two analytic half-cylinders forming the smooth circular coin rim
        let cyl_surf = b.add_cylindrical_surface(Vec3::ZERO, Vec3::Y, Vec3::X, radius);
        // Half-cylinder 1 (-Z side): bot_nx -> bot_px (reverse bot_arc2), bot_px -> top_px, top_px -> top_nx (reverse top_arc1), top_nx -> bot_nx
        b.add_advanced_face_with_edges(
            cyl_surf,
            &[
                flip(bot_arc2),
                seam_px_up,
                flip(top_arc1),
                flip(seam_nx_up),
            ],
            &[],
        );
        // Half-cylinder 2 (+Z side): bot_px -> bot_nx (reverse bot_arc1), bot_nx -> top_nx, top_nx -> top_px (reverse top_arc2), top_px -> bot_px
        b.add_advanced_face_with_edges(
            cyl_surf,
            &[
                flip(bot_arc1),
                seam_nx_up,
                flip(top_arc2),
                flip(seam_px_up),
            ],
            &[],
        );
        return;
    }

    // Custom SVG outline or filleted rim coin: exact planar top/bottom faces + clean quad rim bands.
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

    let rim_inset_scale = if rim_r > 1e-4 {
        ((radius - rim_r) / radius).clamp(0.65, 0.995)
    } else {
        1.0
    };

    let face_outline_top: Vec<Contour> = outline_contours
        .iter()
        .map(|c| c.iter().map(|&p| p * rim_inset_scale).collect())
        .collect();
    let mut face_outline_bot: Vec<Contour> = face_outline_top
        .iter()
        .map(|c| {
            let mut m: Vec<Vec2> = c.iter().map(|&p| Vec2::new(p.x, -p.y)).collect();
            m.reverse();
            m
        })
        .collect();
    normalize_winding_by_nesting(&mut face_outline_bot);

    let top_face = PolyhedronFace {
        label_index: Some(0),
        vertices_3d: Vec::new(),
        normal: Vec3::Y,
        center: Vec3::new(0.0, half_t, 0.0),
        tangent_u: Vec3::X,
        tangent_v: -Vec3::Z,
        vertices_2d: face_outline_top[0].clone(),
        inradius: radius * rim_inset_scale * 0.88,
    };
    let bot_face = PolyhedronFace {
        label_index: Some(1),
        vertices_3d: Vec::new(),
        normal: -Vec3::Y,
        center: Vec3::new(0.0, -half_t, 0.0),
        tangent_u: Vec3::X,
        tangent_v: Vec3::Z,
        vertices_2d: face_outline_bot[0].clone(),
        inradius: radius * rim_inset_scale * 0.88,
    };

    for (idx, (face, outline)) in [
        (&top_face, &face_outline_top),
        (&bot_face, &face_outline_bot),
    ]
    .into_iter()
    .enumerate()
    {
        let face_cfg = config
            .faces
            .get(idx)
            .cloned()
            .unwrap_or_else(|| FaceConfig::new(""));
        let glyphs = extract_coin_face_glyph_contours(
            face,
            idx,
            &face_cfg,
            config,
            font_bytes,
            &mut warnings,
        );
        emit_engraved_or_embossed_planar_brep(
            b,
            face,
            outline,
            &glyphs,
            depth,
            config.engrave_mode,
        );
    }

    // Rim bands (planar quads, no unnecessary diagonal triangulation)
    let segs = if rim_r > 1e-4 {
        config.fillet_segments.clamp(2, 12) as usize
    } else {
        0
    };
    let mut rings: Vec<(f32, f32)> = Vec::new();
    if segs == 0 {
        rings.push((1.0, half_t));
        rings.push((1.0, -half_t));
    } else {
        for s in 0..=segs {
            let a = (s as f32 / segs as f32) * FRAC_PI_2;
            let sc = rim_inset_scale + (1.0 - rim_inset_scale) * a.sin();
            let y = (half_t - rim_r) + rim_r * a.cos();
            rings.push((sc, y));
        }
        for s in 0..=segs {
            let a = FRAC_PI_2 + (s as f32 / segs as f32) * FRAC_PI_2;
            let sc = rim_inset_scale + (1.0 - rim_inset_scale) * a.sin();
            let y = -(half_t - rim_r) + rim_r * a.cos();
            rings.push((sc, y));
        }
    }

    for contour in &outline_contours {
        let m = contour.len();
        if m < 3 {
            continue;
        }
        for w in rings.windows(2) {
            let (s0, y0) = w[0];
            let (s1, y1) = w[1];
            if (y0 - y1).abs() < 1e-5 && (s0 - s1).abs() < 1e-5 {
                continue;
            }
            for i in 0..m {
                let a2 = contour[i];
                let b2 = contour[(i + 1) % m];
                let edge2 = b2 - a2;
                let len = edge2.length();
                if len < 1e-5 {
                    continue;
                }
                let p00 = Vec3::new(a2.x * s0, y0, -a2.y * s0);
                let p10 = Vec3::new(b2.x * s0, y0, -b2.y * s0);
                let p11 = Vec3::new(b2.x * s1, y1, -b2.y * s1);
                let p01 = Vec3::new(a2.x * s1, y1, -a2.y * s1);

                let rad_n = Vec3::new(edge2.y / len, 0.0, edge2.x / len);
                let n = (p10 - p00).cross(p11 - p00).normalize_or_zero();
                if n.length_squared() < 0.25 {
                    continue;
                }
                let (quad, normal) = if n.dot(rad_n) >= 0.0 {
                    ([p00, p10, p11, p01], n)
                } else {
                    ([p00, p01, p11, p10], -n)
                };
                let origin = (p00 + p10 + p11 + p01) * 0.25;
                let ref_u = (quad[1] - quad[0]).normalize_or_zero();
                b.add_planar_face(origin, normal, ref_u, &quad, &[]);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Planar Face Engraving / Embossing B-Rep Builder (Zero Interior Triangles!)
// ---------------------------------------------------------------------------

fn emit_engraved_or_embossed_planar_brep(
    b: &mut StepBrepBuilder,
    face: &PolyhedronFace,
    outer_contours: &[Contour],
    glyph_contours: &[Contour],
    depth: f32,
    mode: EngraveMode,
) {
    if outer_contours.is_empty() {
        return;
    }

    // Build outer boundary edges for the primary outer contour (CCW)
    let outer_pts: Vec<Vec3> = outer_contours[0]
        .iter()
        .map(|&p| face.local_to_world(p, 0.0))
        .collect();
    let outer_edges = b.polyline_edges(&outer_pts);
    if outer_edges.len() < 3 {
        return;
    }

    // Extra holes in the outer silhouette (e.g., donut SVG coin)
    let mut extra_outer_holes: Vec<Vec<(usize, bool)>> = Vec::new();
    for hole in &outer_contours[1..] {
        let pts: Vec<Vec3> = hole.iter().map(|&p| face.local_to_world(p, 0.0)).collect();
        let edges = b.polyline_edges(&pts);
        if edges.len() >= 3 {
            extra_outer_holes.push(edges);
        }
    }

    emit_engraved_or_embossed_with_holes_brep(
        b,
        face,
        &outer_edges,
        &extra_outer_holes,
        glyph_contours,
        depth,
        mode,
    );
}

fn emit_engraved_or_embossed_custom_outer_brep(
    b: &mut StepBrepBuilder,
    face: &PolyhedronFace,
    outer_edges: &[(usize, bool)],
    glyph_contours: &[Contour],
    depth: f32,
    mode: EngraveMode,
) {
    emit_engraved_or_embossed_with_holes_brep(
        b,
        face,
        outer_edges,
        &[],
        glyph_contours,
        depth,
        mode,
    );
}

fn emit_engraved_or_embossed_with_holes_brep(
    b: &mut StepBrepBuilder,
    face: &PolyhedronFace,
    outer_edges: &[(usize, bool)],
    extra_outer_holes: &[Vec<(usize, bool)>],
    glyph_contours: &[Contour],
    depth: f32,
    mode: EngraveMode,
) {
    let plane_z0 = b.add_plane(face.center, face.normal, face.tangent_u);

    if glyph_contours.is_empty() {
        b.add_advanced_face_with_edges(plane_z0, outer_edges, extra_outer_holes);
        return;
    }

    // Compute nesting depth and direct parent of every glyph contour.
    let (depths, parents) = compute_contour_hierarchy(glyph_contours);

    // 1. Main die face at z = 0: outer boundary + depth-0 glyph contours as CW inner holes.
    let mut main_holes: Vec<Vec<(usize, bool)>> = extra_outer_holes.to_vec();
    for (i, c) in glyph_contours.iter().enumerate() {
        if depths[i] == 0 {
            // Depth-0 contour is CCW; reverse to CW for inner hole on z = 0 face.
            let cw_pts: Vec<Vec3> = c
                .iter()
                .rev()
                .map(|&p| face.local_to_world(p, 0.0))
                .collect();
            let edges = b.polyline_edges(&cw_pts);
            if edges.len() >= 3 {
                main_holes.push(edges);
            }
        }
    }
    b.add_advanced_face_with_edges(plane_z0, outer_edges, &main_holes);

    // 2. Any odd-depth glyph islands (e.g., inner counter of '0', '4', '6', '8', '9') sit at z = 0!
    for (i, c) in glyph_contours.iter().enumerate() {
        if depths[i] % 2 == 1 {
            // Odd-depth contour is CW; reverse to CCW for its outer boundary on z = 0.
            let ccw_pts: Vec<Vec3> = c
                .iter()
                .rev()
                .map(|&p| face.local_to_world(p, 0.0))
                .collect();
            let island_outer = b.polyline_edges(&ccw_pts);
            if island_outer.len() < 3 {
                continue;
            }
            let mut island_holes = Vec::new();
            for (j, child) in glyph_contours.iter().enumerate() {
                if parents[j] == Some(i) {
                    let cw_pts: Vec<Vec3> = child
                        .iter()
                        .rev()
                        .map(|&p| face.local_to_world(p, 0.0))
                        .collect();
                    let edges = b.polyline_edges(&cw_pts);
                    if edges.len() >= 3 {
                        island_holes.push(edges);
                    }
                }
            }
            b.add_advanced_face_with_edges(plane_z0, &island_outer, &island_holes);
        }
    }

    // 3. Recessed floor (z = -depth) or raised cap (z = +depth) for every even-depth glyph region.
    let (z_end, is_engrave) = match mode {
        EngraveMode::Engrave => (-depth, true),
        EngraveMode::Emboss => (depth, false),
    };
    let plane_zend = b.add_plane(
        face.center + face.normal * z_end,
        face.normal,
        face.tangent_u,
    );

    for (i, c) in glyph_contours.iter().enumerate() {
        if depths[i] % 2 == 0 {
            // Even-depth contour is already CCW.
            let ccw_pts: Vec<Vec3> = c
                .iter()
                .map(|&p| face.local_to_world(p, z_end))
                .collect();
            let cap_outer = b.polyline_edges(&ccw_pts);
            if cap_outer.len() < 3 {
                continue;
            }
            let mut cap_holes = Vec::new();
            for (j, child) in glyph_contours.iter().enumerate() {
                if parents[j] == Some(i) {
                    // Odd-depth child is already CW!
                    let cw_pts: Vec<Vec3> = child
                        .iter()
                        .map(|&p| face.local_to_world(p, z_end))
                        .collect();
                    let edges = b.polyline_edges(&cw_pts);
                    if edges.len() >= 3 {
                        cap_holes.push(edges);
                    }
                }
            }
            b.add_advanced_face_with_edges(plane_zend, &cap_outer, &cap_holes);
        }
    }

    // 4. Watertight vertical side walls (1 single 4-edge planar face per contour segment).
    for c in glyph_contours {
        let m = c.len();
        if m < 3 {
            continue;
        }
        for i in 0..m {
            let a2 = c[i];
            let b2 = c[(i + 1) % m];
            let d = b2 - a2;
            let len = d.length();
            if len < 1e-5 {
                continue;
            }
            let n2 = if is_engrave {
                Vec2::new(-d.y / len, d.x / len)
            } else {
                Vec2::new(d.y / len, -d.x / len)
            };
            let wall_normal = (face.tangent_u * n2.x + face.tangent_v * n2.y).normalize();

            let a_s = face.local_to_world(a2, 0.0);
            let b_s = face.local_to_world(b2, 0.0);
            let b_e = face.local_to_world(b2, z_end);
            let a_e = face.local_to_world(a2, z_end);

            let tri_n = (b_s - a_s).cross(b_e - a_s);
            let quad = if tri_n.dot(wall_normal) >= 0.0 {
                [a_s, b_s, b_e, a_e]
            } else {
                [a_s, a_e, b_e, b_s]
            };
            let origin = (a_s + b_s + b_e + a_e) * 0.25;
            let ref_u = (quad[1] - quad[0]).normalize_or_zero();
            b.add_planar_face(origin, wall_normal, ref_u, &quad, &[]);
        }
    }
}

fn compute_contour_hierarchy(contours: &[Contour]) -> (Vec<usize>, Vec<Option<usize>>) {
    let n = contours.len();
    let areas: Vec<f32> = contours.iter().map(|c| signed_area(c).abs()).collect();
    let mut depths = vec![0usize; n];
    let mut parents = vec![None; n];

    for i in 0..n {
        if contours[i].is_empty() {
            continue;
        }
        let sample = contours[i][0];
        let mut containing = Vec::new();
        for j in 0..n {
            if i != j && point_in_polygon(sample, &contours[j]) {
                containing.push(j);
            }
        }
        depths[i] = containing.len();
        // Direct parent is the smallest-area contour containing `i`.
        parents[i] = containing
            .into_iter()
            .min_by(|&a, &b| areas[a].partial_cmp(&areas[b]).unwrap_or(std::cmp::Ordering::Equal));
    }

    (depths, parents)
}

// ---------------------------------------------------------------------------
// Low-Level ISO 10303-21 AP214 MANIFOLD_SOLID_BREP Entity Builder
// ---------------------------------------------------------------------------

#[inline]
fn flip(e: (usize, bool)) -> (usize, bool) {
    (e.0, !e.1)
}

fn any_perp(n: Vec3) -> Vec3 {
    let hint = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    hint.cross(n).normalize()
}

fn quantize(v: Vec3) -> (i64, i64, i64) {
    // 0.0001 mm welding precision (matches STEP UNCERTAINTY_MEASURE_WITH_UNIT 1.E-4)
    (
        (v.x as f64 * 10_000.0).round() as i64,
        (v.y as f64 * 10_000.0).round() as i64,
        (v.z as f64 * 10_000.0).round() as i64,
    )
}

struct StepBrepBuilder {
    part_name: String,
    next_id: usize,
    body: String,

    /// Quantized 3D point -> (vertex_point_id, cartesian_point_id, position)
    vertices: HashMap<(i64, i64, i64), (usize, usize, Vec3)>,
    /// Undirected linear edge (min_vid, max_vid) -> edge_curve_id (canonical: min_vid -> max_vid)
    line_edges: HashMap<(usize, usize), usize>,
    /// Circular arc edge (min_vid, max_vid, quantize(center), quantize(mid_dir)) -> (edge_curve_id, start_vid)
    circle_edges: HashMap<(usize, usize, (i64, i64, i64), (i64, i64, i64)), (usize, usize)>,
    /// All emitted ADVANCED_FACE entity IDs
    faces: Vec<usize>,
}

impl StepBrepBuilder {
    fn new(part_name: &str) -> Self {
        let safe_name: String = part_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let safe_name = if safe_name.is_empty() {
            "DiceCraft_Die".to_string()
        } else {
            safe_name
        };

        Self {
            part_name: safe_name,
            next_id: 100,
            body: String::with_capacity(64 * 1024),
            vertices: HashMap::new(),
            line_edges: HashMap::new(),
            circle_edges: HashMap::new(),
            faces: Vec::new(),
        }
    }

    fn alloc(&mut self) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn emit_point(&mut self, p: Vec3) -> usize {
        let id = self.alloc();
        let _ = writeln!(
            self.body,
            "#{id}=CARTESIAN_POINT('',({:.6},{:.6},{:.6}));",
            p.x, p.y, p.z
        );
        id
    }

    fn emit_direction(&mut self, d: Vec3) -> usize {
        let d = d.normalize_or_zero();
        let id = self.alloc();
        let _ = writeln!(
            self.body,
            "#{id}=DIRECTION('',({:.6},{:.6},{:.6}));",
            d.x, d.y, d.z
        );
        id
    }

    fn emit_axis2(&mut self, origin: Vec3, axis: Vec3, ref_dir: Vec3) -> usize {
        let axis = axis.normalize_or_zero();
        let mut r = ref_dir - axis * ref_dir.dot(axis);
        if r.length_squared() < 1e-6 {
            r = any_perp(axis);
        }
        r = r.normalize();

        let p_id = self.emit_point(origin);
        let a_id = self.emit_direction(axis);
        let r_id = self.emit_direction(r);
        let id = self.alloc();
        let _ = writeln!(
            self.body,
            "#{id}=AXIS2_PLACEMENT_3D('',#{p_id},#{a_id},#{r_id});"
        );
        id
    }

    /// Get or create a deduplicated `(vertex_point_id, cartesian_point_id, pos)`.
    fn vertex(&mut self, p: Vec3) -> (usize, usize, Vec3) {
        let key = quantize(p);
        if let Some(&v) = self.vertices.get(&key) {
            return v;
        }
        let cp_id = self.emit_point(p);
        let vp_id = self.alloc();
        let _ = writeln!(self.body, "#{vp_id}=VERTEX_POINT('',#{cp_id});");
        let entry = (vp_id, cp_id, p);
        self.vertices.insert(key, entry);
        entry
    }

    /// Get or create a shared linear `EDGE_CURVE` between `va` and `vb`, returning `(edge_id, same_sense)`.
    fn line_edge(&mut self, va: (usize, usize, Vec3), vb: (usize, usize, Vec3)) -> (usize, bool) {
        let (v0, v1, forward) = if va.0 < vb.0 {
            (va, vb, true)
        } else {
            (vb, va, false)
        };
        let key = (v0.0, v1.0);
        if let Some(&ec_id) = self.line_edges.get(&key) {
            return (ec_id, forward);
        }

        let dir = (v1.2 - v0.2).normalize_or_zero();
        let d_id = self.emit_direction(dir);
        let vec_id = self.alloc();
        let _ = writeln!(self.body, "#{vec_id}=VECTOR('',#{d_id},1.0);");
        let line_id = self.alloc();
        let _ = writeln!(self.body, "#{line_id}=LINE('',#{},#{vec_id});", v0.1);
        let ec_id = self.alloc();
        let _ = writeln!(
            self.body,
            "#{ec_id}=EDGE_CURVE('',#{},#{},#{line_id},.T.);",
            v0.0, v1.0
        );
        self.line_edges.insert(key, ec_id);
        (ec_id, forward)
    }

    /// Get or create a shared minor circular arc `EDGE_CURVE` from `va` to `vb` around `center`/`axis`.
    fn circle_edge(
        &mut self,
        va: (usize, usize, Vec3),
        vb: (usize, usize, Vec3),
        center: Vec3,
        axis: Vec3,
        radius: f32,
    ) -> (usize, bool) {
        let ra = (va.2 - center).normalize_or_zero();
        let rb = (vb.2 - center).normalize_or_zero();
        let mid = (ra + rb).normalize_or_zero();
        self.circle_edge_with_mid(va, vb, center, axis, ra, mid, radius)
    }

    /// Get or create a shared semicircle `EDGE_CURVE` from `va` to `vb` (where `ra` = -`rb`,
    /// so midpoint direction is `axis × ra`).
    fn semicircle_edge(
        &mut self,
        va: (usize, usize, Vec3),
        vb: (usize, usize, Vec3),
        center: Vec3,
        axis: Vec3,
        ref_dir: Vec3,
        radius: f32,
    ) -> (usize, bool) {
        let mid = axis.cross(ref_dir).normalize_or_zero();
        self.circle_edge_with_mid(va, vb, center, axis, ref_dir, mid, radius)
    }

    #[allow(clippy::too_many_arguments)]
    fn circle_edge_with_mid(
        &mut self,
        va: (usize, usize, Vec3),
        vb: (usize, usize, Vec3),
        center: Vec3,
        axis: Vec3,
        ref_dir: Vec3,
        mid_dir: Vec3,
        radius: f32,
    ) -> (usize, bool) {
        let (min_v, max_v) = if va.0 < vb.0 {
            (va.0, vb.0)
        } else {
            (vb.0, va.0)
        };
        // Quantize mid_dir coarsely (1e-2) so both sides of the same arc match deterministically.
        let mid_key = (
            (mid_dir.x * 100.0).round() as i64,
            (mid_dir.y * 100.0).round() as i64,
            (mid_dir.z * 100.0).round() as i64,
        );
        let key = (min_v, max_v, quantize(center), mid_key);
        if let Some(&(ec_id, start_vid)) = self.circle_edges.get(&key) {
            return (ec_id, va.0 == start_vid);
        }

        let ax_id = self.emit_axis2(center, axis, ref_dir);
        let circ_id = self.alloc();
        let _ = writeln!(self.body, "#{circ_id}=CIRCLE('',#{ax_id},{radius:.6});");
        let ec_id = self.alloc();
        let _ = writeln!(
            self.body,
            "#{ec_id}=EDGE_CURVE('',#{},#{},#{circ_id},.T.);",
            va.0, vb.0
        );
        self.circle_edges.insert(key, (ec_id, va.0));
        (ec_id, true)
    }

    fn polyline_edges(&mut self, pts: &[Vec3]) -> Vec<(usize, bool)> {
        let mut verts: Vec<(usize, usize, Vec3)> = Vec::with_capacity(pts.len());
        for &p in pts {
            let v = self.vertex(p);
            if verts.last().map_or(true, |last| last.0 != v.0) {
                verts.push(v);
            }
        }
        if verts.len() >= 2 && verts.first().unwrap().0 == verts.last().unwrap().0 {
            verts.pop();
        }
        if verts.len() < 3 {
            return Vec::new();
        }
        let m = verts.len();
        let mut edges = Vec::with_capacity(m);
        for i in 0..m {
            edges.push(self.line_edge(verts[i], verts[(i + 1) % m]));
        }
        edges
    }

    fn add_plane(&mut self, origin: Vec3, normal: Vec3, ref_u: Vec3) -> usize {
        let ax = self.emit_axis2(origin, normal, ref_u);
        let id = self.alloc();
        let _ = writeln!(self.body, "#{id}=PLANE('',#{ax});");
        id
    }

    fn add_cylindrical_surface(
        &mut self,
        origin: Vec3,
        axis: Vec3,
        ref_dir: Vec3,
        radius: f32,
    ) -> usize {
        let ax = self.emit_axis2(origin, axis, ref_dir);
        let id = self.alloc();
        let _ = writeln!(
            self.body,
            "#{id}=CYLINDRICAL_SURFACE('',#{ax},{radius:.6});"
        );
        id
    }

    fn add_spherical_surface(
        &mut self,
        center: Vec3,
        axis: Vec3,
        ref_dir: Vec3,
        radius: f32,
    ) -> usize {
        let ax = self.emit_axis2(center, axis, ref_dir);
        let id = self.alloc();
        let _ = writeln!(
            self.body,
            "#{id}=SPHERICAL_SURFACE('',#{ax},{radius:.6});"
        );
        id
    }

    fn add_planar_face(
        &mut self,
        origin: Vec3,
        normal: Vec3,
        ref_u: Vec3,
        outer_pts: &[Vec3],
        inner_holes: &[Vec<Vec3>],
    ) {
        let outer_edges = self.polyline_edges(outer_pts);
        if outer_edges.len() < 3 {
            return;
        }
        let mut hole_edges = Vec::with_capacity(inner_holes.len());
        for h in inner_holes {
            let e = self.polyline_edges(h);
            if e.len() >= 3 {
                hole_edges.push(e);
            }
        }
        let plane = self.add_plane(origin, normal, ref_u);
        self.add_advanced_face_with_edges(plane, &outer_edges, &hole_edges);
    }

    fn emit_edge_loop(&mut self, edges: &[(usize, bool)]) -> usize {
        let mut oe_ids = Vec::with_capacity(edges.len());
        for &(ec_id, forward) in edges {
            let oe_id = self.alloc();
            let flag = if forward { ".T." } else { ".F." };
            let _ = writeln!(self.body, "#{oe_id}=ORIENTED_EDGE('',*,*,#{ec_id},{flag});");
            oe_ids.push(oe_id);
        }
        let loop_id = self.alloc();
        let _ = write!(self.body, "#{loop_id}=EDGE_LOOP('',(");
        for (i, id) in oe_ids.iter().enumerate() {
            if i > 0 {
                self.body.push(',');
            }
            let _ = write!(self.body, "#{id}");
        }
        self.body.push_str("));\n");
        loop_id
    }

    fn add_advanced_face_with_edges(
        &mut self,
        surface_id: usize,
        outer_edges: &[(usize, bool)],
        inner_holes: &[Vec<(usize, bool)>],
    ) {
        if outer_edges.is_empty() {
            return;
        }
        let mut bound_ids = Vec::with_capacity(1 + inner_holes.len());

        let outer_loop = self.emit_edge_loop(outer_edges);
        let outer_bound = self.alloc();
        let _ = writeln!(
            self.body,
            "#{outer_bound}=FACE_OUTER_BOUND('',#{outer_loop},.T.);"
        );
        bound_ids.push(outer_bound);

        for hole in inner_holes {
            if hole.is_empty() {
                continue;
            }
            let h_loop = self.emit_edge_loop(hole);
            let h_bound = self.alloc();
            let _ = writeln!(self.body, "#{h_bound}=FACE_BOUND('',#{h_loop},.T.);");
            bound_ids.push(h_bound);
        }

        let face_id = self.alloc();
        let _ = write!(self.body, "#{face_id}=ADVANCED_FACE('',(");
        for (i, id) in bound_ids.iter().enumerate() {
            if i > 0 {
                self.body.push(',');
            }
            let _ = write!(self.body, "#{id}");
        }
        let _ = writeln!(self.body, "),#{surface_id},.T.);");
        self.faces.push(face_id);
    }

    fn finish(mut self) -> String {
        let shell_id = self.alloc();
        let brep_id = self.alloc();
        let rep_id = self.alloc();
        let sdr_id = self.alloc();

        let _ = write!(self.body, "#{shell_id}=CLOSED_SHELL('',(");
        for (i, fid) in self.faces.iter().enumerate() {
            if i > 0 {
                self.body.push(',');
            }
            let _ = write!(self.body, "#{fid}");
        }
        self.body.push_str("));\n");

        let _ = writeln!(
            self.body,
            "#{brep_id}=MANIFOLD_SOLID_BREP('{}',#{shell_id});",
            self.part_name
        );
        let _ = writeln!(
            self.body,
            "#{rep_id}=ADVANCED_BREP_SHAPE_REPRESENTATION('{}',(#{brep_id},#17),#13);",
            self.part_name
        );
        let _ = writeln!(
            self.body,
            "#{sdr_id}=SHAPE_DEFINITION_REPRESENTATION(#8,#{rep_id});"
        );

        let mut out = String::with_capacity(self.body.len() + 2048);
        out.push_str("ISO-10303-21;\n");
        out.push_str("HEADER;\n");
        let _ = writeln!(
            out,
            "FILE_DESCRIPTION(('DiceCraft Analytic B-Rep Solid ({})'),'2;1');",
            self.part_name
        );
        let _ = writeln!(
            out,
            "FILE_NAME('{}.step','2026-01-01T00:00:00',('DiceCraft'),('DiceCraft'),'DiceCraft Analytic STEP Exporter','DiceCraft','');",
            self.part_name
        );
        out.push_str("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\n");
        out.push_str("ENDSEC;\n");
        out.push_str("DATA;\n");

        out.push_str("#1=APPLICATION_CONTEXT('automotive design');\n");
        out.push_str("#2=APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#1);\n");
        out.push_str("#3=PRODUCT_CONTEXT('',#1,'mechanical');\n");
        let _ = writeln!(
            out,
            "#4=PRODUCT('{}','{}','',(#3));",
            self.part_name, self.part_name
        );
        out.push_str("#5=PRODUCT_DEFINITION_FORMATION('','',#4);\n");
        out.push_str("#6=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n");
        out.push_str("#7=PRODUCT_DEFINITION('design','',#5,#6);\n");
        out.push_str("#8=PRODUCT_DEFINITION_SHAPE('','',#7);\n");
        out.push_str("#9=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n");
        out.push_str("#10=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n");
        out.push_str("#11=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n");
        out.push_str("#12=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-4),#9,'distance_accuracy_value','confusion accuracy');\n");
        out.push_str("#13=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#12))GLOBAL_UNIT_ASSIGNED_CONTEXT((#9,#10,#11))REPRESENTATION_CONTEXT('Context #1','3D Context with UNIT and UNCERTAINTY'));\n");
        out.push_str("#14=CARTESIAN_POINT('',(0.,0.,0.));\n");
        out.push_str("#15=DIRECTION('',(0.,0.,1.));\n");
        out.push_str("#16=DIRECTION('',(1.,0.,0.));\n");
        out.push_str("#17=AXIS2_PLACEMENT_3D('',#14,#15,#16);\n");

        out.push_str(&self.body);
        out.push_str("ENDSEC;\n");
        out.push_str("END-ISO-10303-21;\n");
        out
    }
}
