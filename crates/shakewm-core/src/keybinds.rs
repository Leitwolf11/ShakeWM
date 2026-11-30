// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! `xkbcommon`-backed keybinding parser, action dispatcher, and X11 key grabber.

use rustc_hash::FxHashMap;
use shakewm_protocol::{FocusDirection, LayoutKind, WindowId, WorkspaceId};
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, KeyButMask, ModMask};
use x11rb::rust_connection::RustConnection;
use xkbcommon::xkb;

/// Parsed keybinding action triggered by a hotkey or IPC command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Execute a shell command via `/bin/sh -c`.
    Spawn(String),
    /// Close the currently focused window.
    Close,
    /// Reload `main.rhai`.
    Reload,
    /// Cycle focus to next or previous window.
    Focus(FocusDirection),
    /// Switch active workspace.
    SwitchWorkspace(WorkspaceId),
    /// Move focused window to a workspace.
    MoveToWorkspace(WorkspaceId),
    /// Change active workspace layout.
    SetLayout(LayoutKind),
    /// Toggle floating mode on the focused window.
    ToggleFloating,
    /// Toggle fullscreen mode on the focused window.
    ToggleFullscreen,
    /// Cycle focus to the next or previous monitor.
    FocusMonitor(FocusDirection),
    /// Move the focused window to the next or previous monitor.
    MoveToMonitor(FocusDirection),
    /// Terminate `ShakeWM`.
    Quit,
}

/// Normalized `(modifier_mask, keysym)` keybinding trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    /// Relevant modifier bits (`Shift`, `Control`, `Mod1`, `Mod4`).
    pub modifiers: u16,
    /// Resolved `xkbcommon` keysym (case-folded to lowercase for ASCII letters).
    pub keysym: u32,
}

/// Modifier bits stripped during matching (`NumLock` = Mod2, `CapsLock` = Lock).
const RELEVANT_MODS: u16 = 0x0001 | 0x0004 | 0x0008 | 0x0040; // SHIFT | CONTROL | MOD1 | MOD4

/// Modifiers combinations grabbed alongside each binding to ignore CapsLock/NumLock.
const LOCK_MASKS: [u16; 4] = [0, 0x0002, 0x0010, 0x0012]; // 0, Lock, Mod2, Lock|Mod2

/// Compiled keybinding lookup table.
#[derive(Debug, Default)]
pub struct KeybindTable {
    entries: FxHashMap<KeyCombo, Action>,
}

impl KeybindTable {
    /// Builds a [`KeybindTable`] from the string map in `ShakeConfig`.
    pub fn from_config(raw: &FxHashMap<String, String>) -> Self {
        let mut entries = FxHashMap::default();
        for (combo_str, action_str) in raw {
            match (parse_combo(combo_str), parse_action(action_str)) {
                (Some(combo), Some(action)) => {
                    entries.insert(combo, action);
                }
                (None, _) => {
                    tracing::warn!(combo = combo_str, "ignoring unrecognized keybinding combo");
                }
                (_, None) => {
                    tracing::warn!(
                        combo = combo_str,
                        action = action_str,
                        "ignoring unrecognized keybinding action"
                    );
                }
            }
        }
        Self { entries }
    }

    /// Looks up the [`Action`] for a pressed X11 modifier state and resolved `xkbcommon` keysym.
    pub fn lookup(&self, state: KeyButMask, keysym: xkb::Keysym) -> Option<&Action> {
        let mods = u16::from(state) & RELEVANT_MODS;
        let sym = normalize_keysym(keysym.raw());
        self.entries.get(&KeyCombo {
            modifiers: mods,
            keysym: sym,
        })
    }

    /// Grabs all configured key combinations on `root` using `keymap` to resolve keycodes.
    pub fn grab_all(&self, conn: &RustConnection, root: WindowId, keymap: &xkb::Keymap) {
        let _ = conn.ungrab_key(x11rb::protocol::xproto::Grab::ANY, root, ModMask::ANY);

        let sym_to_codes = build_keysym_to_keycodes(keymap);
        for combo in self.entries.keys() {
            let Some(codes) = sym_to_codes.get(&combo.keysym) else {
                continue;
            };
            for &keycode in codes {
                for &lock_mask in &LOCK_MASKS {
                    let mod_mask = ModMask::from(combo.modifiers | lock_mask);
                    let _ = conn.grab_key(
                        false,
                        root,
                        mod_mask,
                        keycode,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    );
                }
            }
        }
    }
}

/// Parses a human-readable keybinding string such as `"Mod4+Shift+Return"`.
pub fn parse_combo(input: &str) -> Option<KeyCombo> {
    let mut modifiers = 0u16;
    let mut key_part: Option<&str> = None;

    for token in input.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match token.to_ascii_lowercase().as_str() {
            "shift" => modifiers |= 0x0001,
            "ctrl" | "control" => modifiers |= 0x0004,
            "alt" | "mod1" => modifiers |= 0x0008,
            "super" | "mod4" | "win" => modifiers |= 0x0040,
            _ => key_part = Some(token),
        }
    }

    let key_name = key_part?;
    let sym = xkb::keysym_from_name(key_name, xkb::KEYSYM_CASE_INSENSITIVE);
    if sym == xkb::Keysym::NoSymbol {
        return None;
    }

    Some(KeyCombo {
        modifiers,
        keysym: normalize_keysym(sym.raw()),
    })
}

/// Parses a keybinding action string from `main.rhai`.
pub fn parse_action(input: &str) -> Option<Action> {
    let trimmed = input.trim();
    if let Some(cmd) = trimmed.strip_prefix("spawn:") {
        return Some(Action::Spawn(cmd.trim().to_owned()));
    }
    if let Some(ws) = trimmed.strip_prefix("workspace:") {
        return ws
            .trim()
            .parse::<WorkspaceId>()
            .ok()
            .map(Action::SwitchWorkspace);
    }
    if let Some(ws) = trimmed.strip_prefix("move-workspace:") {
        return ws
            .trim()
            .parse::<WorkspaceId>()
            .ok()
            .map(Action::MoveToWorkspace);
    }
    if let Some(layout) = trimmed.strip_prefix("layout:") {
        let kind = match layout.trim() {
            "master-stack" => LayoutKind::MasterStack,
            "dwindle" => LayoutKind::Dwindle,
            "floating" => LayoutKind::Floating,
            other => LayoutKind::Custom(other.to_owned()),
        };
        return Some(Action::SetLayout(kind));
    }

    match trimmed {
        "close" => Some(Action::Close),
        "reload" => Some(Action::Reload),
        "focus:next" => Some(Action::Focus(FocusDirection::Next)),
        "focus:prev" => Some(Action::Focus(FocusDirection::Prev)),
        "focus-monitor:next" => Some(Action::FocusMonitor(FocusDirection::Next)),
        "focus-monitor:prev" => Some(Action::FocusMonitor(FocusDirection::Prev)),
        "move-monitor:next" => Some(Action::MoveToMonitor(FocusDirection::Next)),
        "move-monitor:prev" => Some(Action::MoveToMonitor(FocusDirection::Prev)),
        "toggle-floating" => Some(Action::ToggleFloating),
        "toggle-fullscreen" => Some(Action::ToggleFullscreen),
        "quit" => Some(Action::Quit),
        _ => None,
    }
}

const fn normalize_keysym(raw: u32) -> u32 {
    if raw >= 0x0041 && raw <= 0x005A {
        raw + 0x20
    } else {
        raw
    }
}

fn build_keysym_to_keycodes(keymap: &xkb::Keymap) -> FxHashMap<u32, Vec<u8>> {
    let mut map: FxHashMap<u32, Vec<u8>> = FxHashMap::default();
    let min_kc = keymap.min_keycode().raw();
    let max_kc = keymap.max_keycode().raw();
    for raw_kc in min_kc..=max_kc {
        let Ok(kc_u8) = u8::try_from(raw_kc) else {
            continue;
        };
        let kc = xkb::Keycode::new(raw_kc);
        let syms = keymap.key_get_syms_by_level(kc, 0, 0);
        for &sym in syms {
            map.entry(normalize_keysym(sym.raw()))
                .or_default()
                .push(kc_u8);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_combos_and_actions() {
        let combo = parse_combo("Mod4+Shift+Return");
        assert!(combo.is_some());
        if let Some(c) = combo {
            assert_eq!(c.modifiers, 0x0040 | 0x0001);
            assert_eq!(c.keysym, xkb::Keysym::Return.raw());
        }

        assert_eq!(
            parse_action("spawn:alacritty"),
            Some(Action::Spawn("alacritty".to_owned()))
        );
        assert_eq!(
            parse_action("workspace:2"),
            Some(Action::SwitchWorkspace(2))
        );
        assert_eq!(
            parse_action("move-workspace:4"),
            Some(Action::MoveToWorkspace(4))
        );
        assert_eq!(
            parse_action("toggle-floating"),
            Some(Action::ToggleFloating)
        );
        assert_eq!(
            parse_action("layout:dwindle"),
            Some(Action::SetLayout(LayoutKind::Dwindle))
        );
    }
}
