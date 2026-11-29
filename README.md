# DiceCraft

A lightweight, cross-platform **Rust** application for creating, customizing, and exporting 3D polyhedral dice models — designed as a clean-room, Unity-free equivalent to *DiceMaker* that runs natively on **Windows**, **Linux**, and **in-browser (WebAssembly)**.

---

## Project Intention & Goals

- **Zero Unity / Mono Dependency**: Replace the heavy Unity Engine + Mono runtime (~35+ MB of engine/runtime binaries and dozens of managed DLLs) with a fast, self-contained Rust binary and WebAssembly build.
- **Cross-Platform & Web-Ready**: Package cleanly as a standard standalone executable for **Windows** and **Linux**, with support for running **in-browser** (WASM + WebGL/WebGPU).
- **Lightweight, Scalable UI**: Provide a responsive, DPI-aware interface with an interactive 3D viewport and clear parameter controls.
- **Core Capabilities**:
  - Generate standard and custom **3D polyhedral dice** meshes.
  - Configure **dice shapes, dimensions, and face numbers** via input boxes.
  - Render numbers and symbols using **bundled or user-provided fonts** (TrueType/OpenType).
  - Customize **individual faces** by replacing their numbers/glyphs with **custom SVG files** (for custom pips, logos, or bespoke numerals).
  - Engrave or emboss faces onto the 3D geometry and **export 3D models** (e.g., STL) ready for 3D printing.

---

## Index & Summary of Existing Reference Folder

**Source Path**: `C:\Users\nbira\Downloads\dicemaker-windows-preview`

The reference folder contains a Windows preview build of **DiceMaker** (Igor Sapijaszko, 2021) built on the Unity Engine.

> **Note on Clean-Room Implementation**: `EULA.txt` in the reference folder prohibits reverse engineering, decompiling, or disassembling the distributed binaries. All architecture and feature mapping for **DiceCraft** is derived solely from the stated application requirements, directory structure, and the public open-source libraries listed in `Licenses/` and `ScriptingAssemblies.json`.

### Root Directory

| File / Folder | Size | Function |
| :--- | :--- | :--- |
| `DiceMaker.exe` | 653,824 B | Windows executable entry point that bootstraps the Unity Player. |
| `UnityPlayer.dll` | 28,539,304 B | Core Unity Engine native runtime. |
| `UnityCrashHandler64.exe` | 1,232,816 B | Unity crash reporting utility. |
| `README.txt` | 224 B | Author info, Quick Start Guide URL, and contact details. |
| `EULA.txt` | 4,126 B | End-User License Agreement for the preview software. |
| `DiceMaker_Data/` | — | Compiled Unity assets, scenes, metadata, and managed .NET assemblies. |
| `MonoBleedingEdge/` | — | Embedded Mono .NET runtime (`mono-2.0-bdwgc.dll`, `MonoPosixHelper.dll`) and `etc/mono/` configs. |
| `Licenses/` | — | Open-source licenses, notices, and upstream links for third-party libraries and fonts. |

### `DiceMaker_Data/`

#### Engine Assets & Configuration
- **`app.info`**, **`boot.config`**: Application identity (`DiceMaker`) and Unity boot configuration.
- **`RuntimeInitializeOnLoads.json`**, **`ScriptingAssemblies.json`**: Manifest of 90+ managed assemblies loaded at startup.
- **`globalgamemanagers`**, **`globalgamemanagers.assets`** (+ `.resS`): Global Unity project settings and manager assets.
- **`level0`** (+ `.resS`), **`resources.assets`** (+ `.resS`), **`sharedassets0.assets`** (+ `.resS`): Compiled scene data, UI layouts, shaders, and bundled resources.
- **`Resources/`**: Built-in Unity shaders and default resources (`unity default resources`, `unity_builtin_extra`).
- **`Plugins/`**: Native plugin directory (empty).

#### `Managed/` — Functional Libraries
The application's core capabilities are composed from the following key assemblies (alongside ~70 Unity Engine, URP, TextMeshPro, and .NET/Mono standard library DLLs):

| Assembly | Function in Existing App |
| :--- | :--- |
| `MainAssembly.dll` | Primary application logic: UI, polyhedral dice generation, face editing, and export orchestration. |
| `Typography.OpenFont.dll` | OpenType/TrueType font parsing and glyph vector outline extraction. |
| `Unity.VectorGraphics.dll` | SVG parsing and vector path tessellation. |
| `clipper_library.dll` | 2D polygon clipping, boolean operations, and path offsetting (Clipper). |
| `Poly2MeshAssembly.dll` | 2D-to-3D polygon triangulation (built on Poly2Tri). |
| `Parabox.CSG.dll` (+ `Demo`) | 3D Constructive Solid Geometry (boolean subtraction/union to engrave or emboss numbers/SVGs onto dice faces). |
| `Parabox.Stl.dll` | 3D mesh export to `.stl` format. |
| `SFBAssembly.dll` & `Ookii.Dialogs.dll` | Native OS open/save file dialogs (StandaloneFileBrowser). |
| `Newtonsoft.Json.dll` | JSON serialization for saving/loading settings or projects. |
| `UnityFx.Outline.dll` (+ `.URP.dll`) | 3D selection outline rendering for highlighting individual faces/objects. |

### `Licenses/` — Third-Party Dependencies & Assets

| Folder | Upstream Project | Role |
| :--- | :--- | :--- |
| `Clipper/` | [Angus Johnson's Clipper](http://www.angusj.com/delphi/clipper.php) | 2D polygon clipping & offsetting |
| `Neuton/` | [Neuton Font (Google Fonts)](https://fonts.google.com/specimen/Neuton?query=neuton#license) | Bundled typeface (SIL Open Font License) |
| `Parabox_CSG/` | [pb_CSG](https://github.com/karl-/pb_CSG) | 3D mesh CSG boolean operations |
| `Parabox_STL/` | [pb_Stl](https://github.com/karl-/pb_Stl) | STL mesh exporter |
| `Poly2Mesh/` | [Poly2Mesh / Poly2Tri](https://luminaryapps.com/blog/triangulating-3d-polygons-in-unity/) | Polygon triangulation |
| `StandaloneFileBrowser/` | [UnityStandaloneFileBrowser](https://github.com/gkngkc/UnityStandaloneFileBrowser) | Native file picker dialogs |
| `Typography/` | [LayoutFarm/Typography](https://github.com/LayoutFarm/Typography) | Font glyph outline reader |

---

## Functional Mapping for Rust Replacement

To achieve parity in **DiceCraft** without Unity, each core subsystem is implemented in pure cross-platform Rust (Windows, Linux, and WebAssembly):

1. **UI & 3D Viewport**: `eframe` / `egui` + `glow` (OpenGL 3.3 Core on Desktop, WebGL2 in Browser) for a scalable, DPI-aware UI and hardware-accelerated 3D preview with studio lighting and face selection highlighting.
2. **Polyhedral Dice Geometry**: Exact parametric generators for **D4, D6, D8, D10, D% (D100), D12, and D20** using `glam`.
3. **Font & Glyph Outlines**: `ttf-parser` to extract vector outlines from bundled or user-loaded `.ttf`/`.otf` fonts (with kerning and optional 6/9 underline).
4. **SVG Parsing & 2D Tessellation**: `usvg` + `lyon_path` + `lyon_tessellation` + Sutherland-Hodgman convex face clipping to convert text glyphs and per-face custom SVGs into clean, watertight engraved or embossed 3D meshes.
5. **File Dialogs, Presets & Export**: `rfd` (native desktop + web file picker), `serde_json` (`.json` preset save/load), and a built-in Binary & ASCII `.stl` exporter.

---

## Building & Running DiceCraft

### Native Desktop (Windows & Linux)

```bash
# Run in release mode
cargo run --release

# Build standalone executable
cargo build --release
# Output: target/release/dicecraft.exe (Windows) or target/release/dicecraft (Linux)

# Run automated unit tests
cargo test
```

> **Linux note**: Standard X11/Wayland and OpenGL development headers are required when building from source (e.g., on Debian/Ubuntu: `libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgtk-3-dev`).

### WebAssembly (In-Browser)

```bash
# Install Trunk once (optional, for serving/bundling the web app)
cargo install trunk

# Verify WASM compilation
cargo check --target wasm32-unknown-unknown

# Run locally in your browser at http://127.0.0.1:8080
trunk serve --release

# Build static web bundle into dist/
trunk build --release
```

---

## Deploying to GitHub Pages (with Custom Domain)

This repository includes pre-configured GitHub Actions workflows in `.github/workflows/`:
- `pages.yml`: Automatically builds the WebAssembly bundle with Trunk and deploys `dist/` to GitHub Pages on every push to `main`.
- `release.yml`: Runs `cargo test` and packages standalone **Windows** (`.zip`) and **Linux** (`.tar.gz`) release binaries on `v*` tags (or manual dispatch).

### Quick Setup
1. Push this folder to a GitHub repository on the `main` branch.
2. On GitHub, go to **Settings → Pages → Build and deployment → Source** and select **GitHub Actions**.
3. The **Deploy DiceCraft to GitHub Pages** workflow will run automatically and publish the site.
4. *(Optional)* To use your own domain:
   - In **Settings → Pages → Custom domain**, enter your domain (e.g. `dicecraft.yourdomain.com`) and enable **Enforce HTTPS**.
   - At your DNS provider, point a **`CNAME`** record (`dicecraft` → `<your-username>.github.io`) for a subdomain, or **`A`** records to GitHub Pages for an apex domain.


