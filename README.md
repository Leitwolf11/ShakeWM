<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# ShakeWM

A fast, scriptable X11 tiling & reparenting window manager written in Rust, configured with Rhai, and controlled over Unix sockets via `shakectl`.

> ShakeWM is **not** a compositor — it focuses on rock-solid X11 window management, crisp 2D bar/titlebar rendering, zero-allocation layout calculations, and live Rhai hot-reloading.

## Features

- **Layouts:** Built-in Master-Stack, Dwindle, Floating, and user-defined custom layouts in Rhai.
- **Decorations:** Configurable borders, gaps, and reparenting titlebars.
- **Built-in Bar:** Software-rendered 2D status bar (`tiny-skia` + `cosmic-text`) configured from the same `main.rhai`.
- **Rhai Configuration & Hot-Reload:** `$XDG_CONFIG_HOME/ShakeWM/main.rhai` (fallback: `$HOME/.config/ShakeWM/main.rhai`) with rich `ariadne` error diagnostics and automatic fallback on reload failure.
- **IPC (`shakectl`):** Unix domain socket CLI for runtime queries and commands.
- **Standards:** Multi-monitor (`XRandR`), `xkbcommon` keyboard handling, EWMH & ICCCM compliance.

## Supported Platforms

| OS | Architectures | Mirror / Flake |
| --- | --- | --- |
| **NixOS** | `x86_64`, `aarch64` | Flake: `github:Leitwolf11/ShakeWM`<br>Cache: `https://leitwolf11.github.io/ShakeMirror-NixBinCache` |
| **Arch Linux** | `x86_64`, `aarch64` | `https://leitwolf11.github.io/ShakeMirror-ArchLinux/{x86_64,aarch64}` |
| **Void Linux** | `x86_64`, `aarch64` | `https://leitwolf11.github.io/ShakeMirror-VoidLinux` |

## License

Dual-licensed under `BSD-2-Clause OR ISC`. All commits require a Developer Certificate of Origin (`git commit -s`) and REUSE/SPDX headers. See [CONTRIBUTING.md](CONTRIBUTING.md).
