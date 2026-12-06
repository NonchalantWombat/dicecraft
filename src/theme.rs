use eframe::egui::{self, Color32};

pub const UI_THEME_STORAGE_KEY: &str = "dicecraft_ui_theme";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiTheme {
    #[default]
    SlateBlue,
    ObsidianGold,
    ForestMoss,
    CrimsonKeep,
    AmethystDusk,
    WarmEspresso,
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub swatch: Color32,
    pub viewport_backdrop: Color32,
    pub grid_bg: Color32,
    pub grid_border: Color32,
    pub grid_line: Color32,
    pub cell_even: Color32,
    pub cell_odd: Color32,
    pub cell_hover: Color32,
    pub cell_selected_bg: Color32,
    pub cell_selected_border: Color32,
    pub cell_num_selected: Color32,
    pub cell_num_unselected: Color32,
    pub cell_val_unselected: Color32,
    pub cell_svg_badge: Color32,
    pub icon_dark: Color32,
    pub icon_mid: Color32,
    pub icon_light: Color32,
    pub icon_edge: Color32,
    pub icon_accent: Color32,
}

struct ChromeSpec {
    panel_fill: Color32,
    window_fill: Color32,
    window_stroke: Color32,
    faint_bg: Color32,
    extreme_bg: Color32,
    code_bg: Color32,
    hyperlink: Color32,
    sel_bg: Color32,
    sel_stroke: Color32,
    widget_bg: Color32,
    widget_weak_bg: Color32,
    widget_stroke: Color32,
    hover_bg: Color32,
    hover_stroke: Color32,
    active_bg: Color32,
    active_stroke: Color32,
}

fn build_tinted_visuals(spec: ChromeSpec) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = spec.panel_fill;
    v.window_fill = spec.window_fill;
    v.window_stroke.color = spec.window_stroke;
    v.faint_bg_color = spec.faint_bg;
    v.extreme_bg_color = spec.extreme_bg;
    v.code_bg_color = spec.code_bg;
    v.hyperlink_color = spec.hyperlink;

    v.selection.bg_fill = spec.sel_bg;
    v.selection.stroke.color = spec.sel_stroke;

    v.widgets.noninteractive.bg_fill = spec.panel_fill;
    v.widgets.noninteractive.weak_bg_fill = spec.faint_bg;
    v.widgets.noninteractive.bg_stroke.color = spec.widget_stroke;
    v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(206, 209, 214);

    v.widgets.inactive.bg_fill = spec.widget_bg;
    v.widgets.inactive.weak_bg_fill = spec.widget_weak_bg;
    v.widgets.inactive.bg_stroke.color = spec.widget_stroke;
    v.widgets.inactive.fg_stroke.color = Color32::from_rgb(228, 230, 234);

    v.widgets.hovered.bg_fill = spec.hover_bg;
    v.widgets.hovered.weak_bg_fill = spec.hover_bg;
    v.widgets.hovered.bg_stroke.color = spec.hover_stroke;
    v.widgets.hovered.fg_stroke.color = Color32::WHITE;

    v.widgets.active.bg_fill = spec.active_bg;
    v.widgets.active.weak_bg_fill = spec.active_bg;
    v.widgets.active.bg_stroke.color = spec.active_stroke;
    v.widgets.active.fg_stroke.color = Color32::WHITE;

    v.widgets.open.bg_fill = spec.hover_bg;
    v.widgets.open.weak_bg_fill = spec.widget_bg;
    v.widgets.open.bg_stroke.color = spec.hover_stroke;
    v.widgets.open.fg_stroke.color = Color32::WHITE;

    v
}

impl UiTheme {
    pub const ALL: [UiTheme; 6] = [
        UiTheme::SlateBlue,
        UiTheme::ObsidianGold,
        UiTheme::ForestMoss,
        UiTheme::CrimsonKeep,
        UiTheme::AmethystDusk,
        UiTheme::WarmEspresso,
    ];

    pub fn label(self) -> &'static str {
        match self {
            UiTheme::SlateBlue => "Slate Blue (Default)",
            UiTheme::ObsidianGold => "Obsidian & Gold",
            UiTheme::ForestMoss => "Forest Moss",
            UiTheme::CrimsonKeep => "Crimson Keep",
            UiTheme::AmethystDusk => "Amethyst Dusk",
            UiTheme::WarmEspresso => "Warm Espresso",
        }
    }

    pub fn storage_key(self) -> &'static str {
        match self {
            UiTheme::SlateBlue => "slate_blue",
            UiTheme::ObsidianGold => "obsidian_gold",
            UiTheme::ForestMoss => "forest_moss",
            UiTheme::CrimsonKeep => "crimson_keep",
            UiTheme::AmethystDusk => "amethyst_dusk",
            UiTheme::WarmEspresso => "warm_espresso",
        }
    }

    pub fn from_storage_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.storage_key() == s.trim())
    }

    pub fn palette(self) -> ThemePalette {
        match self {
            UiTheme::SlateBlue => ThemePalette {
                swatch: Color32::from_rgb(92, 156, 228),
                viewport_backdrop: Color32::from_rgb(24, 27, 34),
                grid_bg: Color32::from_rgb(20, 23, 30),
                grid_border: Color32::from_rgb(72, 82, 102),
                grid_line: Color32::from_rgb(58, 66, 84),
                cell_even: Color32::from_rgb(26, 30, 39),
                cell_odd: Color32::from_rgb(30, 35, 45),
                cell_hover: Color32::from_rgb(38, 46, 62),
                cell_selected_bg: Color32::from_rgb(44, 92, 148),
                cell_selected_border: Color32::from_rgb(115, 200, 255),
                cell_num_selected: Color32::from_rgb(190, 225, 255),
                cell_num_unselected: Color32::from_rgb(130, 142, 165),
                cell_val_unselected: Color32::from_rgb(228, 234, 244),
                cell_svg_badge: Color32::from_rgb(245, 214, 112),
                icon_dark: Color32::from_rgb(36, 68, 118),
                icon_mid: Color32::from_rgb(56, 108, 178),
                icon_light: Color32::from_rgb(92, 156, 228),
                icon_edge: Color32::from_rgb(220, 236, 255),
                icon_accent: Color32::from_rgb(242, 214, 112),
            },
            UiTheme::ObsidianGold => ThemePalette {
                swatch: Color32::from_rgb(212, 168, 82),
                viewport_backdrop: Color32::from_rgb(22, 21, 24),
                grid_bg: Color32::from_rgb(21, 20, 23),
                grid_border: Color32::from_rgb(92, 78, 52),
                grid_line: Color32::from_rgb(68, 59, 44),
                cell_even: Color32::from_rgb(27, 25, 28),
                cell_odd: Color32::from_rgb(31, 29, 32),
                cell_hover: Color32::from_rgb(46, 41, 37),
                cell_selected_bg: Color32::from_rgb(112, 84, 34),
                cell_selected_border: Color32::from_rgb(238, 198, 114),
                cell_num_selected: Color32::from_rgb(248, 226, 168),
                cell_num_unselected: Color32::from_rgb(164, 148, 118),
                cell_val_unselected: Color32::from_rgb(236, 228, 212),
                cell_svg_badge: Color32::from_rgb(128, 214, 196),
                icon_dark: Color32::from_rgb(68, 56, 36),
                icon_mid: Color32::from_rgb(116, 92, 52),
                icon_light: Color32::from_rgb(184, 146, 76),
                icon_edge: Color32::from_rgb(248, 232, 192),
                icon_accent: Color32::from_rgb(128, 214, 196),
            },
            UiTheme::ForestMoss => ThemePalette {
                swatch: Color32::from_rgb(104, 176, 134),
                viewport_backdrop: Color32::from_rgb(20, 27, 24),
                grid_bg: Color32::from_rgb(18, 25, 22),
                grid_border: Color32::from_rgb(64, 92, 78),
                grid_line: Color32::from_rgb(48, 69, 58),
                cell_even: Color32::from_rgb(23, 32, 28),
                cell_odd: Color32::from_rgb(27, 37, 32),
                cell_hover: Color32::from_rgb(36, 52, 44),
                cell_selected_bg: Color32::from_rgb(38, 88, 64),
                cell_selected_border: Color32::from_rgb(142, 224, 174),
                cell_num_selected: Color32::from_rgb(196, 244, 214),
                cell_num_unselected: Color32::from_rgb(132, 162, 144),
                cell_val_unselected: Color32::from_rgb(220, 236, 226),
                cell_svg_badge: Color32::from_rgb(238, 204, 116),
                icon_dark: Color32::from_rgb(34, 72, 54),
                icon_mid: Color32::from_rgb(54, 112, 82),
                icon_light: Color32::from_rgb(94, 164, 124),
                icon_edge: Color32::from_rgb(214, 242, 224),
                icon_accent: Color32::from_rgb(238, 204, 116),
            },
            UiTheme::CrimsonKeep => ThemePalette {
                swatch: Color32::from_rgb(198, 92, 108),
                viewport_backdrop: Color32::from_rgb(28, 22, 25),
                grid_bg: Color32::from_rgb(26, 20, 23),
                grid_border: Color32::from_rgb(98, 64, 74),
                grid_line: Color32::from_rgb(74, 49, 57),
                cell_even: Color32::from_rgb(32, 25, 29),
                cell_odd: Color32::from_rgb(37, 29, 33),
                cell_hover: Color32::from_rgb(54, 38, 45),
                cell_selected_bg: Color32::from_rgb(104, 42, 56),
                cell_selected_border: Color32::from_rgb(242, 146, 164),
                cell_num_selected: Color32::from_rgb(252, 204, 214),
                cell_num_unselected: Color32::from_rgb(172, 138, 148),
                cell_val_unselected: Color32::from_rgb(240, 224, 228),
                cell_svg_badge: Color32::from_rgb(244, 212, 118),
                icon_dark: Color32::from_rgb(86, 36, 48),
                icon_mid: Color32::from_rgb(134, 54, 72),
                icon_light: Color32::from_rgb(196, 88, 108),
                icon_edge: Color32::from_rgb(248, 222, 228),
                icon_accent: Color32::from_rgb(244, 212, 118),
            },
            UiTheme::AmethystDusk => ThemePalette {
                swatch: Color32::from_rgb(148, 124, 224),
                viewport_backdrop: Color32::from_rgb(24, 22, 33),
                grid_bg: Color32::from_rgb(22, 20, 30),
                grid_border: Color32::from_rgb(82, 72, 116),
                grid_line: Color32::from_rgb(62, 55, 88),
                cell_even: Color32::from_rgb(28, 25, 38),
                cell_odd: Color32::from_rgb(33, 29, 44),
                cell_hover: Color32::from_rgb(46, 41, 66),
                cell_selected_bg: Color32::from_rgb(68, 56, 122),
                cell_selected_border: Color32::from_rgb(194, 176, 255),
                cell_num_selected: Color32::from_rgb(226, 214, 255),
                cell_num_unselected: Color32::from_rgb(156, 144, 190),
                cell_val_unselected: Color32::from_rgb(232, 226, 246),
                cell_svg_badge: Color32::from_rgb(244, 212, 116),
                icon_dark: Color32::from_rgb(54, 44, 98),
                icon_mid: Color32::from_rgb(86, 70, 148),
                icon_light: Color32::from_rgb(138, 116, 212),
                icon_edge: Color32::from_rgb(232, 224, 255),
                icon_accent: Color32::from_rgb(244, 212, 116),
            },
            UiTheme::WarmEspresso => ThemePalette {
                swatch: Color32::from_rgb(198, 132, 92),
                viewport_backdrop: Color32::from_rgb(28, 24, 21),
                grid_bg: Color32::from_rgb(26, 22, 19),
                grid_border: Color32::from_rgb(96, 76, 62),
                grid_line: Color32::from_rgb(72, 58, 48),
                cell_even: Color32::from_rgb(33, 28, 24),
                cell_odd: Color32::from_rgb(38, 32, 28),
                cell_hover: Color32::from_rgb(54, 44, 38),
                cell_selected_bg: Color32::from_rgb(104, 66, 44),
                cell_selected_border: Color32::from_rgb(242, 182, 140),
                cell_num_selected: Color32::from_rgb(252, 220, 192),
                cell_num_unselected: Color32::from_rgb(172, 148, 132),
                cell_val_unselected: Color32::from_rgb(240, 228, 218),
                cell_svg_badge: Color32::from_rgb(242, 210, 120),
                icon_dark: Color32::from_rgb(84, 52, 36),
                icon_mid: Color32::from_rgb(132, 82, 56),
                icon_light: Color32::from_rgb(192, 126, 88),
                icon_edge: Color32::from_rgb(246, 228, 214),
                icon_accent: Color32::from_rgb(242, 210, 120),
            },
        }
    }

    pub fn build_egui_visuals(self) -> egui::Visuals {
        match self {
            UiTheme::SlateBlue => egui::Visuals::dark(),
            UiTheme::ObsidianGold => build_tinted_visuals(ChromeSpec {
                panel_fill: Color32::from_rgb(24, 23, 25),
                window_fill: Color32::from_rgb(28, 27, 30),
                window_stroke: Color32::from_rgb(82, 70, 48),
                faint_bg: Color32::from_rgb(31, 29, 32),
                extreme_bg: Color32::from_rgb(16, 15, 18),
                code_bg: Color32::from_rgb(36, 33, 35),
                hyperlink: Color32::from_rgb(228, 188, 102),
                sel_bg: Color32::from_rgb(112, 84, 34),
                sel_stroke: Color32::from_rgb(238, 198, 114),
                widget_bg: Color32::from_rgb(42, 39, 41),
                widget_weak_bg: Color32::from_rgb(35, 33, 35),
                widget_stroke: Color32::from_rgb(78, 68, 52),
                hover_bg: Color32::from_rgb(58, 52, 46),
                hover_stroke: Color32::from_rgb(196, 158, 84),
                active_bg: Color32::from_rgb(92, 74, 42),
                active_stroke: Color32::from_rgb(238, 198, 114),
            }),
            UiTheme::ForestMoss => build_tinted_visuals(ChromeSpec {
                panel_fill: Color32::from_rgb(21, 27, 24),
                window_fill: Color32::from_rgb(25, 32, 28),
                window_stroke: Color32::from_rgb(58, 84, 70),
                faint_bg: Color32::from_rgb(27, 35, 31),
                extreme_bg: Color32::from_rgb(14, 19, 17),
                code_bg: Color32::from_rgb(30, 40, 35),
                hyperlink: Color32::from_rgb(118, 212, 156),
                sel_bg: Color32::from_rgb(38, 88, 64),
                sel_stroke: Color32::from_rgb(142, 224, 174),
                widget_bg: Color32::from_rgb(34, 46, 40),
                widget_weak_bg: Color32::from_rgb(29, 39, 34),
                widget_stroke: Color32::from_rgb(58, 82, 69),
                hover_bg: Color32::from_rgb(44, 64, 54),
                hover_stroke: Color32::from_rgb(104, 176, 134),
                active_bg: Color32::from_rgb(48, 92, 68),
                active_stroke: Color32::from_rgb(142, 224, 174),
            }),
            UiTheme::CrimsonKeep => build_tinted_visuals(ChromeSpec {
                panel_fill: Color32::from_rgb(28, 22, 25),
                window_fill: Color32::from_rgb(33, 25, 29),
                window_stroke: Color32::from_rgb(92, 58, 68),
                faint_bg: Color32::from_rgb(35, 27, 31),
                extreme_bg: Color32::from_rgb(19, 14, 17),
                code_bg: Color32::from_rgb(42, 31, 36),
                hyperlink: Color32::from_rgb(232, 126, 146),
                sel_bg: Color32::from_rgb(104, 42, 56),
                sel_stroke: Color32::from_rgb(242, 146, 164),
                widget_bg: Color32::from_rgb(46, 35, 40),
                widget_weak_bg: Color32::from_rgb(39, 30, 34),
                widget_stroke: Color32::from_rgb(86, 58, 66),
                hover_bg: Color32::from_rgb(64, 44, 52),
                hover_stroke: Color32::from_rgb(198, 102, 120),
                active_bg: Color32::from_rgb(102, 48, 62),
                active_stroke: Color32::from_rgb(242, 146, 164),
            }),
            UiTheme::AmethystDusk => build_tinted_visuals(ChromeSpec {
                panel_fill: Color32::from_rgb(24, 22, 33),
                window_fill: Color32::from_rgb(28, 26, 39),
                window_stroke: Color32::from_rgb(76, 68, 108),
                faint_bg: Color32::from_rgb(31, 28, 42),
                extreme_bg: Color32::from_rgb(16, 15, 23),
                code_bg: Color32::from_rgb(36, 33, 49),
                hyperlink: Color32::from_rgb(174, 154, 246),
                sel_bg: Color32::from_rgb(68, 56, 122),
                sel_stroke: Color32::from_rgb(194, 176, 255),
                widget_bg: Color32::from_rgb(40, 37, 56),
                widget_weak_bg: Color32::from_rgb(34, 31, 47),
                widget_stroke: Color32::from_rgb(74, 66, 104),
                hover_bg: Color32::from_rgb(54, 48, 78),
                hover_stroke: Color32::from_rgb(148, 128, 226),
                active_bg: Color32::from_rgb(76, 64, 126),
                active_stroke: Color32::from_rgb(194, 176, 255),
            }),
            UiTheme::WarmEspresso => build_tinted_visuals(ChromeSpec {
                panel_fill: Color32::from_rgb(28, 24, 21),
                window_fill: Color32::from_rgb(33, 28, 24),
                window_stroke: Color32::from_rgb(88, 70, 58),
                faint_bg: Color32::from_rgb(35, 30, 26),
                extreme_bg: Color32::from_rgb(19, 16, 14),
                code_bg: Color32::from_rgb(42, 35, 30),
                hyperlink: Color32::from_rgb(226, 158, 114),
                sel_bg: Color32::from_rgb(104, 66, 44),
                sel_stroke: Color32::from_rgb(242, 182, 140),
                widget_bg: Color32::from_rgb(46, 38, 33),
                widget_weak_bg: Color32::from_rgb(39, 33, 29),
                widget_stroke: Color32::from_rgb(84, 68, 56),
                hover_bg: Color32::from_rgb(64, 52, 44),
                hover_stroke: Color32::from_rgb(194, 134, 96),
                active_bg: Color32::from_rgb(98, 66, 46),
                active_stroke: Color32::from_rgb(242, 182, 140),
            }),
        }
    }
}
