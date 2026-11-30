<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# ShakeWM Architecture

`ShakeWM` is organized as a multi-crate Rust workspace separating pure logic (layout, config, protocol, 2D rendering) from the live X11 runtime:

```text
shakewm (binary) ──► shakewm-core (X11 + calloop + XRandR + EWMH/ICCCM + IPC)
                       ├── shakewm-protocol (MessagePack framing + shared types)
                       ├── shakewm-layout   (bump-scope MasterStack / Dwindle / Floating)
                       ├── shakewm-config   (unsandboxed Rhai + ariadne + notify)
                       └── shakebar         (tiny-skia + cosmic-text 2D renderer)
shakectl (binary) ─► shakewm-protocol + rustix Unix socket client
```

## Key Subsystems

- **Event Loop (`calloop`):** Single-threaded, low-latency loop multiplexing the non-blocking Unix domain socket listener, per-client non-blocking IPC sources (with a 2-second timeout), X11 event polling, and `notify` hot-reload triggers.
- **Layout Engine (`shakewm-layout`):** Pure, deterministic geometry solver backed by `bump-scope` to avoid per-relayout heap churn; verified with `proptest` invariants, `insta` snapshots, and `criterion` benchmarks.
- **2D Rendering (`shakebar`):** Pure-Rust software rendering (`tiny-skia` + `cosmic-text`) exported as BGRA8888 buffers blitted to X11 bar and reparenting titlebar windows via `PutImage`.
- **Multi-Monitor & Standards (`shakewm-core`):** `XRandR` output discovery/hotplug, EWMH (`_NET_*`) root/window state synchronization, and ICCCM (`WM_DELETE_WINDOW`, `WM_NORMAL_HINTS`) compliance.
