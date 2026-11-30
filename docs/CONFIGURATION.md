<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# Configuration (`main.rhai`)

`ShakeWM` loads its configuration from `$XDG_CONFIG_HOME/ShakeWM/main.rhai` (falling back to `$HOME/.config/ShakeWM/main.rhai`). Changes are automatically hot-reloaded via `notify`; syntax or schema errors are rendered with `ariadne` and `ShakeWM` retains the last valid configuration.

## Example

See [examples/main.rhai](../examples/main.rhai) for a complete working configuration.

## Custom Layouts

Define `fn layout_<name>(windows, area, gap)` in `main.rhai` returning an array of `#{ window, x, y, width, height }` maps. Activate it with `shakectl layout <name>` or `shakectl dispatch 'layout("<name>")'`.

## Dynamic Status Bar Widget

Define `fn bar_status(state)` in `main.rhai` returning a `String`. The `state` map exposes `version`, `active_workspace`, `workspace_count`, and `window_count`.

## `shakectl dispatch` Rhai Helpers

`shakectl dispatch '<Rhai code>'` evaluates unsandboxed Rhai with `state` in scope and all functions from `main.rhai` available, plus:
- `spawn(cmd)` — launch a shell command
- `workspace(idx)` / `move_workspace(idx)` — switch or move focused window
- `layout(name)` — switch layout (`master-stack`, `dwindle`, `floating`, or custom)
- `focus("next" | "prev")` — cycle focus
- `focus_monitor("next" | "prev")` / `move_monitor("next" | "prev")` — multi-monitor navigation
- `toggle_floating()` / `toggle_fullscreen()` — window state toggles
- `close()` / `reload()` / `quit()` — window and WM lifecycle
