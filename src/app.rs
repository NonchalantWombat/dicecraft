use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::icon::draw_polyhedral_icon;
use crate::mesh_gen::{build_dice_mesh, DiceMesh};
use crate::model::{
    curve_detail_from_tolerance, tolerance_from_curve_detail, DiceConfig, DiceType, EngraveMode,
    DEFAULT_CURVE_TOLERANCE,
};
use crate::stl::{to_ascii_stl, to_binary_stl};
use crate::viewport::{DiceGlRenderer, OrbitCamera};

#[derive(Clone)]
struct FontEntry {
    name: String,
    bytes: Arc<[u8]>,
}

enum AsyncEvent {
    LoadedFont { name: String, bytes: Vec<u8> },
    LoadedSvg { face_idx: usize, name: String, svg: String },
    LoadedCoinOutlineSvg { name: String, svg: String },
    LoadedPreset(DiceConfig),
    Status(String),
}

pub struct DiceCraftApp {
    config: DiceConfig,
    fonts: Vec<FontEntry>,
    selected_font: usize,
    selected_face: usize,
    camera: OrbitCamera,
    wireframe: bool,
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
        let mut fonts = Vec::new();
        let defs = egui::FontDefinitions::default();
        for (name, data) in defs.font_data {
            if ttf_parser::Face::parse(&data.font, 0).is_ok() {
                fonts.push(FontEntry {
                    name,
                    bytes: Arc::from(data.font.as_ref()),
                });
            }
        }
        fonts.sort_by(|a, b| a.name.cmp(&b.name));

        let config = DiceConfig::default();
        let mesh = if let Some(font) = fonts.first() {
            build_dice_mesh(&config, &font.bytes)
        } else {
            build_dice_mesh(&config, &[])
        };

        let gl_renderer = cc.gl.as_ref().map(|gl| DiceGlRenderer::new(gl));

        Self {
            config,
            fonts,
            selected_font: 0,
            selected_face: 0,
            camera: OrbitCamera::default(),
            wireframe: false,
            auto_focus_face: false,
            mesh: Arc::new(mesh),
            mesh_generation: 1,
            dirty: false,
            status_message: "Ready — drag viewport to orbit, scroll to zoom.".into(),
            gl_renderer: Arc::new(Mutex::new(gl_renderer)),
            async_inbox: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn current_font_bytes(&self) -> &[u8] {
        self.fonts
            .get(self.selected_font)
            .map(|f| f.bytes.as_ref())
            .unwrap_or(&[])
    }

    fn rebuild_mesh(&mut self) {
        let font_bytes = self.current_font_bytes().to_vec();
        let mesh = build_dice_mesh(&self.config, &font_bytes);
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
                        self.selected_font = self.fonts.len() - 1;
                        self.dirty = true;
                        self.status_message = format!("Loaded font: {name}");
                    } else {
                        self.status_message = format!("Failed to parse font: {name}");
                    }
                }
                AsyncEvent::LoadedSvg {
                    face_idx,
                    name,
                    svg,
                } => {
                    if let Some(face) = self.config.faces.get_mut(face_idx) {
                        face.custom_svg = Some(svg);
                        face.custom_svg_name = Some(name.clone());
                        self.dirty = true;
                        self.status_message =
                            format!("Applied SVG '{name}' to Face {}", face_idx + 1);
                    }
                }
                AsyncEvent::LoadedCoinOutlineSvg { name, svg } => {
                    self.config.coin_outline_svg = Some(svg);
                    self.config.coin_outline_svg_name = Some(name.clone());
                    self.dirty = true;
                    self.status_message = format!("Applied coin outline SVG: {name}");
                }
                AsyncEvent::LoadedPreset(cfg) => {
                    self.config = cfg;
                    self.selected_face = 0;
                    self.dirty = true;
                    self.status_message = "Loaded preset.".into();
                }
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
        let inbox = self.async_inbox.clone();
        spawn_file_pick("Load Custom Face SVG", &["svg"], move |name, bytes| {
            match String::from_utf8(bytes) {
                Ok(svg) => {
                    inbox.lock().unwrap().push(AsyncEvent::LoadedSvg {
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

    fn trigger_export_stl(&self, binary: bool) {
        let mesh = self.mesh.clone();
        let default_name = format!(
            "dicecraft_{}_{}.stl",
            self.config.dice_type.label().to_lowercase(),
            if binary { "bin" } else { "ascii" }
        );
        let bytes = if binary {
            to_binary_stl(&mesh)
        } else {
            to_ascii_stl(&mesh, self.config.dice_type.label()).into_bytes()
        };
        let inbox = self.async_inbox.clone();
        spawn_file_save(&default_name, &["stl"], bytes, move |msg| {
            inbox.lock().unwrap().push(AsyncEvent::Status(msg));
        });
    }

    fn trigger_save_preset(&self) {
        let default_name = format!(
            "dicecraft_{}.json",
            self.config.dice_type.label().to_lowercase()
        );
        match serde_json::to_vec_pretty(&self.config) {
            Ok(bytes) => {
                let inbox = self.async_inbox.clone();
                spawn_file_save(&default_name, &["json"], bytes, move |msg| {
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
            match serde_json::from_slice::<DiceConfig>(&bytes) {
                Ok(cfg) => inbox.lock().unwrap().push(AsyncEvent::LoadedPreset(cfg)),
                Err(e) => inbox
                    .lock()
                    .unwrap()
                    .push(AsyncEvent::Status(format!("Invalid preset JSON: {e}"))),
            }
        });
    }
}

impl eframe::App for DiceCraftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_async_events();
        if self.dirty {
            self.rebuild_mesh();
        }

        // Top toolbar with polyhedral icon in the top-left (replaces text title)
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                draw_polyhedral_icon(ui, 26.0);
                ui.separator();

                for dt in DiceType::ALL {
                    let selected = self.config.dice_type == dt;
                    let resp = ui
                        .selectable_label(selected, dt.label())
                        .on_hover_text(dt.full_name());
                    if resp.clicked() && !selected {
                        self.config.switch_type(dt);
                        self.selected_face = 0;
                        self.dirty = true;
                        self.status_message = format!("Switched to {}", dt.full_name());
                    }
                }

                ui.separator();
                if ui.button("Export STL (Binary)").clicked() {
                    self.trigger_export_stl(true);
                }
                if ui.button("Export STL (ASCII)").clicked() {
                    self.trigger_export_stl(false);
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
                #[cfg(not(target_arch = "wasm32"))]
                ui.checkbox(&mut self.wireframe, "Wireframe");
            });
        });

        // Bottom status bar
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status_message);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let type_text = if self.config.dice_type == DiceType::DX {
                        format!("DX ({}-sided Trapezohedron)", self.config.dx_sides)
                    } else {
                        self.config.dice_type.full_name().to_string()
                    };
                    ui.label(format!(
                        "{type_text}  |  {} triangles  |  {} vertices",
                        self.mesh.triangle_count(),
                        self.mesh.vertices.len()
                    ));
                });
            });
        });

        // Left sidebar: Global geometry, chamfer/fillet, font, and appearance
        egui::SidePanel::left("global_panel")
            .resizable(true)
            .default_width(265.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Die Dimensions");
                    ui.separator();

                    match self.config.dice_type {
                        DiceType::D2 => {
                            ui.label("Coin Diameter (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.size_mm, 8.0..=60.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.label("Coin Thickness (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.coin_thickness_mm, 1.0..=10.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui.button("Coin Outline SVG…").clicked() {
                                    self.trigger_load_coin_outline_svg();
                                }
                                if self.config.coin_outline_svg.is_some()
                                    && ui.button("Reset Circle").clicked()
                                {
                                    self.config.coin_outline_svg = None;
                                    self.config.coin_outline_svg_name = None;
                                    self.dirty = true;
                                }
                            });
                            if let Some(name) = &self.config.coin_outline_svg_name {
                                ui.small(format!("Outline SVG: {name}"));
                            } else {
                                ui.small("Outline: Standard Circle");
                            }
                        }
                        DiceType::CrystalD4 => {
                            ui.label("Width (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.size_mm, 6.0..=40.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.label("Body Face Length (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.height_mm, 6.0..=60.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.label("Tip Height (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.crystal_tip_mm, 2.0..=25.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                        }
                        DiceType::D10 | DiceType::D100 => {
                            ui.label("Width / Diameter (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.size_mm, 8.0..=60.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.label("Height / Length (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.height_mm, 8.0..=60.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                        }
                        DiceType::RhombicD12 => {
                            ui.label("Width (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.size_mm, 8.0..=60.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.label("Height / Length (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.height_mm, 8.0..=60.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                        }
                        DiceType::DX => {
                            ui.label("Number of Faces (even, 6–100)");
                            let mut sides = self.config.dx_sides;
                            if ui
                                .add(
                                    egui::Slider::new(&mut sides, 6..=100)
                                        .step_by(2.0)
                                        .suffix(" faces"),
                                )
                                .changed()
                            {
                                self.config.set_dx_sides(sides);
                                if self.selected_face >= self.config.faces.len() {
                                    self.selected_face =
                                        self.config.faces.len().saturating_sub(1);
                                }
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.label("Width / Diameter (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.size_mm, 10.0..=80.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.label("Height / Length (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.height_mm, 10.0..=80.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                        }
                        // Regular polyhedra: D4, D6, D8, D12, D20
                        _ => {
                            ui.label("Size (mm)");
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.size_mm, 8.0..=50.0)
                                        .suffix(" mm"),
                                )
                                .changed()
                            {
                                self.dirty = true;
                            }
                        }
                    }

                    ui.add_space(8.0);
                    ui.heading("Edges & Corners");
                    ui.separator();

                    if self.config.dice_type != DiceType::D2 {
                        ui.label("Vertex Chamfer (mm)")
                            .on_hover_text("Chops each vertex evenly toward the centroid.");
                        if ui
                            .add(
                                egui::Slider::new(&mut self.config.chamfer_mm, 0.0..=5.0)
                                    .step_by(0.05)
                                    .suffix(" mm"),
                            )
                            .changed()
                        {
                            self.dirty = true;
                        }
                    }

                    ui.add_space(4.0);
                    ui.label("Edge Fillet Radius (mm)")
                        .on_hover_text("Rounds every edge and corner with a smooth fillet.");
                    if ui
                        .add(
                            egui::Slider::new(&mut self.config.fillet_radius_mm, 0.0..=4.0)
                                .step_by(0.05)
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        self.dirty = true;
                    }

                    if self.config.fillet_radius_mm > 0.01 {
                        ui.label("Fillet Smoothness");
                        if ui
                            .add(
                                egui::Slider::new(&mut self.config.fillet_segments, 2..=12)
                                    .suffix(" seg"),
                            )
                            .changed()
                        {
                            self.dirty = true;
                        }
                    }

                    ui.add_space(8.0);
                    ui.heading("Face Relief");
                    ui.separator();

                    ui.horizontal(|ui| {
                        for mode in [EngraveMode::Engrave, EngraveMode::Emboss] {
                            if ui
                                .selectable_value(&mut self.config.engrave_mode, mode, mode.label())
                                .changed()
                            {
                                self.dirty = true;
                            }
                        }
                    });

                    ui.add_space(4.0);
                    ui.label("Engrave / Emboss Depth (mm)");
                    if ui
                        .add(
                            egui::Slider::new(&mut self.config.depth_mm, 0.1..=3.0)
                                .suffix(" mm"),
                        )
                        .changed()
                    {
                        self.dirty = true;
                    }

                    ui.add_space(4.0);
                    ui.label("Global Glyph Scale");
                    if ui
                        .add(egui::Slider::new(&mut self.config.glyph_scale, 0.25..=1.25))
                        .changed()
                    {
                        self.dirty = true;
                    }

                    if ui
                        .checkbox(&mut self.config.underline_6_9, "Underline 6 and 9")
                        .changed()
                    {
                        self.dirty = true;
                    }

                    // Intuitive Curve Detail slider (0 = Draft 0.01, 50 = Default 0.001, 100 = Ultra 0.0001)
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Curve Detail");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if (self.config.curve_tolerance - DEFAULT_CURVE_TOLERANCE).abs() > 1e-6
                                && ui.small_button("Reset").clicked()
                            {
                                self.config.curve_tolerance = DEFAULT_CURVE_TOLERANCE;
                                self.dirty = true;
                            }
                            ui.small(format!("tol {:.4}", self.config.curve_tolerance));
                        });
                    });
                    let mut detail = curve_detail_from_tolerance(self.config.curve_tolerance);
                    if ui
                        .add(
                            egui::Slider::new(&mut detail, 0.0..=100.0)
                                .step_by(1.0)
                                .suffix("%"),
                        )
                        .on_hover_text("Higher = smoother font & SVG curves (50% = 0.001 default)")
                        .changed()
                    {
                        self.config.curve_tolerance = tolerance_from_curve_detail(detail);
                        self.dirty = true;
                    }

                    ui.add_space(10.0);
                    ui.heading("Typography");
                    ui.separator();

                    let current_font_name = self
                        .fonts
                        .get(self.selected_font)
                        .map(|f| f.name.as_str())
                        .unwrap_or("None");

                    egui::ComboBox::from_label("Font")
                        .selected_text(current_font_name)
                        .show_ui(ui, |ui| {
                            for (i, f) in self.fonts.iter().enumerate() {
                                if ui
                                    .selectable_value(&mut self.selected_font, i, &f.name)
                                    .changed()
                                {
                                    self.dirty = true;
                                }
                            }
                        });

                    if ui.button("Load Custom Font (.ttf / .otf)…").clicked() {
                        self.trigger_load_font();
                    }

                    ui.add_space(10.0);
                    ui.heading("Preview Appearance");
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Die Color:");
                        ui.color_edit_button_rgb(&mut self.config.body_color);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Ink Color:");
                        ui.color_edit_button_rgb(&mut self.config.ink_color);
                    });
                });
            });

        // Right sidebar: Per-face editor & custom SVG overrides
        egui::SidePanel::right("face_panel")
            .resizable(true)
            .default_width(270.0)
            .show(ctx, |ui| {
                ui.heading("Face Editor");
                ui.checkbox(
                    &mut self.auto_focus_face,
                    "Auto-focus camera on selected face",
                );
                ui.separator();

                egui::ScrollArea::vertical()
                    .id_salt("face_list_scroll")
                    .max_height(190.0)
                    .show(ui, |ui| {
                        egui::Grid::new("face_selector_grid")
                            .num_columns(4)
                            .spacing([6.0, 6.0])
                            .show(ui, |ui| {
                                for i in 0..self.config.faces.len() {
                                    let f = &self.config.faces[i];
                                    let badge = if f.custom_svg.is_some() {
                                        format!("#{} [SVG]", i + 1)
                                    } else {
                                        format!("#{}: {}", i + 1, f.text)
                                    };
                                    let is_sel = self.selected_face == i;
                                    if ui.selectable_label(is_sel, badge).clicked() {
                                        self.selected_face = i;
                                        if self.auto_focus_face {
                                            if let Some(pf) = self.mesh.faces.get(i) {
                                                self.camera.focus_normal(pf.normal);
                                            }
                                        }
                                    }
                                    if (i + 1) % 4 == 0 {
                                        ui.end_row();
                                    }
                                }
                            });
                    });

                ui.separator();

                let face_idx = self.selected_face;
                let mut load_svg_clicked = false;
                let mut focus_clicked = false;

                if let Some(face_cfg) = self.config.faces.get_mut(face_idx) {
                    ui.horizontal(|ui| {
                        ui.strong(format!("Face {}", face_idx + 1));
                        if ui.small_button("Focus Camera").clicked() {
                            focus_clicked = true;
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Text:");
                        let resp = ui.text_edit_singleline(&mut face_cfg.text);
                        if resp.changed() {
                            self.dirty = true;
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
                            self.dirty = true;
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
                        self.dirty = true;
                    }

                    ui.label("Rotation (deg)");
                    if ui
                        .add(
                            egui::Slider::new(&mut face_cfg.rotation_deg, -180.0..=180.0)
                                .suffix("°"),
                        )
                        .changed()
                    {
                        self.dirty = true;
                    }

                    ui.label("Offset X");
                    if ui
                        .add(egui::Slider::new(&mut face_cfg.offset_x, -0.6..=0.6))
                        .changed()
                    {
                        self.dirty = true;
                    }

                    ui.label("Offset Y");
                    if ui
                        .add(egui::Slider::new(&mut face_cfg.offset_y, -0.6..=0.6))
                        .changed()
                    {
                        self.dirty = true;
                    }

                    ui.add_space(6.0);
                    if ui.button("Reset Face Transform").clicked() {
                        face_cfg.scale = 1.0;
                        face_cfg.rotation_deg = 0.0;
                        face_cfg.offset_x = 0.0;
                        face_cfg.offset_y = 0.0;
                        self.dirty = true;
                    }
                }

                if load_svg_clicked {
                    self.trigger_load_svg(face_idx);
                }
                if focus_clicked {
                    if let Some(pf) = self.mesh.faces.get(face_idx) {
                        self.camera.focus_normal(pf.normal);
                    }
                }
            });

        // Central 3D viewport
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(24, 27, 34)))
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());

                if response.dragged_by(egui::PointerButton::Primary) {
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
                if response.double_clicked() {
                    self.camera = OrbitCamera::default();
                }

                let aspect = rect.width() / rect.height().max(1.0);
                let camera = self.camera;
                let mesh = self.mesh.clone();
                let generation = self.mesh_generation;
                let body_color = self.config.body_color;
                let ink_color = self.config.ink_color;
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
            });
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            if let Some(renderer) = self.gl_renderer.lock().unwrap().take() {
                renderer.destroy(gl);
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
