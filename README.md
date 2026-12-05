# DiceCraft v1.0

A lightweight, cross-platform **Rust** application for designing, customizing, and exporting 3D-printable polyhedral dice models. Runs natively on **Windows** and **Linux**, as well as **in-browser** via WebAssembly.

![The DiceCraft UI with a D10 in view](assets/DiceCraft_Studio.png)

---

## Features

- **Polyhedral & Custom Dice Types**:
  - Standard tabletop polyhedra: **D4**, **D6**, **D8**, **D10**, **D% (D100)**, **D12**, and **D20**.
  - Specialty shapes: **D2 (Coin)** with circular or custom SVG silhouette, **Crystal D4**, **Rhomboidal D12**, and **DX** (custom trapezohedron supporting any even face count from **6 to 100**).
- **Dimensional Controls**:
  - Uniform size scaling for regular polyhedra, plus independent width, height/length, thickness, and tip controls for non-regular dice (**D2**, **Crystal D4**, **D10/D%**, **Rhomboidal D12**, and **DX**).
- **Edge & Corner Shaping**:
  - **Vertex Chamfering**: Evenly truncates vertices toward the solid's centroid.
  - **Edge Filleting**: Rounds all edges and corners smoothly with configurable radius and segment smoothness.
- **Typography & Custom SVG Support**:
  - Engrave (recessed) or emboss (raised) numerals using bundled or user-loaded `.ttf` / `.otf` fonts.
  - Optional underline bars for `6` and `9`, plus an intuitive **Curve Detail** control.
  - Per-face editing: customize text, scale, offset, rotation, or replace any individual face with a custom `.svg` file.
- **Interactive 3D Viewport & Export**:
  - Hardware-accelerated OpenGL / WebGL2 preview with orbit/zoom camera, face-focusing, studio lighting, and wireframe mode.
  - Independent saved configurations per dice type so edits are retained when switching between dice.
  - Export watertight **ASCII `.stl`** or **ISO 10303-21 `.step`** CAD solids in millimeter units, or batch-export any combination of selected dice into a single **`.zip`** archive.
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