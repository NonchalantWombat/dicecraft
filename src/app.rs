use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::export_zip::{build_dice_set_zip, ExportFormat};
use crate::fonts::BUILTIN_FONTS;
use crate::glb::to_glb;
use crate::icon::draw_polyhedral_icon;
use crate::mesh_gen::{build_dice_mesh, equalize_face_font_scales, DiceMesh};
use crate::model::{
    curve_detail_from_tolerance, tolerance_from_curve_detail, DiceConfig, DiceType, EngraveMode,
    GlyphFitMode, LayoutMode, DEFAULT_CURVE_TOLERANCE,
};
use crate::polyhedra::D4_VERTEX_DIRS;
use crate::step::to_step;
use crate::stl::to_ascii_stl;
use crate::supports::build_supported_dice_mesh;
use crate::theme::{UiTheme, UI_THEME_STORAGE_KEY};
use crate::viewport::{DiceGlRenderer, OrbitCamera};

#[derive(Clone)]
struct FontEntry {
    name: String,
    bytes: Arc<[u8]>,
}

/// JSON preset wrapper supporting either a single die or an entire saved multi-dice set.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum PresetFile {
    FullSet {
        active_type: DiceType,
        configs: Vec<DiceConfig>,
    },
    Single(DiceConfig),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MobileDrawer {
    None,
    Dice,
    Settings,
    Faces,
    MenuExport,
}

enum AsyncEvent {
    LoadedFont { name: String, bytes: Vec<u8> },
    LoadedSvg {
        dice_type: DiceType,
        face_idx: usize,
        name: String,
        svg: String,
    },
    LoadedCoinOutlineSvg { name: String, svg: String },
    LoadedPreset(PresetFile),
    Status(String),
}

pub struct DiceCraftApp {
    active_type: DiceType,
    /// Independent configuration per dice type so switching never loses edits.
    configs: HashMap<DiceType, DiceConfig>,
    /// Independent font selection per dice type.
    font_per_type: HashMap<DiceType, usize>,
    /// Dice types that have been saved or modified by the user.
    saved_types: HashSet<DiceType>,

    /// Batch export selection checkboxes per dice type.
    export_selected: HashMap<DiceType, bool>,
    export_format: ExportFormat,
    export_bundle_blanks: bool,
    export_stl_with_supports: bool,
    show_export_window: bool,

    ui_theme: UiTheme,
    applied_ui_theme: Option<UiTheme>,
    is_compact_layout: bool,
    applied_compact_style: Option<bool>,
    mobile_drawer: MobileDrawer,
    viewport_mt_cooldown: u8,

    fonts: Vec<FontEntry>,
    selected_face: usize,
    camera: OrbitCamera,
    wireframe: bool,
    view_supports: bool,
    auto_focus_face: bool,

    mesh: Arc<DiceMesh>,
    mesh_generation: u64,
    dirty: bool,
    status_message: String,

    gl_renderer: Arc<Mutex<Option<DiceGlRenderer>>>,
    async_inbox: Arc<Mutex<Vec<AsyncEvent>>>,
}

impl DiceCraftApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let fonts: Vec<FontEntry> = BUILTIN_FONTS
            .iter()
            .filter(|f| ttf_parser::Face::parse(f.bytes, 0).is_ok())
            .map(|f| FontEntry {
                name: f.name.to_string(),
                bytes: Arc::from(f.bytes),
            })
            .collect();

        let active_type = DiceType::D20;
        let mut configs = HashMap::new();
        let mut font_per_type = HashMap::new();
        let mut export_selected = HashMap::new();
        for dt in DiceType::ALL {
            configs.insert(dt, DiceConfig::for_type(dt));
            font_per_type.insert(dt, 0);
            export_selected.insert(dt, dt == active_type);
        }

        let initial_cfg = &configs[&active_type];
        let mesh = if let Some(font) = fonts.first() {
            build_dice_mesh(initial_cfg, &font.bytes)
        } else {
            build_dice_mesh(initial_cfg, &[])
        };

        let gl_renderer = cc.gl.as_ref().map(|gl| DiceGlRenderer::new(gl));
        let ui_theme = cc
            .storage
            .and_then(|s| s.get_string(UI_THEME_STORAGE_KEY))
            .and_then(|s| UiTheme::from_storage_key(&s))
            .unwrap_or_default();

        Self {
            active_type,
            configs,
            font_per_type,
            saved_types: HashSet::new(),
            export_selected,
            export_format: ExportFormat::StlAscii,
            export_bundle_blanks: false,
            export_stl_with_supports: false,
            show_export_window: false,
            ui_theme,
            applied_ui_theme: None,
            is_compact_layout: false,
            applied_compact_style: None,
            mobile_drawer: MobileDrawer::None,
            viewport_mt_cooldown: 0,
            fonts,
            selected_face: 0,
            camera: OrbitCamera::default(),
            wireframe: false,
            view_supports: false,
            auto_focus_face: false,
            mesh: Arc::new(mesh),
            mesh_generation: 1,
            dirty: false,
            status_message: "DiceCraft v1.2 ready — edits per dice type are retained automatically when switching."
                .into(),
            gl_renderer: Arc::new(Mutex::new(gl_renderer)),
            async_inbox: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn active_config(&self) -> &DiceConfig {
        &self.configs[&self.active_type]
    }

    fn active_config_mut(&mut self) -> &mut DiceConfig {
        self.configs
            .entry(self.active_type)
            .or_insert_with(|| DiceConfig::for_type(self.active_type))
    }

    fn font_index_for(&self, dt: DiceType) -> usize {
        self.font_per_type.get(&dt).copied().unwrap_or(0)
    }

    fn font_bytes_for(&self, dt: DiceType) -> &[u8] {
        let idx = self.font_index_for(dt);
        self.fonts
            .get(idx)
            .or_else(|| self.fonts.first())
            .map(|f| f.bytes.as_ref())
            .unwrap_or(&[])
    }

    fn mark_active_modified(&mut self) {
        self.saved_types.insert(self.active_type);
        self.export_selected.insert(self.active_type, true);
        self.dirty = true;
    }

    fn rebuild_mesh(&mut self) {
        let font_bytes = self.font_bytes_for(self.active_type).to_vec();
        let cfg = self.active_config().clone();
        let mesh = if self.view_supports {
            build_supported_dice_mesh(&cfg, &font_bytes, false)
        } else {
            build_dice_mesh(&cfg, &font_bytes)
        };
        if let Some(w) = mesh.warnings.first() {
            self.status_message = format!("Warning: {w}");
        }
        self.mesh = Arc::new(mesh);
        self.mesh_generation += 1;
        self.dirty = false;
    }

    fn poll_async_events(&mut self) {
        let events: Vec<AsyncEvent> = {
            let mut guard = self.async_inbox.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        for ev in events {
            match ev {
                AsyncEvent::LoadedFont { name, bytes } => {
                    if ttf_parser::Face::parse(&bytes, 0).is_ok() {
                        self.fonts.push(FontEntry {
                            name: name.clone(),
                            bytes: Arc::from(bytes),
                        });
                        let new_idx = self.fonts.len() - 1;
                        self.font_per_type.insert(self.active_type, new_idx);
                        self.mark_active_modified();
                        self.status_message = format!("Loaded font: {name}");
                    } else {
                        self.status_message = format!("Failed to parse font: {name}");
                    }
                }
                AsyncEvent::LoadedSvg {
                    dice_type,
                    face_idx,
                    name,
                    svg,
                } => {
                    if let Some(cfg) = self.configs.get_mut(&dice_type) {
                        if let Some(face) = cfg.faces.get_mut(face_idx) {
                            face.custom_svg = Some(svg);
                            face.custom_svg_name = Some(name.clone());
                            self.saved_types.insert(dice_type);
                            self.export_selected.insert(dice_type, true);
                            if dice_type == self.active_type {
                                self.dirty = true;
                            }
                            self.status_message = format!(
                                "Applied SVG '{name}' to {} Face {}",
                                dice_type.label(),
                                face_idx + 1
                            );
                        }
                    }
                }
                AsyncEvent::LoadedCoinOutlineSvg { name, svg } => {
                    if let Some(cfg) = self.configs.get_mut(&DiceType::D2) {
                        cfg.coin_outline_svg = Some(svg);
                        cfg.coin_outline_svg_name = Some(name.clone());
                    }
                    self.saved_types.insert(DiceType::D2);
                    self.export_selected.insert(DiceType::D2, true);
                    if self.active_type == DiceType::D2 {
                        self.dirty = true;
                    }
                    self.status_message = format!("Applied coin outline SVG: {name}");
                }
                AsyncEvent::LoadedPreset(preset) => match preset {
                    PresetFile::Single(cfg) => {
                        let dt = cfg.dice_type;
                        self.configs.insert(dt, cfg);
                        self.saved_types.insert(dt);
                        self.export_selected.insert(dt, true);
                        self.active_type = dt;
                        self.selected_face = 0;
                        self.dirty = true;
                        self.status_message = format!("Loaded {} preset.", dt.full_name());
                    }
                    PresetFile::FullSet {
                        active_type,
                        configs,
                    } => {
                        for cfg in configs {
                            let dt = cfg.dice_type;
                            self.configs.insert(dt, cfg);
                            self.saved_types.insert(dt);
                            self.export_selected.insert(dt, true);
                        }
                        self.active_type = active_type;
                        self.selected_face = 0;
                        self.dirty = true;
                        self.status_message = "Loaded full dice set preset.".into();
                    }
                },
                AsyncEvent::Status(msg) => {
                    self.status_message = msg;
                }
            }
        }
    }

    fn trigger_load_font(&self) {
        let inbox = self.async_inbox.clone();
        spawn_file_pick(
            "Load TrueType / OpenType Font",
            &["ttf", "otf"],
            move |name, bytes| {
                inbox
                    .lock()
                    .unwrap()
                    .push(AsyncEvent::LoadedFont { name, bytes });
            },
        );
    }

    fn trigger_load_svg(&self, face_idx: usize) {
        let dice_type = self.active_type;
        let inbox = self.async_inbox.clone();
        spawn_file_pick("Load Custom Face SVG", &["svg"], move |name, bytes| {
            match String::from_utf8(bytes) {
                Ok(svg) => {
                    inbox.lock().unwrap().push(AsyncEvent::LoadedSvg {
                        dice_type,
                        face_idx,
                        name,
                        svg,
                    });
                }
                Err(e) => {
                    inbox
                        .lock()
                        .unwrap()
                        .push(AsyncEvent::Status(format!("Invalid UTF-8 in SVG: {e}")));
                }
            }
        });
    }

    fn trigger_load_coin_outline_svg(&self) {
        let inbox = self.async_inbox.clone();
        spawn_file_pick(
            "Load Coin (D2) Outline SVG",
            &["svg"],
            move |name, bytes| match String::from_utf8(bytes) {
                Ok(svg) => {
                    inbox
                        .lock()
                        .unwrap()
                        .push(AsyncEvent::LoadedCoinOutlineSvg { name, svg });
                }
                Err(e) => {
                    inbox
                        .lock()
                        .unwrap()
                        .push(AsyncEvent::Status(format!("Invalid UTF-8 in SVG: {e}")));
                }
            },
        );
    }

    fn active_file_stem(&self) -> String {
        let cfg = self.active_config();
        if cfg.dice_type.is_variable_sides() {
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
        }
    }

    fn trigger_export_ascii_stl(&self) {
        let cfg = self.active_config();
        let font_bytes = self.font_bytes_for(self.active_type);
        let stem = self.active_file_stem();
        let (mesh, file_stem) = if self.view_supports {
            (
                build_supported_dice_mesh(cfg, font_bytes, true),
                format!("{stem}_supported"),
            )
        } else {
            (self.mesh.as_ref().clone(), stem)
        };
        let default_name = format!("{file_stem}.stl");
        let bytes = to_ascii_stl(&mesh, &file_stem).into_bytes();
        let inbox = self.async_inbox.clone();
        spawn_file_save(&default_name, &["stl"], bytes, move |msg| {
            inbox.lock().unwrap().push(AsyncEvent::Status(msg));
        });
    }

    fn trigger_export_step(&self) {
        let cfg = self.active_config();
        let font_bytes = self.font_bytes_for(self.active_type);
        let stem = self.active_file_stem();
        let default_name = format!("{stem}.step");
        let bytes = to_step(cfg, font_bytes, &stem).into_bytes();
        let inbox = self.async_inbox.clone();
        spawn_file_save(&default_name, &["step", "stp"], bytes, move |msg| {
            inbox.lock().unwrap().push(AsyncEvent::Status(msg));
        });
    }

    fn trigger_export_glb(&self) {
        let cfg = self.active_config();
        let font_bytes = self.font_bytes_for(self.active_type);
        let stem = self.active_file_stem();
        let (mesh, file_stem) = if self.view_supports {
            (
                build_supported_dice_mesh(cfg, font_bytes, true),
                format!("{stem}_supported"),
            )
        } else {
            (self.mesh.as_ref().clone(), stem)
        };
        let default_name = format!("{file_stem}.glb");
        let bytes = to_glb(&mesh, cfg, &file_stem);
        let inbox = self.async_inbox.clone();
        spawn_file_save(&default_name, &["glb"], bytes, move |msg| {
            inbox.lock().unwrap().push(AsyncEvent::Status(msg));
        });
    }

    fn trigger_export_selected_zip(&mut self) {
        let selected_types: Vec<DiceType> = DiceType::ALL
            .into_iter()
            .filter(|dt| self.export_selected.get(dt).copied().unwrap_or(false))
            .collect();

        if selected_types.is_empty() {
            self.status_message = "Select at least one dice type to export.".into();
            return;
        }

        let items: Vec<(&DiceConfig, &[u8])> = selected_types
            .iter()
            .map(|&dt| (&self.configs[&dt], self.font_bytes_for(dt)))
            .collect();

        match build_dice_set_zip(
            &items,
            self.export_format,
            self.export_bundle_blanks,
            self.export_stl_with_supports,
        ) {
            Ok(zip_bytes) => {
                let count = selected_types.len();
                let fmt = self.export_format.label();
                let blanks_note = if self.export_bundle_blanks {
                    " + blanks"
                } else {
                    ""
                };
                let sup_note = if self.export_stl_with_supports {
                    " + supports"
                } else {
                    ""
                };
                let inbox = self.async_inbox.clone();
                spawn_file_save("dicecraft_set.zip", &["zip"], zip_bytes, move |msg| {
                    inbox.lock().unwrap().push(AsyncEvent::Status(format!(
                        "{msg} ({count} dice{blanks_note}{sup_note}, {fmt})"
                    )));
                });
            }
            Err(e) => {
                self.status_message = format!("ZIP export failed: {e}");
            }
        }
    }

    fn trigger_save_preset(&self) {
        let preset = PresetFile::FullSet {
            active_type: self.active_type,
            configs: DiceType::ALL
                .into_iter()
                .filter_map(|dt| self.configs.get(&dt).cloned())
                .collect(),
        };
        match serde_json::to_vec_pretty(&preset) {
            Ok(bytes) => {
                let inbox = self.async_inbox.clone();
                spawn_file_save("dicecraft_set.json", &["json"], bytes, move |msg| {
                    inbox.lock().unwrap().push(AsyncEvent::Status(msg));
                });
            }
            Err(e) => {
                self.async_inbox
                    .lock()
                    .unwrap()
                    .push(AsyncEvent::Status(format!("Preset serialize error: {e}")));
            }
        }
    }

    fn trigger_load_preset(&self) {
        let inbox = self.async_inbox.clone();
        spawn_file_pick("Load DiceCraft Preset", &["json"], move |_name, bytes| {
            match serde_json::from_slice::<PresetFile>(&bytes) {
                Ok(preset) => inbox.lock().unwrap().push(AsyncEvent::LoadedPreset(preset)),
                Err(e) => inbox
                    .lock()
                    .unwrap()
                    .push(AsyncEvent::Status(format!("Invalid preset JSON: {e}"))),
            }
        });
    }

    fn active_type_summary(&self) -> String {
        let cfg = self.active_config();
        match cfg.dice_type {
            DiceType::DX => format!("DX ({}-sided Trapezohedron)", cfg.dx_sides),
            DiceType::CrystalDX => format!("Crystal DX ({}-sided Prism)", cfg.dx_sides),
            DiceType::TopDX => format!("Top DX ({}-sided Asymmetric Bipyramid)", cfg.dx_sides),
            DiceType::GyroDX => format!("Gyro DX ({}-sided Crystal-Trapezohedron)", cfg.dx_sides),
            _ => cfg.dice_type.full_name().to_string(),
        }
    }

    fn select_dice_type(&mut self, dt: DiceType) {
        if self.active_type != dt {
            self.active_type = dt;
            let max_face = self.active_config().faces.len().saturating_sub(1);
            self.selected_face = self.selected_face.min(max_face);
            self.dirty = true;
            self.status_message = format!("Switched to {}", dt.full_name());
        }
    }

    fn save_active_die(&mut self) {
        self.saved_types.insert(self.active_type);
        self.export_selected.insert(self.active_type, true);
        self.status_message = format!(
            "Saved {} configuration ({} dice saved in set).",
            self.active_type.full_name(),
            self.saved_types.len()
        );
    }

    fn reset_active_die(&mut self) {
        let dt = self.active_type;
        self.configs.insert(dt, DiceConfig::for_type(dt));
        self.saved_types.remove(&dt);
        self.selected_face = 0;
        self.dirty = true;
        self.status_message = format!("Reset {} to defaults.", dt.full_name());
    }

    fn show_external_links(&self, ui: &mut egui::Ui, ctx: &egui::Context, compact: bool) {
        let two_rows = !compact && ctx.screen_rect().width() < 1360.0;

        let make_tip_btn = |min_w: f32, h: f32, font_sz: f32| {
            egui::Button::new(
                egui::RichText::new("Open to Tips ☕")
                    .color(egui::Color32::BLACK)
                    .strong()
                    .size(font_sz),
            )
            .fill(egui::Color32::from_rgb(0xFF, 0xDD, 0x00))
            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::BLACK))
            .rounding(egui::Rounding::same(6.0))
            .min_size(egui::vec2(min_w, h))
        };

        let make_gh_btn = |min_w: f32, h: f32, font_sz: f32| {
            egui::Button::new(
                egui::RichText::new("GitHub")
                    .color(egui::Color32::WHITE)
                    .strong()
                    .size(font_sz),
            )
            .fill(egui::Color32::from_rgb(0x24, 0x29, 0x2F))
            .stroke(egui::Stroke::new(
                1.0_f32,
                egui::Color32::from_rgb(0x6E, 0x76, 0x81),
            ))
            .rounding(egui::Rounding::same(6.0))
            .min_size(egui::vec2(min_w, h))
        };

        let make_discord_btn = |min_w: f32, h: f32, font_sz: f32| {
            egui::Button::new(
                egui::RichText::new("Discord")
                    .color(egui::Color32::WHITE)
                    .strong()
                    .size(font_sz),
            )
            .fill(egui::Color32::from_rgb(0x58, 0x65, 0xF2))
            .stroke(egui::Stroke::new(
                1.0_f32,
                egui::Color32::from_rgb(0x8E, 0xA1, 0xE1),
            ))
            .rounding(egui::Rounding::same(6.0))
            .min_size(egui::vec2(min_w, h))
        };

        let make_dw_btn = |min_w: f32, h: f32, font_sz: f32| {
            egui::Button::new(
                egui::RichText::new("DungeonWalls")
                    .color(egui::Color32::WHITE)
                    .strong()
                    .size(font_sz),
            )
            .fill(egui::Color32::from_rgb(0x3B, 0x35, 0x61))
            .stroke(egui::Stroke::new(
                1.0_f32,
                egui::Color32::from_rgb(0x7C, 0x72, 0xA8),
            ))
            .rounding(egui::Rounding::same(6.0))
            .min_size(egui::vec2(min_w, h))
        };

        if two_rows {
            let h = 24.0_f32;
            let font_sz = 12.5_f32;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(make_tip_btn(122.0, h, font_sz))
                        .on_hover_text("Support DiceCraft on Buy Me a Coffee")
                        .clicked()
                    {
                        open_external_url_safe(
                            ctx,
                            "https://www.buymeacoffee.com/NonchalantWombat",
                        );
                    }
                    if ui
                        .add(make_dw_btn(110.0, h, font_sz))
                        .on_hover_text("Visit DungeonWalls.studio")
                        .clicked()
                    {
                        open_external_url_safe(ctx, "https://DungeonWalls.studio");
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add(make_gh_btn(122.0, h, font_sz))
                        .on_hover_text("View source & releases on GitHub (NonchalantWombat/dicecraft)")
                        .clicked()
                    {
                        open_external_url_safe(
                            ctx,
                            "https://github.com/NonchalantWombat/dicecraft",
                        );
                    }
                    if ui
                        .add(make_discord_btn(110.0, h, font_sz))
                        .on_hover_text("Join the community on Discord (opens in a new tab)")
                        .clicked()
                    {
                        open_external_url_safe(ctx, &discord_invite_url());
                    }
                });
            });
            return;
        }

        let h = if compact { 30.0 } else { 32.0 };
        let font_sz = if compact { 12.5 } else { 14.0 };

        if ui
            .add(make_tip_btn(if compact { 112.0 } else { 130.0 }, h, font_sz))
            .on_hover_text("Support DiceCraft on Buy Me a Coffee")
            .clicked()
        {
            open_external_url_safe(ctx, "https://www.buymeacoffee.com/NonchalantWombat");
        }

        if ui
            .add(make_gh_btn(if compact { 68.0 } else { 78.0 }, h, font_sz))
            .on_hover_text("View source & releases on GitHub (NonchalantWombat/dicecraft)")
            .clicked()
        {
            open_external_url_safe(ctx, "https://github.com/NonchalantWombat/dicecraft");
        }

        if ui
            .add(make_discord_btn(if compact { 72.0 } else { 82.0 }, h, font_sz))
            .on_hover_text("Join the community on Discord (opens in a new tab)")
            .clicked()
        {
            open_external_url_safe(ctx, &discord_invite_url());
        }

        if ui
            .add(make_dw_btn(if compact { 104.0 } else { 118.0 }, h, font_sz))
            .on_hover_text("Visit DungeonWalls.studio")
            .clicked()
        {
            open_external_url_safe(ctx, "https://DungeonWalls.studio");
        }
    }

    fn show_mobile_dice_drawer_contents(&mut self, ui: &mut egui::Ui) {
        ui.label(self.active_type_summary());
        ui.add_space(4.0);

        let cols = 4usize;
        let gap = 6.0_f32;
        let avail_w = (ui.available_width() - 4.0).max(200.0);
        let cell_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).max(52.0);
        let cell_h = 36.0_f32;

        egui::Grid::new("mobile_dice_grid")
            .num_columns(cols)
            .spacing([gap, gap])
            .show(ui, |ui| {
                for (i, dt) in DiceType::ALL.into_iter().enumerate() {
                    let selected = self.active_type == dt;
                    let is_saved = self.saved_types.contains(&dt);
                    let label = if is_saved {
                        format!("{} •", dt.label())
                    } else {
                        dt.label().to_string()
                    };
                    let btn = egui::SelectableLabel::new(selected, label);
                    if ui
                        .add_sized(egui::vec2(cell_w, cell_h), btn)
                        .on_hover_text(dt.full_name())
                        .clicked()
                    {
                        self.select_dice_type(dt);
                        self.mobile_drawer = MobileDrawer::None;
                    }
                    if (i + 1) % cols == 0 {
                        ui.end_row();
                    }
                }
            });

        ui.add_space(8.0);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Save Die")
                .on_hover_text("Save this die configuration independently for batch export")
                .clicked()
            {
                self.save_active_die();
            }
            if ui
                .button("Reset Die")
                .on_hover_text("Reset only the currently viewed die to defaults")
                .clicked()
            {
                self.reset_active_die();
            }
        });
    }

    fn show_mobile_menu_export_contents(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.strong("Export 3D Models");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Export STL (ASCII)").clicked() {
                self.trigger_export_ascii_stl();
            }
            if ui.button("Export STEP").clicked() {
                self.trigger_export_step();
            }
            if ui.button("Export GLB").clicked() {
                self.trigger_export_glb();
            }
            if ui.button("Export Set (.zip)…").clicked() {
                self.show_export_window = true;
                self.mobile_drawer = MobileDrawer::None;
            }
        });

        ui.separator();
        ui.strong("Presets");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Save Preset").clicked() {
                self.trigger_save_preset();
            }
            if ui.button("Load Preset").clicked() {
                self.trigger_load_preset();
                self.mobile_drawer = MobileDrawer::None;
            }
        });

        ui.separator();
        ui.strong("View Options");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Reset View").clicked() {
                self.camera = OrbitCamera::default();
            }
            if ui
                .checkbox(&mut self.view_supports, "View Fin Supports")
                .on_hover_text("Preview resin 3D-printing fin supports (vertex-down orientation)")
                .changed()
            {
                self.dirty = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            ui.checkbox(&mut self.wireframe, "Wireframe");
        });

        ui.separator();
        ui.strong("Status & Mesh Info");
        ui.small(&self.status_message);
        ui.small(format!(
            "{}  |  {} triangles  |  {} vertices",
            self.active_type_summary(),
            self.mesh.triangle_count(),
            self.mesh.vertices.len()
        ));

        ui.separator();
        ui.horizontal_wrapped(|ui| {
            self.show_external_links(ui, ctx, true);
        });
    }

    fn show_mobile_drawer_overlay(
        &mut self,
        ctx: &egui::Context,
        layout: LayoutMode,
        top_bottom: f32,
        bottom_top: f32,
    ) {
        let screen = ctx.screen_rect();
        let pal = self.ui_theme.palette();
        let (title, pos, drawer_w, drawer_h) = if layout.landscape {
            let w = (screen.width() * 0.45)
                .clamp(260.0, 360.0)
                .min(screen.width() - 12.0);
            let h = (bottom_top - top_bottom - 10.0).max(160.0);
            let (title, x) = match self.mobile_drawer {
                MobileDrawer::Dice => ("Dice Types", screen.left() + 6.0),
                MobileDrawer::Settings => ("Settings", screen.left() + 6.0),
                MobileDrawer::Faces => ("Face Editor", screen.right() - w - 6.0),
                MobileDrawer::MenuExport => ("Menu & Export", screen.right() - w - 6.0),
                MobileDrawer::None => return,
            };
            (title, egui::Pos2::new(x, top_bottom + 4.0), w, h)
        } else {
            let w = (screen.width() - 12.0).max(200.0);
            let avail_h = (bottom_top - top_bottom - 10.0).max(180.0);
            let h = (screen.height() * 0.56).clamp(220.0, avail_h);
            let title = match self.mobile_drawer {
                MobileDrawer::Dice => "Dice Types",
                MobileDrawer::Settings => "Settings",
                MobileDrawer::Faces => "Face Editor",
                MobileDrawer::MenuExport => "Menu & Export",
                MobileDrawer::None => return,
            };
            (
                title,
                egui::Pos2::new(screen.left() + 6.0, bottom_top - h - 4.0),
                w,
                h,
            )
        };

        let mut close_clicked = false;
        egui::Area::new(egui::Id::new("mobile_overlay_drawer"))
            .fixed_pos(pos)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(ctx.style().visuals.panel_fill)
                    .stroke(egui::Stroke::new(1.2_f32, pal.cell_selected_border))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.set_width((drawer_w - 16.0).max(180.0));
                        ui.set_max_height((drawer_h - 16.0).max(120.0));
                        ui.horizontal(|ui| {
                            ui.strong(title);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("✕ Close").clicked() {
                                        close_clicked = true;
                                    }
                                },
                            );
                        });
                        ui.separator();
                        let scroll_h = (drawer_h - 54.0).max(80.0);
                        egui::ScrollArea::vertical()
                            .id_salt(("mobile_drawer_scroll", title))
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| match self.mobile_drawer {
                                MobileDrawer::Dice => self.show_mobile_dice_drawer_contents(ui),
                                MobileDrawer::Settings => self.show_settings_panel_contents(ui),
                                MobileDrawer::Faces => self.show_face_editor_panel_contents(ui),
                                MobileDrawer::MenuExport => {
                                    self.show_mobile_menu_export_contents(ui, ctx)
                                }
                                MobileDrawer::None => {}
                            });
                    });
            });
        if close_clicked {
            self.mobile_drawer = MobileDrawer::None;
        }
    }

    fn show_floating_viewport_controls(&mut self, ui: &mut egui::Ui, pane_rect: egui::Rect) {
        let pal = self.ui_theme.palette();
        let btn_h = 28.0_f32;
        let pad = 8.0_f32;
        let overlay_w = 32.0 * 2.0 + 50.0 + 18.0;
        let overlay_h = btn_h + 8.0;
        let origin = egui::Pos2::new(
            (pane_rect.right() - overlay_w - pad).max(pane_rect.left() + 4.0),
            (pane_rect.bottom() - overlay_h - pad).max(pane_rect.top() + 4.0),
        );
        egui::Area::new(ui.id().with("mob_zoom_3d"))
            .fixed_pos(origin)
            .order(egui::Order::Middle)
            .show(ui.ctx(), |ui| {
                egui::Frame::none()
                    .fill(pal.grid_bg.gamma_multiply(0.90))
                    .stroke(egui::Stroke::new(1.0_f32, pal.grid_border))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::same(4.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if ui
                                .add_sized(egui::vec2(32.0, btn_h), egui::Button::new("−"))
                                .clicked()
                            {
                                self.camera.distance =
                                    (self.camera.distance * 1.25).clamp(14.0, 140.0);
                            }
                            if ui
                                .add_sized(egui::vec2(32.0, btn_h), egui::Button::new("+"))
                                .clicked()
                            {
                                self.camera.distance =
                                    (self.camera.distance * 0.8).clamp(14.0, 140.0);
                            }
                            if ui
                                .add_sized(egui::vec2(50.0, btn_h), egui::Button::new("Reset"))
                                .clicked()
                            {
                                self.camera = OrbitCamera::default();
                            }
                        });
                    });
            });
    }
}

impl eframe::App for DiceCraftApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(
            UI_THEME_STORAGE_KEY,
            self.ui_theme.storage_key().to_string(),
        );
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let screen = ctx.screen_rect();
        let layout = LayoutMode::from_viewport(screen.width(), screen.height());
        if self.is_compact_layout != layout.compact {
            self.is_compact_layout = layout.compact;
            if !layout.compact {
                self.mobile_drawer = MobileDrawer::None;
            }
        }
        if self.applied_ui_theme != Some(self.ui_theme) {
            ctx.set_visuals(self.ui_theme.build_egui_visuals());
            self.applied_ui_theme = Some(self.ui_theme);
            self.applied_compact_style = None;
        }
        if self.applied_compact_style != Some(layout.compact) {
            ctx.style_mut(|s| {
                if layout.compact {
                    s.spacing.interact_size.y = 28.0;
                    s.spacing.item_spacing = egui::vec2(6.0, 5.0);
                    s.spacing.slider_width = 130.0;
                } else {
                    s.spacing.interact_size.y = 18.0;
                    s.spacing.item_spacing = egui::vec2(8.0, 3.0);
                    s.spacing.slider_width = 100.0;
                }
            });
            self.applied_compact_style = Some(layout.compact);
        }

        self.poll_async_events();
        if self.dirty {
            self.rebuild_mesh();
        }

        let mut top_bar_bottom = screen.top();
        let mut bottom_bar_top = screen.bottom();

        if layout.compact {
            // Compact Top Bar (single horizontal row for both landscape & portrait mobile)
            let top_resp = egui::TopBottomPanel::top("mobile_top_bar").show(ctx, |ui| {
                ui.add_space(1.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    draw_polyhedral_icon(ui, 24.0, self.ui_theme);
                    let is_saved = self.saved_types.contains(&self.active_type);
                    let die_lbl = if is_saved {
                        format!("{} • ▾", self.active_type.label())
                    } else {
                        format!("{} ▾", self.active_type.label())
                    };
                    let d_open = self.mobile_drawer == MobileDrawer::Dice;
                    if ui.selectable_label(d_open, die_lbl).clicked() {
                        self.mobile_drawer = if d_open {
                            MobileDrawer::None
                        } else {
                            MobileDrawer::Dice
                        };
                    }
                    if ui
                        .button("Save")
                        .on_hover_text("Save active die configuration for batch export")
                        .clicked()
                    {
                        self.save_active_die();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let m_open = self.mobile_drawer == MobileDrawer::MenuExport;
                        if ui.selectable_label(m_open, "Menu").clicked() {
                            self.mobile_drawer = if m_open {
                                MobileDrawer::None
                            } else {
                                MobileDrawer::MenuExport
                            };
                        }
                        if layout.landscape {
                            let f_open = self.mobile_drawer == MobileDrawer::Faces;
                            if ui.selectable_label(f_open, "Faces").clicked() {
                                self.mobile_drawer = if f_open {
                                    MobileDrawer::None
                                } else {
                                    MobileDrawer::Faces
                                };
                            }
                            let s_open = self.mobile_drawer == MobileDrawer::Settings;
                            if ui.selectable_label(s_open, "Settings").clicked() {
                                self.mobile_drawer = if s_open {
                                    MobileDrawer::None
                                } else {
                                    MobileDrawer::Settings
                                };
                            }
                        }
                    });
                });
                ui.add_space(1.0);
            });
            top_bar_bottom = top_resp.response.rect.bottom();

            // Portrait-only thumb-friendly bottom navigation bar
            if !layout.landscape {
                let bot_resp = egui::TopBottomPanel::bottom("mobile_bottom_bar").show(ctx, |ui| {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let btn_w = ((ui.available_width() - 18.0) / 4.0).max(58.0);
                        let h = 32.0_f32;
                        for (drawer, label) in [
                            (MobileDrawer::Dice, "Dice"),
                            (MobileDrawer::Settings, "Settings"),
                            (MobileDrawer::Faces, "Faces"),
                            (MobileDrawer::MenuExport, "Export"),
                        ] {
                            let active = self.mobile_drawer == drawer;
                            if ui
                                .add_sized(
                                    egui::vec2(btn_w, h),
                                    egui::SelectableLabel::new(active, label),
                                )
                                .clicked()
                            {
                                self.mobile_drawer = if active {
                                    MobileDrawer::None
                                } else {
                                    drawer
                                };
                            }
                        }
                    });
                    ui.add_space(2.0);
                });
                bottom_bar_top = bot_resp.response.rect.top();
            }
        } else {
            // Desktop Top toolbar: 2x polyhedral icon on left, 2 clean rows of controls, and links on farthest right
            egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    draw_polyhedral_icon(ui, 52.0, self.ui_theme);
                    ui.separator();

                    ui.vertical(|ui| {
                        // Row 1: Dice types + Save/Reset Die
                        ui.horizontal_wrapped(|ui| {
                            for dt in DiceType::ALL {
                                let selected = self.active_type == dt;
                                let is_saved = self.saved_types.contains(&dt);
                                let label = if is_saved {
                                    format!("{} •", dt.label())
                                } else {
                                    dt.label().to_string()
                                };
                                let hover = if is_saved {
                                    format!("{} (saved edits retained)", dt.full_name())
                                } else {
                                    dt.full_name().to_string()
                                };
                                let resp =
                                    ui.selectable_label(selected, label).on_hover_text(hover);
                                if resp.clicked() && !selected {
                                    self.select_dice_type(dt);
                                }
                            }

                            ui.separator();
                            if ui
                                .button("Save Die")
                                .on_hover_text(
                                    "Save this die configuration independently for batch export",
                                )
                                .clicked()
                            {
                                self.save_active_die();
                            }
                            if ui
                                .button("Reset Die")
                                .on_hover_text("Reset only the currently viewed die to defaults")
                                .clicked()
                            {
                                self.reset_active_die();
                            }
                        });

                        // Row 2: Export, Presets, and View controls
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Export STL (ASCII)").clicked() {
                                self.trigger_export_ascii_stl();
                            }
                            if ui.button("Export STEP").clicked() {
                                self.trigger_export_step();
                            }
                            if ui
                                .button("Export GLB")
                                .on_hover_text(
                                    "Export binary glTF 2.0 (.glb) with embedded PBR textures & materials",
                                )
                                .clicked()
                            {
                                self.trigger_export_glb();
                            }
                            if ui
                                .selectable_label(self.show_export_window, "Export Set (.zip)…")
                                .on_hover_text(
                                    "Select multiple dice types and export all into a single .zip",
                                )
                                .clicked()
                            {
                                self.show_export_window = !self.show_export_window;
                            }

                            ui.separator();
                            if ui.button("Save Preset").clicked() {
                                self.trigger_save_preset();
                            }
                            if ui.button("Load Preset").clicked() {
                                self.trigger_load_preset();
                            }

                            ui.separator();
                            if ui.button("Reset View").clicked() {
                                self.camera = OrbitCamera::default();
                            }
                            if ui
                                .checkbox(&mut self.view_supports, "View Fin Supports")
                                .on_hover_text(
                                    "Preview resin 3D-printing fin supports (vertex-down orientation)",
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            ui.checkbox(&mut self.wireframe, "Wireframe");
                        });
                    });

                    // Farthest right of the upper menu region
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.show_external_links(ui, ctx, false);
                    });
                });
                ui.add_space(2.0);
            });
        }

        // Batch Export Dice Set (.zip) modal window
        if self.show_export_window {
            let mut open = self.show_export_window;
            let mut do_export_zip = false;
            egui::Window::new("Export Dice Set (.zip)")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(340.0)
                .max_width((screen.width() - 24.0).max(220.0))
                .max_height((screen.height() - 48.0).max(220.0))
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height((screen.height() - 110.0).max(160.0))
                        .show(ui, |ui| {
                            ui.label("Check the dice types to include in the .zip archive. All edits made to each die are retained.");
                            ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        if ui.button("Select All").clicked() {
                            for dt in DiceType::ALL {
                                self.export_selected.insert(dt, true);
                            }
                        }
                        if ui.button("Select None").clicked() {
                            for dt in DiceType::ALL {
                                self.export_selected.insert(dt, false);
                            }
                        }
                        if ui.button("Select Saved").clicked() {
                            for dt in DiceType::ALL {
                                let is_saved = self.saved_types.contains(&dt);
                                self.export_selected.insert(dt, is_saved);
                            }
                        }
                    });

                    ui.separator();
                    egui::Grid::new("export_dice_grid")
                        .num_columns(2)
                        .spacing([14.0, 6.0])
                        .show(ui, |ui| {
                            for (idx, dt) in DiceType::ALL.into_iter().enumerate() {
                                let checked = self.export_selected.entry(dt).or_insert(false);
                                let is_saved = self.saved_types.contains(&dt);
                                let text = if dt.is_variable_sides() {
                                    let sides = dt.sanitize_sides(self.configs[&dt].dx_sides);
                                    if is_saved {
                                        format!("{} ({sides} faces) [Saved]", dt.label())
                                    } else {
                                        format!("{} ({sides} faces)", dt.label())
                                    }
                                } else if is_saved {
                                    format!("{} [Saved]", dt.label())
                                } else {
                                    dt.label().to_string()
                                };
                                ui.checkbox(checked, text).on_hover_text(dt.full_name());
                                if idx % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });

                    ui.separator();
                    ui.label("Export Format:");
                    ui.horizontal_wrapped(|ui| {
                        for fmt in [
                            ExportFormat::StlAscii,
                            ExportFormat::Step,
                            ExportFormat::Glb,
                            ExportFormat::Both,
                            ExportFormat::All,
                        ] {
                            ui.selectable_value(&mut self.export_format, fmt, fmt.label());
                        }
                    });

                    ui.add_space(6.0);
                    ui.checkbox(&mut self.export_bundle_blanks, "Bundle blanks with export")
                        .on_hover_text(
                            "Also export an unnumbered blank version of each selected die with identical shape and dimensions",
                        );
                    ui.checkbox(
                        &mut self.export_stl_with_supports,
                        "Export STL with fin supports",
                    )
                    .on_hover_text(
                        "Orient each STL vertex-down on Z=0 with pre-generated resin fin supports",
                    );

                    ui.add_space(8.0);
                    let selected_count = DiceType::ALL
                        .into_iter()
                        .filter(|dt| self.export_selected.get(dt).copied().unwrap_or(false))
                        .count();

                    ui.horizontal(|ui| {
                        let btn = egui::Button::new(format!(
                            "Export {selected_count} Selected as .zip"
                        ));
                        if ui.add_enabled(selected_count > 0, btn).clicked() {
                            do_export_zip = true;
                        }
                    });
                        });
                });
            self.show_export_window = open;
            if do_export_zip {
                self.trigger_export_selected_zip();
            }
        }

        if !layout.compact {
            // Desktop Bottom status bar
            egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(&self.status_message);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(format!(
                            "{}  |  {} triangles  |  {} vertices",
                            self.active_type_summary(),
                            self.mesh.triangle_count(),
                            self.mesh.vertices.len()
                        ));
                    });
                });
            });

            // Desktop Left sidebar: Global geometry, chamfer/fillet, font, and appearance
            egui::SidePanel::left("global_panel")
                .resizable(true)
                .default_width(265.0)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.show_settings_panel_contents(ui);
                    });
                });

            // Desktop Right sidebar: Per-face editor & custom SVG overrides
            egui::SidePanel::right("face_panel")
                .resizable(true)
                .default_width(270.0)
                .show(ctx, |ui| {
                    self.show_face_editor_panel_contents(ui);
                });
        }

        // Central 3D viewport
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(self.ui_theme.palette().viewport_backdrop))
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());

                // Multi-touch pinch zoom (mobile/tablet)
                let mt = ui.input(|i| i.multi_touch());
                if let Some(mt) = mt {
                    if response.hovered() || response.dragged() || rect.contains(mt.start_pos) {
                        if (mt.zoom_delta - 1.0).abs() > 1e-4 {
                            self.camera.distance =
                                (self.camera.distance / mt.zoom_delta).clamp(14.0, 140.0);
                        }
                        self.viewport_mt_cooldown = 4;
                    }
                } else if self.viewport_mt_cooldown > 0 {
                    self.viewport_mt_cooldown -= 1;
                }

                let single_touch_ok = mt.is_none() && self.viewport_mt_cooldown == 0;
                if single_touch_ok && response.dragged_by(egui::PointerButton::Primary) {
                    let delta = response.drag_delta();
                    self.camera.yaw -= delta.x * 0.01;
                    self.camera.pitch = (self.camera.pitch + delta.y * 0.01).clamp(-1.52, 1.52);
                }
                if response.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll.abs() > 0.01 {
                        self.camera.distance =
                            (self.camera.distance * (1.0 - scroll * 0.002)).clamp(14.0, 140.0);
                    }
                }
                if single_touch_ok && response.double_clicked() {
                    self.camera = OrbitCamera::default();
                }

                let aspect = rect.width() / rect.height().max(1.0);
                let camera = self.camera;
                let mesh = self.mesh.clone();
                let generation = self.mesh_generation;
                let body_color = self.active_config().body_color;
                let ink_color = self.active_config().ink_color;
                let selected_face = Some(self.selected_face);
                let wireframe = self.wireframe;
                let renderer_arc = self.gl_renderer.clone();

                let callback = egui::PaintCallback {
                    rect,
                    callback: Arc::new(eframe::egui_glow::CallbackFn::new(
                        move |_info, painter| {
                            let gl = painter.gl();
                            let mut guard = renderer_arc.lock().unwrap();
                            if let Some(renderer) = guard.as_mut() {
                                renderer.upload_if_needed(gl, &mesh, generation);
                                renderer.paint(
                                    gl,
                                    aspect,
                                    camera,
                                    body_color,
                                    ink_color,
                                    selected_face,
                                    wireframe,
                                );
                            }
                        },
                    )),
                };
                ui.painter().add(callback);

                if self.is_compact_layout && self.mobile_drawer == MobileDrawer::None {
                    self.show_floating_viewport_controls(ui, rect);
                }
            });

        if layout.compact && self.mobile_drawer != MobileDrawer::None {
            self.show_mobile_drawer_overlay(ctx, layout, top_bar_bottom, bottom_bar_top);
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            if let Some(renderer) = self.gl_renderer.lock().unwrap().take() {
                renderer.destroy(gl);
            }
        }
    }
}

impl DiceCraftApp {
    fn show_settings_panel_contents(&mut self, ui: &mut egui::Ui) {
                    let mut modified = false;
                    let mut load_coin_svg = false;
                    let mut load_font = false;
                    let mut do_equalize_scales = false;
                    let active_type = self.active_type;

                    ui.heading("Die Dimensions");
                    ui.separator();

                    {
                        let cfg = self.active_config_mut();
                        match active_type {
                            DiceType::D2 => {
                                ui.label("Coin Diameter (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 8.0..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Coin Thickness (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.coin_thickness_mm, 1.0..=10.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Coin Outline SVG…").clicked() {
                                        load_coin_svg = true;
                                    }
                                    if cfg.coin_outline_svg.is_some()
                                        && ui.button("Reset Circle").clicked()
                                    {
                                        cfg.coin_outline_svg = None;
                                        cfg.coin_outline_svg_name = None;
                                        modified = true;
                                    }
                                });
                                if let Some(name) = &cfg.coin_outline_svg_name {
                                    ui.small(format!("Outline SVG: {name}"));
                                } else {
                                    ui.small("Outline: Standard Circle");
                                }
                            }
                            DiceType::CrystalD4 => {
                                ui.label("Width (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 6.0..=40.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Body Face Length (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.height_mm, 6.0..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Tip Height (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.crystal_tip_mm, 2.0..=25.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                            DiceType::ArchD4 | DiceType::WedgeD4 => {
                                let (w_label, l_min) = if active_type == DiceType::ArchD4 {
                                    ("Width (mm)", 12.0)
                                } else {
                                    ("Base Width (mm)", 10.0)
                                };
                                ui.label(w_label);
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 8.0..=40.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Length (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.height_mm, l_min..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                            DiceType::D10 | DiceType::D100 | DiceType::RhombicD12 => {
                                let w_label = if active_type == DiceType::RhombicD12 {
                                    "Width (mm)"
                                } else {
                                    "Width / Diameter (mm)"
                                };
                                ui.label(w_label);
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 8.0..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Height / Length (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.height_mm, 8.0..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                            DiceType::DX => {
                                ui.label("Number of Faces (even, 6–100)");
                                let mut sides = cfg.dx_sides;
                                if ui
                                    .add(
                                        egui::Slider::new(&mut sides, 6..=100)
                                            .step_by(2.0)
                                            .suffix(" faces"),
                                    )
                                    .changed()
                                {
                                    cfg.set_dx_sides(sides);
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Width / Diameter (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 10.0..=80.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Height / Length (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.height_mm, 10.0..=80.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                            DiceType::CrystalDX => {
                                ui.label("Number of Side Faces (3–100)");
                                let mut sides = cfg.dx_sides;
                                if ui
                                    .add(
                                        egui::Slider::new(&mut sides, 3..=100)
                                            .step_by(1.0)
                                            .suffix(" faces"),
                                    )
                                    .changed()
                                {
                                    cfg.set_dx_sides(sides);
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Width / Diameter (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 10.0..=80.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Body Face Length (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.height_mm, 6.0..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Tip Height (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.crystal_tip_mm, 1.5..=25.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                            DiceType::TopDX => {
                                ui.label("Number of Top Faces (3–100)");
                                let mut sides = cfg.dx_sides;
                                if ui
                                    .add(
                                        egui::Slider::new(&mut sides, 3..=100)
                                            .step_by(1.0)
                                            .suffix(" faces"),
                                    )
                                    .changed()
                                {
                                    cfg.set_dx_sides(sides);
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Width / Diameter (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 10.0..=80.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Top Half Height (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.height_mm, 4.0..=40.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Bottom Half Height (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.crystal_tip_mm, 4.0..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                            DiceType::GyroDX => {
                                ui.label("Number of Belt Faces (even, 6–100)");
                                let mut sides = cfg.dx_sides;
                                if ui
                                    .add(
                                        egui::Slider::new(&mut sides, 6..=100)
                                            .step_by(2.0)
                                            .suffix(" faces"),
                                    )
                                    .changed()
                                {
                                    cfg.set_dx_sides(sides);
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Width / Diameter (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 10.0..=80.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Body Belt Height (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.height_mm, 6.0..=60.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Tip Height (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.crystal_tip_mm, 1.5..=25.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                            _ => {
                                ui.label("Size (mm)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut cfg.size_mm, 8.0..=50.0)
                                            .suffix(" mm"),
                                    )
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                        }

                        ui.add_space(8.0);
                        ui.heading("Edges & Corners");
                        ui.separator();

                        if active_type != DiceType::D2 {
                            ui.label("Vertex Chamfer (mm)")
                                .on_hover_text("Chops each vertex evenly toward the centroid.");
                            if ui
                                .add(
                                    egui::Slider::new(&mut cfg.chamfer_mm, 0.0..=5.0)
                                        .step_by(0.05)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                modified = true;
                            }
                        }

                        ui.add_space(4.0);
                        ui.label("Edge Fillet Radius (mm)")
                            .on_hover_text("Rounds every edge and corner with a smooth fillet.");
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.fillet_radius_mm, 0.0..=4.0)
                                    .step_by(0.05)
                                    .suffix(" mm"),
                            )
                            .changed()
                        {
                            modified = true;
                        }

                        if cfg.fillet_radius_mm > 0.01 {
                            ui.label("Fillet Smoothness");
                            if ui
                                .add(
                                    egui::Slider::new(&mut cfg.fillet_segments, 2..=12)
                                        .suffix(" seg"),
                                )
                                .changed()
                            {
                                modified = true;
                            }
                        }

                        ui.add_space(8.0);
                        ui.heading("Face Relief");
                        ui.separator();

                        ui.horizontal(|ui| {
                            for mode in [EngraveMode::Engrave, EngraveMode::Emboss] {
                                if ui
                                    .selectable_value(&mut cfg.engrave_mode, mode, mode.label())
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                        });

                        ui.add_space(4.0);
                        ui.label("Engrave / Emboss Depth (mm)");
                        if ui
                            .add(
                                egui::Slider::new(&mut cfg.depth_mm, 0.1..=3.0).suffix(" mm"),
                            )
                            .changed()
                        {
                            modified = true;
                        }

                        ui.add_space(6.0);
                        ui.label("Number Scaling Mode");
                        ui.horizontal(|ui| {
                            for fit in [GlyphFitMode::Standard, GlyphFitMode::MaximizeToFace] {
                                let tip = match fit {
                                    GlyphFitMode::Standard => {
                                        "Scale numbers using Global Glyph Scale × per-face scale"
                                    }
                                    GlyphFitMode::MaximizeToFace => {
                                        "Automatically maximize each face's text/SVG to fill its available face shape"
                                    }
                                };
                                if ui
                                    .selectable_value(&mut cfg.glyph_fit_mode, fit, fit.label())
                                    .on_hover_text(tip)
                                    .changed()
                                {
                                    modified = true;
                                }
                            }
                        });

                        if cfg.glyph_fit_mode == GlyphFitMode::Standard {
                            ui.add_space(4.0);
                            ui.label("Global Glyph Scale");
                            if ui
                                .add(egui::Slider::new(&mut cfg.glyph_scale, 0.25..=1.25))
                                .changed()
                            {
                                modified = true;
                            }
                        }

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui
                                .button("Equalize Font Sizes")
                                .on_hover_text(
                                    "Adjusts each face's scale so all numbers have identical font size; you can tweak individual faces afterward",
                                )
                                .clicked()
                            {
                                do_equalize_scales = true;
                            }
                            if ui
                                .button("Reset Scales")
                                .on_hover_text("Reset every face's individual scale back to 1.0")
                                .clicked()
                            {
                                for f in &mut cfg.faces {
                                    f.scale = 1.0;
                                }
                                modified = true;
                            }
                        });

                        if active_type == DiceType::D4
                            && ui
                                .checkbox(&mut cfg.d4_single_number, "Single Number per Face")
                                .on_hover_text(
                                    "Place 1 centered number per face instead of the standard 3 corner numbers near each point",
                                )
                                .changed()
                        {
                            modified = true;
                        }

                        if active_type == DiceType::D6
                            && ui
                                .checkbox(&mut cfg.d6_pips, "Use Pips (Dots)")
                                .on_hover_text(
                                    "Render traditional dice pips (dots) instead of numbers on faces 1–6",
                                )
                                .changed()
                        {
                            modified = true;
                        }

                        if ui
                            .checkbox(&mut cfg.underline_6_9, "Underline 6 and 9")
                            .changed()
                        {
                            modified = true;
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label("Curve Detail");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if (cfg.curve_tolerance - DEFAULT_CURVE_TOLERANCE).abs() > 1e-6
                                        && ui.small_button("Reset").clicked()
                                    {
                                        cfg.curve_tolerance = DEFAULT_CURVE_TOLERANCE;
                                        modified = true;
                                    }
                                    ui.small(format!("tol {:.4}", cfg.curve_tolerance));
                                },
                            );
                        });
                        let mut detail = curve_detail_from_tolerance(cfg.curve_tolerance);
                        if ui
                            .add(
                                egui::Slider::new(&mut detail, 0.0..=100.0)
                                    .step_by(1.0)
                                    .suffix("%"),
                            )
                            .on_hover_text(
                                "Higher = smoother font & SVG curves (50% = 0.001 default)",
                            )
                            .changed()
                        {
                            cfg.curve_tolerance = tolerance_from_curve_detail(detail);
                            modified = true;
                        }
                    }

                    // Clamp selected face if DX face count shrunk
                    let face_len = self.active_config().faces.len();
                    if self.selected_face >= face_len {
                        self.selected_face = face_len.saturating_sub(1);
                    }

                    ui.add_space(10.0);
                    ui.heading("Typography");
                    ui.separator();

                    let mut cur_font_idx = self.font_index_for(active_type);
                    let current_font_name = self
                        .fonts
                        .get(cur_font_idx)
                        .map(|f| f.name.as_str())
                        .unwrap_or("None")
                        .to_string();

                    egui::ComboBox::from_label("Font")
                        .selected_text(current_font_name)
                        .show_ui(ui, |ui| {
                            for (i, f) in self.fonts.iter().enumerate() {
                                if ui
                                    .selectable_value(&mut cur_font_idx, i, &f.name)
                                    .changed()
                                {
                                    self.font_per_type.insert(active_type, cur_font_idx);
                                    modified = true;
                                }
                            }
                        });

                    if ui.button("Load Custom Font (.ttf / .otf)…").clicked() {
                        load_font = true;
                    }

                    ui.add_space(10.0);
                    ui.heading("Preview Appearance");
                    ui.separator();
                    let mut color_changed = false;
                    {
                        let cfg = self.active_config_mut();
                        ui.horizontal(|ui| {
                            ui.label("Die Color:");
                            if ui.color_edit_button_rgb(&mut cfg.body_color).changed() {
                                color_changed = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Ink Color:");
                            if ui.color_edit_button_rgb(&mut cfg.ink_color).changed() {
                                color_changed = true;
                            }
                        });
                    }
                    if color_changed {
                        self.saved_types.insert(active_type);
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("UI Theme:");
                        let (sw, _) =
                            ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(sw, 3.0, self.ui_theme.palette().swatch);
                        ui.painter().rect_stroke(
                            sw,
                            3.0,
                            egui::Stroke::new(0.9_f32, egui::Color32::from_gray(165)),
                        );
                        egui::ComboBox::from_id_salt("ui_theme_combo")
                            .selected_text(self.ui_theme.label())
                            .width(146.0)
                            .show_ui(ui, |ui| {
                                for theme in UiTheme::ALL {
                                    let pal = theme.palette();
                                    ui.horizontal(|ui| {
                                        let (item_sw, _) = ui.allocate_exact_size(
                                            egui::vec2(12.0, 12.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(item_sw, 2.5, pal.swatch);
                                        ui.painter().rect_stroke(
                                            item_sw,
                                            2.5,
                                            egui::Stroke::new(
                                                0.8_f32,
                                                egui::Color32::from_gray(160),
                                            ),
                                        );
                                        if ui
                                            .selectable_label(
                                                self.ui_theme == theme,
                                                theme.label(),
                                            )
                                            .clicked()
                                        {
                                            self.ui_theme = theme;
                                        }
                                    });
                                }
                            });
                    });

                    if do_equalize_scales {
                        let font_bytes = self.font_bytes_for(active_type).to_vec();
                        equalize_face_font_scales(self.active_config_mut(), &font_bytes);
                        self.mark_active_modified();
                        self.status_message = format!(
                            "Equalized font sizes across all {} faces.",
                            active_type.label()
                        );
                    }
                    if modified {
                        self.mark_active_modified();
                    }
                    if load_coin_svg {
                        self.trigger_load_coin_outline_svg();
                    }
                    if load_font {
                        self.trigger_load_font();
                    }
    }

    fn show_face_editor_panel_contents(&mut self, ui: &mut egui::Ui) {
                ui.heading("Face Editor");
                ui.checkbox(
                    &mut self.auto_focus_face,
                    "Auto-focus camera on selected face",
                );
                ui.separator();

                let face_items: Vec<(String, String, bool)> = self
                    .active_config()
                    .faces
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        let num = format!("#{}", i + 1);
                        let is_svg = f.custom_svg.is_some();
                        let val = if is_svg {
                            "SVG".to_string()
                        } else if f.text.is_empty() {
                            "—".to_string()
                        } else {
                            f.text.clone()
                        };
                        (num, val, is_svg)
                    })
                    .collect();

                let pal = self.ui_theme.palette();
                let cols = 4usize;
                let grid_frame = egui::Frame::none()
                    .fill(pal.grid_bg)
                    .stroke(egui::Stroke::new(1.0_f32, pal.grid_border))
                    .rounding(egui::Rounding::same(4.0))
                    .inner_margin(egui::Margin::same(1.0));

                grid_frame.show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("face_list_scroll")
                        .max_height(if self.is_compact_layout { 165.0 } else { 210.0 })
                        .show(ui, |ui| {
                            let avail_w = (ui.available_width() - 4.0).max(160.0);
                            let cell_w = (avail_w / (cols as f32)).floor().max(44.0);
                            let cell_h = 40.0_f32;
                            let grid_line = egui::Stroke::new(1.0_f32, pal.grid_line);

                            egui::Grid::new("face_selector_grid")
                                .num_columns(cols)
                                .spacing([0.0, 0.0])
                                .show(ui, |ui| {
                                    for (i, (num, val, is_svg)) in face_items.iter().enumerate() {
                                        let is_sel = self.selected_face == i;
                                        let (rect, resp) = ui.allocate_exact_size(
                                            egui::vec2(cell_w, cell_h),
                                            egui::Sense::click(),
                                        );

                                        let bg = if is_sel {
                                            pal.cell_selected_bg
                                        } else if resp.hovered() {
                                            pal.cell_hover
                                        } else if (i / cols) % 2 == 0 {
                                            pal.cell_even
                                        } else {
                                            pal.cell_odd
                                        };

                                        let border = if is_sel {
                                            egui::Stroke::new(1.5_f32, pal.cell_selected_border)
                                        } else {
                                            grid_line
                                        };

                                        let painter = ui.painter();
                                        painter.rect(rect, 0.0, bg, border);

                                        // Small muted face number at top-left
                                        painter.text(
                                            rect.left_top() + egui::vec2(4.0, 3.0),
                                            egui::Align2::LEFT_TOP,
                                            num,
                                            egui::FontId::proportional(10.0),
                                            if is_sel {
                                                pal.cell_num_selected
                                            } else {
                                                pal.cell_num_unselected
                                            },
                                        );

                                        // Prominent face value / SVG badge centered below
                                        let val_color = if *is_svg {
                                            pal.cell_svg_badge
                                        } else if is_sel {
                                            egui::Color32::WHITE
                                        } else {
                                            pal.cell_val_unselected
                                        };
                                        painter.text(
                                            rect.center() + egui::vec2(0.0, 5.0),
                                            egui::Align2::CENTER_CENTER,
                                            val,
                                            egui::FontId::proportional(14.0),
                                            val_color,
                                        );

                                        let is_d4_apex = self.active_type == DiceType::D4
                                            && !self.active_config().d4_single_number;
                                        if resp.clicked() {
                                            self.selected_face = i;
                                            if self.auto_focus_face {
                                                if is_d4_apex && i < D4_VERTEX_DIRS.len() {
                                                    self.camera
                                                        .focus_normal(D4_VERTEX_DIRS[i].normalize());
                                                } else if let Some(pf) = self.mesh.faces.get(i) {
                                                    self.camera.focus_normal(pf.normal);
                                                }
                                            }
                                        }

                                        if (i + 1) % cols == 0 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        });
                });

                ui.separator();

                let face_idx = self.selected_face;
                let is_d4_apex =
                    self.active_type == DiceType::D4 && !self.active_config().d4_single_number;
                let mut load_svg_clicked = false;
                let mut focus_clicked = false;
                let mut face_modified = false;

                if let Some(face_cfg) = self.active_config_mut().faces.get_mut(face_idx) {
                    ui.horizontal(|ui| {
                        if is_d4_apex {
                            ui.strong(format!("Point {}", face_idx + 1));
                        } else {
                            ui.strong(format!("Face {}", face_idx + 1));
                        }
                        if ui.small_button("Focus Camera").clicked() {
                            focus_clicked = true;
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Text:");
                        let resp = ui.text_edit_singleline(&mut face_cfg.text);
                        if resp.changed() {
                            face_modified = true;
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Replace with SVG…").clicked() {
                            load_svg_clicked = true;
                        }
                        if face_cfg.custom_svg.is_some() && ui.button("Clear SVG").clicked() {
                            face_cfg.custom_svg = None;
                            face_cfg.custom_svg_name = None;
                            face_modified = true;
                        }
                    });
                    if let Some(svg_name) = &face_cfg.custom_svg_name {
                        ui.small(format!("Active SVG: {svg_name}"));
                    }

                    ui.add_space(8.0);
                    ui.label("Face Scale");
                    if ui
                        .add(egui::Slider::new(&mut face_cfg.scale, 0.2..=2.0))
                        .changed()
                    {
                        face_modified = true;
                    }

                    ui.label("Rotation (deg)");
                    if ui
                        .add(
                            egui::Slider::new(&mut face_cfg.rotation_deg, -180.0..=180.0)
                                .suffix("°"),
                        )
                        .changed()
                    {
                        face_modified = true;
                    }

                    ui.label("Offset X");
                    if ui
                        .add(egui::Slider::new(&mut face_cfg.offset_x, -0.6..=0.6))
                        .changed()
                    {
                        face_modified = true;
                    }

                    ui.label("Offset Y");
                    if ui
                        .add(egui::Slider::new(&mut face_cfg.offset_y, -0.6..=0.6))
                        .changed()
                    {
                        face_modified = true;
                    }

                    ui.add_space(6.0);
                    if ui.button("Reset Face Transform").clicked() {
                        face_cfg.scale = 1.0;
                        face_cfg.rotation_deg = 0.0;
                        face_cfg.offset_x = 0.0;
                        face_cfg.offset_y = 0.0;
                        face_modified = true;
                    }
                }

                if face_modified {
                    self.mark_active_modified();
                }
                if load_svg_clicked {
                    self.trigger_load_svg(face_idx);
                }
                if focus_clicked {
                    if is_d4_apex && face_idx < D4_VERTEX_DIRS.len() {
                        self.camera
                            .focus_normal(D4_VERTEX_DIRS[face_idx].normalize());
                    } else if let Some(pf) = self.mesh.faces.get(face_idx) {
                        self.camera.focus_normal(pf.normal);
                    }
                }
    }
}

// ---------------------------------------------------------------------------
// Cross-platform File Open & Save Helpers (Native Desktop + WebAssembly)
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
fn spawn_file_pick<F>(title: &str, extensions: &[&str], on_loaded: F)
where
    F: FnOnce(String, Vec<u8>) + Send + 'static,
{
    let title = title.to_string();
    let exts: Vec<String> = extensions.iter().map(|s| s.to_string()).collect();
    std::thread::spawn(move || {
        let ext_refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        if let Some(path) = rfd::FileDialog::new()
            .set_title(&title)
            .add_filter("Supported files", &ext_refs)
            .pick_file()
        {
            if let Ok(bytes) = std::fs::read(&path) {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".into());
                on_loaded(name, bytes);
            }
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn spawn_file_pick<F>(title: &str, extensions: &[&str], on_loaded: F)
where
    F: FnOnce(String, Vec<u8>) + 'static,
{
    let title = title.to_string();
    let exts: Vec<String> = extensions.iter().map(|s| s.to_string()).collect();
    wasm_bindgen_futures::spawn_local(async move {
        let ext_refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        if let Some(file) = rfd::AsyncFileDialog::new()
            .set_title(&title)
            .add_filter("Supported files", &ext_refs)
            .pick_file()
            .await
        {
            let name = file.file_name();
            let bytes = file.read().await;
            on_loaded(name, bytes);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_file_save<F>(default_name: &str, extensions: &[&str], bytes: Vec<u8>, on_done: F)
where
    F: FnOnce(String) + Send + 'static,
{
    let default_name = default_name.to_string();
    let exts: Vec<String> = extensions.iter().map(|s| s.to_string()).collect();
    std::thread::spawn(move || {
        let ext_refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("Export file", &ext_refs)
            .save_file()
        {
            match std::fs::write(&path, &bytes) {
                Ok(()) => on_done(format!("Saved to {}", path.display())),
                Err(e) => on_done(format!("Save failed: {e}")),
            }
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn spawn_file_save<F>(default_name: &str, _extensions: &[&str], bytes: Vec<u8>, on_done: F)
where
    F: FnOnce(String) + 'static,
{
    use wasm_bindgen::JsCast;
    let trigger = || -> Result<(), wasm_bindgen::JsValue> {
        let window = web_sys::window().ok_or("no window")?;
        let document = window.document().ok_or("no document")?;
        let array = js_sys::Uint8Array::from(bytes.as_slice());
        let parts = js_sys::Array::new();
        parts.push(&array.buffer());
        let opts = web_sys::BlobPropertyBag::new();
        opts.set_type("application/octet-stream");
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)?;
        let a: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
        a.set_href(&url);
        a.set_download(default_name);
        a.click();
        web_sys::Url::revoke_object_url(&url)?;
        Ok(())
    };
    match trigger() {
        Ok(()) => on_done(format!("Downloaded {default_name}")),
        Err(e) => on_done(format!("Browser download failed: {e:?}")),
    }
}

/// Reconstruct the Discord invite URL at click time so neither source nor compiled
/// binaries contain a contiguous invite literal for automated scrapers.
pub(crate) fn discord_invite_url() -> String {
    const PARTS_REV: [&str; 7] = ["sptth", "//:", "drocsid", "gg.", "/", "rrN8", "N6EKK"];
    let mut url = String::with_capacity(32);
    for part in PARTS_REV {
        for ch in part.chars().rev() {
            url.push(ch);
        }
    }
    url
}

#[cfg(target_arch = "wasm32")]
fn open_external_url_safe(ctx: &egui::Context, url: &str) {
    use wasm_bindgen::JsCast;
    let opened = (|| -> Result<(), wasm_bindgen::JsValue> {
        let window = web_sys::window().ok_or("no window")?;
        let document = window.document().ok_or("no document")?;
        let a: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
        a.set_href(url);
        a.set_target("_blank");
        a.set_rel("noopener noreferrer nofollow");
        a.click();
        Ok(())
    })();
    if opened.is_err() {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn open_external_url_safe(ctx: &egui::Context, url: &str) {
    ctx.open_url(egui::OpenUrl::new_tab(url));
}
