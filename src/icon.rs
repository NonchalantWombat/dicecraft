use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};

/// Draw a crisp, DPI-scalable polyhedral (D20-inspired icosahedron) icon in the UI.
pub fn draw_polyhedral_icon(ui: &mut egui::Ui, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    let c = rect.center();
    let r = size * 0.46;

    // Outer regular hexagon (icosahedron silhouette)
    let mut outer = [Pos2::ZERO; 6];
    for (i, pt) in outer.iter_mut().enumerate() {
        let ang = -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::TAU / 6.0);
        *pt = c + Vec2::new(ang.cos() * r, ang.sin() * r);
    }

    // Inner upright triangle (front D20 face)
    let r_in = r * 0.56;
    let inner = [
        c + Vec2::new(0.0, -r_in),
        c + Vec2::new(r_in * 0.866, r_in * 0.5),
        c + Vec2::new(-r_in * 0.866, r_in * 0.5),
    ];

    // Shaded facets
    let fill_dark = Color32::from_rgb(36, 68, 118);
    let fill_mid = Color32::from_rgb(56, 108, 178);
    let fill_light = Color32::from_rgb(92, 156, 228);
    let accent = Color32::from_rgb(242, 214, 112);

    // Base hexagon fill
    painter.add(egui::Shape::convex_polygon(
        outer.to_vec(),
        fill_dark,
        Stroke::NONE,
    ));

    // Upper-left & upper-right lighter bevel facets
    painter.add(egui::Shape::convex_polygon(
        vec![outer[0], outer[1], inner[1], inner[0]],
        fill_mid,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![outer[0], inner[0], inner[2], outer[5]],
        fill_mid,
        Stroke::NONE,
    ));

    // Center hero triangle
    painter.add(egui::Shape::convex_polygon(
        inner.to_vec(),
        fill_light,
        Stroke::NONE,
    ));

    // Crisp facet edges
    let edge = Stroke::new((size * 0.055).max(1.1), Color32::from_rgb(220, 236, 255));
    let inner_edge = Stroke::new((size * 0.048).max(1.0), accent);

    // Spokes from inner triangle vertices to outer hexagon vertices
    let spokes = [
        (inner[0], outer[0]),
        (inner[0], outer[1]),
        (inner[0], outer[5]),
        (inner[1], outer[1]),
        (inner[1], outer[2]),
        (inner[1], outer[3]),
        (inner[2], outer[3]),
        (inner[2], outer[4]),
        (inner[2], outer[5]),
    ];
    for (a, b) in spokes {
        painter.line_segment([a, b], edge);
    }

    // Outer hexagon outline
    painter.add(egui::Shape::closed_line(outer.to_vec(), edge));
    // Highlighted center triangle outline
    painter.add(egui::Shape::closed_line(inner.to_vec(), inner_edge));

    response.on_hover_text("DiceCraft v1.0 — 3D Polyhedral Dice Generator")
}

/// Generate a 64x64 RGBA window icon of the same polyhedral emblem for native OS taskbars.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_window_icon() -> egui::IconData {
    let size: usize = 64;
    let mut rgba = vec![0u8; size * size * 4];
    let cx = (size as f32) * 0.5;
    let cy = (size as f32) * 0.5;
    let r = (size as f32) * 0.44;
    let r_in = r * 0.56;

    let mut outer = [(0.0f32, 0.0f32); 6];
    for (i, pt) in outer.iter_mut().enumerate() {
        let ang = -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::TAU / 6.0);
        *pt = (cx + ang.cos() * r, cy + ang.sin() * r);
    }
    let inner = [
        (cx, cy - r_in),
        (cx + r_in * 0.866, cy + r_in * 0.5),
        (cx - r_in * 0.866, cy + r_in * 0.5),
    ];

    let outer_edges: Vec<((f32, f32), (f32, f32))> = (0..6)
        .map(|i| (outer[i], outer[(i + 1) % 6]))
        .collect();
    let inner_edges = [
        (inner[0], inner[1]),
        (inner[1], inner[2]),
        (inner[2], inner[0]),
    ];
    let spokes = [
        (inner[0], outer[0]),
        (inner[0], outer[1]),
        (inner[0], outer[5]),
        (inner[1], outer[1]),
        (inner[1], outer[2]),
        (inner[1], outer[3]),
        (inner[2], outer[3]),
        (inner[2], outer[4]),
        (inner[2], outer[5]),
    ];

    for y in 0..size {
        for x in 0..size {
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            if !point_in_convex(p, &outer) {
                continue;
            }
            let mut color = if point_in_convex(p, &inner) {
                [92u8, 156, 228, 255]
            } else if p.1 < cy + r * 0.15 {
                [56u8, 108, 178, 255]
            } else {
                [36u8, 68, 118, 255]
            };

            let on_outer = outer_edges.iter().any(|&(a, b)| dist_to_seg(p, a, b) < 1.8);
            let on_spoke = spokes.iter().any(|&(a, b)| dist_to_seg(p, a, b) < 1.3);
            let on_inner = inner_edges.iter().any(|&(a, b)| dist_to_seg(p, a, b) < 1.5);

            if on_inner {
                color = [242, 214, 112, 255];
            } else if on_outer || on_spoke {
                color = [220, 236, 255, 255];
            }

            let idx = (y * size + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&color);
        }
    }

    egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn point_in_convex(p: (f32, f32), poly: &[(f32, f32)]) -> bool {
    let n = poly.len();
    let mut pos = 0;
    let mut neg = 0;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        if cross > 0.0 {
            pos += 1;
        } else if cross < 0.0 {
            neg += 1;
        }
    }
    pos == 0 || neg == 0
}

#[cfg(not(target_arch = "wasm32"))]
fn dist_to_seg(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-6 {
        return (p.0 - a.0).hypot(p.1 - a.1);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len_sq).clamp(0.0, 1.0);
    let qx = a.0 + t * dx;
    let qy = a.1 + t * dy;
    (p.0 - qx).hypot(p.1 - qy)
}
