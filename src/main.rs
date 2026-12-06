mod app;
mod export_zip;
mod fonts;
mod icon;
mod mesh_gen;
mod model;
mod polyhedra;
mod step;
mod stl;
mod supports;
mod theme;
mod vector_2d;
mod viewport;

use app::DiceCraftApp;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::init();
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([840.0, 560.0])
            .with_title("DiceCraft v1.1 — 3D Polyhedral Dice Generator")
            .with_icon(std::sync::Arc::new(icon::create_window_icon())),
        depth_buffer: 24,
        ..Default::default()
    };
    eframe::run_native(
        "DiceCraft",
        native_options,
        Box::new(|cc| Ok(Box::new(DiceCraftApp::new(cc)))),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;
    console_error_panic_hook::set_once();

    let web_options = eframe::WebOptions {
        depth_buffer: 24,
        ..Default::default()
    };

    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window()
            .expect("No window")
            .document()
            .expect("No document");

        if let Some(loading) = document.get_element_by_id("loading") {
            loading.remove();
        }

        let canvas = document
            .get_element_by_id("dicecraft_canvas")
            .expect("Failed to find #dicecraft_canvas")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("#dicecraft_canvas is not a HtmlCanvasElement");

        let start_result = eframe::WebRunner::new()
            .start(
                canvas,
                web_options,
                Box::new(|cc| Ok(Box::new(DiceCraftApp::new(cc)))),
            )
            .await;

        if let Err(e) = start_result {
            log::error!("Failed to start DiceCraft web runner: {e:?}");
        }
    });
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use zip::ZipArchive;

    use crate::export_zip::{build_dice_set_zip, ExportFormat};
    use crate::mesh_gen::build_dice_mesh;
    use crate::model::{
        curve_detail_from_tolerance, tolerance_from_curve_detail, DiceConfig, DiceType,
        EngraveMode, DEFAULT_CURVE_TOLERANCE,
    };
    use crate::polyhedra::generate_polyhedron;
    use crate::step::to_step;
    use crate::stl::to_ascii_stl;

    fn default_font_bytes() -> Vec<u8> {
        crate::fonts::BUILTIN_FONTS[0].bytes.to_vec()
    }

    #[test]
    fn all_builtin_google_fonts_parse_and_have_digits() {
        assert!(crate::fonts::BUILTIN_FONTS.len() >= 8);
        for f in crate::fonts::BUILTIN_FONTS {
            assert!(
                !f.name.to_lowercase().contains("emoji"),
                "Built-in fonts must not include emoji fonts: {}",
                f.name
            );
            let face = ttf_parser::Face::parse(f.bytes, 0)
                .unwrap_or_else(|e| panic!("Font '{}' failed to parse: {e:?}", f.name));
            for ch in '0'..='9' {
                assert!(
                    face.glyph_index(ch).is_some(),
                    "Font '{}' missing digit '{ch}'",
                    f.name
                );
            }
        }
    }

    #[test]
    fn all_polyhedra_have_valid_faces() {
        for dt in DiceType::ALL {
            if dt == DiceType::D2 {
                continue;
            }
            let cfg = DiceConfig::for_type(dt);
            let faces = generate_polyhedron(&cfg);
            let editable = faces.iter().filter(|f| f.label_index.is_some()).count();
            assert_eq!(
                editable,
                dt.face_count(cfg.dx_sides),
                "{dt:?} editable face count mismatch"
            );
            for f in &faces {
                assert!((f.normal.length() - 1.0).abs() < 1e-4);
                assert!(f.normal.dot(f.center) > 0.0, "Normal must point outward");
                assert!(f.inradius > 0.3, "Inradius should be positive");
            }
        }
    }

    #[test]
    fn mesh_generation_stl_and_step_export_all_dice() {
        let font = default_font_bytes();
        for dt in DiceType::ALL {
            for mode in [EngraveMode::Engrave, EngraveMode::Emboss] {
                let mut cfg = DiceConfig::for_type(dt);
                cfg.engrave_mode = mode;
                let mesh = build_dice_mesh(&cfg, &font);
                assert!(mesh.warnings.is_empty(), "{dt:?} {mode:?}: {:?}", mesh.warnings);
                assert_eq!(mesh.faces.len(), dt.face_count(cfg.dx_sides));
                assert!(mesh.triangle_count() > dt.face_count(cfg.dx_sides) * 4);

                let ascii = to_ascii_stl(&mesh, dt.label());
                assert!(ascii.starts_with(&format!("solid {}", dt.label())));
                assert!(ascii.trim_end().ends_with(&format!("endsolid {}", dt.label())));

                let step = to_step(&cfg, &font, dt.label());
                assert!(step.starts_with("ISO-10303-21;"));
                assert!(step.contains("MANIFOLD_SOLID_BREP("));
                assert!(step.contains("ADVANCED_BREP_SHAPE_REPRESENTATION("));
                assert!(step.contains("CLOSED_SHELL("));
                assert!(step.contains("ADVANCED_FACE("));
                assert!(step.contains("SI_UNIT(.MILLI.,.METRE.)"));
                assert!(!step.contains("FACETED_BREP("), "STEP must be true analytic B-Rep, not triangulated FACETED_BREP");
                assert!(step.trim_end().ends_with("END-ISO-10303-21;"));
            }
        }
    }

    #[test]
    fn analytic_step_has_exact_brep_faces_and_manifold_edges() {
        // 1. Blank sharp D6 => exact 6 PLANE ADVANCED_FACEs, 12 EDGE_CURVEs, 0 triangulation!
        let mut d6 = DiceConfig::for_type(DiceType::D6);
        for f in &mut d6.faces {
            f.text.clear();
        }
        let step_d6 = to_step(&d6, &[], "D6_blank");
        assert_eq!(step_d6.matches("=ADVANCED_FACE(").count(), 6);
        assert_eq!(step_d6.matches("=EDGE_CURVE(").count(), 12);
        assert_eq!(step_d6.matches("=ORIENTED_EDGE(").count(), 24);

        // 2. Blank filleted D6 => 6 PLANE + 12 CYLINDRICAL_SURFACE + 8 SPHERICAL_SURFACE = 26 faces!
        d6.fillet_radius_mm = 1.5;
        let step_fillet = to_step(&d6, &[], "D6_fillet");
        assert_eq!(step_fillet.matches("=ADVANCED_FACE(").count(), 26);
        assert_eq!(step_fillet.matches("=CYLINDRICAL_SURFACE(").count(), 12);
        assert_eq!(step_fillet.matches("=SPHERICAL_SURFACE(").count(), 8);
        assert!(step_fillet.contains("=CIRCLE("));

        // 3. Blank circular D2 coin => 2 PLANE + 2 half-CYLINDRICAL_SURFACE = 4 analytic faces!
        let mut d2 = DiceConfig::for_type(DiceType::D2);
        for f in &mut d2.faces {
            f.text.clear();
        }
        let step_d2 = to_step(&d2, &[], "D2_blank");
        assert_eq!(step_d2.matches("=ADVANCED_FACE(").count(), 4);
        assert!(step_d2.contains("=CYLINDRICAL_SURFACE("));
        assert!(step_d2.contains("=CIRCLE("));
    }

    #[test]
    fn batch_zip_export_packages_selected_dice_with_edits() {
        let font = default_font_bytes();
        let mut d6 = DiceConfig::for_type(DiceType::D6);
        d6.size_mm = 22.0;
        d6.faces[0].text = "CRIT".into();

        let mut d20 = DiceConfig::for_type(DiceType::D20);
        d20.chamfer_mm = 1.0;

        let mut dx = DiceConfig::for_type(DiceType::DX);
        dx.set_dx_sides(12);

        let items: Vec<(&DiceConfig, &[u8])> = vec![
            (&d6, font.as_slice()),
            (&d20, font.as_slice()),
            (&dx, font.as_slice()),
        ];

        let zip_bytes = build_dice_set_zip(&items, ExportFormat::Both, false, false)
            .expect("ZIP export should succeed");
        let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
            .expect("Output should be a valid ZIP archive");

        // 3 dice x 2 formats (STL + STEP) = 6 files
        assert_eq!(archive.len(), 6);
        for expected in [
            "dicecraft_d6.stl",
            "dicecraft_d6.step",
            "dicecraft_d20.stl",
            "dicecraft_d20.step",
            "dicecraft_dx_12.stl",
            "dicecraft_dx_12.step",
        ] {
            assert!(
                archive.by_name(expected).is_ok(),
                "Expected {expected} inside dicecraft_set.zip"
            );
        }
    }

    #[test]
    fn batch_zip_export_bundles_blanks_when_enabled() {
        use std::io::Read;

        let font = default_font_bytes();
        let mut d6 = DiceConfig::for_type(DiceType::D6);
        d6.size_mm = 22.0;
        d6.faces[0].text = "CRIT".into();

        let mut d20 = DiceConfig::for_type(DiceType::D20);
        d20.chamfer_mm = 1.0;

        let mut dx = DiceConfig::for_type(DiceType::DX);
        dx.set_dx_sides(12);

        let items: Vec<(&DiceConfig, &[u8])> = vec![
            (&d6, font.as_slice()),
            (&d20, font.as_slice()),
            (&dx, font.as_slice()),
        ];

        let zip_bytes = build_dice_set_zip(&items, ExportFormat::Both, true, false)
            .expect("ZIP export with blanks should succeed");
        let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
            .expect("Output should be a valid ZIP archive");

        // 3 dice x 2 formats x 2 (numbered + blank) = 12 files
        assert_eq!(archive.len(), 12);
        for expected in [
            "dicecraft_d6.stl",
            "dicecraft_d6.step",
            "dicecraft_d6_blank.stl",
            "dicecraft_d6_blank.step",
            "dicecraft_d20.stl",
            "dicecraft_d20.step",
            "dicecraft_d20_blank.stl",
            "dicecraft_d20_blank.step",
            "dicecraft_dx_12.stl",
            "dicecraft_dx_12.step",
            "dicecraft_dx_12_blank.stl",
            "dicecraft_dx_12_blank.step",
        ] {
            assert!(
                archive.by_name(expected).is_ok(),
                "Expected {expected} inside dicecraft_set.zip"
            );
        }

        // Verify blank D6 STEP contains exact 6 planar faces with zero number cutouts
        let mut blank_step = String::new();
        archive
            .by_name("dicecraft_d6_blank.step")
            .unwrap()
            .read_to_string(&mut blank_step)
            .unwrap();
        assert_eq!(blank_step.matches("=ADVANCED_FACE(").count(), 6);
    }

    #[test]
    fn dx_even_face_counts_from_6_to_100_work() {
        let font = default_font_bytes();
        for sides in [6, 10, 14, 24, 50, 100] {
            let mut cfg = DiceConfig::for_type(DiceType::DX);
            cfg.set_dx_sides(sides);
            cfg.size_mm = 30.0;
            cfg.height_mm = 26.0;
            let mesh = build_dice_mesh(&cfg, &font);
            assert!(mesh.warnings.is_empty(), "DX({sides}) warnings: {:?}", mesh.warnings);
            assert_eq!(mesh.faces.len(), sides as usize, "DX({sides}) face count");
            for f in &mesh.faces {
                assert_eq!(f.vertices_3d.len(), 4, "DX({sides}) faces must be 4-sided kites");
            }
        }
    }

    #[test]
    fn scalable_dimensions_work_for_non_regular_dice() {
        let font = default_font_bytes();
        for dt in [
            DiceType::D10,
            DiceType::CrystalD4,
            DiceType::RhombicD12,
            DiceType::DX,
        ] {
            let mut cfg = DiceConfig::for_type(dt);
            cfg.size_mm = 16.0;
            cfg.height_mm = 28.0;
            cfg.crystal_tip_mm = 10.0;
            let mesh = build_dice_mesh(&cfg, &font);
            assert!(mesh.warnings.is_empty(), "{dt:?} scaled warnings: {:?}", mesh.warnings);
            assert_eq!(mesh.faces.len(), dt.face_count(cfg.dx_sides));
        }
    }

    #[test]
    fn coin_d2_svg_outline_and_fillet_work() {
        let font = default_font_bytes();
        let mut cfg = DiceConfig::for_type(DiceType::D2);
        cfg.coin_outline_svg = Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <polygon points="50,2 95,28 95,72 50,98 5,72 5,28" fill="black"/>
            </svg>"#
                .to_string(),
        );
        cfg.fillet_radius_mm = 0.6;
        let mesh = build_dice_mesh(&cfg, &font);
        assert!(mesh.warnings.is_empty(), "Coin warnings: {:?}", mesh.warnings);
        assert_eq!(mesh.faces.len(), 2);
        assert!(mesh.triangle_count() > 200);
    }

    #[test]
    fn chamfer_and_fillet_polyhedra_work() {
        let font = default_font_bytes();
        for dt in [
            DiceType::CrystalD4,
            DiceType::D6,
            DiceType::RhombicD12,
            DiceType::D20,
        ] {
            let mut cfg = DiceConfig::for_type(dt);
            cfg.chamfer_mm = 1.5;
            cfg.fillet_radius_mm = 1.0;
            cfg.fillet_segments = 4;
            let mesh = build_dice_mesh(&cfg, &font);
            assert!(mesh.warnings.is_empty(), "{dt:?} chamfer+fillet warnings: {:?}", mesh.warnings);
            assert_eq!(mesh.faces.len(), dt.face_count(cfg.dx_sides));
            assert!(mesh.triangle_count() > 500);
        }
    }

    #[test]
    fn curve_detail_slider_mapping_is_intuitive() {
        assert!((DEFAULT_CURVE_TOLERANCE - 0.001).abs() < 1e-7);
        assert!((curve_detail_from_tolerance(0.001) - 50.0).abs() < 1e-4);
        assert!((tolerance_from_curve_detail(50.0) - 0.001).abs() < 1e-6);
        // Higher detail => smaller tolerance (smoother curves)
        assert!(tolerance_from_curve_detail(90.0) < tolerance_from_curve_detail(10.0));
    }

    #[test]
    fn custom_svg_face_replacement_works() {
        let font = default_font_bytes();
        let mut cfg = DiceConfig::for_type(DiceType::D6);
        cfg.faces[0].custom_svg = Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <polygon points="50,5 61,35 95,35 68,57 79,91 50,70 21,91 32,57 5,35 39,35" fill="black"/>
            </svg>"#
                .to_string(),
        );
        let mesh = build_dice_mesh(&cfg, &font);
        assert!(mesh.warnings.is_empty(), "SVG warnings: {:?}", mesh.warnings);
        assert!(mesh.triangle_count() > 60);
    }

    #[test]
    fn maximize_to_face_and_equalize_font_scales_work() {
        let font = default_font_bytes();

        // 1. MaximizeToFace works cleanly on D20, D10, and D2 Coin without warnings
        for dt in [DiceType::D20, DiceType::D10, DiceType::D2] {
            let mut cfg = DiceConfig::for_type(dt);
            cfg.glyph_fit_mode = crate::model::GlyphFitMode::MaximizeToFace;
            let mesh = build_dice_mesh(&cfg, &font);
            assert!(mesh.warnings.is_empty(), "{dt:?} MaximizeToFace warnings: {:?}", mesh.warnings);
            assert!(mesh.triangle_count() > dt.face_count(cfg.dx_sides) * 4);
        }

        // 2. Equalize Font Sizes adjusts single-digit ("1") vs double-digit ("20") scales
        //    so "1" gets a smaller face.scale than "20" (matching their true em-height!).
        let mut d20 = DiceConfig::for_type(DiceType::D20);
        crate::mesh_gen::equalize_face_font_scales(&mut d20, &font);
        assert_eq!(d20.glyph_fit_mode, crate::model::GlyphFitMode::Standard);
        let scale_20 = d20.faces[0].scale; // Face 0 is "20"
        let scale_1 = d20.faces[1].scale;  // Face 1 is "1"
        assert!(
            scale_1 < scale_20,
            "Expected single-digit '1' scale ({scale_1}) < double-digit '20' scale ({scale_20}) for equal font size"
        );
    }

    #[test]
    fn resin_fin_supports_generate_cleanly_for_all_dice() {
        let font = default_font_bytes();

        for dt in DiceType::ALL {
            let cfg = DiceConfig::for_type(dt);
            let base = build_dice_mesh(&cfg, &font);
            let supported = crate::supports::build_supported_dice_mesh(&cfg, &font, true);
            assert!(
                supported.warnings.is_empty(),
                "{dt:?} support warnings: {:?}",
                supported.warnings
            );
            assert!(
                supported.triangle_count() > base.triangle_count() + 10,
                "{dt:?} should include fin support triangles (base={}, supported={})",
                base.triangle_count(),
                supported.triangle_count()
            );

            // Build plate must sit flush at z = 0.0, while die vertices hover ~4.0 mm above z = 0.
            let mut min_z_all = f32::MAX;
            let mut min_z_die = f32::MAX;
            for v in &supported.vertices {
                min_z_all = min_z_all.min(v.position[2]);
                if v.is_ink < 1.5 {
                    min_z_die = min_z_die.min(v.position[2]);
                }
            }
            assert!(
                min_z_all.abs() < 1e-3,
                "{dt:?} supported STL base should rest at z=0.0, got {min_z_all}"
            );
            assert!(
                (min_z_die - 4.0).abs() < 0.05,
                "{dt:?} die lowest vertex should lift ~4.0 mm off build plate, got {min_z_die}"
            );
        }

        // Verify ZIP export with both `bundle_blanks` and `stl_with_supports` enabled
        let d6 = DiceConfig::for_type(DiceType::D6);
        let d20 = DiceConfig::for_type(DiceType::D20);
        let items: Vec<(&DiceConfig, &[u8])> = vec![(&d6, font.as_slice()), (&d20, font.as_slice())];
        let zip_bytes =
            build_dice_set_zip(&items, ExportFormat::StlAscii, true, true)
                .expect("ZIP export with supports and blanks should succeed");
        let mut archive = ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
        assert_eq!(archive.len(), 4);
        for expected in [
            "dicecraft_d6_supported.stl",
            "dicecraft_d6_blank_supported.stl",
            "dicecraft_d20_supported.stl",
            "dicecraft_d20_blank_supported.stl",
        ] {
            assert!(
                archive.by_name(expected).is_ok(),
                "Expected {expected} inside supported ZIP"
            );
        }
    }

    #[test]
    fn resin_fin_supports_are_watertight_2_manifold() {
        use std::collections::HashMap;

        let font = default_font_bytes();
        let mut cases: Vec<(String, DiceConfig)> = DiceType::ALL
            .into_iter()
            .map(|dt| (format!("{dt:?}"), DiceConfig::for_type(dt)))
            .collect();

        for sides in [6, 14, 50] {
            let mut dx = DiceConfig::for_type(DiceType::DX);
            dx.set_dx_sides(sides);
            cases.push((format!("DX({sides})"), dx));
        }

        let mut d6_cf = DiceConfig::for_type(DiceType::D6);
        d6_cf.chamfer_mm = 1.5;
        d6_cf.fillet_radius_mm = 1.0;
        cases.push(("D6_chamfer_fillet".into(), d6_cf));

        let mut d20_cf = DiceConfig::for_type(DiceType::D20);
        d20_cf.chamfer_mm = 1.2;
        d20_cf.fillet_radius_mm = 0.8;
        cases.push(("D20_chamfer_fillet".into(), d20_cf));

        for (label, cfg) in cases {
            let supported = crate::supports::build_supported_dice_mesh(&cfg, &font, true);
            let mut half_edges: HashMap<((i64, i64, i64), (i64, i64, i64)), usize> =
                HashMap::new();
            let mut support_tris = 0usize;
            let mut vent_ramp_tris = 0usize;

            let q = |p: [f32; 3]| -> (i64, i64, i64) {
                (
                    (p[0] as f64 * 1000.0).round() as i64,
                    (p[1] as f64 * 1000.0).round() as i64,
                    (p[2] as f64 * 1000.0).round() as i64,
                )
            };

            for tri in supported.indices.chunks_exact(3) {
                let v0 = supported.vertices[tri[0] as usize];
                let v1 = supported.vertices[tri[1] as usize];
                let v2 = supported.vertices[tri[2] as usize];
                if v0.is_ink < 1.5 {
                    continue;
                }
                support_tris += 1;
                assert!(
                    !(v0.normal[2] < -0.95 && v0.position[2] > 0.1),
                    "{label}: unexpected flat horizontal overhang at z={}",
                    v0.position[2]
                );
                if v0.normal[2] < -0.15
                    && v0.normal[2] > -0.85
                    && v0.position[2] >= -1e-3
                    && v0.position[2] <= 1.65
                {
                    vent_ramp_tris += 1;
                }
                let pts = [q(v0.position), q(v1.position), q(v2.position)];
                for e in 0..3 {
                    let a = pts[e];
                    let b = pts[(e + 1) % 3];
                    assert_ne!(a, b, "{label}: degenerate support edge");
                    *half_edges.entry((a, b)).or_insert(0) += 1;
                }
            }

            assert!(support_tris > 0, "{label}: expected support triangles");
            if matches!(
                cfg.dice_type,
                DiceType::D4
                    | DiceType::CrystalD4
                    | DiceType::D6
                    | DiceType::D8
                    | DiceType::D12
                    | DiceType::RhombicD12
                    | DiceType::D20
            ) && cfg.chamfer_mm == 0.0
            {
                assert!(
                    vent_ramp_tris > 0,
                    "{label}: expected sloped triangular drainage ramp faces"
                );
            }
            for (&(a, b), &count) in &half_edges {
                assert_eq!(
                    count, 1,
                    "{label}: duplicate/overlapping support half-edge ({a:?} -> {b:?}) count={count}"
                );
                let rev = half_edges.get(&(b, a)).copied().unwrap_or(0);
                assert_eq!(
                    rev, 1,
                    "{label}: open/non-manifold support edge ({a:?} -> {b:?}) rev={rev}"
                );
            }
        }
    }

    #[test]
    fn d20_supports_consistent_across_all_sizes() {
        let font = default_font_bytes();
        let sizes = [10.0, 16.0, 20.0, 25.0, 33.5, 36.0, 42.5, 50.0];
        let mut expected_support_tris: Option<usize> = None;

        for size in sizes {
            let mut cfg = DiceConfig::for_type(DiceType::D20);
            cfg.size_mm = size;
            let supported = crate::supports::build_supported_dice_mesh(&cfg, &font, true);
            let support_tris = supported
                .indices
                .chunks_exact(3)
                .filter(|tri| supported.vertices[tri[0] as usize].is_ink > 1.5)
                .count();

            match expected_support_tris {
                None => expected_support_tris = Some(support_tris),
                Some(exp) => assert_eq!(
                    support_tris, exp,
                    "D20 at size {size} mm produced {support_tris} support tris, expected {exp}"
                ),
            }
        }
    }

    #[test]
    fn d6_pips_mode_generates_stl_step_and_blank_cleanly() {
        let font = default_font_bytes();
        for &fit in &[crate::model::GlyphFitMode::Standard, crate::model::GlyphFitMode::MaximizeToFace] {
            for &mode in &[crate::model::EngraveMode::Engrave, crate::model::EngraveMode::Emboss] {
                let mut cfg = DiceConfig::for_type(DiceType::D6);
                cfg.d6_pips = true;
                cfg.glyph_fit_mode = fit;
                cfg.engrave_mode = mode;

                let mesh = crate::mesh_gen::build_dice_mesh(&cfg, &font);
                assert!(
                    mesh.warnings.is_empty(),
                    "unexpected D6 pips warnings: {:?}",
                    mesh.warnings
                );
                let ink_tris = mesh
                    .indices
                    .chunks_exact(3)
                    .filter(|t| mesh.vertices[t[0] as usize].is_ink > 0.5)
                    .count();
                assert!(ink_tris > 100, "expected pip geometry tris, got {ink_tris}");

                let stl = crate::stl::to_ascii_stl(&mesh, "d6_pips");
                assert!(stl.starts_with("solid d6_pips"));
                let step = crate::step::to_step(&cfg, &font, "d6_pips");
                assert!(step.contains("ADVANCED_FACE"));
            }
        }

        let mut cfg = DiceConfig::for_type(DiceType::D6);
        cfg.d6_pips = true;
        let blank = cfg.as_blank();
        assert!(!blank.d6_pips);
        let blank_mesh = crate::mesh_gen::build_dice_mesh(&blank, &font);
        assert_eq!(blank_mesh.indices.len() / 3, 12);
    }

    #[test]
    fn new_dx_series_support_3_to_100_faces() {
        let font = default_font_bytes();

        for &dt in &[DiceType::CrystalDX, DiceType::TopDX] {
            for sides in [3_u32, 7, 14, 100] {
                let mut cfg = DiceConfig::for_type(dt);
                cfg.set_dx_sides(sides);
                if dt == DiceType::TopDX {
                    cfg.height_mm = 9.0;
                    cfg.crystal_tip_mm = 26.0;
                }
                assert_eq!(cfg.faces.len(), sides as usize);

                let mesh = crate::mesh_gen::build_dice_mesh(&cfg, &font);
                assert!(
                    mesh.warnings.is_empty(),
                    "{dt:?} ({sides}) warnings: {:?}",
                    mesh.warnings
                );
                assert!(mesh.indices.len() >= 18);

                let supported = crate::supports::build_supported_dice_mesh(&cfg, &font, true);
                let support_tris = supported
                    .indices
                    .chunks_exact(3)
                    .filter(|t| supported.vertices[t[0] as usize].is_ink > 1.5)
                    .count();
                assert!(
                    support_tris > 0,
                    "{dt:?} ({sides}) should generate resin supports"
                );
            }
        }

        for sides in [6_u32, 14, 100] {
            let mut cfg = DiceConfig::for_type(DiceType::GyroDX);
            cfg.set_dx_sides(sides);
            assert_eq!(cfg.faces.len(), sides as usize);

            let mesh = crate::mesh_gen::build_dice_mesh(&cfg, &font);
            assert!(
                mesh.warnings.is_empty(),
                "GyroDX ({sides}) warnings: {:?}",
                mesh.warnings
            );
            assert!(mesh.indices.len() >= 36);

            let step = crate::step::to_step(&cfg, &font, "gyro_dx");
            assert!(step.contains("ADVANCED_FACE"));
        }
    }

    #[test]
    fn d4_default_apex_mode_and_single_number_toggle_work() {
        let font = default_font_bytes();
        let default_cfg = DiceConfig::for_type(DiceType::D4);
        assert!(
            !default_cfg.d4_single_number,
            "D4 should default to top-read 3-corner apex mode"
        );

        let count_ink_tris = |m: &crate::mesh_gen::DiceMesh| -> usize {
            m.indices
                .chunks_exact(3)
                .filter(|t| m.vertices[t[0] as usize].is_ink > 0.5)
                .count()
        };

        let apex_mesh = crate::mesh_gen::build_dice_mesh(&default_cfg, &font);
        assert!(apex_mesh.warnings.is_empty());
        let apex_ink = count_ink_tris(&apex_mesh);

        let mut single_cfg = default_cfg.clone();
        single_cfg.d4_single_number = true;
        let single_mesh = crate::mesh_gen::build_dice_mesh(&single_cfg, &font);
        assert!(single_mesh.warnings.is_empty());
        let single_ink = count_ink_tris(&single_mesh);

        assert!(
            apex_ink > single_ink * 2,
            "expected 3-corner D4 ink tris ({apex_ink}) > 2x single-number ({single_ink})"
        );

        // Verify each of the 4 faces receives glyph contours in all 3 corner Voronoi sectors.
        let solid = crate::polyhedra::generate_polyhedron_solid(&default_cfg);
        let mut warnings = Vec::new();
        for face in &solid.faces {
            let idx = face.label_index.expect("D4 face should have label_index");
            let contours = crate::mesh_gen::extract_face_glyph_contours(
                face,
                idx,
                &default_cfg.faces[idx],
                &default_cfg,
                &font,
                &mut warnings,
            );
            assert!(warnings.is_empty());

            let corner_dirs: Vec<glam::Vec2> = crate::polyhedra::D4_VERTEX_DIRS
                .iter()
                .filter(|v| v.dot(face.normal) > 0.0)
                .map(|v| glam::Vec2::new(v.dot(face.tangent_u), v.dot(face.tangent_v)).normalize())
                .collect();
            assert_eq!(corner_dirs.len(), 3);

            for (ci, &dir_k) in corner_dirs.iter().enumerate() {
                let has_corner_contour = contours.iter().any(|c| {
                    let centroid = c.iter().copied().sum::<glam::Vec2>() / (c.len() as f32);
                    let best = corner_dirs
                        .iter()
                        .enumerate()
                        .max_by(|(_, a), (_, b)| {
                            centroid
                                .dot(**a)
                                .partial_cmp(&centroid.dot(**b))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|(j, _)| j);
                    best == Some(ci) && centroid.dot(dir_k) > 0.0
                });
                assert!(
                    has_corner_contour,
                    "face {idx} missing contour near corner {ci}"
                );
            }
        }

        // Sharp, chamfered, filleted, MaximizeToFace, and Emboss variants all succeed cleanly.
        for &(chamfer, fillet, fit, mode) in &[
            (
                0.0_f32,
                0.0_f32,
                crate::model::GlyphFitMode::Standard,
                crate::model::EngraveMode::Engrave,
            ),
            (
                1.5,
                0.0,
                crate::model::GlyphFitMode::Standard,
                crate::model::EngraveMode::Engrave,
            ),
            (
                0.0,
                0.8,
                crate::model::GlyphFitMode::MaximizeToFace,
                crate::model::EngraveMode::Emboss,
            ),
        ] {
            let mut cfg = default_cfg.clone();
            cfg.chamfer_mm = chamfer;
            cfg.fillet_radius_mm = fillet;
            cfg.glyph_fit_mode = fit;
            cfg.engrave_mode = mode;

            let m = crate::mesh_gen::build_dice_mesh(&cfg, &font);
            assert!(m.warnings.is_empty(), "warnings: {:?}", m.warnings);
            assert!(crate::stl::to_ascii_stl(&m, "d4").starts_with("solid d4"));
            assert!(crate::step::to_step(&cfg, &font, "d4").contains("ADVANCED_FACE"));

            let supported = crate::supports::build_supported_dice_mesh(&cfg, &font, true);
            assert!(
                supported
                    .indices
                    .chunks_exact(3)
                    .any(|t| supported.vertices[t[0] as usize].is_ink > 1.5),
                "expected supports for D4"
            );
        }

        let blank_mesh = crate::mesh_gen::build_dice_mesh(&default_cfg.as_blank(), &font);
        assert_eq!(blank_mesh.indices.len() / 3, 4);
    }

    #[test]
    fn curated_ui_themes_roundtrip_and_stay_dark_mode() {
        use std::collections::HashSet;
        use eframe::egui::Color32;

        use crate::theme::UiTheme;

        assert_eq!(UiTheme::default(), UiTheme::SlateBlue);
        let default_pal = UiTheme::SlateBlue.palette();
        assert_eq!(default_pal.viewport_backdrop, Color32::from_rgb(24, 27, 34));
        assert_eq!(default_pal.grid_bg, Color32::from_rgb(20, 23, 30));
        assert_eq!(default_pal.icon_dark, Color32::from_rgb(36, 68, 118));

        let mut keys = HashSet::new();
        let mut swatches = HashSet::new();
        for theme in UiTheme::ALL {
            assert!(keys.insert(theme.storage_key()));
            assert_eq!(UiTheme::from_storage_key(theme.storage_key()), Some(theme));
            assert!(!theme.label().is_empty());

            let pal = theme.palette();
            swatches.insert(pal.swatch.to_array());

            let visuals = theme.build_egui_visuals();
            assert!(visuals.dark_mode);
            let [r, g, b, _] = visuals.panel_fill.to_array();
            let lum = (r as f32 * 0.299 + g as f32 * 0.587 + b as f32 * 0.114) / 255.0;
            assert!(
                lum < 0.22,
                "{:?} panel_fill should stay dark (lum={lum:.3})",
                theme
            );
        }
        assert_eq!(swatches.len(), UiTheme::ALL.len());
    }
}
