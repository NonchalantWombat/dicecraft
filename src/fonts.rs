/// Built-in open-source Google Fonts (SIL OFL / Apache 2.0) embedded directly
/// in the binary and WebAssembly bundle — zero emoji fonts.
pub struct BuiltinFont {
    pub name: &'static str,
    pub bytes: &'static [u8],
}

pub const BUILTIN_FONTS: &[BuiltinFont] = &[
    BuiltinFont {
        name: "Poppins Bold",
        bytes: include_bytes!("../assets/fonts/Poppins-Bold.ttf"),
    },
    BuiltinFont {
        name: "Cinzel Decorative Bold",
        bytes: include_bytes!("../assets/fonts/CinzelDecorative-Bold.ttf"),
    },
    BuiltinFont {
        name: "Almendra Bold",
        bytes: include_bytes!("../assets/fonts/Almendra-Bold.ttf"),
    },
    BuiltinFont {
        name: "Uncial Antiqua",
        bytes: include_bytes!("../assets/fonts/UncialAntiqua-Regular.ttf"),
    },
    BuiltinFont {
        name: "Abril Fatface",
        bytes: include_bytes!("../assets/fonts/AbrilFatface-Regular.ttf"),
    },
    BuiltinFont {
        name: "Bebas Neue",
        bytes: include_bytes!("../assets/fonts/BebasNeue-Regular.ttf"),
    },
    BuiltinFont {
        name: "Righteous",
        bytes: include_bytes!("../assets/fonts/Righteous-Regular.ttf"),
    },
    BuiltinFont {
        name: "Audiowide",
        bytes: include_bytes!("../assets/fonts/Audiowide-Regular.ttf"),
    },
    BuiltinFont {
        name: "Black Ops One",
        bytes: include_bytes!("../assets/fonts/BlackOpsOne-Regular.ttf"),
    },
    BuiltinFont {
        name: "Permanent Marker",
        bytes: include_bytes!("../assets/fonts/PermanentMarker-Regular.ttf"),
    },
];
