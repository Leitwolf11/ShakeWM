// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! `shakewm` X11 window manager executable.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use shakewm_config::{default_config_path, load_from_path};
use shakewm_core::{ShakeWm, WmOptions};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// `ShakeWM` — A fast, scriptable X11 window manager configured in Rhai.
#[derive(Debug, Parser)]
#[command(name = "shakewm", version, about)]
struct Cli {
    /// Path to `main.rhai` (defaults to `$XDG_CONFIG_HOME/ShakeWM/main.rhai`).
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// X11 `DISPLAY` to manage (defaults to `$DISPLAY`).
    #[arg(short, long)]
    display: Option<String>,

    /// Unix socket path for `shakectl` IPC.
    #[arg(short, long)]
    socket: Option<PathBuf>,

    /// Validate `main.rhai` and exit without connecting to X11.
    #[arg(long)]
    check_config: bool,
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer());

    #[cfg(feature = "tracy")]
    let registry = registry.with(tracing_tracy::TracyLayer::default());

    registry.init();
}

fn main() -> ExitCode {
    init_tracing();
    let cli = Cli::parse();

    if cli.check_config {
        let path = cli.config.unwrap_or_else(default_config_path);
        match load_from_path(&path) {
            Ok(_) => {
                tracing::info!(path = %path.display(), "configuration is valid");
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                tracing::error!("{err}");
                return ExitCode::FAILURE;
            }
        }
    }

    let wm = ShakeWm::new(WmOptions {
        display: cli.display,
        config_path: cli.config,
        socket_path: cli.socket,
    });

    match wm.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("ShakeWM exited with error: {err}");
            ExitCode::FAILURE
        }
    }
}
