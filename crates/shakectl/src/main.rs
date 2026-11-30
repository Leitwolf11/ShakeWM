// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! `shakectl` — Minimal Unix domain socket + `MessagePack` CLI controller for `ShakeWM`.
//!
//! Runtime window manager actions are executed via `shakectl dispatch '<Rhai code>'`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, connect, recv,
    send, socket_with,
};
use shakewm_protocol::{
    IpcRequest, IpcResponse, ProtocolError, default_socket_path, encode_frame, try_decode_frame,
};
use thiserror::Error;

/// Control a running `ShakeWM` instance over its Unix domain socket (`MessagePack`).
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
    /// Evaluate an unsandboxed Rhai snippet against the running WM.
    Dispatch {
        /// Rhai code to execute (e.g. `'layout("dwindle"); workspace(2)'`).
        code: String,
    },
    /// Query window manager state (monitors, workspaces, windows, layout).
    State,
    /// Terminate `shakewm`.
    Quit,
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

fn main() -> ExitCode {
    let cli = Cli::parse();
    let socket = cli.socket.unwrap_or_else(|| default_socket_path(None));

    let request = match cli.command {
        Command::Ping => IpcRequest::Ping,
        Command::Reload => IpcRequest::Reload,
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
