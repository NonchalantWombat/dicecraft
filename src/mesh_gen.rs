use glam::{Vec2, Vec3};
use lyon_path::geom::euclid::Point2D;
use lyon_path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};
use std::f32::consts::{FRAC_PI_2, TAU};

use crate::model::{DiceConfig, DiceType, EngraveMode, FaceConfig, GlyphFitMode};
use crate::polyhedra::{
    generate_polyhedron_solid, FilletCorner, FilletEdge, PolyhedronFace, D4_VERTEX_DIRS,
};
use crate::vector_2d::{
    clip_polygon_to_convex, d6_pips_to_contours, normalize_winding_by_nesting, signed_area,
    svg_to_contours, text_to_contours, text_to_contours_with_extent, Contour,
};

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// 0.0 = die body surface, 1.0 = engraved/embossed ink surface
    pub is_ink: f32,
    /// Editable face index (0..face_count), or -1.0 for structural/chamfer/fillet surfaces.
    pub face_index: f32,
}

#[derive(Debug, Clone)]
pub struct DiceMesh {
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
    /// Editable faces indexed by `label_index` (used for camera focusing).
    pub faces: Vec<PolyhedronFace>,
    pub warnings: Vec<String>,
}

impl DiceMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Build the complete, watertight 3D mesh for the current `DiceConfig` and font bytes.
pub fn build_dice_mesh(config: &DiceConfig, font_bytes: &[u8]) -> DiceMesh {
    if config.dice_type == DiceType::D2 {
        return build_coin_mesh(config, font_bytes);
    }

    let solid = generate_polyhedron_solid(config);

    let mut vertices: Vec<MeshVertex> = Vec::with_capacity(8192);
    let mut indices: Vec<u32> = Vec::with_capacity(16384);
    let mut warnings: Vec<String> = Vec::new();

    let depth = config.depth_mm.clamp(0.05, config.size_mm * 0.25);

    // Emit all planar faces (numbered faces + structural/chamfer faces).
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

            emit_engraved_or_embossed_face(
                face,
                label_idx as f32,
                std::slice::from_ref(&face.vertices_2d),
                &glyph_contours,
                depth,
                config.engrave_mode,
                &mut vertices,
                &mut indices,
            );
        } else {
            // Structural face (Crystal D4 pyramid caps or vertex chamfer facets)
            emit_triangulated_contours(
                face,
                -1.0,
                std::slice::from_ref(&face.vertices_2d),
                0.0,
                0.0,
                &mut vertices,
                &mut indices,
            );
        }
    }

    // Emit smooth cylindrical edge fillets & spherical corner patches if filleting is enabled.
    if solid.fillet_radius > 1e-4 {
        let segs = config.fillet_segments.clamp(2, 16) as usize;
        for edge in &solid.fillet_edges {
            emit_fillet_edge(edge, solid.fillet_radius, segs, &mut vertices, &mut indices);
        }
        for corner in &solid.fillet_corners {
            emit_fillet_corner(
                corner,
                solid.fillet_radius,
                segs,
                &mut vertices,
                &mut indices,
            );
        }
    }

    // Collect editable faces sorted by label_index so `mesh.faces[selected_face]` matches UI.
    let mut editable_faces: Vec<PolyhedronFace> = solid
        .faces
        .into_iter()
        .filter(|f| f.label_index.is_some())
        .collect();
    editable_faces.sort_by_key(|f| f.label_index.unwrap_or(usize::MAX));

    DiceMesh {
        vertices,
        indices,
        faces: editable_faces,
        warnings,
    }
}

// ---------------------------------------------------------------------------
// Coin (D2) Mesh Generation (Circle or Custom SVG Outline + Optional Rim Fillet)
// ---------------------------------------------------------------------------

fn build_coin_mesh(config: &DiceConfig, font_bytes: &[u8]) -> DiceMesh {
    let mut vertices: Vec<MeshVertex> = Vec::with_capacity(4096);
    let mut indices: Vec<u32> = Vec::with_capacity(8192);
    let mut warnings: Vec<String> = Vec::new();

    let radius = config.size_mm * 0.5;
    let thickness = config.coin_thickness_mm.clamp(1.0, config.size_mm * 0.6);
    let half_t = thickness * 0.5;
    let depth = config.depth_mm.clamp(0.05, half_t * 0.65);

    // Build outer coin silhouette contours in 2D (centered at origin, max extent = size_mm).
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
            Ok(_) => {
                warnings.push("Coin outline SVG had no vector paths; using circle.".into());
                vec![make_circle_contour(radius, config.curve_tolerance)]
            }
            Err(e) => {
                warnings.push(format!("Coin outline SVG error ({e}); using circle."));
                vec![make_circle_contour(radius, config.curve_tolerance)]
            }
        }
    } else {
        vec![make_circle_contour(radius, config.curve_tolerance)]
    };
    normalize_winding_by_nesting(&mut outline_contours);

    // Optional rounded rim fillet on the coin's top and bottom edges.
    let rim_r = if config.fillet_radius_mm > 1e-4 {
        config.fillet_radius_mm.min(half_t * 0.48).min(radius * 0.25)
    } else {
        0.0
    };
    let rim_inset_scale = if rim_r > 1e-4 {
        ((radius - rim_r) / radius).clamp(0.65, 0.995)
    } else {
        1.0
    };

    // Scaled outline for the flat top/bottom faces (slightly inset when rim filleting is active).
    let face_outline_top: Vec<Contour> = outline_contours
        .iter()
        .map(|c| c.iter().map(|&p| p * rim_inset_scale).collect())
        .collect();
    // Bottom face has tangent_v = +Z (flipped Y relative to top face's -Z), so mirror Y of outline
    // to match the exact 3D outer rim coordinates!
    let mut face_outline_bot: Vec<Contour> = face_outline_top
        .iter()
        .map(|c| {
            let mut m: Vec<Vec2> = c.iter().map(|&p| Vec2::new(p.x, -p.y)).collect();
            m.reverse();
            m
        })
        .collect();
    normalize_winding_by_nesting(&mut face_outline_bot);

    // Construct the two editable PolyhedronFace descriptors (Top = Face 0, Bottom = Face 1).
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

    // Emit Top (Face 0) and Bottom (Face 1) with text or custom SVG engraving/embossing.
    for (label_idx, (face, face_outline)) in [
        (&top_face, &face_outline_top),
        (&bot_face, &face_outline_bot),
    ]
    .into_iter()
    .enumerate()
    {
        let face_cfg = config
            .faces
            .get(label_idx)
            .cloned()
            .unwrap_or_else(|| FaceConfig::new(""));

        let glyph_contours = extract_coin_face_glyph_contours(
            face,
            label_idx,
            &face_cfg,
            config,
            font_bytes,
            &mut warnings,
        );

        emit_engraved_or_embossed_face(
            face,
            label_idx as f32,
            face_outline,
            &glyph_contours,
            depth,
            config.engrave_mode,
            &mut vertices,
            &mut indices,
        );
    }

    // Emit outer coin rim (with optional smooth quarter-circle fillet bands at top & bottom).
    let segs = if rim_r > 1e-4 {
        config.fillet_segments.clamp(2, 12) as usize
    } else {
        0
    };

    // Build profile rings from top (+half_t) down to bottom (-half_t):
    // Each ring is (scale_xy, y_pos, radial_weight, vertical_weight).
    let mut rings: Vec<(f32, f32, f32, f32)> = Vec::new();
    if segs == 0 {
        rings.push((1.0, half_t, 1.0, 0.0));
        rings.push((1.0, -half_t, 1.0, 0.0));
    } else {
        // Top fillet arc: angle 0 (flat top) -> PI/2 (vertical rim)
        for s in 0..=segs {
            let a = (s as f32 / segs as f32) * FRAC_PI_2;
            let sc = rim_inset_scale + (1.0 - rim_inset_scale) * a.sin();
            let y = (half_t - rim_r) + rim_r * a.cos();
            rings.push((sc, y, a.sin(), a.cos()));
        }
        // Bottom fillet arc: angle PI/2 (vertical rim) -> PI (flat bottom)
        for s in 0..=segs {
            let a = FRAC_PI_2 + (s as f32 / segs as f32) * FRAC_PI_2;
            let sc = rim_inset_scale + (1.0 - rim_inset_scale) * a.sin();
            let y = -(half_t - rim_r) + rim_r * a.cos();
            rings.push((sc, y, a.sin(), a.cos()));
        }
    }

    for contour in &outline_contours {
        let m = contour.len();
        if m < 3 {
            continue;
        }
        for w in rings.windows(2) {
            let (s0, y0, nr0, ny0) = w[0];
            let (s1, y1, nr1, ny1) = w[1];
            if (y0 - y1).abs() < 1e-6 && (s0 - s1).abs() < 1e-6 {
                continue;
            }
            for i in 0..m {
                let a2 = contour[i];
                let b2 = contour[(i + 1) % m];
                let edge2 = b2 - a2;
                let len = edge2.length();
                if len < 1e-6 {
                    continue;
                }
                // Outline contour is CCW for outer loop, CW for inner hole -> outward radial normal is RIGHT: (dy, -dx).
                let out_u = edge2.y / len;
                let out_v = -edge2.x / len;
                // Map 2D (u, v) to 3D using top_face basis: X = u, Z = -v.
                let rad_n = Vec3::new(out_u, 0.0, -out_v);
                let n0 = (rad_n * nr0 + Vec3::Y * ny0).normalize_or_zero();
                let n1 = (rad_n * nr1 + Vec3::Y * ny1).normalize_or_zero();

                let p00 = Vec3::new(a2.x * s0, y0, -a2.y * s0);
                let p10 = Vec3::new(b2.x * s0, y0, -b2.y * s0);
                let p11 = Vec3::new(b2.x * s1, y1, -b2.y * s1);
                let p01 = Vec3::new(a2.x * s1, y1, -a2.y * s1);

                let avg_n = (n0 + n1).normalize_or_zero();
                emit_quad(
                    p00,
                    p10,
                    p11,
                    p01,
                    n0,
                    n0,
                    n1,
                    n1,
                    avg_n,
                    &mut vertices,
                    &mut indices,
                );
            }
        }
    }

    DiceMesh {
        vertices,
        indices,
        faces: vec![top_face, bot_face],
        warnings,
    }
}

pub(crate) fn make_circle_contour(radius: f32, tolerance: f32) -> Contour {
    // Scale circle resolution smoothly with curve detail (48..192 segments).
    let segs = ((0.12 / tolerance.max(0.0001)).sqrt() * 8.0).clamp(48.0, 192.0) as usize;
    (0..segs)
        .map(|i| {
            let a = (i as f32 / segs as f32) * TAU;
            Vec2::new(radius * a.cos(), radius * a.sin())
        })
        .collect()
}

pub(crate) fn extract_coin_face_glyph_contours(
    face: &PolyhedronFace,
    label_idx: usize,
    face_cfg: &FaceConfig,
    config: &DiceConfig,
    font_bytes: &[u8],
    warnings: &mut Vec<String>,
) -> Vec<Contour> {
    let raw = extract_raw_glyph_contours(label_idx, face_cfg, config, font_bytes, warnings);
    if raw.is_empty() {
        return Vec::new();
    }

    let rot_rad = face_cfg.rotation_deg.to_radians();
    let (sin_r, cos_r) = rot_rad.sin_cos();
    let offset = Vec2::new(
        face_cfg.offset_x * face.inradius,
        face_cfg.offset_y * face.inradius,
    );

    let rotated: Vec<Contour> = raw
        .into_iter()
        .map(|c| {
            c.into_iter()
                .map(|p| Vec2::new(p.x * cos_r - p.y * sin_r, p.x * sin_r + p.y * cos_r))
                .collect()
        })
        .collect();

    let target_size = match config.glyph_fit_mode {
        GlyphFitMode::Standard => face.inradius * 2.0 * config.glyph_scale * face_cfg.scale,
        GlyphFitMode::MaximizeToFace => {
            let max_r = face.inradius * 0.90;
            let fit = max_fit_scale_in_circle(&rotated, offset, max_r);
            fit * face_cfg.scale
        }
    };

    let mut transformed: Vec<Contour> = rotated
        .into_iter()
        .map(|c| c.into_iter().map(|p| p * target_size + offset).collect())
        .collect();

    normalize_winding_by_nesting(&mut transformed);
    transformed
}

// ---------------------------------------------------------------------------
// Shared Face Engraving / Embossing Helpers
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn emit_engraved_or_embossed_face(
    face: &PolyhedronFace,
    face_index_attr: f32,
    outer_contours: &[Contour],
    glyph_contours: &[Contour],
    depth: f32,
    mode: EngraveMode,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    if glyph_contours.is_empty() {
        emit_triangulated_contours(
            face,
            face_index_attr,
            outer_contours,
            0.0,
            0.0,
            vertices,
            indices,
        );
        return;
    }

    let mut face_and_holes = Vec::with_capacity(outer_contours.len() + glyph_contours.len());
    face_and_holes.extend(outer_contours.iter().cloned());
    face_and_holes.extend(glyph_contours.iter().cloned());

    // 1. Planar die face at z = 0 with glyph footprint cut out.
    emit_triangulated_contours(
        face,
        face_index_attr,
        &face_and_holes,
        0.0,
        0.0,
        vertices,
        indices,
    );

    let (z_end, is_engrave) = match mode {
        EngraveMode::Engrave => (-depth, true),
        EngraveMode::Emboss => (depth, false),
    };

    // 2. Recessed floor (z = -depth) or raised cap (z = +depth).
    emit_triangulated_contours(
        face,
        face_index_attr,
        glyph_contours,
        z_end,
        1.0,
        vertices,
        indices,
    );

    // 3. Watertight vertical side walls between z = 0 and z = z_end.
    emit_side_walls(
        face,
        face_index_attr,
        glyph_contours,
        0.0,
        z_end,
        is_engrave,
        1.0,
        vertices,
        indices,
    );
}

fn extract_raw_glyph_contours(
    label_idx: usize,
    face_cfg: &FaceConfig,
    config: &DiceConfig,
    font_bytes: &[u8],
    warnings: &mut Vec<String>,
) -> Vec<Contour> {
    if let Some(svg_src) = &face_cfg.custom_svg {
        match svg_to_contours(svg_src, config.curve_tolerance) {
            Ok(c) => c,
            Err(e) => {
                warnings.push(format!("Face {}: {e}", label_idx + 1));
                Vec::new()
            }
        }
    } else if config.dice_type == DiceType::D6 && config.d6_pips {
        let trimmed = face_cfg.text.trim();
        if trimmed.is_empty() {
            Vec::new()
        } else if let Ok(v) = trimmed.parse::<u8>() {
            if (1..=6).contains(&v) {
                d6_pips_to_contours(v, config.curve_tolerance)
            } else {
                match text_to_contours(
                    &face_cfg.text,
                    font_bytes,
                    config.underline_6_9,
                    config.curve_tolerance,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        warnings.push(format!("Face {}: {e}", label_idx + 1));
                        Vec::new()
                    }
                }
            }
        } else {
            match text_to_contours(
                &face_cfg.text,
                font_bytes,
                config.underline_6_9,
                config.curve_tolerance,
            ) {
                Ok(c) => c,
                Err(e) => {
                    warnings.push(format!("Face {}: {e}", label_idx + 1));
                    Vec::new()
                }
            }
        }
    } else {
        match text_to_contours(
            &face_cfg.text,
            font_bytes,
            config.underline_6_9,
            config.curve_tolerance,
        ) {
            Ok(c) => c,
            Err(e) => {
                warnings.push(format!("Face {}: {e}", label_idx + 1));
                Vec::new()
            }
        }
    }
}

pub(crate) fn extract_face_glyph_contours(
    face: &PolyhedronFace,
    label_idx: usize,
    face_cfg: &FaceConfig,
    config: &DiceConfig,
    font_bytes: &[u8],
    warnings: &mut Vec<String>,
) -> Vec<Contour> {
    if config.dice_type == DiceType::D4 && !config.d4_single_number {
        return extract_d4_apex_glyph_contours(face, config, font_bytes, warnings);
    }

    let raw = extract_raw_glyph_contours(label_idx, face_cfg, config, font_bytes, warnings);
    if raw.is_empty() {
        return Vec::new();
    }

    let rot_rad = face_cfg.rotation_deg.to_radians();
    let (sin_r, cos_r) = rot_rad.sin_cos();
    let offset = Vec2::new(
        face_cfg.offset_x * face.inradius,
        face_cfg.offset_y * face.inradius,
    );

    let rotated: Vec<Contour> = raw
        .into_iter()
        .map(|c| {
            c.into_iter()
                .map(|p| Vec2::new(p.x * cos_r - p.y * sin_r, p.x * sin_r + p.y * cos_r))
                .collect()
        })
        .collect();

    // Inset the convex face polygon slightly (94%) so engravings never pierce outer edges.
    let clip_poly: Vec<Vec2> = face.vertices_2d.iter().map(|&p| p * 0.94).collect();

    let is_d6_pips = config.dice_type == DiceType::D6
        && config.d6_pips
        && face_cfg.custom_svg.is_none()
        && face_cfg
            .text
            .trim()
            .parse::<u8>()
            .map_or(false, |v| (1..=6).contains(&v));

    let target_size = match config.glyph_fit_mode {
        GlyphFitMode::Standard => face.inradius * 2.0 * config.glyph_scale * face_cfg.scale,
        GlyphFitMode::MaximizeToFace => {
            // Leave a clean 14% border margin inside the actual face polygon shape.
            let safe_poly: Vec<Vec2> = face.vertices_2d.iter().map(|&p| p * 0.86).collect();
            let fit = if is_d6_pips {
                let ref_box = vec![vec![
                    Vec2::new(-0.42, -0.42),
                    Vec2::new(0.42, -0.42),
                    Vec2::new(0.42, 0.42),
                    Vec2::new(-0.42, 0.42),
                ]];
                max_fit_scale_in_convex(&ref_box, offset, &safe_poly)
            } else {
                max_fit_scale_in_convex(&rotated, offset, &safe_poly)
            };
            fit * face_cfg.scale
        }
    };

    let mut transformed: Vec<Contour> = Vec::with_capacity(rotated.len());
    for contour in rotated {
        let pts: Vec<Vec2> = contour
            .into_iter()
            .map(|p| p * target_size + offset)
            .collect();

        let clipped = clip_polygon_to_convex(&pts, &clip_poly);
        if clipped.len() >= 3 && signed_area(&clipped).abs() > 1e-6 {
            transformed.push(clipped);
        }
    }

    normalize_winding_by_nesting(&mut transformed);
    transformed
}

/// Compute the exact maximum uniform scale `s` such that `s * p + offset` lies inside
/// every edge of the CCW convex polygon `safe_poly` for all vertices `p` in `contours`.
fn max_fit_scale_in_convex(contours: &[Contour], offset: Vec2, safe_poly: &[Vec2]) -> f32 {
    let m = safe_poly.len();
    if m < 3 {
        return 1.0;
    }
    let mut s_max = f32::MAX;
    for i in 0..m {
        let a = safe_poly[i];
        let b = safe_poly[(i + 1) % m];
        let edge = b - a;
        let len = edge.length();
        if len < 1e-6 {
            continue;
        }
        // For a CCW polygon, outward unit normal of edge a -> b is (edge.y, -edge.x) / len.
        let n = Vec2::new(edge.y / len, -edge.x / len);
        let d = n.dot(a); // Signed distance from origin to edge (> 0)
        let clearance = d - n.dot(offset);
        if clearance <= 1e-4 {
            return 0.1;
        }
        for c in contours {
            for &p in c {
                let proj = n.dot(p);
                if proj > 1e-5 {
                    let s = clearance / proj;
                    if s < s_max {
                        s_max = s;
                    }
                }
            }
        }
    }
    if s_max.is_finite() && s_max > 0.05 {
        s_max
    } else {
        1.0
    }
}

/// Top-read D4 glyph layout: place the 3 rollable apex numbers near their respective corners
/// on each triangular face so every upright point shows its rolled value on all 3 visible faces.
fn extract_d4_apex_glyph_contours(
    face: &PolyhedronFace,
    config: &DiceConfig,
    font_bytes: &[u8],
    warnings: &mut Vec<String>,
) -> Vec<Contour> {
    let corners: Vec<(usize, Vec2)> = D4_VERTEX_DIRS
        .iter()
        .enumerate()
        .filter(|&(_, v)| v.dot(face.normal) > 0.0)
        .filter_map(|(k, &v)| {
            let d = Vec2::new(v.dot(face.tangent_u), v.dot(face.tangent_v)).normalize_or_zero();
            if d.length_squared() > 1e-4 {
                Some((k, d))
            } else {
                None
            }
        })
        .collect();

    if corners.is_empty() {
        return Vec::new();
    }

    let outer_clip: Vec<Vec2> = face.vertices_2d.iter().map(|&p| p * 0.94).collect();
    let outer_safe: Vec<Vec2> = face.vertices_2d.iter().map(|&p| p * 0.90).collect();

    let mut transformed: Vec<Contour> = Vec::new();

    for &(k, dir_k) in &corners {
        let Some(corner_cfg) = config.faces.get(k) else {
            continue;
        };
        let raw = extract_raw_glyph_contours(k, corner_cfg, config, font_bytes, warnings);
        if raw.is_empty() {
            continue;
        }

        // Local glyph basis with +Y pointing toward apex `k` and +X pointing right.
        let right_k = Vec2::new(dir_k.y, -dir_k.x);
        let rot_rad = corner_cfg.rotation_deg.to_radians();
        let (sin_r, cos_r) = rot_rad.sin_cos();

        let oriented: Vec<Contour> = raw
            .into_iter()
            .map(|c| {
                c.into_iter()
                    .map(|p| {
                        let rx = p.x * cos_r - p.y * sin_r;
                        let ry = p.x * sin_r + p.y * cos_r;
                        right_k * rx + dir_k * ry
                    })
                    .collect()
            })
            .collect();

        let ray_dist = ray_distance_in_convex(&outer_safe, dir_k);
        let y_base = (0.28 * ray_dist).min(0.52 * face.inradius);
        let sector_height = (ray_dist - y_base).max(0.1 * face.inradius);
        let anchor_dist = y_base + sector_height * 0.34;
        let offset_2d = right_k * (corner_cfg.offset_x * face.inradius * 0.5)
            + dir_k * (corner_cfg.offset_y * face.inradius * 0.5);
        let anchor = dir_k * anchor_dist + offset_2d;

        // Build pairwise-disjoint Voronoi wedge polygons for corner `k`.
        let mut sector_clip = outer_clip.clone();
        let mut sector_safe = outer_safe.clone();
        for &(j, dir_j) in &corners {
            if j == k {
                continue;
            }
            let sep = (dir_k - dir_j).normalize_or_zero();
            if sep.length_squared() > 1e-4 {
                sector_clip = clip_polygon_halfplane(&sector_clip, sep, 0.03 * face.inradius);
                sector_safe = clip_polygon_halfplane(&sector_safe, sep, 0.06 * face.inradius);
            }
        }
        sector_safe = clip_polygon_halfplane(&sector_safe, dir_k, y_base);

        if sector_clip.len() < 3 {
            continue;
        }

        let target_size = match config.glyph_fit_mode {
            GlyphFitMode::Standard => {
                (sector_height * (2.0 / 3.0)) * config.glyph_scale * corner_cfg.scale
            }
            GlyphFitMode::MaximizeToFace => {
                if sector_safe.len() >= 3 {
                    max_fit_scale_in_convex(&oriented, anchor, &sector_safe) * corner_cfg.scale
                } else {
                    (sector_height * (2.0 / 3.0)) * config.glyph_scale * corner_cfg.scale
                }
            }
        };

        for contour in oriented {
            let pts: Vec<Vec2> = contour
                .into_iter()
                .map(|p| p * target_size + anchor)
                .collect();

            let clipped = clip_polygon_to_convex(&pts, &sector_clip);
            if clipped.len() >= 3 && signed_area(&clipped).abs() > 1e-6 {
                transformed.push(clipped);
            }
        }
    }

    normalize_winding_by_nesting(&mut transformed);
    transformed
}

/// Ray distance from `(0, 0)` along unit direction `dir` to the boundary of CCW convex `poly_ccw`.
fn ray_distance_in_convex(poly_ccw: &[Vec2], dir: Vec2) -> f32 {
    let m = poly_ccw.len();
    let mut min_t = f32::MAX;
    for i in 0..m {
        let a = poly_ccw[i];
        let b = poly_ccw[(i + 1) % m];
        let edge = b - a;
        let len = edge.length();
        if len < 1e-6 {
            continue;
        }
        let n = Vec2::new(edge.y / len, -edge.x / len);
        let denom = n.dot(dir);
        if denom > 1e-6 {
            let t = n.dot(a) / denom;
            if t > 0.0 && t < min_t {
                min_t = t;
            }
        }
    }
    if min_t.is_finite() {
        min_t
    } else {
        1.0
    }
}

/// Clip a 2D polygon against the single half-plane `p · normal >= min_dot`.
fn clip_polygon_halfplane(poly: &[Vec2], normal: Vec2, min_dot: f32) -> Contour {
    if poly.is_empty() {
        return Vec::new();
    }
    let mut output = Vec::with_capacity(poly.len() + 1);
    let mut prev = *poly.last().unwrap();
    let mut prev_d = prev.dot(normal) - min_dot;
    let mut prev_in = prev_d >= 0.0;

    for &curr in poly {
        let curr_d = curr.dot(normal) - min_dot;
        let curr_in = curr_d >= 0.0;
        if curr_in != prev_in {
            let denom = prev_d - curr_d;
            let t = if denom.abs() > 1e-10 {
                (prev_d / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            output.push(prev + (curr - prev) * t);
        }
        if curr_in {
            output.push(curr);
        }
        prev = curr;
        prev_d = curr_d;
        prev_in = curr_in;
    }

    let mut cleaned: Vec<Vec2> = Vec::with_capacity(output.len());
    for p in output {
        if cleaned
            .last()
            .map_or(true, |last| last.distance_squared(p) > 1e-10)
        {
            cleaned.push(p);
        }
    }
    if cleaned.len() >= 2
        && cleaned.first().unwrap().distance_squared(*cleaned.last().unwrap()) < 1e-10
    {
        cleaned.pop();
    }
    cleaned
}

/// Compute the maximum uniform scale `s` such that `|s * p + offset| <= radius`.
fn max_fit_scale_in_circle(contours: &[Contour], offset: Vec2, radius: f32) -> f32 {
    let avail = (radius - offset.length()).max(0.1);
    let mut max_r = 0.0_f32;
    for c in contours {
        for &p in c {
            max_r = max_r.max(p.length());
        }
    }
    if max_r > 1e-5 {
        avail / max_r
    } else {
        radius
    }
}

/// Adjust every text face's individual `face.scale` so that all numbered faces render at
/// the exact same typographic font size (canceling out single-digit vs. double-digit width
/// differences and 6/9 underline height differences). Users can then tweak individual faces
/// freely from this equalized baseline.
pub fn equalize_face_font_scales(config: &mut DiceConfig, font_bytes: &[u8]) {
    config.glyph_fit_mode = GlyphFitMode::Standard;

    // Collect each editable face's inradius so even dice with varying face sizes equalize cleanly.
    let face_inradii: Vec<f32> = if config.dice_type == DiceType::D2 {
        vec![config.size_mm * 0.44; config.faces.len()]
    } else {
        let solid = generate_polyhedron_solid(config);
        let mut radii = vec![1.0_f32; config.faces.len()];
        for f in &solid.faces {
            if let Some(idx) = f.label_index {
                if idx < radii.len() {
                    radii[idx] = f.inradius.max(0.1);
                }
            }
        }
        radii
    };

    let min_inradius = face_inradii
        .iter()
        .copied()
        .reduce(f32::min)
        .unwrap_or(1.0)
        .max(0.1);

    // Measure raw em-space extent for every text face (skipping custom SVG faces).
    let mut ratios: Vec<Option<f32>> = Vec::with_capacity(config.faces.len());
    let mut max_ratio: f32 = 0.0;

    for (i, face_cfg) in config.faces.iter().enumerate() {
        if face_cfg.custom_svg.is_some() || face_cfg.text.trim().is_empty() {
            ratios.push(None);
            continue;
        }
        if let Ok((contours, raw_extent)) = text_to_contours_with_extent(
            &face_cfg.text,
            font_bytes,
            config.underline_6_9,
            config.curve_tolerance,
        ) {
            if !contours.is_empty() && raw_extent > 1e-4 {
                let inradius_factor = face_inradii.get(i).copied().unwrap_or(min_inradius) / min_inradius;
                let ratio = raw_extent / inradius_factor.max(0.1);
                if ratio > max_ratio {
                    max_ratio = ratio;
                }
                ratios.push(Some(ratio));
                continue;
            }
        }
        ratios.push(None);
    }

    if max_ratio <= 1e-4 {
        return;
    }

    for (i, maybe_ratio) in ratios.into_iter().enumerate() {
        if let Some(ratio) = maybe_ratio {
            if let Some(face_cfg) = config.faces.get_mut(i) {
                face_cfg.scale = (ratio / max_ratio).clamp(0.2, 2.0);
            }
        }
    }
}

fn emit_triangulated_contours(
    face: &PolyhedronFace,
    face_index_attr: f32,
    contours: &[Contour],
    z_offset: f32,
    is_ink: f32,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    let mut path_builder = Path::builder();
    for contour in contours {
        if contour.len() < 3 {
            continue;
        }
        path_builder.begin(Point2D::new(contour[0].x, contour[0].y));
        for p in &contour[1..] {
            path_builder.line_to(Point2D::new(p.x, p.y));
        }
        path_builder.end(true);
    }
    let path = path_builder.build();

    let mut geom: VertexBuffers<Vec2, u32> = VertexBuffers::new();
    let mut tessellator = FillTessellator::new();
    let options = FillOptions::default().with_fill_rule(FillRule::EvenOdd);

    if tessellator
        .tessellate_path(
            &path,
            &options,
            &mut BuffersBuilder::new(&mut geom, |v: FillVertex| {
                let p = v.position();
                Vec2::new(p.x, p.y)
            }),
        )
        .is_err()
    {
        return;
    }

    let base_idx = vertices.len() as u32;
    let n = face.normal.to_array();

    for p2 in &geom.vertices {
        let p3 = face.local_to_world(*p2, z_offset);
        vertices.push(MeshVertex {
            position: p3.to_array(),
            normal: n,
            is_ink,
            face_index: face_index_attr,
        });
    }

    for tri in geom.indices.chunks_exact(3) {
        let i0 = base_idx + tri[0];
        let i1 = base_idx + tri[1];
        let i2 = base_idx + tri[2];
        let p0 = Vec3::from_array(vertices[i0 as usize].position);
        let p1 = Vec3::from_array(vertices[i1 as usize].position);
        let p2 = Vec3::from_array(vertices[i2 as usize].position);
        let tri_n = (p1 - p0).cross(p2 - p0);
        if tri_n.dot(face.normal) >= 0.0 {
            indices.extend_from_slice(&[i0, i1, i2]);
        } else {
            indices.extend_from_slice(&[i0, i2, i1]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_side_walls(
    face: &PolyhedronFace,
    face_index_attr: f32,
    contours: &[Contour],
    z_start: f32,
    z_end: f32,
    engrave: bool,
    is_ink: f32,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    for contour in contours {
        let m = contour.len();
        if m < 3 {
            continue;
        }
        for i in 0..m {
            let a2 = contour[i];
            let b2 = contour[(i + 1) % m];
            let d = b2 - a2;
            let len = d.length();
            if len < 1e-6 {
                continue;
            }
            let n2 = if engrave {
                Vec2::new(-d.y / len, d.x / len)
            } else {
                Vec2::new(d.y / len, -d.x / len)
            };
            let wall_normal = (face.tangent_u * n2.x + face.tangent_v * n2.y).normalize();

            let a_s = face.local_to_world(a2, z_start);
            let b_s = face.local_to_world(b2, z_start);
            let b_e = face.local_to_world(b2, z_end);
            let a_e = face.local_to_world(a2, z_end);

            let base = vertices.len() as u32;
            let wn = wall_normal.to_array();
            for pos in [a_s, b_s, b_e, a_e] {
                vertices.push(MeshVertex {
                    position: pos.to_array(),
                    normal: wn,
                    is_ink,
                    face_index: face_index_attr,
                });
            }

            let tri_n = (b_s - a_s).cross(b_e - a_s);
            if tri_n.dot(wall_normal) >= 0.0 {
                indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            } else {
                indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Cylindrical Edge Fillets & Spherical Corner Patches (Minkowski Sum)
// ---------------------------------------------------------------------------

fn slerp_unit(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    let dot = a.dot(b).clamp(-1.0, 1.0);
    if dot > 0.9999 {
        return a.lerp(b, t).normalize_or_zero();
    }
    let omega = dot.acos();
    let sin_omega = omega.sin();
    if sin_omega.abs() < 1e-6 {
        return a.lerp(b, t).normalize_or_zero();
    }
    let s0 = ((1.0 - t) * omega).sin() / sin_omega;
    let s1 = (t * omega).sin() / sin_omega;
    (a * s0 + b * s1).normalize_or_zero()
}

fn emit_fillet_edge(
    edge: &FilletEdge,
    r: f32,
    segments: usize,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    for s in 0..segments {
        let t0 = s as f32 / segments as f32;
        let t1 = (s + 1) as f32 / segments as f32;
        let n0 = slerp_unit(edge.normal_a, edge.normal_b, t0);
        let n1 = slerp_unit(edge.normal_a, edge.normal_b, t1);
        let avg_n = (n0 + n1).normalize_or_zero();

        let p00 = edge.a + n0 * r;
        let p10 = edge.b + n0 * r;
        let p11 = edge.b + n1 * r;
        let p01 = edge.a + n1 * r;

        emit_quad(p00, p10, p11, p01, n0, n0, n1, n1, avg_n, vertices, indices);
    }
}

fn emit_fillet_corner(
    corner: &FilletCorner,
    r: f32,
    segments: usize,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    let m = corner.cyclic_normals.len();
    if m < 3 {
        return;
    }

    // Build boundary ring of unit normals matching every incident FilletEdge arc vertex-for-vertex.
    let mut ring: Vec<Vec3> = Vec::with_capacity(m * segments);
    for i in 0..m {
        let na = corner.cyclic_normals[i];
        let nb = corner.cyclic_normals[(i + 1) % m];
        for s in 0..segments {
            let t = s as f32 / segments as f32;
            ring.push(slerp_unit(na, nb, t));
        }
    }

    let center_n = corner
        .cyclic_normals
        .iter()
        .copied()
        .sum::<Vec3>()
        .normalize_or_zero();
    if center_n.length_squared() < 0.5 {
        return;
    }

    // Subdivide smoothly from boundary ring inward to `center_n` in concentric spherical rings.
    let radial_steps = (segments / 2).max(1);
    let ring_len = ring.len();

    let mut prev_ring = ring;
    for step in 1..radial_steps {
        let frac = step as f32 / radial_steps as f32;
        let next_ring: Vec<Vec3> = prev_ring
            .iter()
            .map(|&n| slerp_unit(n, center_n, frac))
            .collect();

        for i in 0..ring_len {
            let j = (i + 1) % ring_len;
            let n00 = prev_ring[i];
            let n10 = prev_ring[j];
            let n11 = next_ring[j];
            let n01 = next_ring[i];
            let avg_n = (n00 + n10 + n11 + n01).normalize_or_zero();

            emit_quad(
                corner.center + n00 * r,
                corner.center + n10 * r,
                corner.center + n11 * r,
                corner.center + n01 * r,
                n00,
                n10,
                n11,
                n01,
                avg_n,
                vertices,
                indices,
            );
        }
        prev_ring = next_ring;
    }

    // Final triangle fan to `center_n`
    let c_pos = corner.center + center_n * r;
    for i in 0..ring_len {
        let j = (i + 1) % ring_len;
        let n0 = prev_ring[i];
        let n1 = prev_ring[j];
        let p0 = corner.center + n0 * r;
        let p1 = corner.center + n1 * r;
        let avg_n = (n0 + n1 + center_n).normalize_or_zero();

        let base = vertices.len() as u32;
        vertices.push(MeshVertex {
            position: p0.to_array(),
            normal: n0.to_array(),
            is_ink: 0.0,
            face_index: -1.0,
        });
        vertices.push(MeshVertex {
            position: p1.to_array(),
            normal: n1.to_array(),
            is_ink: 0.0,
            face_index: -1.0,
        });
        vertices.push(MeshVertex {
            position: c_pos.to_array(),
            normal: center_n.to_array(),
            is_ink: 0.0,
            face_index: -1.0,
        });

        let tri_n = (p1 - p0).cross(c_pos - p0);
        if tri_n.dot(avg_n) >= 0.0 {
            indices.extend_from_slice(&[base, base + 1, base + 2]);
        } else {
            indices.extend_from_slice(&[base, base + 2, base + 1]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_quad(
    p00: Vec3,
    p10: Vec3,
    p11: Vec3,
    p01: Vec3,
    n00: Vec3,
    n10: Vec3,
    n11: Vec3,
    n01: Vec3,
    outward_hint: Vec3,
    vertices: &mut Vec<MeshVertex>,
    indices: &mut Vec<u32>,
) {
    let base = vertices.len() as u32;
    for (p, n) in [(p00, n00), (p10, n10), (p11, n11), (p01, n01)] {
        vertices.push(MeshVertex {
            position: p.to_array(),
            normal: n.to_array(),
            is_ink: 0.0,
            face_index: -1.0,
        });
    }
    let tri_n = (p10 - p00).cross(p11 - p00);
    if tri_n.dot(outward_hint) >= 0.0 {
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    } else {
        indices.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
    }
}
