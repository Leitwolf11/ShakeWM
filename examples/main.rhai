// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

// Example ShakeWM configuration ($XDG_CONFIG_HOME/ShakeWM/main.rhai)
// Rhai runs unsandboxed; custom layouts are defined as `fn layout_<name>(windows, area, gap)`,
// and optional right-side bar text is produced by `fn bar_status(state)`.

fn bar_status(state) {
    "WS " + (state.active_workspace + 1) + "/" + state.workspace_count + " | " + state.window_count + " win"
}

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
    workspaces: ["1", "2", "3", "4", "5", "6", "7", "8", "9"],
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
        "Mod4+Shift+space": "toggle-floating",
        "Mod4+j": "focus:next",
        "Mod4+k": "focus:prev",
        "Mod4+1": "workspace:0",
        "Mod4+2": "workspace:1",
        "Mod4+3": "workspace:2",
        "Mod4+Shift+1": "move-workspace:0",
        "Mod4+Shift+2": "move-workspace:1",
        "Mod4+d": "layout:dwindle",
        "Mod4+m": "layout:master-stack",
        "Mod4+c": "layout:columns",
    },
    rules: [
        #{ class: "pavucontrol", floating: true },
        #{ title: "Picture-in-Picture", floating: true },
    ],
}
