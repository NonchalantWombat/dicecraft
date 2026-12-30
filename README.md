# DiceCraft v1.2

A lightweight, cross-platform **Rust** application for designing, customizing, and exporting 3D-printable polyhedral dice models. Runs natively on **Windows** and **Linux**, as well as **in-browser** via WebAssembly.

![A selection of (some) of all the dice you can make with DiceCraft Studio!](assets/All_Dice.webp)

---

## Features

- **Polyhedral & Custom Dice Types**:
  - Standard tabletop polyhedra: **D4** (top-read 3-corner numbering by default, with a toggle for 1 centered number per face), **D6** (numerals or traditional **Pips / Dots**), **D8**, **D10**, **D% (D100)**, **D12**, and **D20**.
  - Specialty shapes: **D2 (Coin)** (circular or custom SVG silhouette), **Crystal D4**, **Arch D4 (Infinity)**, **Wedge D4 (Disphenoid)**, and **Rhomboidal D12**.
  - Custom **DX Series**:
    - **DX**: custom trapezohedron supporting any even face count from **6 to 100**.
    - **Crystal DX (C-DX)**: elongated *n*-sided prism capped by *n*-sided pyramids (**3 to 100** faces).
    - **Top DX (T-DX)**: asymmetric spinning-top bipyramid placing all **3 to 100** numbers on the upper half, with independently scalable top and bottom heights.
    - **Gyro DX (G-DX)**: crystal–trapezohedron hybrid featuring **6 to 100** (even) alternating triangular belt faces closed by top and bottom pyramids.
- **Dimensional Controls**:
  - Uniform size scaling for regular polyhedra, plus independent width, height/length, thickness, and tip controls for non-regular dice (**D2**, **Crystal D4**, **Arch D4**, **Wedge D4**, **D10/D%**, **Rhomboidal D12**, **DX**, **Crystal DX**, **Top DX**, and **Gyro DX**).
- **Edge & Corner Shaping**:
  - **Vertex Chamfering**: Evenly truncates vertices toward the solid's centroid.
  - **Edge Filleting**: Rounds all edges and corners smoothly with configurable radius and segment smoothness.
- **Typography & Custom SVG Support**:
  - Engrave (recessed) or emboss (raised) numerals using bundled or user-loaded `.ttf` / `.otf` fonts.
  - **Standard** vs **Maximize to Face** scaling, **Equalize Font Sizes**, optional underline bars for `6` and `9`, and an intuitive **Curve Detail** control.
  - Per-face / per-point editing: customize text, scale, offset, rotation, or replace any individual face with a custom `.svg` file.
- **Interactive 3D Viewport, Themes & Export**:
  - Hardware-accelerated OpenGL / WebGL2 preview with orbit/zoom camera, multi-touch pinch zoom, face/point focusing, studio lighting, and wireframe mode.
  - **Responsive Mobile UI**: Automatically switches to compact overlay drawers/bottom sheets and touch-friendly controls in both portrait and landscape mobile viewports with zero feature loss.
  - **6 Curated Dark-Mode UI Themes** (*Slate Blue*, *Obsidian & Gold*, *Forest Moss*, *Crimson Keep*, *Amethyst Dusk*, and *Warm Espresso*) with automatic persistence.
  - Independent saved configurations per dice type so edits are retained when switching between dice.
  - Export watertight **ASCII `.stl`**, analytic **ISO 10303-21 `.step`** CAD solids, or binary **`.glb` (glTF 2.0 with embedded PBR textures)** in millimeter/meter units, or batch-export any combination of selected dice into a single **`.zip`** archive.
  - **Resin 3D-Printing Fin Supports**: Preview and export vertex-down **fin supports** with self-supporting triangular drainage vents and scale-independent wall/tip geometry.
  - **Blank Dice Bundling**: Optionally bundle matching unnumbered blank dice alongside exported sets.
  - Save and load `.json` presets (single die or full multi-dice set).

---

## Core Dependencies

| Crate | Role |
| :--- | :--- |
| `eframe` / `egui` | Cross-platform, DPI-aware immediate-mode GUI (Desktop & WebAssembly) |
| `glow` | OpenGL 3.3 Core (Desktop) and WebGL2 (Browser) 3D rendering |
| `glam` | 3D/2D vector and matrix math for polyhedra, transforms, and camera |
| `ttf-parser` | TrueType / OpenType font parsing and glyph outline extraction |
| `usvg` | SVG parsing and path normalization |
| `lyon_path` / `lyon_tessellation` | Curve flattening and 2D polygon triangulation |
| `rfd` | Native desktop and browser file open/save dialogs |
| `zip` | In-memory `.zip` archive creation for batch multi-dice export |
| `serde` / `serde_json` | JSON preset serialization |

---

## Building & Running

### Native Desktop (Windows & Linux)

```bash
# Run in release mode
cargo run --release

# Build standalone executable
cargo build --release
# Output: target/release/dicecraft.exe (Windows) or target/release/dicecraft (Linux)

# Run unit tests
cargo test
```

> **Linux build prerequisites**: Standard X11/Wayland and OpenGL development headers are required when building from source (e.g., on Debian/Ubuntu: `libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgtk-3-dev libgl1-mesa-dev`).

### WebAssembly (In-Browser)

```bash
# Install Trunk (one-time setup)
cargo install trunk

# Verify WASM compilation
cargo check --target wasm32-unknown-unknown

# Run locally in your browser at http://127.0.0.1:8080
trunk serve --release

# Build static web bundle into dist/
trunk build --release
```