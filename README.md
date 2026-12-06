<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# ShakeWM

A fast, scriptable X11 tiling & reparenting window manager written in Rust, configured with unsandboxed Rhai, and controlled over Unix domain sockets (`MessagePack`) via `shakectl`.

> ShakeWM is **not** a compositor — it focuses on rock-solid X11 window management, crisp 2D bar/titlebar rendering (`shakebar`), bump-allocated layout calculation, and live Rhai hot-reloading.

## Features

- **Layouts:** Built-in Master-Stack, Dwindle, Floating, and user-defined custom layouts in Rhai (`fn layout_<name>(windows, area, gap)`).
- **Decorations:** Configurable borders, gaps, and reparenting titlebars rendered via `shakebar` (`tiny-skia` + `cosmic-text`).
- **Built-in Bar (`shakebar`):** Per-monitor 2D status bar with clickable workspace pills and optional Rhai `fn bar_status(state)` widget.
- **Rhai Configuration & Hot-Reload:** `$XDG_CONFIG_HOME/ShakeWM/main.rhai` (fallback: `$HOME/.config/ShakeWM/main.rhai`) with `ariadne` error diagnostics and automatic fallback on reload failure.
- **IPC (`shakectl`):** Minimal, non-blocking Unix domain socket + `MessagePack` CLI (`ping`, `state`, `reload`, `dispatch '<Rhai code>'`, `completions`, `quit`).
- **Standards:** Multi-monitor (`XRandR` with per-monitor workspaces & hotplug), `xkbcommon` keyboard handling, EWMH & ICCCM compliance.

## Installation

### Arch Linux (`x86_64`, `aarch64`)

```bash
curl -fsSL https://leitwolf11.github.io/ShakeMirror-ArchLinux/shakewm.gpg | sudo pacman-key --add -
sudo pacman-key --lsign-key 3F2A02DD2CFDF8943DF87BD72DBB94C30E5BF826
```

Add to `/etc/pacman.conf`:

```ini
[shakewm]
Server = https://leitwolf11.github.io/ShakeMirror-ArchLinux/$arch
```

```bash
sudo pacman -Syu shakewm
```

### Void Linux (`x86_64`, `aarch64`)

```bash
echo "repository=https://leitwolf11.github.io/ShakeMirror-VoidLinux" | sudo tee /etc/xbps.d/99-shakewm.conf
sudo xbps-install -S shakewm
```

Verify the RSA fingerprint matches `a6:b0:7e:7c:1b:64:57:d8:59:77:0f:83:ab:d9:98:89`.

### NixOS (`x86_64`, `aarch64`)

```nix
# flake.nix
{
  inputs.shakewm.url = "github:Leitwolf11/ShakeWM";

  outputs = { nixpkgs, shakewm, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        shakewm.nixosModules.default
        {
          services.xserver.windowManager.shakewm.enable = true;
          nix.settings = {
            extra-substituters = [ "https://leitwolf11.github.io/ShakeMirror-NixBinCache" ];
            extra-trusted-public-keys = [ "shakewm-cache-1:TwL4f+Yf/f5L7HJR7bg82O2RnAyXNYRAgByWShF3eXQ=" ];
          };
        }
      ];
    };
  };
}
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Configuration (`main.rhai`)](docs/CONFIGURATION.md)
- [IPC & `shakectl`](docs/IPC.md)
- [Roadmap (`SemVer 2.0.0`)](docs/ROADMAP.md)
- [Security Policy](SECURITY.md) | [Versioning](VERSIONING.md) | [Contributing](CONTRIBUTING.md)

## License

Dual-licensed under `BSD-2-Clause OR ISC`. All commits require a Developer Certificate of Origin (`git commit -s`) and REUSE/SPDX headers.
