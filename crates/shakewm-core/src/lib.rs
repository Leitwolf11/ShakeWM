// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! Core X11 window manager runtime for `ShakeWM`.
//!
//! Coordinates the `calloop` event loop, `x11rb` X11 connection, `xkbcommon` keyboard
//! bindings, pointer move/resize drags, multi-workspace management, window rules,
//! `rustix` Unix domain socket IPC server, `shakebar` 2D status bar rendering, and
//! `shakewm-config` Rhai hot-reloading.

pub mod ewmh;
pub mod keybinds;
pub mod monitors;

use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use ewmh::{EwmhState, Strut, apply_struts};
use keybinds::{Action, KeybindTable, parse_action};
use monitors::{cycle_monitor_index, discover_monitors, enable_randr_events};
use rustc_hash::{FxHashMap, FxHashSet};
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, accept_with,
    bind, listen, recv, send, socket_with,
};
use shakebar::{BarContent, BarRenderer};
use shakewm_config::{ConfigWatcher, LoadedConfig, default_config_path, load_from_path};
use shakewm_layout::{LayoutEngine, LayoutParams};
use shakewm_protocol::{
    FocusDirection, IpcRequest, IpcResponse, LayoutKind, MonitorInfo, Rect, WindowId,
    WmStateSnapshot, WorkspaceId, default_socket_path, encode_frame, try_decode_frame,
};
use thiserror::Error;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ButtonIndex, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt,
    CreateGCAux, CreateWindowAux, EventMask, GrabMode, ImageFormat, InputFocus, ModMask, PropMode,
    StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use xkbcommon::xkb;

/// Errors returned by the `ShakeWM` core runtime.
#[derive(Debug, Error)]
pub enum WmError {
    /// Failed to connect to the X11 display server.
    #[error("X11 connection error: {0}")]
    X11Connect(#[from] x11rb::errors::ConnectError),
    /// X11 protocol request failed.
    #[error("X11 protocol error: {0}")]
    X11Connection(#[from] x11rb::errors::ConnectionError),
    /// X11 server returned a protocol reply error (for instance, another WM is already active).
    #[error("X11 reply error (is another window manager already running?): {0}")]
    X11Reply(#[from] x11rb::errors::ReplyError),
    /// X11 resource ID allocation failed.
    #[error("X11 reply-or-id error: {0}")]
    X11ReplyOrId(#[from] x11rb::errors::ReplyOrIdError),
    /// Unix socket or OS syscall error via `rustix`.
    #[error("OS syscall error: {0}")]
    Os(#[from] rustix::io::Errno),
    /// `calloop` event loop error.
    #[error("event loop error: {0}")]
    EventLoop(#[from] calloop::Error),
    /// Failed to initialize `xkbcommon` keymap.
    #[error("failed to initialize xkbcommon keymap")]
    XkbInit,
}

/// Startup options for [`ShakeWm`].
#[derive(Debug, Clone)]
pub struct WmOptions {
    /// Optional X11 `DISPLAY` override (defaults to `$DISPLAY`).
    pub display: Option<String>,
    /// Optional path to `main.rhai` (defaults to `$XDG_CONFIG_HOME/ShakeWM/main.rhai`).
    pub config_path: Option<PathBuf>,
    /// Optional IPC Unix socket path override.
    pub socket_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    Resize,
}

#[derive(Debug, Clone, Copy)]
struct PointerDrag {
    window: WindowId,
    kind: DragKind,
    start_root_x: i32,
    start_root_y: i32,
    start_rect: Rect,
}

#[derive(Debug, Clone, Copy)]
struct FrameInfo {
    frame: WindowId,
    gc: u32,
    width: u32,
}

#[derive(Debug)]
struct WorkspaceState {
    layout: LayoutKind,
    windows: Vec<WindowId>,
    floating: FxHashSet<WindowId>,
    floating_rects: FxHashMap<WindowId, Rect>,
    focused: Option<WindowId>,
    fullscreen: Option<WindowId>,
}

impl WorkspaceState {
    fn new(layout: LayoutKind) -> Self {
        Self {
            layout,
            windows: Vec::new(),
            floating: FxHashSet::default(),
            floating_rects: FxHashMap::default(),
            focused: None,
            fullscreen: None,
        }
    }

    fn tiled_windows(&self) -> Vec<WindowId> {
        self.windows
            .iter()
            .copied()
            .filter(|w| !self.floating.contains(w))
            .collect()
    }
}

struct RuntimeState {
    conn: RustConnection,
    screen_num: usize,
    root: WindowId,
    screen_rect: Rect,
    ewmh: EwmhState,
    monitors: Vec<MonitorInfo>,
    active_monitor: usize,
    dock_struts: FxHashMap<WindowId, Strut>,
    bar_window: Option<WindowId>,
    bar_gc: Option<u32>,
    bar_renderer: BarRenderer,
    config_path: PathBuf,
    loaded: LoadedConfig,
    watcher: Option<ConfigWatcher>,
    layout_engine: LayoutEngine,
    workspaces: Vec<WorkspaceState>,
    active_workspace: WorkspaceId,
    window_titles: FxHashMap<WindowId, String>,
    frames: FxHashMap<WindowId, FrameInfo>,
    frame_to_client: FxHashMap<WindowId, WindowId>,
    xkb_keymap: xkb::Keymap,
    xkb_state: xkb::State,
    keybinds: KeybindTable,
    drag: Option<PointerDrag>,
    should_quit: bool,
}

impl RuntimeState {
    fn current_ws(&self) -> &WorkspaceState {
        &self.workspaces[self.active_workspace]
    }

    fn current_ws_mut(&mut self) -> &mut WorkspaceState {
        &mut self.workspaces[self.active_workspace]
    }

    fn active_monitor_rect(&self) -> Rect {
        self.monitors
            .get(self.active_monitor)
            .map_or(self.screen_rect, |m| m.rect)
    }

    fn work_area(&self) -> Rect {
        let mon = self.active_monitor_rect();
        let mut struts: Vec<Strut> = self.dock_struts.values().copied().collect();
        if self.loaded.config.bar.enabled && self.current_ws().fullscreen.is_none() {
            struts.push(Strut {
                top: self.loaded.config.bar.height,
                ..Strut::default()
            });
        }
        apply_struts(mon, &struts)
    }

    fn relayout(&mut self) {
        #[cfg(feature = "tracy")]
        let _span = tracy_client::span!("relayout");

        if let Some(fs_win) = self.current_ws().fullscreen {
            let mon = self.active_monitor_rect();
            if let Some(bar_win) = self.bar_window {
                let _ = self.conn.unmap_window(bar_win);
            }
            self.apply_fullscreen_geometry(fs_win, mon);
            self.sync_ewmh();
            let _ = self.conn.flush();
            return;
        }

        let work_area = self.work_area();
        let params = LayoutParams {
            work_area,
            outer_gap: self.loaded.config.outer_gap,
            inner_gap: self.loaded.config.inner_gap,
            master_ratio: self.loaded.config.master_ratio,
            master_count: self.loaded.config.master_count,
        };

        let ws = &self.workspaces[self.active_workspace];
        let tiled = ws.tiled_windows();
        let layout = ws.layout.clone();
        let focused = ws.focused;
        let floating_list: Vec<(WindowId, Rect)> = ws
            .windows
            .iter()
            .copied()
            .filter(|w| ws.floating.contains(w))
            .map(|w| {
                let rect = ws
                    .floating_rects
                    .get(&w)
                    .copied()
                    .unwrap_or_else(|| default_floating_rect(work_area));
                (w, rect)
            })
            .collect();

        let placements = self
            .layout_engine
            .arrange(&layout, &tiled, params, Some(&self.loaded));

        let border = self.loaded.config.decoration.border_width;
        for placement in placements {
            self.apply_window_geometry(placement.window, placement.rect, border, focused);
        }

        for (win, rect) in floating_list {
            self.apply_window_geometry(win, rect, border, focused);
            let target = self.map_target(win);
            let _ = self.conn.configure_window(
                target,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            );
        }

        self.sync_ewmh();
        self.redraw_bar();
        let _ = self.conn.flush();
    }

    fn apply_fullscreen_geometry(&self, win: WindowId, mon: Rect) {
        if let Some(frame_info) = self.frames.get(&win) {
            let _ = self.conn.configure_window(
                frame_info.frame,
                &ConfigureWindowAux::new()
                    .x(mon.x)
                    .y(mon.y)
                    .width(mon.width)
                    .height(mon.height)
                    .border_width(0)
                    .stack_mode(StackMode::ABOVE),
            );
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .x(0)
                    .y(0)
                    .width(mon.width)
                    .height(mon.height)
                    .border_width(0),
            );
        } else {
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .x(mon.x)
                    .y(mon.y)
                    .width(mon.width)
                    .height(mon.height)
                    .border_width(0)
                    .stack_mode(StackMode::ABOVE),
            );
        }
    }

    fn sync_ewmh(&self) {
        let all_clients: Vec<WindowId> = self
            .workspaces
            .iter()
            .flat_map(|ws| ws.windows.iter().copied())
            .collect();
        self.ewmh
            .update_client_list(&self.conn, self.root, &all_clients);
        self.ewmh
            .update_active_window(&self.conn, self.root, self.current_ws().focused);
        self.ewmh
            .update_current_desktop(&self.conn, self.root, self.active_workspace);
    }

    fn snapshot(&self) -> WmStateSnapshot {
        let ws = self.current_ws();
        let mut floating: Vec<WindowId> = ws.floating.iter().copied().collect();
        floating.sort_unstable();
        WmStateSnapshot {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            active_monitor: self.active_monitor,
            monitors: self.monitors.clone(),
            active_workspace: self.active_workspace,
            workspace_count: self.workspaces.len(),
            layout: ws.layout.clone(),
            focused_window: ws.focused,
            fullscreen_window: ws.fullscreen,
            managed_windows: ws.windows.clone(),
            floating_windows: floating,
            screen: self.active_monitor_rect(),
        }
    }

    fn apply_window_geometry(
        &mut self,
        win: WindowId,
        rect: Rect,
        border: u32,
        focused: Option<WindowId>,
    ) {
        let w = rect.width.saturating_sub(border * 2).max(1);
        let h = rect.height.saturating_sub(border * 2).max(1);
        let color = if focused == Some(win) {
            self.loaded.config.decoration.border_focused
        } else {
            self.loaded.config.decoration.border_unfocused
        };

        if let Some(frame_info) = self.frames.get_mut(&win) {
            let tb_h = self.loaded.config.decoration.titlebar_height;
            frame_info.width = w;
            let frame_id = frame_info.frame;
            let _ = self.conn.configure_window(
                frame_id,
                &ConfigureWindowAux::new()
                    .x(rect.x)
                    .y(rect.y)
                    .width(w)
                    .height(h)
                    .border_width(border),
            );
            let _ = self.conn.change_window_attributes(
                frame_id,
                &ChangeWindowAttributesAux::new().border_pixel(color & 0x00FF_FFFF),
            );
            let client_h = h.saturating_sub(tb_h).max(1);
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .x(0)
                    .y(tb_h.cast_signed())
                    .width(w)
                    .height(client_h)
                    .border_width(0),
            );
            self.redraw_titlebar(win);
        } else {
            let aux = ConfigureWindowAux::new()
                .x(rect.x)
                .y(rect.y)
                .width(w)
                .height(h)
                .border_width(border);
            let _ = self.conn.configure_window(win, &aux);
            let _ = self.conn.change_window_attributes(
                win,
                &ChangeWindowAttributesAux::new().border_pixel(color & 0x00FF_FFFF),
            );
        }
    }

    fn redraw_titlebar(&mut self, client: WindowId) {
        let Some(&frame_info) = self.frames.get(&client) else {
            return;
        };
        let title = self
            .window_titles
            .get(&client)
            .map_or("Window", String::as_str);
        let focused = self.current_ws().focused == Some(client);
        let Some(surface) = self.bar_renderer.render_titlebar(
            frame_info.width,
            title,
            focused,
            &self.loaded.config.decoration,
        ) else {
            return;
        };
        let depth = self.conn.setup().roots[self.screen_num].root_depth;
        let width = u16::try_from(surface.width).unwrap_or(u16::MAX);
        let height = u16::try_from(surface.height).unwrap_or(u16::MAX);
        let _ = self.conn.put_image(
            ImageFormat::Z_PIXMAP,
            frame_info.frame,
            frame_info.gc,
            width,
            height,
            0,
            0,
            0,
            depth,
            &surface.bgra,
        );
    }

    fn ensure_frame(&mut self, client: WindowId) {
        if !self.loaded.config.decoration.titlebar_enabled || self.frames.contains_key(&client) {
            return;
        }
        let Ok(frame) = self.conn.generate_id() else {
            return;
        };
        let Ok(gc) = self.conn.generate_id() else {
            return;
        };
        let screen = &self.conn.setup().roots[self.screen_num];
        let aux = CreateWindowAux::new()
            .background_pixel(screen.black_pixel)
            .event_mask(
                EventMask::SUBSTRUCTURE_REDIRECT
                    | EventMask::SUBSTRUCTURE_NOTIFY
                    | EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::ENTER_WINDOW,
            );
        if self
            .conn
            .create_window(
                screen.root_depth,
                frame,
                self.root,
                0,
                0,
                100,
                100,
                0,
                WindowClass::INPUT_OUTPUT,
                screen.root_visual,
                &aux,
            )
            .is_err()
        {
            return;
        }
        let _ = self.conn.create_gc(gc, frame, &CreateGCAux::new());
        let tb_h = i16::try_from(self.loaded.config.decoration.titlebar_height).unwrap_or(24);
        let _ = self.conn.reparent_window(client, frame, 0, tb_h);
        self.frames.insert(
            client,
            FrameInfo {
                frame,
                gc,
                width: 100,
            },
        );
        self.frame_to_client.insert(frame, client);
    }

    fn destroy_frame(&mut self, client: WindowId) {
        if let Some(info) = self.frames.remove(&client) {
            self.frame_to_client.remove(&info.frame);
            let _ = self.conn.free_gc(info.gc);
            let _ = self.conn.destroy_window(info.frame);
        }
    }

    fn unframe_all_on_exit(&mut self) {
        let pairs: Vec<(WindowId, FrameInfo)> = self.frames.drain().collect();
        self.frame_to_client.clear();
        for (client, info) in pairs {
            let _ = self.conn.reparent_window(client, self.root, 0, 0);
            let _ = self.conn.free_gc(info.gc);
            let _ = self.conn.destroy_window(info.frame);
        }
        let _ = self.conn.flush();
    }

    fn map_target(&self, client: WindowId) -> WindowId {
        self.frames.get(&client).map_or(client, |f| f.frame)
    }

    fn redraw_bar(&mut self) {
        let (Some(bar_win), Some(gc)) = (self.bar_window, self.bar_gc) else {
            return;
        };
        if !self.loaded.config.bar.enabled {
            let _ = self.conn.unmap_window(bar_win);
            return;
        }
        let _ = self.conn.map_window(bar_win);

        let ws = &self.workspaces[self.active_workspace];
        let layout_label = match &ws.layout {
            LayoutKind::MasterStack => "[M-S]",
            LayoutKind::Dwindle => "[DWN]",
            LayoutKind::Floating => "[FLT]",
            LayoutKind::Custom(name) => name.as_str(),
        };
        let focused_title = ws
            .focused
            .and_then(|w| self.window_titles.get(&w))
            .map_or("ShakeWM", String::as_str);

        let snapshot = self.snapshot();
        let dynamic_status = self
            .loaded
            .eval_bar_status(&snapshot)
            .unwrap_or_else(|| concat!("ShakeWM v", env!("CARGO_PKG_VERSION")).to_owned());

        let ws_labels: Vec<&str> = self
            .loaded
            .config
            .workspaces
            .iter()
            .map(String::as_str)
            .collect();
        let content = BarContent {
            workspaces: &ws_labels,
            active_workspace: self.active_workspace,
            layout_name: layout_label,
            focused_title,
            status_text: &dynamic_status,
        };

        let Some(surface) =
            self.bar_renderer
                .render_bar(self.screen_rect.width, &self.loaded.config.bar, &content)
        else {
            return;
        };

        let depth = self.conn.setup().roots[self.screen_num].root_depth;
        let width = u16::try_from(surface.width).unwrap_or(u16::MAX);
        let height = u16::try_from(surface.height).unwrap_or(u16::MAX);
        let _ = self.conn.put_image(
            ImageFormat::Z_PIXMAP,
            bar_win,
            gc,
            width,
            height,
            0,
            0,
            0,
            depth,
            &surface.bgra,
        );
    }

    fn focus_window(&mut self, win: WindowId) {
        self.current_ws_mut().focused = Some(win);
        let _ = self
            .conn
            .set_input_focus(InputFocus::POINTER_ROOT, win, x11rb::CURRENT_TIME);
        self.relayout();
    }

    fn cycle_focus(&mut self, dir: FocusDirection) {
        let ws = self.current_ws();
        if ws.windows.is_empty() {
            return;
        }
        let next_idx = ws
            .focused
            .and_then(|f| ws.windows.iter().position(|&w| w == f))
            .map_or(0, |idx| match dir {
                FocusDirection::Next => (idx + 1) % ws.windows.len(),
                FocusDirection::Prev => (idx + ws.windows.len() - 1) % ws.windows.len(),
            });
        let target = ws.windows[next_idx];
        self.focus_window(target);
    }

    fn switch_workspace(&mut self, target: WorkspaceId) {
        if target >= self.workspaces.len() || target == self.active_workspace {
            return;
        }
        let old_wins: Vec<WindowId> = self.workspaces[self.active_workspace]
            .windows
            .iter()
            .map(|&w| self.map_target(w))
            .collect();
        for win in old_wins {
            let _ = self.conn.unmap_window(win);
        }
        self.active_workspace = target;
        let new_wins: Vec<WindowId> = self.workspaces[self.active_workspace]
            .windows
            .iter()
            .map(|&w| self.map_target(w))
            .collect();
        for win in new_wins {
            let _ = self.conn.map_window(win);
        }
        if let Some(focused) = self.workspaces[self.active_workspace].focused {
            let _ =
                self.conn
                    .set_input_focus(InputFocus::POINTER_ROOT, focused, x11rb::CURRENT_TIME);
        }
        self.relayout();
    }

    fn move_focused_to_workspace(&mut self, target: WorkspaceId) {
        if target >= self.workspaces.len() || target == self.active_workspace {
            return;
        }
        let Some(win) = self.current_ws().focused else {
            return;
        };
        let was_floating = self.current_ws_mut().floating.remove(&win);
        let saved_rect = self.current_ws_mut().floating_rects.remove(&win);
        if let Some(pos) = self.current_ws().windows.iter().position(|&w| w == win) {
            self.current_ws_mut().windows.remove(pos);
        }
        self.current_ws_mut().focused = self.current_ws().windows.last().copied();
        let target_win = self.map_target(win);
        let _ = self.conn.unmap_window(target_win);

        let dst = &mut self.workspaces[target];
        if !dst.windows.contains(&win) {
            dst.windows.push(win);
        }
        if was_floating {
            dst.floating.insert(win);
            if let Some(rect) = saved_rect {
                dst.floating_rects.insert(win, rect);
            }
        }
        dst.focused = Some(win);
        self.relayout();
    }

    fn toggle_floating(&mut self) {
        let work_area = self.work_area();
        let ws = self.current_ws_mut();
        let Some(win) = ws.focused else {
            return;
        };
        if !ws.floating.remove(&win) {
            ws.floating.insert(win);
            ws.floating_rects
                .entry(win)
                .or_insert_with(|| default_floating_rect(work_area));
        }
        self.relayout();
    }

    fn toggle_fullscreen(&mut self, target: Option<WindowId>) {
        let Some(win) = target.or_else(|| self.current_ws().focused) else {
            return;
        };
        let now_fs = if self.current_ws().fullscreen == Some(win) {
            self.current_ws_mut().fullscreen = None;
            false
        } else {
            if let Some(prev) = self.current_ws().fullscreen {
                self.ewmh.set_fullscreen_state(&self.conn, prev, false);
            }
            self.current_ws_mut().fullscreen = Some(win);
            true
        };
        self.ewmh.set_fullscreen_state(&self.conn, win, now_fs);
        self.relayout();
    }

    fn focus_monitor(&mut self, dir: FocusDirection) {
        let next = cycle_monitor_index(self.active_monitor, self.monitors.len(), dir);
        if next == self.active_monitor {
            return;
        }
        self.active_monitor = next;
        if let Some(bar_win) = self.bar_window {
            let mon = self.active_monitor_rect();
            let _ = self.conn.configure_window(
                bar_win,
                &ConfigureWindowAux::new()
                    .x(mon.x)
                    .y(mon.y)
                    .width(mon.width)
                    .height(self.loaded.config.bar.height),
            );
        }
        if let Some(mon_ws) = self.monitors.get(next).map(|m| m.active_workspace)
            && mon_ws < self.workspaces.len()
        {
            self.switch_workspace(mon_ws);
            return;
        }
        self.relayout();
    }

    fn move_focused_to_monitor(&mut self, dir: FocusDirection) {
        let next = cycle_monitor_index(self.active_monitor, self.monitors.len(), dir);
        if next == self.active_monitor {
            return;
        }
        if let Some(target_ws) = self.monitors.get(next).map(|m| m.active_workspace)
            && target_ws < self.workspaces.len()
        {
            self.move_focused_to_workspace(target_ws);
        }
    }

    fn close_window(&self, win: WindowId) {
        if !self.ewmh.try_send_delete_window(&self.conn, win) {
            let _ = self.conn.destroy_window(win);
        }
        let _ = self.conn.flush();
    }

    fn refresh_monitors(&mut self) {
        self.monitors = discover_monitors(&self.conn, self.root, self.screen_rect);
        if self.active_monitor >= self.monitors.len() {
            self.active_monitor = 0;
        }
        if let Some(bar_win) = self.bar_window {
            let mon = self.active_monitor_rect();
            let _ = self.conn.configure_window(
                bar_win,
                &ConfigureWindowAux::new()
                    .x(mon.x)
                    .y(mon.y)
                    .width(mon.width)
                    .height(self.loaded.config.bar.height),
            );
        }
        self.relayout();
    }

    fn dispatch_action(&mut self, action: Action) {
        match action {
            Action::Spawn(cmd) => spawn_command(&cmd),
            Action::Close => {
                if let Some(win) = self.current_ws().focused {
                    self.close_window(win);
                }
            }
            Action::Reload => {
                let _ = self.reload_config();
            }
            Action::Focus(dir) => self.cycle_focus(dir),
            Action::SwitchWorkspace(ws) => self.switch_workspace(ws),
            Action::MoveToWorkspace(ws) => self.move_focused_to_workspace(ws),
            Action::SetLayout(layout) => {
                self.current_ws_mut().layout = layout;
                self.relayout();
            }
            Action::ToggleFloating => self.toggle_floating(),
            Action::ToggleFullscreen => self.toggle_fullscreen(None),
            Action::FocusMonitor(dir) => self.focus_monitor(dir),
            Action::MoveToMonitor(dir) => self.move_focused_to_monitor(dir),
            Action::Quit => self.should_quit = true,
        }
    }

    fn reload_config(&mut self) -> Result<(), String> {
        match load_from_path(&self.config_path) {
            Ok(loaded) => {
                let target_ws_count = loaded.config.workspaces.len().max(1);
                while self.workspaces.len() < target_ws_count {
                    self.workspaces
                        .push(WorkspaceState::new(loaded.config.default_layout.clone()));
                }
                self.keybinds = KeybindTable::from_config(&loaded.config.keybinds);
                self.keybinds
                    .grab_all(&self.conn, self.root, &self.xkb_keymap);
                self.current_ws_mut().layout = loaded.config.default_layout.clone();
                self.loaded = loaded;
                tracing::info!(path = %self.config_path.display(), "reloaded main.rhai");
                self.relayout();
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string();
                tracing::error!("config reload failed (keeping last good config):\n{msg}");
                Err(msg)
            }
        }
    }

    fn manage_window(&mut self, win: WindowId) {
        if self.ewmh.is_dock_window(&self.conn, win) {
            let _ = self.conn.map_window(win);
            if let Some(strut) = self.ewmh.read_strut(&self.conn, win) {
                self.dock_struts.insert(win, strut);
            }
            self.relayout();
            return;
        }

        let title = self.ewmh.read_window_title(&self.conn, win);
        let class = read_string_property(&self.conn, win, AtomEnum::WM_CLASS);
        if !title.is_empty() {
            self.window_titles.insert(win, title.clone());
        }

        let mut target_ws = self.active_workspace;
        let mut should_float = self.ewmh.is_floating_window_type(&self.conn, win);
        for rule in &self.loaded.config.rules {
            if rule.matches(&class, &title) {
                if let Some(ws_idx) = rule.workspace
                    && ws_idx < self.workspaces.len()
                {
                    target_ws = ws_idx;
                }
                if let Some(f) = rule.floating {
                    should_float = f;
                }
            }
        }

        let _ = self.conn.change_window_attributes(
            win,
            &ChangeWindowAttributesAux::new()
                .event_mask(EventMask::ENTER_WINDOW | EventMask::PROPERTY_CHANGE),
        );

        let work_area = self.work_area();
        let ws = &mut self.workspaces[target_ws];
        if !ws.windows.contains(&win) {
            ws.windows.push(win);
        }
        if should_float {
            ws.floating.insert(win);
            ws.floating_rects
                .entry(win)
                .or_insert_with(|| default_floating_rect(work_area));
        }

        self.ensure_frame(win);

        if target_ws == self.active_workspace {
            if let Some(frame_info) = self.frames.get(&win) {
                let _ = self.conn.map_window(frame_info.frame);
            }
            let _ = self.conn.map_window(win);
            self.focus_window(win);
        } else {
            self.workspaces[target_ws].focused = Some(win);
            self.redraw_bar();
            let _ = self.conn.flush();
        }
    }

    fn remove_window(&mut self, win: WindowId) {
        if self.dock_struts.remove(&win).is_some() {
            self.relayout();
            return;
        }
        self.destroy_frame(win);
        let mut changed_active = false;
        for (idx, ws) in self.workspaces.iter_mut().enumerate() {
            if let Some(pos) = ws.windows.iter().position(|&w| w == win) {
                ws.windows.remove(pos);
                ws.floating.remove(&win);
                ws.floating_rects.remove(&win);
                if ws.fullscreen == Some(win) {
                    ws.fullscreen = None;
                }
                if ws.focused == Some(win) {
                    ws.focused = ws.windows.last().copied();
                }
                if idx == self.active_workspace {
                    changed_active = true;
                }
            }
        }
        self.window_titles.remove(&win);
        if changed_active {
            self.relayout();
        }
    }

    fn start_pointer_drag(&mut self, win: WindowId, button: u8, root_x: i16, root_y: i16) {
        if !self.current_ws().windows.contains(&win) {
            return;
        }
        let kind = match button {
            1 => DragKind::Move,
            3 => DragKind::Resize,
            _ => return,
        };
        let start_rect = self
            .conn
            .get_geometry(win)
            .ok()
            .and_then(|c| c.reply().ok())
            .map_or_else(
                || default_floating_rect(self.work_area()),
                |g| {
                    Rect::new(
                        i32::from(g.x),
                        i32::from(g.y),
                        u32::from(g.width),
                        u32::from(g.height),
                    )
                },
            );

        self.current_ws_mut().floating.insert(win);
        self.current_ws_mut().floating_rects.insert(win, start_rect);
        self.drag = Some(PointerDrag {
            window: win,
            kind,
            start_root_x: i32::from(root_x),
            start_root_y: i32::from(root_y),
            start_rect,
        });
        let _ = self.conn.grab_pointer(
            false,
            self.root,
            EventMask::POINTER_MOTION | EventMask::BUTTON_RELEASE,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            x11rb::CURRENT_TIME,
        );
        self.focus_window(win);
    }

    fn update_pointer_drag(&mut self, root_x: i16, root_y: i16) {
        let Some(drag) = self.drag else {
            return;
        };
        let dx = i32::from(root_x) - drag.start_root_x;
        let dy = i32::from(root_y) - drag.start_root_y;
        let new_rect = match drag.kind {
            DragKind::Move => Rect::new(
                drag.start_rect.x.saturating_add(dx),
                drag.start_rect.y.saturating_add(dy),
                drag.start_rect.width,
                drag.start_rect.height,
            ),
            DragKind::Resize => {
                let w = drag
                    .start_rect
                    .width
                    .cast_signed()
                    .saturating_add(dx)
                    .max(64);
                let h = drag
                    .start_rect
                    .height
                    .cast_signed()
                    .saturating_add(dy)
                    .max(48);
                Rect::new(
                    drag.start_rect.x,
                    drag.start_rect.y,
                    w.cast_unsigned(),
                    h.cast_unsigned(),
                )
            }
        };
        self.current_ws_mut()
            .floating_rects
            .insert(drag.window, new_rect);
        let border = self.loaded.config.decoration.border_width;
        let focused = self.current_ws().focused;
        self.apply_window_geometry(drag.window, new_rect, border, focused);
        let _ = self.conn.flush();
    }

    fn handle_button_press(
        &mut self,
        event_win: WindowId,
        child: WindowId,
        detail: u8,
        event_x: i16,
        root_x: i16,
        root_y: i16,
    ) {
        if Some(event_win) == self.bar_window {
            if let Some(ws) =
                BarRenderer::workspace_hit_test(i32::from(event_x), self.workspaces.len())
            {
                self.switch_workspace(ws);
            }
            return;
        }
        let target = if let Some(&client) = self.frame_to_client.get(&event_win) {
            Some(client)
        } else if child != x11rb::NONE {
            Some(self.frame_to_client.get(&child).copied().unwrap_or(child))
        } else {
            None
        };
        if let Some(client) = target {
            self.start_pointer_drag(client, detail, root_x, root_y);
        }
    }

    fn handle_client_message(&mut self, window: WindowId, msg_type: u32, data: [u32; 5]) {
        if msg_type != self.ewmh.atoms._NET_WM_STATE {
            return;
        }
        let is_fs = data[1] == self.ewmh.atoms._NET_WM_STATE_FULLSCREEN
            || data[2] == self.ewmh.atoms._NET_WM_STATE_FULLSCREEN;
        if !is_fs {
            return;
        }
        match data[0] {
            0 if self.current_ws().fullscreen == Some(window) => {
                self.toggle_fullscreen(Some(window));
            }
            1 if self.current_ws().fullscreen != Some(window) => {
                self.toggle_fullscreen(Some(window));
            }
            2 => self.toggle_fullscreen(Some(window)),
            _ => {}
        }
    }

    fn handle_x11_events(&mut self) {
        while let Ok(Some(event)) = self.conn.poll_for_event() {
            match event {
                Event::MapRequest(ev) => self.manage_window(ev.window),
                Event::ConfigureRequest(ev) => {
                    let aux = ConfigureWindowAux::new()
                        .x(i32::from(ev.x))
                        .y(i32::from(ev.y))
                        .width(u32::from(ev.width))
                        .height(u32::from(ev.height))
                        .border_width(u32::from(ev.border_width));
                    let _ = self.conn.configure_window(ev.window, &aux);
                    let _ = self.conn.flush();
                }
                Event::UnmapNotify(ev) if !self.is_hidden_workspace_window(ev.window) => {
                    self.remove_window(ev.window);
                }
                Event::DestroyNotify(ev) => self.remove_window(ev.window),
                Event::EnterNotify(ev) => {
                    let client = self
                        .frame_to_client
                        .get(&ev.event)
                        .copied()
                        .unwrap_or(ev.event);
                    if self.current_ws().windows.contains(&client) {
                        self.focus_window(client);
                    }
                }
                Event::KeyPress(ev) => {
                    let sym = self
                        .xkb_state
                        .key_get_one_sym(xkb::Keycode::new(u32::from(ev.detail)));
                    if let Some(action) = self.keybinds.lookup(ev.state, sym).cloned() {
                        self.dispatch_action(action);
                    }
                }
                Event::ButtonPress(ev) => {
                    self.handle_button_press(
                        ev.event, ev.child, ev.detail, ev.event_x, ev.root_x, ev.root_y,
                    );
                }
                Event::MotionNotify(ev) if self.drag.is_some() => {
                    self.update_pointer_drag(ev.root_x, ev.root_y);
                }
                Event::ButtonRelease(_) if self.drag.is_some() => {
                    self.drag = None;
                    let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                    let _ = self.conn.flush();
                }
                Event::PropertyNotify(ev)
                    if ev.atom == u32::from(AtomEnum::WM_NAME)
                        || ev.atom == self.ewmh.atoms._NET_WM_NAME =>
                {
                    let title = self.ewmh.read_window_title(&self.conn, ev.window);
                    if !title.is_empty() {
                        self.window_titles.insert(ev.window, title);
                        self.redraw_titlebar(ev.window);
                        self.redraw_bar();
                        let _ = self.conn.flush();
                    }
                }
                Event::ClientMessage(ev) => {
                    self.handle_client_message(ev.window, ev.type_, ev.data.as_data32());
                }
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                    self.refresh_monitors();
                }
                Event::Expose(ev) if Some(ev.window) == self.bar_window => {
                    self.redraw_bar();
                    let _ = self.conn.flush();
                }
                Event::Expose(ev) => {
                    if let Some(&client) = self.frame_to_client.get(&ev.window) {
                        self.redraw_titlebar(client);
                        let _ = self.conn.flush();
                    }
                }
                _ => {}
            }
        }
    }

    fn is_hidden_workspace_window(&self, win: WindowId) -> bool {
        self.workspaces
            .iter()
            .enumerate()
            .any(|(idx, ws)| idx != self.active_workspace && ws.windows.contains(&win))
    }

    fn handle_ipc(&mut self, request: IpcRequest) -> IpcResponse {
        match request {
            IpcRequest::Ping => IpcResponse::Ok {
                message: Some("pong".to_owned()),
            },
            IpcRequest::Reload => match self.reload_config() {
                Ok(()) => IpcResponse::Ok {
                    message: Some("configuration reloaded".to_owned()),
                },
                Err(message) => IpcResponse::Error { message },
            },
            IpcRequest::Dispatch { code } => {
                let snapshot = self.snapshot();
                match self.loaded.eval_dispatch(&code, &snapshot) {
                    Ok(outcome) => {
                        for action_str in outcome.actions {
                            if let Some(action) = parse_action(&action_str) {
                                self.dispatch_action(action);
                            }
                        }
                        let message = (!outcome.value.is_empty()).then_some(outcome.value);
                        IpcResponse::Ok { message }
                    }
                    Err(err) => IpcResponse::Error {
                        message: err.to_string(),
                    },
                }
            }
            IpcRequest::QueryState => IpcResponse::State {
                state: self.snapshot(),
            },
            IpcRequest::Quit => {
                self.should_quit = true;
                IpcResponse::Ok {
                    message: Some("shutting down ShakeWM".to_owned()),
                }
            }
        }
    }
}

/// Top-level `ShakeWM` window manager handle.
pub struct ShakeWm {
    options: WmOptions,
}

impl ShakeWm {
    /// Constructs a new `ShakeWM` instance with `options`.
    pub const fn new(options: WmOptions) -> Self {
        Self { options }
    }

    /// Connects to X11, initializes keybinds, IPC Unix socket, and `shakebar`, and runs the
    /// `calloop` event loop until [`IpcRequest::Quit`] or termination.
    ///
    /// # Errors
    ///
    /// Returns [`WmError`] if X11 connection, WM selection, `xkbcommon`, IPC socket creation,
    /// or event loop execution fails.
    pub fn run(self) -> Result<(), WmError> {
        let (conn, screen_num, root, screen_rect) =
            connect_and_claim_root(self.options.display.as_deref())?;

        let config_path = self.options.config_path.unwrap_or_else(default_config_path);
        let loaded = load_initial_config(&config_path);
        let watcher = start_watcher(&config_path);
        let (xkb_keymap, xkb_state) = init_xkb()?;

        let keybinds = KeybindTable::from_config(&loaded.config.keybinds);
        keybinds.grab_all(&conn, root, &xkb_keymap);
        grab_pointer_buttons(&conn, root);

        let ewmh = EwmhState::init(&conn, root, screen_num)?;
        ewmh.update_desktops(&conn, root, &loaded.config.workspaces);
        enable_randr_events(&conn, root);
        let monitors = discover_monitors(&conn, root, screen_rect);

        let (bar_window, bar_gc) = create_bar_window(
            &conn,
            screen_num,
            root,
            monitors.first().map_or(screen_rect.width, |m| m.rect.width),
            loaded.config.bar.height,
        )?;

        let socket_path = self
            .options
            .socket_path
            .unwrap_or_else(|| default_socket_path(self.options.display.as_deref()));
        let listener = bind_ipc_socket(&socket_path)?;
        tracing::info!(socket = %socket_path.display(), "ShakeWM IPC listening");

        let ws_count = loaded.config.workspaces.len().max(1);
        let workspaces = (0..ws_count)
            .map(|_| WorkspaceState::new(loaded.config.default_layout.clone()))
            .collect();

        let mut state = RuntimeState {
            conn,
            screen_num,
            root,
            screen_rect,
            ewmh,
            monitors,
            active_monitor: 0,
            dock_struts: FxHashMap::default(),
            bar_window: Some(bar_window),
            bar_gc: Some(bar_gc),
            bar_renderer: BarRenderer::new(),
            config_path,
            loaded,
            watcher,
            layout_engine: LayoutEngine::new(),
            workspaces,
            active_workspace: 0,
            window_titles: FxHashMap::default(),
            frames: FxHashMap::default(),
            frame_to_client: FxHashMap::default(),
            xkb_keymap,
            xkb_state,
            keybinds,
            drag: None,
            should_quit: false,
        };
        state.relayout();

        let mut event_loop: EventLoop<'_, RuntimeState> = EventLoop::try_new()?;
        let handle = event_loop.handle();
        let accept_handle = handle.clone();

        handle
            .insert_source(
                Generic::new(listener, Interest::READ, Mode::Level),
                move |_readiness, fd, _state| {
                    accept_ipc_clients(fd, &accept_handle);
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|e| e.error)?;

        handle
            .insert_source(
                Timer::from_duration(Duration::from_millis(16)),
                |_, (), state| {
                    state.handle_x11_events();
                    if state
                        .watcher
                        .as_ref()
                        .is_some_and(ConfigWatcher::poll_changed)
                    {
                        let _ = state.reload_config();
                    }
                    TimeoutAction::ToDuration(Duration::from_millis(16))
                },
            )
            .map_err(|e| e.error)?;

        let signal = event_loop.get_signal();
        event_loop.run(Some(Duration::from_millis(32)), &mut state, |state| {
            state.handle_x11_events();
            if state.should_quit {
                signal.stop();
            }
        })?;

        state.unframe_all_on_exit();
        state.ewmh.cleanup(&state.conn);
        let _ = std::fs::remove_file(&socket_path);
        Ok(())
    }
}

fn default_floating_rect(work_area: Rect) -> Rect {
    let w = (work_area.width * 2 / 3).max(120);
    let h = (work_area.height * 2 / 3).max(90);
    let x = work_area
        .x
        .saturating_add(((work_area.width.saturating_sub(w)) / 2).cast_signed());
    let y = work_area
        .y
        .saturating_add(((work_area.height.saturating_sub(h)) / 2).cast_signed());
    Rect::new(x, y, w, h)
}

fn spawn_command(command: &str) {
    let result = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(err) = result {
        tracing::error!(command, error = %err, "failed to spawn command");
    }
}

fn connect_and_claim_root(
    display: Option<&str>,
) -> Result<(RustConnection, usize, WindowId, Rect), WmError> {
    let (conn, screen_num) = RustConnection::connect(display)?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let screen_rect = Rect::new(
        0,
        0,
        u32::from(screen.width_in_pixels),
        u32::from(screen.height_in_pixels),
    );
    let mask = EventMask::SUBSTRUCTURE_REDIRECT
        | EventMask::SUBSTRUCTURE_NOTIFY
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::PROPERTY_CHANGE;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask))?
        .check()?;
    let _ = conn.change_property(
        PropMode::REPLACE,
        root,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        8,
        7,
        b"ShakeWM",
    );
    Ok((conn, screen_num, root, screen_rect))
}

fn read_string_property(conn: &RustConnection, win: WindowId, atom: AtomEnum) -> String {
    conn.get_property(false, win, atom, AtomEnum::STRING, 0, 256)
        .ok()
        .and_then(|c| c.reply().ok())
        .map_or_default(|reply| {
            String::from_utf8_lossy(&reply.value)
                .replace('\0', " ")
                .trim()
                .to_owned()
        })
}

fn grab_pointer_buttons(conn: &RustConnection, root: WindowId) {
    for button in [ButtonIndex::M1, ButtonIndex::M3] {
        let _ = conn.grab_button(
            false,
            root,
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            button,
            ModMask::M4,
        );
    }
}

fn load_initial_config(config_path: &Path) -> LoadedConfig {
    if config_path.exists() {
        match load_from_path(config_path) {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::error!("initial config error (using defaults):\n{err}");
                LoadedConfig::fallback_default()
            }
        }
    } else {
        tracing::info!(path = %config_path.display(), "config not found; using built-in defaults");
        LoadedConfig::fallback_default()
    }
}

fn start_watcher(config_path: &Path) -> Option<ConfigWatcher> {
    match ConfigWatcher::start(config_path.to_path_buf()) {
        Ok(w) => Some(w),
        Err(err) => {
            tracing::warn!(error = %err, "config hot-reload watcher unavailable");
            None
        }
    }
}

fn init_xkb() -> Result<(xkb::Keymap, xkb::State), WmError> {
    let xkb_ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap =
        xkb::Keymap::new_from_names(&xkb_ctx, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .ok_or(WmError::XkbInit)?;
    let state = xkb::State::new(&keymap);
    Ok((keymap, state))
}

fn create_bar_window(
    conn: &RustConnection,
    screen_num: usize,
    root: WindowId,
    width: u32,
    height: u32,
) -> Result<(WindowId, u32), WmError> {
    let win = conn.generate_id()?;
    let gc = conn.generate_id()?;
    let screen = &conn.setup().roots[screen_num];
    let aux = CreateWindowAux::new()
        .background_pixel(screen.black_pixel)
        .override_redirect(1)
        .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS);
    conn.create_window(
        screen.root_depth,
        win,
        root,
        0,
        0,
        u16::try_from(width).unwrap_or(u16::MAX),
        u16::try_from(height.max(1)).unwrap_or(28),
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &aux,
    )?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;
    conn.map_window(win)?;
    conn.flush()?;
    Ok((win, gc))
}

fn bind_ipc_socket(path: &Path) -> Result<OwnedFd, WmError> {
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    let addr = SocketAddrUnix::new(path.as_os_str().as_encoded_bytes())?;
    bind(&fd, &addr)?;
    listen(&fd, 16)?;
    Ok(fd)
}

/// Maximum idle/read duration permitted for a single IPC client connection.
const IPC_CLIENT_TIMEOUT: Duration = Duration::from_secs(2);

fn accept_ipc_clients(listener: &OwnedFd, handle: &LoopHandle<'_, RuntimeState>) {
    while let Ok(client_fd) = accept_with(
        listener.as_fd(),
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
    ) {
        let mut buf = Vec::with_capacity(256);
        let started = Instant::now();
        let _ = handle.insert_source(
            Generic::new(client_fd, Interest::READ, Mode::Level),
            move |_readiness, fd, state| {
                if started.elapsed() > IPC_CLIENT_TIMEOUT {
                    return Ok(PostAction::Remove);
                }
                Ok(poll_ipc_client(fd, &mut buf, state))
            },
        );
    }
}

fn poll_ipc_client(client_fd: &OwnedFd, buf: &mut Vec<u8>, state: &mut RuntimeState) -> PostAction {
    let mut chunk = [0u8; 4096];
    loop {
        match recv(client_fd, &mut chunk, RecvFlags::empty()) {
            Ok((0, _)) => return PostAction::Remove,
            Ok((n, _)) => {
                buf.extend_from_slice(&chunk[..n]);
                match try_decode_frame::<IpcRequest>(buf) {
                    Ok(Some(req)) => {
                        let resp = state.handle_ipc(req);
                        if let Ok(encoded) = encode_frame(&resp) {
                            let _ = send(client_fd, &encoded, SendFlags::NOSIGNAL);
                        }
                        return PostAction::Remove;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        let resp = IpcResponse::Error {
                            message: err.to_string(),
                        };
                        if let Ok(encoded) = encode_frame(&resp) {
                            let _ = send(client_fd, &encoded, SendFlags::NOSIGNAL);
                        }
                        return PostAction::Remove;
                    }
                }
            }
            Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => {
                return PostAction::Continue;
            }
            Err(_) => return PostAction::Remove,
        }
    }
}
