<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# ShakeWM Roadmap (SemVer 2.0.0)

## v0.1.0 — Foundation & Core Skeleton
- Cargo workspace architecture (`protocol`, `layout`, `config`, `bar`, `core`, `shakewm`, `shakectl`).
- CI/CD, REUSE/SPDX, DCO, heavy Clippy, rustdoc, `cargo-audit`, `actionlint`, `zizmor`, Codecov, Codacy, Dependabot.
- Pure-Rust deterministic layout engine (Master-Stack, Dwindle, Floating) with `bump-scope`, `proptest`, `insta`, and `criterion`.
- Rhai configuration loader (`$XDG_CONFIG_HOME/ShakeWM/main.rhai`) with `ariadne` diagnostics and `notify` hot-reload watcher.
- Unix domain socket IPC server (`rustix` + `calloop`) and `shakectl` CLI.
- Basic X11 connection (`x11rb`), root window selection, window mapping/focus, and Xephyr smoke test.

## v0.2.0 — Keyboard, Mouse & Custom Rhai Layouts
- Full `xkbcommon` keymap & keybinding dispatch (keysym/modifier matching).
- Pointer bindings (move/resize floating windows, focus-follows-mouse).
- Custom layout callbacks written directly in `main.rhai` with safety fallback.
- Workspaces / tags and window rules.

## v0.3.0 — Reparenting Titlebars & Built-in Bar
- Reparenting frame windows with configurable titlebars, borders, and gaps.
- `tiny-skia` + `cosmic-text` 2D renderer blitting via `MIT-SHM` / `PutImage`.
- Built-in status bar configured from `main.rhai` (workspaces, active title, custom Rhai widgets).

## v0.4.0 — Multi-Monitor (XRandR) & Full EWMH / ICCCM
- Dynamic `XRandR` output discovery, hotplugging, and per-monitor workspaces.
- Complete EWMH (`_NET_WM_STATE_FULLSCREEN`, `_NET_ACTIVE_WINDOW`, struts, desktop lists) & ICCCM (`WM_DELETE_WINDOW`, `WM_TAKE_FOCUS`, size hints).

## v0.5.0 — Packaging & Mirror Automation
- Automated release pipeline publishing `x86_64` & `aarch64` artifacts to:
  - `Leitwolf11/ShakeMirror-ArchLinux`
  - `Leitwolf11/ShakeMirror-VoidLinux`
  - `Leitwolf11/ShakeMirror-NixBinCache`
- Verified NixOS module & flake (`github:Leitwolf11/ShakeWM`).

## v1.0.0 — Stable Release
- Frozen IPC protocol (`shakectl` v1) and stable Rhai configuration API.
- Full benchmark suite, stress tests, and zero-warning documentation.
