# mousekit

A small Windows utility written in Rust that adds mouse button chords, axis lock
and a hold-to-slow key. It has a settings window and lives in the system tray.

## Features

| Input | Action |
|---|---|
| Hold right, click left | Open the window switcher (Ctrl+Alt+Tab), then click a window |
| Hold right, scroll up / down | Previous / next virtual desktop (direction can be reversed) |
| Hold the slow key (default: Right Ctrl) | Lower the pointer speed until released |
| Ctrl+Alt+H / Ctrl+Alt+V | Toggle horizontal / vertical axis lock |
| Ctrl+Alt+Q | Quit |
| Close the settings window | Hide to the tray |
| Left-click / right-click the tray icon | Open settings / show the Open settings and Quit menu |

Chords are cancelled, and the right button behaves normally, if it is held longer than the timeout or moved further than the movement limit. Starting a second copy reopens the running one.

## Settings

| Setting | Default | Range |
|---|---|---|
| Slow key | Right Ctrl | Left/Right Ctrl, Right Alt, Right Shift, Caps Lock, Scroll Lock |
| Pointer speed while slowed | 3 | 1–10 (Windows pointer speed scale) |
| Chord timeout | 500 ms | 100–2000 ms |
| Chord movement limit | 10 px | 1–100 px |
| Window switcher chord | On | On / off |
| Virtual desktop chord | On | On / off |
| Reverse scroll direction | Off | On / off |
| Axis lock hotkey letters | H, V | A–Z except Q |
| Run as administrator | Off | On / off |

Settings are saved to `mousekit.cfg` next to the executable.

## Tech stack

Language: Rust (2021 edition).

| Library | Version | Used for |
|---|---|---|
| [eframe](https://crates.io/crates/eframe) | 0.38.0 | Application framework for the settings window (`glow` and `default_fonts` features) |
| [egui](https://crates.io/crates/egui) | 0.38.0 | Immediate-mode GUI, via eframe |
| [winit](https://crates.io/crates/winit) | 0.30.13 | Windowing and events, via eframe |
| [glow](https://crates.io/crates/glow) | 0.17.0 | OpenGL rendering, via eframe |
| [glutin](https://crates.io/crates/glutin) | 0.32.3 | OpenGL context creation, via eframe |
| [raw-window-handle](https://crates.io/crates/raw-window-handle) | 0.6.2 | Getting the native window handle for hide/show |
| [windows-sys](https://crates.io/crates/windows-sys) | 0.59.0 | Win32 API bindings |

`Cargo.lock` records the full dependency tree.

Windows APIs used:

- `WH_MOUSE_LL` low-level mouse hook for chords and axis lock
- `SendInput` for the injected clicks and keyboard shortcuts
- `SystemParametersInfoW` for the temporary pointer speed
- `GetAsyncKeyState` with a 10 ms timer for the slow key
- `RegisterHotKey` for the Ctrl+Alt shortcuts
- `Shell_NotifyIconW` for the tray icon
- A named mutex for single-instance behaviour

## Project layout

```
src/
  main.rs   hooks, chord state machine, slow key, hotkeys
  gui.rs    settings window and config file
  tray.rs   tray icon, menu and single-instance check
```

## Building

You need Rust 1.95 or newer, installed with [rustup](https://rustup.rs).

### On Windows

The default MSVC toolchain also needs the Visual Studio Build Tools with the
"Desktop development with C++" workload.

If you prefer clicking through:

Download Build Tools for Visual Studio from
visualstudio.microsoft.com/downloads, under the tools section. Run it, and on
the Workloads tab tick Desktop development with C++. Keep the default components
(MSVC compiler and Windows SDK) and click Install. It can be all be done with
the following PowerShell command as well. If you already have Visual Studio or
Build Tools, open Visual Studio Installer, click Modify and tick the same
workload.

```powershell
winget install --id Microsoft.VisualStudio.BuildTools --exact --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

```powershell
cargo build --release
```

The executable is written to `target\release\mousekit.exe`.

### Cross-compiling from Linux

On Ubuntu or Debian:

```bash
sudo apt install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

The executable is written to `target/x86_64-pc-windows-gnu/release/mousekit.exe`.

## Limitations

- Chords and axis lock do not work over elevated (administrator) windows unless
  **Run as administrator** is on. Turning it on restarts mousekit through a UAC
  prompt, and each later start prompts again. If you refuse the prompt at
  startup, mousekit runs without elevation. After turning it off, quit and start
  mousekit again to drop elevation.
- Axis lock may not affect games that read raw mouse input.
- The slow key keeps its normal function, so Caps Lock and Scroll Lock still
  toggle.
- If the app is force-closed while the slow key is held, the pointer may stay
  slow. Reset it in Windows mouse settings or sign out and back in. The Windows
  default pointer speed is 10 on a scale of 1–20 (Settings > Bluetooth & devices
  > Mouse).
- Antivirus or SmartScreen may flag an unsigned program that uses input hooks.

## Disclosure

This project was built by **Claude**, an AI model made by Anthropic, under human
supervision. The human set the requirements, tested builds on Windows and
reported problems; Claude wrote the code and documentation and cross-compiled
the builds. Claude could not run the program on Windows itself, and there are no
automated tests. Review the source before relying on it.

## License

MouseKit is released under the [Unlicense](LICENSE), placing it in the public
domain where possible. You are free to use, modify, and redistribute it for any
purpose. It is provided "as is", without warranty; see the license for details.
