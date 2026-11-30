// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

// Example ShakeWM configuration ($XDG_CONFIG_HOME/ShakeWM/main.rhai)
// Rhai runs unsandboxed; custom layouts are defined as `fn layout_<name>(windows, area, gap)`.

fn layout_columns(windows, area, gap) {
    let n = windows.len();
    if n == 0 {
        return [];
    }
    let total_gap = gap * (n - 1);
    let col_w = (area.width - total_gap) / n;
    let out = [];
    for (win, i) in windows {
        out.push(#{
            window: win,
            x: area.x + i * (col_w + gap),
            y: area.y,
            width: col_w,
            height: area.height,
        });
    }
    out
}

#{
    default_layout: #{ kind: "master-stack" },
    outer_gap: 8,
    inner_gap: 8,
    master_ratio: 0.55,
    master_count: 1,
    bar: #{
        enabled: true,
        height: 28,
        background: 0xFF1A1B26,
        foreground: 0xFFC0CAF5,
        accent: 0xFF7AA2F7,
        font_family: "monospace",
        font_size: 13,
    },
    decoration: #{
        titlebar_enabled: true,
        titlebar_height: 24,
        border_width: 2,
        border_focused: 0xFF7AA2F7,
        border_unfocused: 0xFF414868,
        titlebar_text: 0xFFC0CAF5,
    },
    keybinds: #{
        "Mod4+Return": "spawn:xterm",
        "Mod4+Shift+q": "close",
        "Mod4+Shift+r": "reload",
        "Mod4+j": "focus:next",
        "Mod4+k": "focus:prev",
    },
}
