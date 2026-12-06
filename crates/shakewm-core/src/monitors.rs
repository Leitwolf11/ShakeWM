// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! `XRandR` multi-monitor discovery, hotplug reconciliation, and workspace assignment.

use shakewm_protocol::{FocusDirection, MonitorInfo, Rect, WindowId, WorkspaceId};
use x11rb::protocol::randr::{self, ConnectionExt as RandrExt, NotifyMask};
use x11rb::rust_connection::RustConnection;

/// Result of assigning a workspace to a monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceSwitch {
    /// Target workspace was already active on this monitor; no change needed.
    NoChange,
    /// Two monitors swapped their currently visible workspaces (both remain mapped).
    Swapped {
        /// Other monitor index that participated in the swap.
        other_monitor: usize,
    },
    /// Active monitor replaced its visible workspace with a previously hidden one.
    Replaced {
        /// Workspace that became hidden and should be unmapped.
        hidden: WorkspaceId,
        /// Workspace that became visible and should be mapped.
        shown: WorkspaceId,
    },
}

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
    workspace_count: usize,
) -> Vec<MonitorInfo> {
    let ws_count = workspace_count.max(1);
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
    for &output in &resources.outputs {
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
            active_workspace: 0,
        });
    }

    if monitors.is_empty() {
        return vec![default_monitor(fallback_rect)];
    }

    // Ensure primary monitor comes first, then left-to-right / top-to-bottom.
    monitors.sort_by(|a, b| {
        b.primary
            .cmp(&a.primary)
            .then_with(|| a.rect.x.cmp(&b.rect.x))
            .then_with(|| a.rect.y.cmp(&b.rect.y))
    });
    assign_initial_workspaces(&mut monitors, ws_count);
    monitors
}

/// Assigns distinct initial workspace indices (`0`, `1`, ...) to each discovered monitor,
/// clamping within `workspace_count`.
pub fn assign_initial_workspaces(monitors: &mut [MonitorInfo], workspace_count: usize) {
    let ws_count = workspace_count.max(1);
    for (idx, mon) in monitors.iter_mut().enumerate() {
        mon.active_workspace = idx % ws_count;
    }
}

/// Preserves existing workspace assignments for monitors that remain connected across an
/// `XRandR` hotplug event and assigns unused workspaces to newly connected monitors.
pub fn reconcile_monitors(
    previous: &[MonitorInfo],
    discovered: &mut [MonitorInfo],
    workspace_count: usize,
) {
    let ws_count = workspace_count.max(1);
    let mut used = Vec::with_capacity(discovered.len());

    for mon in discovered.iter_mut() {
        if let Some(prev) = previous.iter().find(|p| p.name == mon.name)
            && prev.active_workspace < ws_count
            && !used.contains(&prev.active_workspace)
        {
            mon.active_workspace = prev.active_workspace;
            used.push(prev.active_workspace);
        } else {
            mon.active_workspace = usize::MAX;
        }
    }

    for mon in discovered.iter_mut() {
        if mon.active_workspace == usize::MAX {
            let next_free = (0..ws_count).find(|ws| !used.contains(ws)).unwrap_or(0);
            mon.active_workspace = next_free;
            used.push(next_free);
        }
    }
}

/// Assigns `target_ws` to `monitors[active_monitor]`.
///
/// If another monitor is currently displaying `target_ws`, the two monitors swap their active
/// workspaces so both remain visible without blanking either output.
pub fn assign_workspace_to_monitor(
    monitors: &mut [MonitorInfo],
    active_monitor: usize,
    target_ws: WorkspaceId,
) -> WorkspaceSwitch {
    let Some(current_ws) = monitors.get(active_monitor).map(|m| m.active_workspace) else {
        return WorkspaceSwitch::NoChange;
    };
    if current_ws == target_ws {
        return WorkspaceSwitch::NoChange;
    }

    if let Some(other_idx) = monitors
        .iter()
        .enumerate()
        .find(|&(idx, m)| idx != active_monitor && m.active_workspace == target_ws)
        .map(|(idx, _)| idx)
    {
        monitors[active_monitor].active_workspace = target_ws;
        monitors[other_idx].active_workspace = current_ws;
        return WorkspaceSwitch::Swapped {
            other_monitor: other_idx,
        };
    }

    monitors[active_monitor].active_workspace = target_ws;
    WorkspaceSwitch::Replaced {
        hidden: current_ws,
        shown: target_ws,
    }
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

    fn mk_mon(name: &str, x: i32, ws: WorkspaceId) -> MonitorInfo {
        MonitorInfo {
            name: name.to_owned(),
            rect: Rect::new(x, 0, 1920, 1080),
            primary: x == 0,
            active_workspace: ws,
        }
    }

    #[test]
    fn cycles_monitor_indices_with_wraparound() {
        assert_eq!(cycle_monitor_index(0, 3, FocusDirection::Next), 1);
        assert_eq!(cycle_monitor_index(2, 3, FocusDirection::Next), 0);
        assert_eq!(cycle_monitor_index(0, 3, FocusDirection::Prev), 2);
        assert_eq!(cycle_monitor_index(0, 1, FocusDirection::Next), 0);
    }

    #[test]
    fn switching_to_other_monitors_workspace_swaps_them() {
        let mut mons = vec![mk_mon("DP-1", 0, 0), mk_mon("HDMI-1", 1920, 1)];
        let outcome = assign_workspace_to_monitor(&mut mons, 0, 1);
        assert_eq!(outcome, WorkspaceSwitch::Swapped { other_monitor: 1 });
        assert_eq!(mons[0].active_workspace, 1);
        assert_eq!(mons[1].active_workspace, 0);
    }

    #[test]
    fn switching_to_hidden_workspace_replaces_active_monitor() {
        let mut mons = vec![mk_mon("DP-1", 0, 0), mk_mon("HDMI-1", 1920, 1)];
        let outcome = assign_workspace_to_monitor(&mut mons, 0, 4);
        assert_eq!(
            outcome,
            WorkspaceSwitch::Replaced {
                hidden: 0,
                shown: 4
            }
        );
        assert_eq!(mons[0].active_workspace, 4);
        assert_eq!(mons[1].active_workspace, 1);
    }

    #[test]
    fn reconcile_preserves_existing_and_assigns_free_workspace() {
        let prev = vec![mk_mon("DP-1", 0, 3)];
        let mut next = vec![mk_mon("DP-1", 0, 0), mk_mon("HDMI-1", 1920, 0)];
        reconcile_monitors(&prev, &mut next, 9);
        assert_eq!(next[0].active_workspace, 3);
        assert_eq!(next[1].active_workspace, 0);
    }
}
