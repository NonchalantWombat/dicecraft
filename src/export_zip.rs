use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::glb::to_glb;
use crate::mesh_gen::build_dice_mesh;
use crate::model::DiceConfig;
use crate::step::to_step;
use crate::stl::to_ascii_stl;
use crate::supports::build_supported_dice_mesh;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    StlAscii,
    Step,
    Glb,
    Both,
    All,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::StlAscii => "STL (ASCII)",
            ExportFormat::Step => "STEP (.step)",
            ExportFormat::Glb => "GLB (.glb)",
            ExportFormat::Both => "STL + STEP",
            ExportFormat::All => "All (STL + STEP + GLB)",
        }
    }
}

fn write_die_entries(
    zip: &mut ZipWriter<Cursor<Vec<u8>>>,
    options: SimpleFileOptions,
    cfg: &DiceConfig,
    font_bytes: &[u8],
    base_name: &str,
    format: ExportFormat,
    stl_with_supports: bool,
) -> Result<(), String> {
    if matches!(
        format,
        ExportFormat::StlAscii | ExportFormat::Both | ExportFormat::All
    ) {
        let (mesh, stl_name) = if stl_with_supports {
            (
                build_supported_dice_mesh(cfg, font_bytes, true),
                format!("{base_name}_supported"),
            )
        } else {
            (build_dice_mesh(cfg, font_bytes), base_name.to_string())
        };
        let stl_str = to_ascii_stl(&mesh, &stl_name);
        zip.start_file(format!("{stl_name}.stl"), options)
            .map_err(|e| format!("ZIP error: {e}"))?;
        zip.write_all(stl_str.as_bytes())
            .map_err(|e| format!("ZIP write error: {e}"))?;
    }

    if matches!(
        format,
        ExportFormat::Step | ExportFormat::Both | ExportFormat::All
    ) {
        let step_str = to_step(cfg, font_bytes, base_name);
        zip.start_file(format!("{base_name}.step"), options)
            .map_err(|e| format!("ZIP error: {e}"))?;
        zip.write_all(step_str.as_bytes())
            .map_err(|e| format!("ZIP write error: {e}"))?;
    }

    if matches!(format, ExportFormat::Glb | ExportFormat::All) {
        let mesh = build_dice_mesh(cfg, font_bytes);
        let glb_bytes = to_glb(&mesh, cfg, base_name);
        zip.start_file(format!("{base_name}.glb"), options)
            .map_err(|e| format!("ZIP error: {e}"))?;
        zip.write_all(&glb_bytes)
            .map_err(|e| format!("ZIP write error: {e}"))?;
    }

    Ok(())
}

/// Generate meshes for every selected dice config and package them into an in-memory `.zip` archive.
/// - When `bundle_blanks` is `true`, an unnumbered `<name>_blank` geometry export is included alongside each die.
/// - When `stl_with_supports` is `true`, STL files are oriented vertex-down on `z = 0` with resin fin supports.
pub fn build_dice_set_zip(
    selected_configs: &[(&DiceConfig, &[u8])],
    format: ExportFormat,
    bundle_blanks: bool,
    stl_with_supports: bool,
) -> Result<Vec<u8>, String> {
    if selected_configs.is_empty() {
        return Err("No dice types selected for export.".into());
    }

    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);

    for (cfg, font_bytes) in selected_configs {
        let base_name = if cfg.dice_type.is_variable_sides() {
            format!(
                "dicecraft_{}_{}",
                cfg.dice_type.label().to_lowercase().replace('-', "_"),
                cfg.dice_type.sanitize_sides(cfg.dx_sides)
            )
        } else {
            format!(
                "dicecraft_{}",
                cfg.dice_type
                    .label()
                    .to_lowercase()
                    .replace('-', "_")
                    .replace('%', "100")
            )
        };

        write_die_entries(
            &mut zip,
            options,
            cfg,
            font_bytes,
            &base_name,
            format,
            stl_with_supports,
        )?;

        if bundle_blanks {
            let blank_cfg = cfg.as_blank();
            let blank_name = format!("{base_name}_blank");
            write_die_entries(
                &mut zip,
                options,
                &blank_cfg,
                &[],
                &blank_name,
                format,
                stl_with_supports,
            )?;
        }
    }

    let finished = zip.finish().map_err(|e| format!("ZIP finish error: {e}"))?;
    Ok(finished.into_inner())
}
