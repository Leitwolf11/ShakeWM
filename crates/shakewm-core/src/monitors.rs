// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! `XRandR` multi-monitor discovery and hotplug helpers for `ShakeWM`.

use shakewm_protocol::{FocusDirection, MonitorInfo, Rect, WindowId};
use x11rb::protocol::randr::{self, ConnectionExt as RandrExt, NotifyMask};
use x11rb::rust_connection::RustConnection;

/// Subscribes to `XRandR` screen, CRTC, and output change notifications on `root`.
pub fn enable_randr_events(conn: &RustConnection, root: WindowId) {
    let mask = NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE;
    let _ = conn.randr_select_input(root, mask);
}

/// Discovers all active `XRandR` outputs on `root`, falling back to a single `"default"`
/// monitor matching `fallback_rect` when `XRandR` is unavailable or reports no active CRTCs.
pub fn discover_monitors(
    conn: &RustConnection,
    root: WindowId,
    fallback_rect: Rect,
) -> Vec<MonitorInfo> {
    let Some(resources) = conn
        .randr_get_screen_resources_current(root)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return vec![default_monitor(fallback_rect)];
    };

    let primary_output = conn
        .randr_get_output_primary(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.output);

    let mut monitors = Vec::new();
    for (idx, &output) in resources.outputs.iter().enumerate() {
        let Ok(info_cookie) = conn.randr_get_output_info(output, resources.config_timestamp) else {
            continue;
        };
        let Ok(info) = info_cookie.reply() else {
            continue;
        };
        if info.connection != randr::Connection::CONNECTED || info.crtc == 0 {
            continue;
        }
        let Ok(crtc_cookie) = conn.randr_get_crtc_info(info.crtc, resources.config_timestamp)
        else {
            continue;
        };
        let Ok(crtc) = crtc_cookie.reply() else {
            continue;
        };
        if crtc.width == 0 || crtc.height == 0 {
            continue;
        }

        let name = String::from_utf8_lossy(&info.name).into_owned();
        monitors.push(MonitorInfo {
            name,
            rect: Rect::new(
                i32::from(crtc.x),
                i32::from(crtc.y),
                u32::from(crtc.width),
                u32::from(crtc.height),
            ),
            primary: primary_output == Some(output),
            active_workspace: idx,
        });
    }

    if monitors.is_empty() {
        return vec![default_monitor(fallback_rect)];
    }

    // Ensure primary monitor comes first for deterministic indexing.
    monitors.sort_by(|a, b| {
        b.primary
            .cmp(&a.primary)
            .then_with(|| a.rect.x.cmp(&b.rect.x))
            .then_with(|| a.rect.y.cmp(&b.rect.y))
    });
    monitors
}

/// Computes the next or previous monitor index with wrap-around.
#[must_use]
pub const fn cycle_monitor_index(current: usize, count: usize, dir: FocusDirection) -> usize {
    if count <= 1 {
        return 0;
    }
    match dir {
        FocusDirection::Next => (current + 1) % count,
        FocusDirection::Prev => (current + count - 1) % count,
    }
}

fn default_monitor(rect: Rect) -> MonitorInfo {
    MonitorInfo {
        name: "default".to_owned(),
        rect,
        primary: true,
        active_workspace: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_monitor_indices_with_wraparound() {
        assert_eq!(cycle_monitor_index(0, 3, FocusDirection::Next), 1);
        assert_eq!(cycle_monitor_index(2, 3, FocusDirection::Next), 0);
        assert_eq!(cycle_monitor_index(0, 3, FocusDirection::Prev), 2);
        assert_eq!(cycle_monitor_index(0, 1, FocusDirection::Next), 0);
    }
}
