// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! Core X11 window manager runtime for `ShakeWM`.
//!
//! Coordinates the `calloop` event loop, `x11rb` X11 connection, `xkbcommon` keyboard state,
//! `rustix` Unix domain socket IPC server, `shakebar` 2D status bar rendering, and
//! `shakewm-config` Rhai hot-reloading.

use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, Mode, PostAction};
use rustc_hash::FxHashMap;
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, accept_with,
    bind, listen, recv, send, socket_with,
};
use shakebar::{BarContent, BarRenderer};
use shakewm_config::{ConfigWatcher, LoadedConfig, default_config_path, load_from_path};
use shakewm_layout::{LayoutEngine, LayoutParams};
use shakewm_protocol::{
    FocusDirection, IpcRequest, IpcResponse, LayoutKind, Rect, WindowId, WmStateSnapshot,
    default_socket_path, encode_frame, try_decode_frame,
};
use thiserror::Error;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt, CreateGCAux,
    CreateWindowAux, EventMask, ImageFormat, InputFocus, PropMode, WindowClass,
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

struct RuntimeState {
    conn: RustConnection,
    screen_num: usize,
    _root: WindowId,
    screen_rect: Rect,
    bar_window: Option<WindowId>,
    bar_gc: Option<u32>,
    bar_renderer: BarRenderer,
    config_path: PathBuf,
    loaded: LoadedConfig,
    watcher: Option<ConfigWatcher>,
    layout_engine: LayoutEngine,
    active_layout: LayoutKind,
    active_workspace: usize,
    windows: Vec<WindowId>,
    window_titles: FxHashMap<WindowId, String>,
    focused: Option<WindowId>,
    _xkb_state: xkb::State,
    should_quit: bool,
}

impl RuntimeState {
    fn work_area(&self) -> Rect {
        let bar_h = if self.loaded.config.bar.enabled {
            self.loaded.config.bar.height
        } else {
            0
        };
        Rect::new(
            self.screen_rect.x,
            self.screen_rect.y.saturating_add(bar_h.cast_signed()),
            self.screen_rect.width,
            self.screen_rect.height.saturating_sub(bar_h).max(1),
        )
    }

    fn relayout(&mut self) {
        #[cfg(feature = "tracy")]
        let _span = tracy_client::span!("relayout");

        let params = LayoutParams {
            work_area: self.work_area(),
            outer_gap: self.loaded.config.outer_gap,
            inner_gap: self.loaded.config.inner_gap,
            master_ratio: self.loaded.config.master_ratio,
            master_count: self.loaded.config.master_count,
        };
        let placements = self.layout_engine.arrange(
            &self.active_layout,
            &self.windows,
            params,
            Some(&self.loaded),
        );

        let border = self.loaded.config.decoration.border_width;
        for placement in placements {
            let w = placement.rect.width.saturating_sub(border * 2).max(1);
            let h = placement.rect.height.saturating_sub(border * 2).max(1);
            let aux = ConfigureWindowAux::new()
                .x(placement.rect.x)
                .y(placement.rect.y)
                .width(w)
                .height(h)
                .border_width(border);
            let _ = self.conn.configure_window(placement.window, &aux);

            let color = if self.focused == Some(placement.window) {
                self.loaded.config.decoration.border_focused
            } else {
                self.loaded.config.decoration.border_unfocused
            };
            let _ = self.conn.change_window_attributes(
                placement.window,
                &ChangeWindowAttributesAux::new().border_pixel(color & 0x00FF_FFFF),
            );
        }

        self.redraw_bar();
        let _ = self.conn.flush();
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

        let layout_label = match &self.active_layout {
            LayoutKind::MasterStack => "[M-S]",
            LayoutKind::Dwindle => "[DWN]",
            LayoutKind::Floating => "[FLT]",
            LayoutKind::Custom(name) => name.as_str(),
        };
        let focused_title = self
            .focused
            .and_then(|w| self.window_titles.get(&w))
            .map_or("ShakeWM", String::as_str);

        let content = BarContent {
            workspaces: &["1", "2", "3", "4", "5"],
            active_workspace: self.active_workspace,
            layout_name: layout_label,
            focused_title,
            status_text: concat!("ShakeWM v", env!("CARGO_PKG_VERSION")),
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
        self.focused = Some(win);
        let _ = self
            .conn
            .set_input_focus(InputFocus::POINTER_ROOT, win, x11rb::CURRENT_TIME);
        self.relayout();
    }

    fn cycle_focus(&mut self, dir: FocusDirection) {
        if self.windows.is_empty() {
            return;
        }
        let next_idx = match self
            .focused
            .and_then(|f| self.windows.iter().position(|&w| w == f))
        {
            Some(idx) => match dir {
                FocusDirection::Next => (idx + 1) % self.windows.len(),
                FocusDirection::Prev => (idx + self.windows.len() - 1) % self.windows.len(),
            },
            None => 0,
        };
        let target = self.windows[next_idx];
        self.focus_window(target);
    }

    fn reload_config(&mut self) -> Result<(), String> {
        match load_from_path(&self.config_path) {
            Ok(loaded) => {
                self.active_layout = loaded.config.default_layout.clone();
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

    fn remove_window(&mut self, win: WindowId) {
        if let Some(pos) = self.windows.iter().position(|&w| w == win) {
            self.windows.remove(pos);
            self.window_titles.remove(&win);
            if self.focused == Some(win) {
                self.focused = self.windows.last().copied();
            }
            self.relayout();
        }
    }

    fn handle_x11_events(&mut self) {
        while let Ok(Some(event)) = self.conn.poll_for_event() {
            match event {
                Event::MapRequest(ev) => {
                    let _ = self.conn.map_window(ev.window);
                    let _ = self.conn.change_window_attributes(
                        ev.window,
                        &ChangeWindowAttributesAux::new().event_mask(EventMask::ENTER_WINDOW),
                    );
                    if !self.windows.contains(&ev.window) {
                        self.windows.push(ev.window);
                    }
                    self.focus_window(ev.window);
                }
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
                Event::UnmapNotify(ev) => {
                    self.remove_window(ev.window);
                }
                Event::DestroyNotify(ev) => {
                    self.remove_window(ev.window);
                }
                Event::EnterNotify(ev) => {
                    if self.windows.contains(&ev.event) {
                        self.focus_window(ev.event);
                    }
                }
                Event::Expose(ev) if Some(ev.window) == self.bar_window => {
                    self.redraw_bar();
                    let _ = self.conn.flush();
                }
                _ => {}
            }
        }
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
            IpcRequest::SetLayout { layout } => {
                self.active_layout = layout;
                self.relayout();
                IpcResponse::Ok {
                    message: Some("layout updated".to_owned()),
                }
            }
            IpcRequest::Focus { direction } => {
                self.cycle_focus(direction);
                IpcResponse::Ok { message: None }
            }
            IpcRequest::CloseFocused => {
                if let Some(win) = self.focused {
                    let _ = self.conn.destroy_window(win);
                    let _ = self.conn.flush();
                }
                IpcResponse::Ok { message: None }
            }
            IpcRequest::QueryState => IpcResponse::State {
                state: WmStateSnapshot {
                    version: env!("CARGO_PKG_VERSION").to_owned(),
                    active_workspace: self.active_workspace,
                    layout: self.active_layout.clone(),
                    focused_window: self.focused,
                    managed_windows: self.windows.clone(),
                    screen: self.screen_rect,
                },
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

    /// Connects to X11, initializes the IPC Unix socket and `shakebar`, and runs the
    /// `calloop` event loop until [`IpcRequest::Quit`] or termination.
    ///
    /// # Errors
    ///
    /// Returns [`WmError`] if X11 connection, WM selection, `xkbcommon`, IPC socket creation,
    /// or event loop execution fails.
    pub fn run(self) -> Result<(), WmError> {
        let (conn, screen_num) = RustConnection::connect(self.options.display.as_deref())?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let screen_rect = Rect::new(
            0,
            0,
            u32::from(screen.width_in_pixels),
            u32::from(screen.height_in_pixels),
        );

        // Become the active window manager on the root window.
        let mask = EventMask::SUBSTRUCTURE_REDIRECT
            | EventMask::SUBSTRUCTURE_NOTIFY
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE;
        conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask))?
            .check()?;

        // Advertise WM name on root (_NET_WM_NAME / WM_NAME basic property).
        let _ = conn.change_property(
            PropMode::REPLACE,
            root,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            8,
            7,
            b"ShakeWM",
        );

        let config_path = self.options.config_path.unwrap_or_else(default_config_path);
        let loaded = load_initial_config(&config_path);
        let watcher = start_watcher(&config_path);
        let xkb_state = init_xkb()?;

        // Create built-in shakebar window.
        let (bar_window, bar_gc) = create_bar_window(
            &conn,
            screen_num,
            root,
            screen_rect.width,
            loaded.config.bar.height,
        )?;

        // Bind IPC Unix socket via rustix.
        let socket_path = self
            .options
            .socket_path
            .unwrap_or_else(|| default_socket_path(self.options.display.as_deref()));
        let listener = bind_ipc_socket(&socket_path)?;
        tracing::info!(socket = %socket_path.display(), "ShakeWM IPC listening");

        let active_layout = loaded.config.default_layout.clone();
        let mut state = RuntimeState {
            conn,
            screen_num,
            _root: root,
            screen_rect,
            bar_window: Some(bar_window),
            bar_gc: Some(bar_gc),
            bar_renderer: BarRenderer::new(),
            config_path,
            loaded,
            watcher,
            layout_engine: LayoutEngine::new(),
            active_layout,
            active_workspace: 0,
            windows: Vec::new(),
            window_titles: FxHashMap::default(),
            focused: None,
            _xkb_state: xkb_state,
            should_quit: false,
        };
        state.relayout();

        let mut event_loop: EventLoop<'_, RuntimeState> = EventLoop::try_new()?;
        let handle = event_loop.handle();

        // Register Unix IPC listener fd in calloop.
        handle
            .insert_source(
                Generic::new(listener, Interest::READ, Mode::Level),
                |_readiness, fd, state| {
                    handle_ipc_accept(fd, state);
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|e| e.error)?;

        // Periodic lightweight poll for X11 events & config hot-reload watcher.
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

        let _ = std::fs::remove_file(&socket_path);
        Ok(())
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

fn init_xkb() -> Result<xkb::State, WmError> {
    let xkb_ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap =
        xkb::Keymap::new_from_names(&xkb_ctx, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .ok_or(WmError::XkbInit)?;
    Ok(xkb::State::new(&keymap))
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

fn bind_ipc_socket(path: &PathBuf) -> Result<OwnedFd, WmError> {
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

fn handle_ipc_accept(listener: &OwnedFd, state: &mut RuntimeState) {
    while let Ok(client_fd) = accept_with(listener.as_fd(), SocketFlags::CLOEXEC) {
        let mut buf = Vec::with_capacity(256);
        let mut chunk = [0u8; 4096];
        loop {
            match recv(&client_fd, &mut chunk, RecvFlags::empty()) {
                Ok((0, _)) | Err(_) => break,
                Ok((n, _)) => {
                    buf.extend_from_slice(&chunk[..n]);
                    match try_decode_frame::<IpcRequest>(&mut buf) {
                        Ok(Some(req)) => {
                            let resp = state.handle_ipc(req);
                            if let Ok(encoded) = encode_frame(&resp) {
                                let _ = send(&client_fd, &encoded, SendFlags::NOSIGNAL);
                            }
                            break;
                        }
                        Ok(None) => {}
                        Err(err) => {
                            let resp = IpcResponse::Error {
                                message: err.to_string(),
                            };
                            if let Ok(encoded) = encode_frame(&resp) {
                                let _ = send(&client_fd, &encoded, SendFlags::NOSIGNAL);
                            }
                            break;
                        }
                    }
                }
            }
        }
    }
}
