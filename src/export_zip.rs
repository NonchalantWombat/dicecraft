use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::mesh_gen::build_dice_mesh;
use crate::model::{DiceConfig, DiceType};
use crate::step::to_step;
use crate::stl::to_ascii_stl;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    StlAscii,
    Step,
    Both,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::StlAscii => "STL (ASCII)",
            ExportFormat::Step => "STEP (.step)",
            ExportFormat::Both => "Both (STL + STEP)",
        }
    }
}

/// Generate meshes for every selected dice config and package them into an in-memory `.zip` archive.
pub fn build_dice_set_zip(
    selected_configs: &[(&DiceConfig, &[u8])],
    format: ExportFormat,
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
        let base_name = if cfg.dice_type == DiceType::DX {
            format!("dicecraft_dx_{}", cfg.dx_sides)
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

        if matches!(format, ExportFormat::StlAscii | ExportFormat::Both) {
            let mesh = build_dice_mesh(cfg, font_bytes);
            let stl_str = to_ascii_stl(&mesh, &base_name);
            zip.start_file(format!("{base_name}.stl"), options)
                .map_err(|e| format!("ZIP error: {e}"))?;
            zip.write_all(stl_str.as_bytes())
                .map_err(|e| format!("ZIP write error: {e}"))?;
        }

        if matches!(format, ExportFormat::Step | ExportFormat::Both) {
            let step_str = to_step(cfg, font_bytes, &base_name);
            zip.start_file(format!("{base_name}.step"), options)
                .map_err(|e| format!("ZIP error: {e}"))?;
            zip.write_all(step_str.as_bytes())
                .map_err(|e| format!("ZIP write error: {e}"))?;
        }
    }

    let finished = zip.finish().map_err(|e| format!("ZIP finish error: {e}"))?;
    Ok(finished.into_inner())
}
