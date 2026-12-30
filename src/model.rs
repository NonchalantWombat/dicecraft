use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutMode {
    pub compact: bool,
    pub landscape: bool,
}

impl LayoutMode {
    pub fn from_viewport(width: f32, height: f32) -> Self {
        Self {
            compact: width < 960.0 || height < 540.0,
            landscape: width >= height,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiceType {
    D2,
    D4,
    CrystalD4,
    ArchD4,
    WedgeD4,
    D6,
    D8,
    D10,
    D100,
    D12,
    RhombicD12,
    D20,
    DX,
    CrystalDX,
    TopDX,
    GyroDX,
}

impl DiceType {
    pub const ALL: [DiceType; 16] = [
        DiceType::D2,
        DiceType::D4,
        DiceType::CrystalD4,
        DiceType::ArchD4,
        DiceType::WedgeD4,
        DiceType::D6,
        DiceType::D8,
        DiceType::D10,
        DiceType::D100,
        DiceType::D12,
        DiceType::RhombicD12,
        DiceType::D20,
        DiceType::DX,
        DiceType::CrystalDX,
        DiceType::TopDX,
        DiceType::GyroDX,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DiceType::D2 => "D2",
            DiceType::D4 => "D4",
            DiceType::CrystalD4 => "C-D4",
            DiceType::ArchD4 => "A-D4",
            DiceType::WedgeD4 => "W-D4",
            DiceType::D6 => "D6",
            DiceType::D8 => "D8",
            DiceType::D10 => "D10",
            DiceType::D100 => "D%",
            DiceType::D12 => "D12",
            DiceType::RhombicD12 => "R-D12",
            DiceType::D20 => "D20",
            DiceType::DX => "DX",
            DiceType::CrystalDX => "C-DX",
            DiceType::TopDX => "T-DX",
            DiceType::GyroDX => "G-DX",
        }
    }

    pub fn full_name(self) -> &'static str {
        match self {
            DiceType::D2 => "D2 (Coin)",
            DiceType::D4 => "D4 (Tetrahedron)",
            DiceType::CrystalD4 => "Crystal D4",
            DiceType::ArchD4 => "Arch D4 (Infinity)",
            DiceType::WedgeD4 => "Wedge D4 (Disphenoid)",
            DiceType::D6 => "D6 (Cube)",
            DiceType::D8 => "D8 (Octahedron)",
            DiceType::D10 => "D10 (Pentagonal Trapezohedron)",
            DiceType::D100 => "D% (Percentile)",
            DiceType::D12 => "D12 (Dodecahedron)",
            DiceType::RhombicD12 => "Rhomboidal D12 (Rhombic Dodecahedron)",
            DiceType::D20 => "D20 (Icosahedron)",
            DiceType::DX => "DX (Custom Trapezohedron)",
            DiceType::CrystalDX => "Crystal DX (N-Sided Prism)",
            DiceType::TopDX => "Top DX (Asymmetric Bipyramid)",
            DiceType::GyroDX => "Gyro DX (Crystal-Trapezohedron)",
        }
    }

    pub fn is_variable_sides(self) -> bool {
        matches!(
            self,
            DiceType::DX | DiceType::CrystalDX | DiceType::TopDX | DiceType::GyroDX
        )
    }

    pub fn sanitize_sides(self, sides: u32) -> u32 {
        match self {
            DiceType::DX | DiceType::GyroDX => sanitize_dx_sides(sides),
            DiceType::CrystalDX | DiceType::TopDX => sanitize_any_dx_sides(sides),
            _ => sides,
        }
    }

    #[allow(dead_code)]
    pub fn face_count(self, dx_sides: u32) -> usize {
        match self {
            DiceType::D2 => 2,
            DiceType::D4 | DiceType::CrystalD4 | DiceType::ArchD4 | DiceType::WedgeD4 => 4,
            DiceType::D6 => 6,
            DiceType::D8 => 8,
            DiceType::D10 | DiceType::D100 => 10,
            DiceType::D12 | DiceType::RhombicD12 => 12,
            DiceType::D20 => 20,
            DiceType::DX | DiceType::GyroDX => sanitize_dx_sides(dx_sides) as usize,
            DiceType::CrystalDX | DiceType::TopDX => sanitize_any_dx_sides(dx_sides) as usize,
        }
    }

    pub fn default_size_mm(self) -> f32 {
        match self {
            DiceType::D2 => 25.0,
            DiceType::D4 => 20.0,
            DiceType::CrystalD4 => 14.0,
            DiceType::ArchD4 => 16.0,
            DiceType::WedgeD4 => 13.0,
            DiceType::D6 => 16.0,
            DiceType::D8 => 16.0,
            DiceType::D10 | DiceType::D100 => 18.0,
            DiceType::D12 | DiceType::RhombicD12 => 18.0,
            DiceType::D20 => 20.0,
            DiceType::DX | DiceType::CrystalDX | DiceType::TopDX | DiceType::GyroDX => 22.0,
        }
    }

    /// Default secondary height/length in mm for dice that expose independent width & height.
    pub fn default_height_mm(self) -> f32 {
        match self {
            DiceType::CrystalD4 => 18.0, // Body face length
            DiceType::ArchD4 => 22.0,
            DiceType::WedgeD4 => 22.0,
            DiceType::D10 | DiceType::D100 => 18.5,
            DiceType::RhombicD12 => 18.0,
            DiceType::DX => 22.0,
            DiceType::CrystalDX => 16.0,
            DiceType::TopDX => 11.0,
            DiceType::GyroDX => 12.0,
            _ => self.default_size_mm(),
        }
    }

    pub fn default_crystal_tip_mm(self) -> f32 {
        match self {
            DiceType::TopDX => 18.0,
            DiceType::GyroDX => 6.0,
            _ => default_crystal_tip_mm(),
        }
    }

    pub fn default_labels(self, dx_sides: u32) -> Vec<String> {
        match self {
            DiceType::D2 => vec!["1", "2"].into_iter().map(String::from).collect(),
            DiceType::D4 => vec!["1", "2", "3", "4"]
                .into_iter()
                .map(String::from)
                .collect(),
            DiceType::CrystalD4 | DiceType::ArchD4 | DiceType::WedgeD4 => vec!["1", "4", "2", "3"]
                .into_iter()
                .map(String::from)
                .collect(),
            DiceType::D6 => vec!["1", "6", "2", "5", "3", "4"]
                .into_iter()
                .map(String::from)
                .collect(),
            DiceType::D8 => vec!["1", "8", "2", "7", "3", "6", "4", "5"]
                .into_iter()
                .map(String::from)
                .collect(),
            DiceType::D10 => vec!["0", "2", "4", "6", "8", "9", "7", "5", "3", "1"]
                .into_iter()
                .map(String::from)
                .collect(),
            DiceType::D100 => vec!["00", "20", "40", "60", "80", "90", "70", "50", "30", "10"]
                .into_iter()
                .map(String::from)
                .collect(),
            DiceType::D12 | DiceType::RhombicD12 => vec![
                "1", "12", "2", "11", "3", "10", "4", "9", "5", "8", "6", "7",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            DiceType::D20 => vec![
                "20", "1", "2", "19", "8", "13", "14", "7", "12", "9", "18", "3", "4", "17",
                "16", "5", "10", "11", "6", "15",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            DiceType::DX | DiceType::GyroDX => {
                let total = sanitize_dx_sides(dx_sides);
                let half = total / 2;
                let mut labels = Vec::with_capacity(total as usize);
                // Upper ring: odd numbers 1, 3, 5, ...
                for i in 0..half {
                    labels.push((2 * i + 1).to_string());
                }
                // Lower ring (indexed so face i+half is opposite face i):
                // Opposite of (2*i + 1) is total - 2*i (so opposite pairs sum to total + 1).
                for i in 0..half {
                    labels.push((total - 2 * i).to_string());
                }
                labels
            }
            DiceType::CrystalDX | DiceType::TopDX => {
                let total = sanitize_any_dx_sides(dx_sides);
                (1..=total).map(|i| i.to_string()).collect()
            }
        }
    }
}

/// Clamp and round `sides` to an even integer in `6..=100`.
pub fn sanitize_dx_sides(sides: u32) -> u32 {
    let clamped = sides.clamp(6, 100);
    (clamped / 2) * 2
}

/// Clamp `sides` to any integer in `3..=100`.
pub fn sanitize_any_dx_sides(sides: u32) -> u32 {
    sides.clamp(3, 100)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngraveMode {
    Engrave,
    Emboss,
}

impl EngraveMode {
    pub fn label(self) -> &'static str {
        match self {
            EngraveMode::Engrave => "Engrave (Recessed)",
            EngraveMode::Emboss => "Emboss (Raised)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GlyphFitMode {
    #[default]
    Standard,
    MaximizeToFace,
}

impl GlyphFitMode {
    pub fn label(self) -> &'static str {
        match self {
            GlyphFitMode::Standard => "Standard",
            GlyphFitMode::MaximizeToFace => "Maximize to Face",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceConfig {
    pub text: String,
    /// Optional custom SVG source replacing the text glyph for this face.
    pub custom_svg: Option<String>,
    pub custom_svg_name: Option<String>,
    /// Multiplier relative to the global glyph scale (1.0 = default).
    pub scale: f32,
    /// Offset in face-local X (as fraction of face inradius).
    pub offset_x: f32,
    /// Offset in face-local Y (as fraction of face inradius).
    pub offset_y: f32,
    /// Rotation in degrees (CCW around face normal).
    pub rotation_deg: f32,
}

impl FaceConfig {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            custom_svg: None,
            custom_svg_name: None,
            scale: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            rotation_deg: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiceConfig {
    pub dice_type: DiceType,
    /// Primary size or width/diameter in millimeters.
    pub size_mm: f32,
    /// Independent height / body face length in millimeters (for D10, D%, Crystal D4, Rhombic D12, DX).
    #[serde(default = "default_height_mm")]
    pub height_mm: f32,
    /// Pyramid tip height in millimeters (for Crystal D4 end caps).
    #[serde(default = "default_crystal_tip_mm")]
    pub crystal_tip_mm: f32,
    /// Number of faces for DX trapezohedron (any even integer from 6 to 100).
    #[serde(default = "default_dx_sides")]
    pub dx_sides: u32,
    /// Coin thickness in millimeters (used when `dice_type == DiceType::D2`).
    #[serde(default = "default_coin_thickness")]
    pub coin_thickness_mm: f32,
    /// Optional SVG outline defining the Coin (D2) silhouette. Defaults to a circle if `None`.
    #[serde(default)]
    pub coin_outline_svg: Option<String>,
    #[serde(default)]
    pub coin_outline_svg_name: Option<String>,
    /// Vertex chamfer distance in millimeters (chops each vertex evenly toward the centroid).
    #[serde(default)]
    pub chamfer_mm: f32,
    /// Edge fillet radius in millimeters (rounds all edges and corners smoothly).
    #[serde(default)]
    pub fillet_radius_mm: f32,
    /// Subdivision segments per filleted edge arc.
    #[serde(default = "default_fillet_segments")]
    pub fillet_segments: u32,
    /// Engraving/embossing depth in millimeters.
    pub depth_mm: f32,
    pub engrave_mode: EngraveMode,
    /// Global glyph scale as a fraction of each face's inscribed diameter (0.2 .. 1.3).
    pub glyph_scale: f32,
    /// How glyphs are sized within each face (`Standard` vs `MaximizeToFace`).
    #[serde(default)]
    pub glyph_fit_mode: GlyphFitMode,
    /// Add an underline bar under "6" and "9".
    pub underline_6_9: bool,
    /// Render traditional circular pips (dots) instead of numbers on D6 faces.
    #[serde(default)]
    pub d6_pips: bool,
    /// Place 1 centered number per face on D4 instead of the default 3 corner numbers near each point.
    #[serde(default)]
    pub d4_single_number: bool,
    /// Curve flattening tolerance (smaller = smoother curves; default = 0.001).
    #[serde(default = "default_curve_tolerance")]
    pub curve_tolerance: f32,
    /// RGB die body color (0..1).
    pub body_color: [f32; 3],
    /// RGB engraved/embossed ink color (0..1).
    pub ink_color: [f32; 3],
    /// Per-face configurations.
    pub faces: Vec<FaceConfig>,
}

fn default_height_mm() -> f32 {
    18.5
}

fn default_crystal_tip_mm() -> f32 {
    8.5
}

fn default_dx_sides() -> u32 {
    14
}

fn default_coin_thickness() -> f32 {
    3.2
}

fn default_fillet_segments() -> u32 {
    5
}

pub const DEFAULT_CURVE_TOLERANCE: f32 = 0.001;

fn default_curve_tolerance() -> f32 {
    DEFAULT_CURVE_TOLERANCE
}

/// Convert a 0..=100 intuitive "Curve Detail" slider value into flattening tolerance:
/// - 0   => 0.01   (Draft / Fast)
/// - 50  => 0.001  (High / Default)
/// - 100 => 0.0001 (Ultra Fine)
pub fn tolerance_from_curve_detail(detail: f32) -> f32 {
    let d = detail.clamp(0.0, 100.0);
    10.0_f32.powf(-2.0 - 0.02 * d)
}

/// Inverse of `tolerance_from_curve_detail`: converts tolerance into 0..=100 detail level.
pub fn curve_detail_from_tolerance(tol: f32) -> f32 {
    let t = tol.clamp(0.0001, 0.01);
    ((-t.log10() - 2.0) / 0.02).clamp(0.0, 100.0)
}

impl Default for DiceConfig {
    fn default() -> Self {
        Self::for_type(DiceType::D20)
    }
}

impl DiceConfig {
    pub fn for_type(dice_type: DiceType) -> Self {
        let dx_sides = default_dx_sides();
        let faces = dice_type
            .default_labels(dx_sides)
            .into_iter()
            .map(FaceConfig::new)
            .collect();
        Self {
            dice_type,
            size_mm: dice_type.default_size_mm(),
            height_mm: dice_type.default_height_mm(),
            crystal_tip_mm: dice_type.default_crystal_tip_mm(),
            dx_sides,
            coin_thickness_mm: default_coin_thickness(),
            coin_outline_svg: None,
            coin_outline_svg_name: None,
            chamfer_mm: 0.0,
            fillet_radius_mm: 0.0,
            fillet_segments: default_fillet_segments(),
            depth_mm: 0.75,
            engrave_mode: EngraveMode::Engrave,
            glyph_scale: 0.72,
            glyph_fit_mode: GlyphFitMode::Standard,
            underline_6_9: true,
            d6_pips: false,
            d4_single_number: false,
            curve_tolerance: DEFAULT_CURVE_TOLERANCE,
            body_color: [0.18, 0.34, 0.56],
            ink_color: [0.95, 0.85, 0.45],
            faces,
        }
    }

    #[allow(dead_code)]
    pub fn switch_type(&mut self, dice_type: DiceType) {
        if self.dice_type != dice_type {
            self.dice_type = dice_type;
            self.size_mm = dice_type.default_size_mm();
            self.height_mm = dice_type.default_height_mm();
            self.crystal_tip_mm = dice_type.default_crystal_tip_mm();
            self.faces = dice_type
                .default_labels(self.dx_sides)
                .into_iter()
                .map(FaceConfig::new)
                .collect();
        }
    }

    /// Update `dx_sides` (clamped for the active variable-sided die type) and rebuild the face list cleanly.
    pub fn set_dx_sides(&mut self, sides: u32) {
        let clean = self.dice_type.sanitize_sides(sides);
        if self.dx_sides != clean
            || (self.dice_type.is_variable_sides() && self.faces.len() != clean as usize)
        {
            self.dx_sides = clean;
            if self.dice_type.is_variable_sides() {
                self.faces = self
                    .dice_type
                    .default_labels(clean)
                    .into_iter()
                    .map(FaceConfig::new)
                    .collect();
            }
        }
    }

    /// Return a copy of this configuration with all face numbers and custom face SVGs cleared,
    /// preserving the exact shape, scale, dimensions, chamfer, fillet, and coin outline.
    pub fn as_blank(&self) -> Self {
        let mut blank = self.clone();
        blank.d6_pips = false;
        for face in &mut blank.faces {
            face.text.clear();
            face.custom_svg = None;
            face.custom_svg_name = None;
        }
        blank
    }
}
