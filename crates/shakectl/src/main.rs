// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! `shakectl` — CLI controller communicating with `shakewm` over a Unix domain socket.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, connect, recv,
    send, socket_with,
};
use shakewm_protocol::{
    FocusDirection, IpcRequest, IpcResponse, LayoutKind, ProtocolError, default_socket_path,
    encode_frame, try_decode_frame,
};
use thiserror::Error;

/// Control a running `ShakeWM` instance over its Unix domain socket.
#[derive(Debug, Parser)]
#[command(name = "shakectl", version, about)]
struct Cli {
    /// Override the Unix domain socket path.
    #[arg(short, long, env = "SHAKEWM_SOCKET")]
    socket: Option<PathBuf>,

    /// Emit raw JSON responses.
    #[arg(long)]
    json: bool,

    /// Subcommand to execute.
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check whether `shakewm` is responsive.
    Ping,
    /// Reload `main.rhai`.
    Reload,
    /// Switch the active workspace layout.
    Layout {
        /// Layout name (`master-stack`, `dwindle`, `floating`, or a custom Rhai layout name).
        name: String,
    },
    /// Move focus to the next or previous window.
    Focus {
        /// Focus cycle direction.
        direction: CliDirection,
    },
    /// Close the currently focused window.
    Close,
    /// Switch to a zero-based workspace index.
    Workspace {
        /// Target workspace index (0-based).
        index: usize,
    },
    /// Move the focused window to a zero-based workspace index.
    MoveToWorkspace {
        /// Destination workspace index (0-based).
        index: usize,
    },
    /// Toggle floating mode on the focused window.
    ToggleFloating,
    /// Spawn a shell command via `ShakeWM`.
    Spawn {
        /// Command string to execute.
        command: String,
    },
    /// Dispatch a Rhai snippet (equivalent to `hyprctl dispatch` with Rhai syntax).
    Dispatch {
        /// Rhai code to evaluate (e.g. `'layout("dwindle"); workspace(2)'`).
        code: String,
    },
    /// Query window manager state.
    State,
    /// Terminate `shakewm`.
    Quit,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliDirection {
    Next,
    Prev,
}

#[derive(Debug, Error)]
enum CtlError {
    #[error("OS socket error: {0}")]
    Os(#[from] rustix::io::Errno),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("JSON formatting error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("server closed IPC connection without a response")]
    UnexpectedEof,
}

fn send_request(socket_path: &Path, request: &IpcRequest) -> Result<IpcResponse, CtlError> {
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )?;
    let addr = SocketAddrUnix::new(socket_path.as_os_str().as_encoded_bytes())?;
    connect(&fd, &addr)?;

    let encoded = encode_frame(request)?;
    send(&fd, &encoded, SendFlags::NOSIGNAL)?;

    let mut buf = Vec::with_capacity(256);
    let mut chunk = [0u8; 4096];
    loop {
        let (n, _) = recv(&fd, &mut chunk, RecvFlags::empty())?;
        if n == 0 {
            return Err(CtlError::UnexpectedEof);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(response) = try_decode_frame::<IpcResponse>(&mut buf)? {
            return Ok(response);
        }
    }
}

fn parse_layout(name: &str) -> LayoutKind {
    match name {
        "master-stack" => LayoutKind::MasterStack,
        "dwindle" => LayoutKind::Dwindle,
        "floating" => LayoutKind::Floating,
        other => LayoutKind::Custom(other.to_owned()),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let socket = cli.socket.unwrap_or_else(|| default_socket_path(None));

    let request = match cli.command {
        Command::Ping => IpcRequest::Ping,
        Command::Reload => IpcRequest::Reload,
        Command::Layout { name } => IpcRequest::SetLayout {
            layout: parse_layout(&name),
        },
        Command::Focus { direction } => IpcRequest::Focus {
            direction: match direction {
                CliDirection::Next => FocusDirection::Next,
                CliDirection::Prev => FocusDirection::Prev,
            },
        },
        Command::Close => IpcRequest::CloseFocused,
        Command::Workspace { index } => IpcRequest::SwitchWorkspace { workspace: index },
        Command::MoveToWorkspace { index } => IpcRequest::MoveToWorkspace { workspace: index },
        Command::ToggleFloating => IpcRequest::ToggleFloating,
        Command::Spawn { command } => IpcRequest::Spawn { command },
        Command::Dispatch { code } => IpcRequest::Dispatch { code },
        Command::State => IpcRequest::QueryState,
        Command::Quit => IpcRequest::Quit,
    };

    match send_request(&socket, &request) {
        Ok(resp) => {
            if cli.json {
                match serde_json::to_string_pretty(&resp) {
                    Ok(out) => println!("{out}"),
                    Err(err) => {
                        eprintln!("shakectl: {err}");
                        return ExitCode::FAILURE;
                    }
                }
            } else {
                match &resp {
                    IpcResponse::Ok { message } => {
                        if let Some(msg) = message {
                            println!("{msg}");
                        }
                    }
                    IpcResponse::State { state } => {
                        if let Ok(out) = serde_json::to_string_pretty(state) {
                            println!("{out}");
                        }
                    }
                    IpcResponse::Error { message } => {
                        eprintln!("error: {message}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!(
                "shakectl: failed to communicate with `{}`: {err}",
                socket.display()
            );
            ExitCode::FAILURE
        }
    }
}
