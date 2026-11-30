// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! Shared IPC protocol types and length-prefixed `MessagePack` framing for `ShakeWM` and `shakectl`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Unique X11 window identifier.
pub type WindowId = u32;

/// Zero-based workspace index.
pub type WorkspaceId = usize;

/// Axis-aligned rectangle in X11 screen coordinates (pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    /// Horizontal offset from the top-left corner of the root window.
    pub x: i32,
    /// Vertical offset from the top-left corner of the root window.
    pub y: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl Rect {
    /// Creates a new rectangle.
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns the right edge (`x + width`) saturating on overflow.
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.width.cast_signed())
    }

    /// Returns the bottom edge (`y + height`) saturating on overflow.
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.height.cast_signed())
    }

    /// Insets the rectangle uniformly on all four sides by `margin` pixels.
    #[must_use]
    pub const fn inset(self, margin: u32) -> Self {
        let double = margin.saturating_mul(2);
        let raw_w = self.width.saturating_sub(double);
        let raw_h = self.height.saturating_sub(double);
        let width = if raw_w < 1 { 1 } else { raw_w };
        let height = if raw_h < 1 { 1 } else { raw_h };
        Self {
            x: self.x.saturating_add(margin.cast_signed()),
            y: self.y.saturating_add(margin.cast_signed()),
            width,
            height,
        }
    }
}

/// Active window layout strategy.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "kind", content = "name", rename_all = "kebab-case")]
pub enum LayoutKind {
    /// Classic master area on the left with a vertical stack on the right.
    #[default]
    MasterStack,
    /// Recursive binary space partitioning alternating horizontal and vertical splits.
    Dwindle,
    /// Unconstrained floating windows.
    Floating,
    /// User-defined layout function evaluated in `main.rhai`.
    Custom(String),
}

/// Focus navigation direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FocusDirection {
    /// Focus the next managed window in stack order.
    Next,
    /// Focus the previous managed window in stack order.
    Prev,
}

/// Request sent from `shakectl` to `shakewm` over the Unix domain socket.
///
/// All runtime window manager actions (switching layouts, workspaces, monitors, floating,
/// fullscreen, spawning, closing, etc.) are executed through [`IpcRequest::Dispatch`] using
/// Rhai syntax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum IpcRequest {
    /// Ping the daemon to verify liveness.
    Ping,
    /// Reload `$XDG_CONFIG_HOME/ShakeWM/main.rhai`.
    Reload,
    /// Evaluate an unsandboxed Rhai snippet against the running WM (`shakectl dispatch`).
    Dispatch {
        /// Rhai source code to evaluate.
        code: String,
    },
    /// Query a snapshot of the window manager state.
    QueryState,
    /// Gracefully terminate `ShakeWM`.
    Quit,
}

/// Physical or virtual display output discovered via `XRandR`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    /// Output name reported by `XRandR` (e.g. `"DP-1"`, `"HDMI-1"`, or `"default"`).
    pub name: String,
    /// Monitor bounding rectangle in root coordinates.
    pub rect: Rect,
    /// Whether this output is the primary monitor.
    pub primary: bool,
    /// Currently active workspace index on this monitor.
    pub active_workspace: WorkspaceId,
}

/// Snapshot of window manager runtime state returned by [`IpcRequest::QueryState`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WmStateSnapshot {
    /// Active `ShakeWM` `SemVer` string.
    pub version: String,
    /// Currently active monitor index.
    pub active_monitor: usize,
    /// Discovered `XRandR` monitors.
    pub monitors: Vec<MonitorInfo>,
    /// Currently active workspace index.
    pub active_workspace: WorkspaceId,
    /// Total number of configured workspaces.
    pub workspace_count: usize,
    /// Currently active layout.
    pub layout: LayoutKind,
    /// Currently focused window, if any.
    pub focused_window: Option<WindowId>,
    /// Currently fullscreen window on the active workspace, if any.
    pub fullscreen_window: Option<WindowId>,
    /// Managed window identifiers on the active workspace.
    pub managed_windows: Vec<WindowId>,
    /// Floating window identifiers on the active workspace.
    pub floating_windows: Vec<WindowId>,
    /// Active monitor geometry in pixels.
    pub screen: Rect,
}

/// Response returned from `shakewm` to `shakectl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum IpcResponse {
    /// Command succeeded with an optional human-readable message.
    Ok {
        /// Optional status message.
        message: Option<String>,
    },
    /// State query succeeded.
    State {
        /// Runtime window manager state snapshot.
        state: WmStateSnapshot,
    },
    /// Command failed with an error message.
    Error {
        /// Human-readable error explanation.
        message: String,
    },
}

/// Wire framing and serialization errors for IPC messages.
#[derive(Debug, Error)]
pub enum ProtocolError {
    /// `MessagePack` serialization failed.
    #[error("IPC MessagePack encode error: {0}")]
    Encode(#[from] rmp_serde::encode::Error),
    /// `MessagePack` deserialization failed.
    #[error("IPC MessagePack decode error: {0}")]
    Decode(#[from] rmp_serde::decode::Error),
    /// Frame exceeded the maximum permitted payload size.
    #[error("IPC frame too large: {size} bytes (max {max} bytes)")]
    FrameTooLarge {
        /// Observed frame size in bytes.
        size: usize,
        /// Configured maximum size in bytes.
        max: usize,
    },
}

/// Maximum allowed IPC message payload size (1 MiB).
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Length-prefix header size in bytes (big-endian `u32`).
const HEADER_LEN: usize = 4;

/// Encodes a serializable IPC message as a 4-byte length-prefixed `MessagePack` frame.
///
/// # Errors
///
/// Returns [`ProtocolError::Encode`] if serialization fails or [`ProtocolError::FrameTooLarge`]
/// if the serialized payload exceeds [`MAX_FRAME_BYTES`].
pub fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, ProtocolError> {
    let payload = rmp_serde::to_vec_named(value)?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            size: payload.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    let len_u32 = u32::try_from(payload.len()).map_err(|_| ProtocolError::FrameTooLarge {
        size: payload.len(),
        max: MAX_FRAME_BYTES,
    })?;
    let mut frame = Vec::with_capacity(HEADER_LEN + payload.len());
    frame.extend_from_slice(&len_u32.to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Extracts and decodes the first length-prefixed `MessagePack` frame from `buffer`.
///
/// Returns `Ok(None)` if no complete frame is available yet. Consumes the decoded frame
/// bytes from `buffer` on success.
///
/// # Errors
///
/// Returns [`ProtocolError::FrameTooLarge`] if the advertised length exceeds
/// [`MAX_FRAME_BYTES`], or [`ProtocolError::Decode`] if the payload is malformed.
pub fn try_decode_frame<T: for<'de> Deserialize<'de>>(
    buffer: &mut Vec<u8>,
) -> Result<Option<T>, ProtocolError> {
    if buffer.len() < HEADER_LEN {
        return Ok(None);
    }

    let len_bytes: [u8; HEADER_LEN] = [buffer[0], buffer[1], buffer[2], buffer[3]];
    let payload_len = usize::try_from(u32::from_be_bytes(len_bytes)).unwrap_or(usize::MAX);
    if payload_len > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            size: payload_len,
            max: MAX_FRAME_BYTES,
        });
    }

    let total_len = HEADER_LEN + payload_len;
    if buffer.len() < total_len {
        return Ok(None);
    }

    let parsed = rmp_serde::from_slice(&buffer[HEADER_LEN..total_len])?;
    buffer.drain(..total_len);
    Ok(Some(parsed))
}

/// Resolves the default Unix domain socket path for `ShakeWM`.
///
/// Uses `$XDG_RUNTIME_DIR/shakewm-<display>.sock`, falling back to `/tmp/shakewm-<display>.sock`.
pub fn default_socket_path(display: Option<&str>) -> PathBuf {
    let base =
        std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    let raw_display = display
        .map(ToOwned::to_owned)
        .or_else(|| std::env::var("DISPLAY").ok())
        .unwrap_or_else(|| "0".to_owned());
    let sanitized: String = raw_display
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    base.join(format!("shakewm-{sanitized}.sock"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_ipc_frame() -> Result<(), ProtocolError> {
        let req = IpcRequest::Dispatch {
            code: r#"layout("dwindle"); workspace(2)"#.to_owned(),
        };
        let mut buf = encode_frame(&req)?;
        let decoded: Option<IpcRequest> = try_decode_frame(&mut buf)?;
        assert_eq!(decoded, Some(req));
        assert_eq!(buf, Vec::<u8>::new());
        Ok(())
    }

    #[test]
    fn partial_frame_returns_none() -> Result<(), ProtocolError> {
        let full = encode_frame(&IpcRequest::Ping)?;
        let mut partial = full[..full.len().saturating_sub(1)].to_vec();
        let decoded: Option<IpcRequest> = try_decode_frame(&mut partial)?;
        assert_eq!(decoded, None);
        Ok(())
    }
}
