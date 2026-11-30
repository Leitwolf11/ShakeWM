// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! EWMH (`_NET_*`) and ICCCM (`WM_PROTOCOLS` / `WM_DELETE_WINDOW`) helpers for `ShakeWM`.

use shakewm_protocol::{Rect, WindowId};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, PropMode,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

use crate::WmError;

#[allow(missing_docs, clippy::pub_underscore_fields)]
mod raw_atoms {
    x11rb::atom_manager! {
        pub Atoms: AtomsCookie {
            UTF8_STRING,
            WM_PROTOCOLS,
            WM_DELETE_WINDOW,
            _NET_SUPPORTED,
            _NET_SUPPORTING_WM_CHECK,
            _NET_WM_NAME,
            _NET_NUMBER_OF_DESKTOPS,
            _NET_CURRENT_DESKTOP,
            _NET_DESKTOP_NAMES,
            _NET_CLIENT_LIST,
            _NET_ACTIVE_WINDOW,
            _NET_WM_STATE,
            _NET_WM_STATE_FULLSCREEN,
            _NET_WM_WINDOW_TYPE,
            _NET_WM_WINDOW_TYPE_DIALOG,
            _NET_WM_WINDOW_TYPE_UTILITY,
            _NET_WM_WINDOW_TYPE_SPLASH,
            _NET_WM_WINDOW_TYPE_DOCK,
            _NET_WM_STRUT_PARTIAL,
        }
    }
}

/// Interned EWMH and ICCCM atoms cached once per X11 connection.
pub use raw_atoms::Atoms;

/// Edge space reserved by a dock/panel window (`_NET_WM_STRUT_PARTIAL`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Strut {
    /// Pixels reserved on the left edge.
    pub left: u32,
    /// Pixels reserved on the right edge.
    pub right: u32,
    /// Pixels reserved on the top edge.
    pub top: u32,
    /// Pixels reserved on the bottom edge.
    pub bottom: u32,
}

/// Subtracts the maximum edge reservations from `base` while preserving at least a `1x1` area.
#[must_use]
pub fn apply_struts(base: Rect, struts: &[Strut]) -> Rect {
    let mut left = 0u32;
    let mut right = 0u32;
    let mut top = 0u32;
    let mut bottom = 0u32;
    for s in struts {
        left = left.max(s.left);
        right = right.max(s.right);
        top = top.max(s.top);
        bottom = bottom.max(s.bottom);
    }
    let x = base.x.saturating_add(left.cast_signed());
    let y = base.y.saturating_add(top.cast_signed());
    let width = base.width.saturating_sub(left.saturating_add(right)).max(1);
    let height = base
        .height
        .saturating_sub(top.saturating_add(bottom))
        .max(1);
    Rect::new(x, y, width, height)
}

/// Cached EWMH/ICCCM state tied to the X11 root window.
#[derive(Debug)]
pub struct EwmhState {
    /// Interned X11 atoms.
    pub atoms: Atoms,
    /// Off-screen check window advertised via `_NET_SUPPORTING_WM_CHECK`.
    check_window: WindowId,
}

impl EwmhState {
    /// Interns all EWMH/ICCCM atoms and advertises `ShakeWM` on `root`.
    ///
    /// # Errors
    ///
    /// Returns [`WmError`] if atom interning or check window creation fails.
    pub fn init(conn: &RustConnection, root: WindowId, screen_num: usize) -> Result<Self, WmError> {
        let atoms = Atoms::new(conn)?.reply()?;
        let check_window = conn.generate_id()?;
        let screen = &conn.setup().roots[screen_num];
        conn.create_window(
            screen.root_depth,
            check_window,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new(),
        )?;

        let supported = [
            atoms._NET_SUPPORTED,
            atoms._NET_SUPPORTING_WM_CHECK,
            atoms._NET_WM_NAME,
            atoms._NET_NUMBER_OF_DESKTOPS,
            atoms._NET_CURRENT_DESKTOP,
            atoms._NET_DESKTOP_NAMES,
            atoms._NET_CLIENT_LIST,
            atoms._NET_ACTIVE_WINDOW,
            atoms._NET_WM_STATE,
            atoms._NET_WM_STATE_FULLSCREEN,
            atoms._NET_WM_WINDOW_TYPE,
            atoms._NET_WM_WINDOW_TYPE_DIALOG,
            atoms._NET_WM_WINDOW_TYPE_UTILITY,
            atoms._NET_WM_WINDOW_TYPE_SPLASH,
            atoms._NET_WM_WINDOW_TYPE_DOCK,
            atoms._NET_WM_STRUT_PARTIAL,
        ];
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            atoms._NET_SUPPORTED,
            AtomEnum::ATOM,
            &supported,
        );
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            atoms._NET_SUPPORTING_WM_CHECK,
            AtomEnum::WINDOW,
            &[check_window],
        );
        let _ = conn.change_property32(
            PropMode::REPLACE,
            check_window,
            atoms._NET_SUPPORTING_WM_CHECK,
            AtomEnum::WINDOW,
            &[check_window],
        );
        let _ = conn.change_property8(
            PropMode::REPLACE,
            check_window,
            atoms._NET_WM_NAME,
            atoms.UTF8_STRING,
            b"ShakeWM",
        );

        Ok(Self {
            atoms,
            check_window,
        })
    }

    /// Destroys the `_NET_SUPPORTING_WM_CHECK` window on clean shutdown.
    pub fn cleanup(&self, conn: &RustConnection) {
        let _ = conn.destroy_window(self.check_window);
    }

    /// Updates `_NET_NUMBER_OF_DESKTOPS` and `_NET_DESKTOP_NAMES` on `root`.
    pub fn update_desktops(&self, conn: &RustConnection, root: WindowId, names: &[String]) {
        let count = u32::try_from(names.len()).unwrap_or(1);
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            self.atoms._NET_NUMBER_OF_DESKTOPS,
            AtomEnum::CARDINAL,
            &[count],
        );
        let mut encoded = Vec::new();
        for name in names {
            encoded.extend_from_slice(name.as_bytes());
            encoded.push(0);
        }
        let _ = conn.change_property8(
            PropMode::REPLACE,
            root,
            self.atoms._NET_DESKTOP_NAMES,
            self.atoms.UTF8_STRING,
            &encoded,
        );
    }

    /// Updates `_NET_CURRENT_DESKTOP` on `root`.
    pub fn update_current_desktop(&self, conn: &RustConnection, root: WindowId, active: usize) {
        let idx = u32::try_from(active).unwrap_or(0);
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            self.atoms._NET_CURRENT_DESKTOP,
            AtomEnum::CARDINAL,
            &[idx],
        );
    }

    /// Updates `_NET_CLIENT_LIST` on `root`.
    pub fn update_client_list(&self, conn: &RustConnection, root: WindowId, clients: &[WindowId]) {
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            self.atoms._NET_CLIENT_LIST,
            AtomEnum::WINDOW,
            clients,
        );
    }

    /// Updates `_NET_ACTIVE_WINDOW` on `root`.
    pub fn update_active_window(
        &self,
        conn: &RustConnection,
        root: WindowId,
        focused: Option<WindowId>,
    ) {
        let win = focused.unwrap_or(x11rb::NONE);
        let _ = conn.change_property32(
            PropMode::REPLACE,
            root,
            self.atoms._NET_ACTIVE_WINDOW,
            AtomEnum::WINDOW,
            &[win],
        );
    }

    /// Updates `_NET_WM_STATE` on `win` to reflect whether it is fullscreen.
    pub fn set_fullscreen_state(&self, conn: &RustConnection, win: WindowId, fullscreen: bool) {
        let states: &[Atom] = if fullscreen {
            &[self.atoms._NET_WM_STATE_FULLSCREEN]
        } else {
            &[]
        };
        let _ = conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            states,
        );
    }

    /// Reads the UTF-8 title (`_NET_WM_NAME`) falling back to legacy `WM_NAME`.
    pub fn read_window_title(&self, conn: &RustConnection, win: WindowId) -> String {
        if let Some(title) =
            read_prop_string(conn, win, self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING)
            && !title.is_empty()
        {
            return title;
        }
        read_prop_string(conn, win, AtomEnum::WM_NAME.into(), AtomEnum::STRING.into())
            .unwrap_or_default()
    }

    /// Sends an ICCCM `WM_DELETE_WINDOW` client message if `win` advertises support in
    /// `WM_PROTOCOLS`. Returns `true` if sent, `false` if the caller should destroy the window.
    pub fn try_send_delete_window(&self, conn: &RustConnection, win: WindowId) -> bool {
        let supports = read_prop_atoms(conn, win, self.atoms.WM_PROTOCOLS)
            .is_some_and(|protocols| protocols.contains(&self.atoms.WM_DELETE_WINDOW));
        if !supports {
            return false;
        }
        let msg = ClientMessageEvent::new(
            32,
            win,
            self.atoms.WM_PROTOCOLS,
            [self.atoms.WM_DELETE_WINDOW, x11rb::CURRENT_TIME, 0, 0, 0],
        );
        conn.send_event(false, win, EventMask::NO_EVENT, msg)
            .is_ok()
    }

    /// Returns `true` if `win` has `_NET_WM_WINDOW_TYPE` indicating dialog/utility/splash.
    pub fn is_floating_window_type(&self, conn: &RustConnection, win: WindowId) -> bool {
        read_prop_atoms(conn, win, self.atoms._NET_WM_WINDOW_TYPE).is_some_and(|types| {
            types.iter().any(|&t| {
                t == self.atoms._NET_WM_WINDOW_TYPE_DIALOG
                    || t == self.atoms._NET_WM_WINDOW_TYPE_UTILITY
                    || t == self.atoms._NET_WM_WINDOW_TYPE_SPLASH
            })
        })
    }

    /// Returns `true` if `win` advertises `_NET_WM_WINDOW_TYPE_DOCK`.
    pub fn is_dock_window(&self, conn: &RustConnection, win: WindowId) -> bool {
        read_prop_atoms(conn, win, self.atoms._NET_WM_WINDOW_TYPE)
            .is_some_and(|types| types.contains(&self.atoms._NET_WM_WINDOW_TYPE_DOCK))
    }

    /// Reads `_NET_WM_STRUT_PARTIAL` if present on `win`.
    pub fn read_strut(&self, conn: &RustConnection, win: WindowId) -> Option<Strut> {
        let reply = conn
            .get_property(
                false,
                win,
                self.atoms._NET_WM_STRUT_PARTIAL,
                AtomEnum::CARDINAL,
                0,
                12,
            )
            .ok()?
            .reply()
            .ok()?;
        let mut vals = reply.value32()?;
        let left = vals.next()?;
        let right = vals.next()?;
        let top = vals.next()?;
        let bottom = vals.next()?;
        Some(Strut {
            left,
            right,
            top,
            bottom,
        })
    }
}

fn read_prop_string(conn: &RustConnection, win: WindowId, prop: Atom, ty: Atom) -> Option<String> {
    let reply = conn
        .get_property(false, win, prop, ty, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    if reply.value.is_empty() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&reply.value)
            .replace('\0', " ")
            .trim()
            .to_owned(),
    )
}

fn read_prop_atoms(conn: &RustConnection, win: WindowId, prop: Atom) -> Option<Vec<Atom>> {
    let reply = conn
        .get_property(false, win, prop, AtomEnum::ATOM, 0, 64)
        .ok()?
        .reply()
        .ok()?;
    Some(reply.value32()?.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_struts_reserves_max_edges() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let struts = [
            Strut {
                left: 0,
                right: 0,
                top: 28,
                bottom: 0,
            },
            Strut {
                left: 10,
                right: 0,
                top: 20,
                bottom: 32,
            },
        ];
        assert_eq!(apply_struts(screen, &struts), Rect::new(10, 28, 1910, 1020));
    }
}
