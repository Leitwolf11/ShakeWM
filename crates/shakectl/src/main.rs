// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! `shakectl` — Minimal Unix domain socket + `MessagePack` CLI controller for `ShakeWM`.
//!
//! Runtime window manager actions are executed via `shakectl dispatch '<Rhai code>'`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::{Shell, generate};
use clap_complete_nushell::Nushell;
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
    /// Generate shell completion scripts (Bash, Zsh, Fish, Elvish, PowerShell, Nushell).
    Completions {
        /// Target shell to generate completions for.
        shell: CompletionShell,
    },
    /// Terminate `shakewm`.
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CompletionShell {
    Bash,
    Elvish,
    Fish,
    Nushell,
    #[value(name = "powershell")]
    PowerShell,
    Zsh,
}

fn write_completions(shell: CompletionShell, out: &mut impl Write) {
    let mut cmd = Cli::command();
    match shell {
        CompletionShell::Bash => generate(Shell::Bash, &mut cmd, "shakectl", out),
        CompletionShell::Elvish => generate(Shell::Elvish, &mut cmd, "shakectl", out),
        CompletionShell::Fish => generate(Shell::Fish, &mut cmd, "shakectl", out),
        CompletionShell::PowerShell => generate(Shell::PowerShell, &mut cmd, "shakectl", out),
        CompletionShell::Zsh => generate(Shell::Zsh, &mut cmd, "shakectl", out),
        CompletionShell::Nushell => generate(Nushell, &mut cmd, "shakectl", out),
    }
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

    let request = match cli.command {
        Command::Completions { shell } => {
            let mut buf = Vec::new();
            write_completions(shell, &mut buf);
            if let Err(err) = std::io::stdout().write_all(&buf)
                && err.kind() != std::io::ErrorKind::BrokenPipe
            {
                eprintln!("shakectl: failed to write completions: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
        Command::Ping => IpcRequest::Ping,
        Command::Reload => IpcRequest::Reload,
        Command::Dispatch { code } => IpcRequest::Dispatch { code },
        Command::State => IpcRequest::QueryState,
        Command::Quit => IpcRequest::Quit,
    };

    let socket = cli.socket.unwrap_or_else(|| default_socket_path(None));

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_completions_for_all_supported_shells() {
        for shell in [
            CompletionShell::Bash,
            CompletionShell::Elvish,
            CompletionShell::Fish,
            CompletionShell::Nushell,
            CompletionShell::PowerShell,
            CompletionShell::Zsh,
        ] {
            let mut buf = Vec::new();
            write_completions(shell, &mut buf);
            let script = String::from_utf8_lossy(&buf);
            assert!(!script.is_empty());
            assert!(script.contains("shakectl"));
            assert!(script.contains("dispatch"));
        }
    }
}
