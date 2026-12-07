# embedded-gui

<p align="center">
  <img src="assets/aztec_rustacean.png" alt="embedded-gui" width="100%">
</p>

[![crates.io](https://img.shields.io/crates/v/embedded-gui.svg)](https://crates.io/crates/embedded-gui)
[![docs.rs](https://img.shields.io/docsrs/embedded-gui)](https://docs.rs/embedded-gui)
[![CI](https://github.com/leftger/embedded-gui/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/leftger/embedded-gui/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

`embedded-gui` is a `#![no_std]` GUI library for microcontrollers targeting
[`embedded-graphics`](https://crates.io/crates/embedded-graphics) `DrawTarget`
displays. Widget trees, event queues, dirty-region lists, and text storage are
backed by fixed-capacity `heapless` containers with no dynamic heap allocation.

## Workspace layout

| Path | Description |
| --- | --- |
| [`crates/embedded-gui`](crates/embedded-gui) | Core `#![no_std]` widget, layout, rendering, animation, and input library |
| [`crates/embedded-gui-codegen`](crates/embedded-gui-codegen) | KDL parser and Rust code generator |
| [`crates/embedded-gui-macros`](crates/embedded-gui-macros) | Procedural macros (`include_gui!`, `include_project!`, `gui_kdl!`) |
| [`crates/embedded-gui-live`](crates/embedded-gui-live) | Frame streaming protocol (RGB565 + control) over USB-CDC/UART |
| [`crates/embedded-gui-studio`](crates/embedded-gui-studio) | Desktop KDL preview and codegen application (`eframe`) |
| [`size_harness`](size_harness) | Standalone `thumbv7em-none-eabihf` binary for flash/RAM size checks |
| [`web_demo`](web_demo/README.md) | WebAssembly (`wasm32-unknown-unknown`) browser demo |
| [`docs`](docs) | Architecture notes, bring-up guides, and specifications |

## Overview

- **Storage model**: `GuiContext<NODES, EVENTS, DIRTY>` pre-allocates widget
  nodes, event queues, dirty rectangles, and a `StringArena` for widget text.
  Common presets (`MicroGuiContext`, `SmallGuiContext`, `StandardGuiContext`,
  `LargeGuiContext`) are provided.
- **UI construction**: Widgets can be built imperatively (`WidgetBuilder`,
  `GuiContext::spawn`), declaratively in Rust (`Render` and `ViewContext`), or
  compiled from `.kdl` screen files at build time (`include_gui!`).
- **Layout**: Row/column flex containers (`LinearLayout`, `FlexBuilder`) and
  2D grids (`GridLayout`) with `px`, `fr`, and `auto` tracks, spans, alignment,
  and padding.
- **Widgets**: Labels, buttons, toggles, checkboxes, sliders, dropdowns,
  rollers, spinboxes, progress bars, gauges, sparklines/charts, tables,
  seven/fourteen-segment displays, text areas, and on-screen keyboards.
- **Rendering**: Dirty-rectangle merging (`render_dirty`) and bounded
  scratch-buffer rendering (`render_dirty_buffered` /
  `render_dirty_buffered_async`) for partial SPI/I2C/parallel transfers without a
  full-screen framebuffer. Optional RGB888, GRAY8, alpha blending, gradients,
  and hardware 2D blitter hooks.
- **Fonts and i18n**: Built-in packed fonts, custom `BitmapFont` / `Font` trait
  implementations, `SparseBitmapFont` Unicode subsets, optional
  `embedded-graphics` `MonoFont` interop, and static Flash/ROM translation
  tables (`TranslationTable`).
- **Motion and navigation**: Tweens, spring/inertia animators, keyframe
  timelines, screen stacks (`ScreenStack`) with transition effects, and input
  routing for touch/pointer, D-pad/keyboard, and rotary encoders.

## Usage

Add `embedded-gui` to `Cargo.toml`. For firmware targets, disable default
features and enable a math backend (`libm` or `micromath`):

```toml
[dependencies]
embedded-gui = { version = "0.2.7", default-features = false, features = ["libm"] }
```

### Pure-Rust view

```rust
use embedded_graphics_core::pixelcolor::{Rgb565, RgbColor};
use embedded_gui::prelude::*;

struct ClimateCard {
    title: &'static str,
    eco: bool,
}

impl Render for ClimateCard {
    fn render<'a, 'ctx, const NODES: usize, const EVENTS: usize, const DIRTY: usize>(
        &self,
        cx: &mut ViewContext<'a, 'ctx, NODES, EVENTS, DIRTY>,
    ) -> Result<WidgetId, GuiError> {
        cx.column(|col| {
            col.padding((8, 12))
                .gap(6)
                .child(|c| c.label(self.title))?
                .child(|c| c.button("SET AUTO"))?
                .when_child(self.eco, |c| c.label("ECO ACTIVE"))?
                .build()
        })
    }
}

fn draw<D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>>(
    display: &mut D,
) -> Result<(), GuiError> {
    let mut gui = GuiContext::<32, 16, 16>::new(Rect::new(0, 0, 320, 240));
    let view = ClimateCard {
        title: "Living Room",
        eco: true,
    };
    gui.render_view(&view)?;

    let mut scratch = [Rgb565::BLACK; 512];
    let _ = gui.render_dirty_buffered(display, &mut scratch);
    Ok(())
}
```

### Build-time KDL codegen

With the `macros` feature enabled, KDL screen definitions can be compiled into
`no_std` Rust structs and typed widget handles:

```kdl
screen id="Dashboard" width=320 height=240 theme="dark" {
    grid cols="140px 1fr" rows="24px 1fr 48px" gap=6 padding=8 {
        banner col=0 row=0 col_span=2 text="Living Room Climate"
        spinbox id="TempSetpoint" col=0 row=1 min=100 max=350 value=225 digits=4 decimals=1
        scale id="RoomGauge" col=1 row=1 mode="radial" min=10.0 max=40.0 value=22.5
        button id="FanBtn" col=0 row=2 text="FAN HIGH"
        toggle id="EcoMode" col=1 row=2 checked=true
    }
}
```

```rust
use embedded_gui::prelude::*;

include_gui!("ui/dashboard.kdl");

fn init() -> Result<DashboardApp, GuiError> {
    let mut gui = GuiContext::<64, 32, 16>::new(Rect::new(0, 0, 320, 240));
    DashboardApp::build(&mut gui)
}
```

See [docs/kdl-gui-codegen-guide.md](docs/kdl-gui-codegen-guide.md) for the
complete KDL schema and widget attributes.

## Feature flags

| Feature | Default | Description |
| --- | --- | --- |
| `std` | Yes | Standard library support (`test_buffer`, host timing) |
| `rich-widgets` | Yes | Enables `textarea` and complex data/input widgets |
| `textarea` | Via `rich-widgets` | `TextArea` storage and bounded undo/redo history |
| `macros` | Yes | Enables `include_gui!`, `include_project!`, and `gui_kdl!` |
| `image-decode` | No | Host-side PNG/JPEG/BMP/PPM decoding (requires `std`) |
| `libm` | No | `libm` floating-point math for `no_std` targets |
| `micromath` | No | `micromath` floating-point approximations for `no_std` |
| `embedded-graphics` | No | `embedded_graphics` `MonoFont` and primitive interop |
| `embedded-text` | No | `embedded-text` `TextBox` adapter |
| `embedded-layout` | No | `embedded-layout` `View` alignment adapter |
| `embedded-dsp` | No | `SpectrumAnalyzerWidget` and `TouchInputFilter` |
| `embedded-3dgfx` | No | 3D overlay integration via `embedded-3dgfx` |
| `embassy-time` | No | Embassy timer integration (`FrameClock`, `FramePacer`) |
| `embassy` | No | Enables `embassy-time` plus `EmbassyTransferSignal`, `InputChannel`, `UiSignal` |
| `triple-buffering` | No | Enables `TripleSwapChain` / `StandardTripleSwapChain` |
| `color-rgb888` | No | Sets `ActiveColor` to `Rgb888` instead of `Rgb565` |
| `color-gray8` | No | Sets `ActiveColor` to `Gray8` instead of `Rgb565` |

## Building and testing

Minimum supported Rust version: `1.87` (Rust 2024 edition).

Run the workspace test suite (on Linux, `libsdl2-dev` is required for
`embedded-graphics-simulator` tests and examples):

```sh
cargo test --workspace --all-features
```

Run a simulator example from `crates/embedded-gui/examples/`:

```sh
cargo run -p embedded-gui --example dashboard_app --features std
```

Check `no_std` builds against embedded targets (CI checks `thumbv6m-none-eabi`,
`thumbv7em-none-eabihf`, `thumbv8m.main-none-eabihf`, and
`riscv32imac-unknown-none-elf`):

```sh
cargo check -p embedded-gui --lib --no-default-features --features libm --target thumbv7em-none-eabihf
```

Measure Cortex-M4F flash/RAM footprint with `size_harness`:

```sh
cargo build --manifest-path size_harness/Cargo.toml --target thumbv7em-none-eabihf --release
arm-none-eabi-size size_harness/target/thumbv7em-none-eabihf/release/size_harness
```

## Documentation

- [Platform Bring-Up Guide](docs/platform-bring-up-guide.md) — `DrawTarget`, framebuffer, DMA, and frame loop setup
- [Hardware Acceleration](docs/hardware-acceleration.md) — `Hardware2DAccelerator` and blitter dispatch (DMA2D, PXP, ESP32)
- [Memory Footprint](docs/memory-footprint.md) — `size_harness` measurements and budgeting
- [KDL GUI Codegen Guide](docs/kdl-gui-codegen-guide.md) — KDL screen syntax, layouts, and widget attributes
- [KDL Projects Workflow](docs/kdl-projects.md) — multi-screen projects and Studio-to-firmware flow
- [VSCode Workflow Guide](docs/vscode-editor-guide.md) — editor snippets and KDL workflow
- [Custom Fonts Abstraction](docs/custom-fonts-abstraction.md) — `BitmapFont`, `Font` trait, and `MonoFont` interop
- [Internationalization Guide](docs/i18n-localization-guide.md) — `TranslationTable`, `SparseBitmapFont`, and text shaping
- [Interaction Behavior Contract](docs/interaction-behavior-contract.md) — focus, event routing, and pointer semantics
- [Textarea Keybindings](docs/textarea-input-keybindings.md) — text input navigation and editing events
- [Animation Presets](docs/animation-presets.md) — easing and preset helpers in `embedded_gui::presets`
- [Transition Presets](docs/transition-presets.md) — screen transition presets and timing helpers
- [WebAssembly Demo](web_demo/README.md) — running `embedded-gui` in a browser via `wasm32-unknown-unknown`

## License

Dual-licensed under either of:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
