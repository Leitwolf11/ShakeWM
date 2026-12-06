<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# IPC Protocol & `shakectl`

`ShakeWM` exposes a Unix domain socket at `$XDG_RUNTIME_DIR/shakewm-<display>.sock` (fallback: `/tmp/shakewm-<display>.sock`).

## Wire Format

Each message is framed as:

```text
+-----------------------+-----------------------------------+
| u32 big-endian length | MessagePack payload (rmp-serde)   |
| (4 bytes, <= 1 MiB)   | named-field encoding              |
+-----------------------+-----------------------------------+
```

Connections are handled non-blockingly as individual `calloop` sources with a 2-second idle timeout so stalled clients never block X11 event processing.

## `shakectl` Commands

`shakectl` stays intentionally minimal; all runtime WM actions run through `dispatch` using Rhai:

```bash
shakectl ping
shakectl state [--json]
shakectl reload
shakectl dispatch '<Rhai code>'
shakectl completions <bash|zsh|fish|elvish|powershell|nushell>
shakectl quit
```

### `dispatch` Examples

```bash
shakectl dispatch 'layout("dwindle"); workspace(2)'
shakectl dispatch 'toggle_fullscreen()'
shakectl dispatch 'focus_monitor("next"); move_workspace(3)'
shakectl dispatch 'spawn("alacritty")'
shakectl dispatch 'close()'
```
