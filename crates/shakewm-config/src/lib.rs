// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! Rhai configuration loader, `ariadne` diagnostic renderer, and `notify` hot-reload watcher.
//!
//! Configuration is loaded from `$XDG_CONFIG_HOME/ShakeWM/main.rhai`, falling back to
//! `$HOME/.config/ShakeWM/main.rhai`. Rhai runs **unsandboxed** so users have full scripting
//! power, while invalid reloads are reported via [`ariadne`] and fall back to the last known
//! good configuration.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ariadne::{Color, Label, Report, ReportKind, Source};
use lasso::{Spur, ThreadedRodeo};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use rhai::{AST, Dynamic, Engine, EvalAltResult, Map, Position, Scope};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use shakewm_layout::{CustomLayoutProvider, LayoutParams, Placement};
use shakewm_protocol::{LayoutKind, Rect, WindowId, WorkspaceId};
use thiserror::Error;

/// Configuration for the built-in status bar (`shakebar`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarConfig {
    /// Whether the built-in bar is enabled.
    pub enabled: bool,
    /// Height of the bar in pixels.
    pub height: u32,
    /// Background color (`0xAARRGGBB`).
    pub background: u32,
    /// Foreground text color (`0xAARRGGBB`).
    pub foreground: u32,
    /// Accent color for the active workspace pill (`0xAARRGGBB`).
    pub accent: u32,
    /// Font family name passed to `cosmic-text`.
    pub font_family: String,
    /// Font size in pixels.
    pub font_size: u32,
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            height: 28,
            background: 0xFF1A_1B26,
            foreground: 0xFFC0_CAF5,
            accent: 0xFF7A_A2F7,
            font_family: "monospace".to_owned(),
            font_size: 13,
        }
    }
}

/// Configuration for reparenting window titlebars and borders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecorationConfig {
    /// Whether reparenting titlebars are drawn above managed windows.
    pub titlebar_enabled: bool,
    /// Titlebar height in pixels when enabled.
    pub titlebar_height: u32,
    /// Window border width in pixels.
    pub border_width: u32,
    /// Focused window border/titlebar color (`0xAARRGGBB`).
    pub border_focused: u32,
    /// Unfocused window border/titlebar color (`0xAARRGGBB`).
    pub border_unfocused: u32,
    /// Titlebar text color (`0xAARRGGBB`).
    pub titlebar_text: u32,
}

impl Default for DecorationConfig {
    fn default() -> Self {
        Self {
            titlebar_enabled: true,
            titlebar_height: 24,
            border_width: 2,
            border_focused: 0xFF7A_A2F7,
            border_unfocused: 0xFF41_4868,
            titlebar_text: 0xFFC0_CAF5,
        }
    }
}

/// Declarative matching rule applied when a new X11 window is mapped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WindowRule {
    /// Optional substring matched against `WM_CLASS` (case-insensitive).
    pub class: Option<String>,
    /// Optional substring matched against `WM_NAME` / title (case-insensitive).
    pub title: Option<String>,
    /// Optional zero-based workspace index to place matching windows on.
    pub workspace: Option<WorkspaceId>,
    /// If `Some(true)`, open matching windows in floating mode.
    pub floating: Option<bool>,
}

impl WindowRule {
    /// Returns `true` if this rule matches the given window `class` and `title`.
    pub fn matches(&self, class: &str, title: &str) -> bool {
        let class_ok = self.class.as_ref().is_none_or(|needle| {
            class
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase())
        });
        let title_ok = self.title.as_ref().is_none_or(|needle| {
            title
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase())
        });
        class_ok && title_ok && (self.class.is_some() || self.title.is_some())
    }
}

/// Complete runtime configuration for `ShakeWM`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShakeConfig {
    /// Default layout strategy for workspaces.
    pub default_layout: LayoutKind,
    /// Labels for configured workspaces (determines workspace count; minimum 1).
    pub workspaces: Vec<String>,
    /// Outer gap in pixels.
    pub outer_gap: u32,
    /// Inner gap in pixels.
    pub inner_gap: u32,
    /// Master ratio for `MasterStack`.
    pub master_ratio: f64,
    /// Master window count for `MasterStack`.
    pub master_count: usize,
    /// Built-in status bar settings.
    pub bar: BarConfig,
    /// Reparenting titlebar and border settings.
    pub decoration: DecorationConfig,
    /// Keybindings mapping combo strings (e.g. `"Mod4+Return"`) to actions.
    pub keybinds: FxHashMap<String, String>,
    /// Window placement and floating rules evaluated on map.
    pub rules: Vec<WindowRule>,
}

impl Default for ShakeConfig {
    fn default() -> Self {
        let mut keybinds = FxHashMap::default();
        keybinds.insert("Mod4+Return".to_owned(), "spawn:xterm".to_owned());
        keybinds.insert("Mod4+Shift+q".to_owned(), "close".to_owned());
        keybinds.insert("Mod4+Shift+r".to_owned(), "reload".to_owned());
        keybinds.insert("Mod4+Shift+space".to_owned(), "toggle-floating".to_owned());
        keybinds.insert("Mod4+j".to_owned(), "focus:next".to_owned());
        keybinds.insert("Mod4+k".to_owned(), "focus:prev".to_owned());
        for idx in 1..=9 {
            keybinds.insert(format!("Mod4+{idx}"), format!("workspace:{}", idx - 1));
            keybinds.insert(
                format!("Mod4+Shift+{idx}"),
                format!("move-workspace:{}", idx - 1),
            );
        }
        Self {
            default_layout: LayoutKind::MasterStack,
            workspaces: (1..=9).map(|n| n.to_string()).collect(),
            outer_gap: 8,
            inner_gap: 8,
            master_ratio: 0.55,
            master_count: 1,
            bar: BarConfig::default(),
            decoration: DecorationConfig::default(),
            keybinds,
            rules: Vec::new(),
        }
    }
}

/// Errors produced when locating, reading, parsing, or evaluating `main.rhai`.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Failed to read the configuration file from disk.
    #[error("failed to read config file `{path}`: {source}")]
    Io {
        /// File path that failed to load.
        path: PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// Rhai compilation or evaluation failed; `diagnostic` holds an `ariadne`-formatted report.
    #[error("Rhai configuration error:\n{diagnostic}")]
    Rhai {
        /// Rendered `ariadne` diagnostic string.
        diagnostic: String,
    },
    /// File watcher initialization failed.
    #[error("failed to start config file watcher: {0}")]
    Watch(#[from] notify::Error),
}

/// Resolves the default configuration file path:
/// `$XDG_CONFIG_HOME/ShakeWM/main.rhai`, or `$HOME/.config/ShakeWM/main.rhai`.
pub fn default_config_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("ShakeWM").join("main.rhai");
    }
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    home.join(".config").join("ShakeWM").join("main.rhai")
}

/// Loaded configuration alongside its compiled Rhai AST for custom layout evaluation.
#[derive(Debug)]
pub struct LoadedConfig {
    /// Parsed [`ShakeConfig`] values.
    pub config: ShakeConfig,
    /// Compiled Rhai AST (retained to invoke custom layout functions).
    ast: AST,
    /// Shared unsandboxed Rhai engine.
    engine: Arc<Engine>,
    /// Interned identifier pool for fast runtime lookups.
    interner: Arc<ThreadedRodeo>,
}

impl LoadedConfig {
    /// Returns a default configuration with an empty Rhai AST.
    pub fn fallback_default() -> Self {
        let engine = Arc::new(build_unsandboxed_engine());
        Self {
            config: ShakeConfig::default(),
            ast: AST::empty(),
            engine,
            interner: Arc::new(ThreadedRodeo::default()),
        }
    }

    /// Interns a string into the config engine's shared string pool.
    pub fn intern(&self, text: &str) -> Spur {
        self.interner.get_or_intern(text)
    }
}

impl CustomLayoutProvider for LoadedConfig {
    fn compute(
        &self,
        name: &str,
        windows: &[WindowId],
        params: LayoutParams,
    ) -> Option<Vec<Placement>> {
        let fn_name = format!("layout_{name}");
        let mut scope = Scope::new();
        let win_array: rhai::Array = windows
            .iter()
            .map(|&w| Dynamic::from(i64::from(w)))
            .collect();
        let area_map = rect_to_map(params.work_area);

        let result: Result<rhai::Array, Box<EvalAltResult>> = self.engine.call_fn(
            &mut scope,
            &self.ast,
            &fn_name,
            (win_array, area_map, i64::from(params.inner_gap)),
        );

        let arr = match result {
            Ok(a) => a,
            Err(err) => {
                tracing::warn!(layout = name, error = %err, "custom Rhai layout failed; falling back");
                return None;
            }
        };

        let mut placements = Vec::with_capacity(arr.len());
        for item in arr {
            let map = item.try_cast::<Map>()?;
            let window = u32::try_from(map.get("window")?.as_int().ok()?).ok()?;
            let x = i32::try_from(map.get("x")?.as_int().ok()?).ok()?;
            let y = i32::try_from(map.get("y")?.as_int().ok()?).ok()?;
            let width = u32::try_from(map.get("width")?.as_int().ok()?).ok()?;
            let height = u32::try_from(map.get("height")?.as_int().ok()?).ok()?;
            placements.push(Placement {
                window,
                rect: Rect::new(x, y, width.max(1), height.max(1)),
            });
        }

        Some(placements)
    }
}

fn rect_to_map(rect: Rect) -> Map {
    let mut map = Map::new();
    map.insert("x".into(), Dynamic::from(i64::from(rect.x)));
    map.insert("y".into(), Dynamic::from(i64::from(rect.y)));
    map.insert("width".into(), Dynamic::from(i64::from(rect.width)));
    map.insert("height".into(), Dynamic::from(i64::from(rect.height)));
    map
}

/// Builds an unsandboxed Rhai [`Engine`] with unlimited expression/operation limits.
pub fn build_unsandboxed_engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_max_expr_depths(0, 0);
    engine.set_max_call_levels(0);
    engine.set_max_operations(0);
    engine.set_max_string_size(0);
    engine.set_max_array_size(0);
    engine.set_max_map_size(0);
    engine.register_fn("env", |key: &str| -> String {
        std::env::var(key).unwrap_or_default()
    });
    engine
}

/// Loads and evaluates a `main.rhai` configuration file from `path`.
///
/// # Errors
///
/// Returns [`ConfigError::Io`] if the file cannot be read, or [`ConfigError::Rhai`] containing
/// an `ariadne`-formatted diagnostic if compilation or evaluation fails.
pub fn load_from_path(path: &Path) -> Result<LoadedConfig, ConfigError> {
    let source = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let name = path.display().to_string();
    load_from_str(&name, &source)
}

/// Compiles and evaluates a Rhai configuration script from an in-memory string.
///
/// The script should return a map matching [`ShakeConfig`] (or bind a `config` map variable).
///
/// # Errors
///
/// Returns [`ConfigError::Rhai`] with an `ariadne`-formatted diagnostic on syntax or runtime errors.
pub fn load_from_str(source_name: &str, source: &str) -> Result<LoadedConfig, ConfigError> {
    let engine = Arc::new(build_unsandboxed_engine());
    let ast = engine.compile(source).map_err(|err| ConfigError::Rhai {
        diagnostic: render_ariadne(source_name, source, err.position(), &err.to_string()),
    })?;

    let mut scope = Scope::new();
    let value: Dynamic = engine
        .eval_ast_with_scope(&mut scope, &ast)
        .map_err(|err| ConfigError::Rhai {
            diagnostic: render_ariadne(source_name, source, err.position(), &err.to_string()),
        })?;

    let target_value = if value.is_unit() {
        scope
            .get_value::<Dynamic>("config")
            .unwrap_or_else(|| Dynamic::from(Map::new()))
    } else {
        value
    };

    let config: ShakeConfig =
        rhai::serde::from_dynamic(&target_value).map_err(|err| ConfigError::Rhai {
            diagnostic: render_ariadne(
                source_name,
                source,
                Position::NONE,
                &format!("config schema mismatch: {err}"),
            ),
        })?;

    Ok(LoadedConfig {
        config,
        ast,
        engine,
        interner: Arc::new(ThreadedRodeo::default()),
    })
}

fn render_ariadne(source_name: &str, source: &str, pos: Position, message: &str) -> String {
    let offset = position_to_byte_offset(source, pos);
    let end = (offset + 1).min(source.len().max(1));
    let mut output = Vec::new();
    let report = Report::build(ReportKind::Error, (source_name, offset..end))
        .with_message("ShakeWM Rhai configuration error")
        .with_label(
            Label::new((source_name, offset..end))
                .with_message(message)
                .with_color(Color::Red),
        )
        .finish();

    if report
        .write((source_name, Source::from(source)), &mut output)
        .is_err()
    {
        return message.to_owned();
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn position_to_byte_offset(source: &str, pos: Position) -> usize {
    let Some(line) = pos.line() else {
        return 0;
    };
    let col = pos.position().unwrap_or(1);
    let mut offset = 0usize;
    for (idx, line_str) in source.split_inclusive('\n').enumerate() {
        if idx + 1 == line {
            let col_offset = line_str
                .char_indices()
                .nth(col.saturating_sub(1))
                .map_or(line_str.len(), |(i, _)| i);
            return (offset + col_offset).min(source.len());
        }
        offset += line_str.len();
    }
    source.len().saturating_sub(1)
}

/// Watches a `main.rhai` file (or its parent directory) for hot-reload notifications.
pub struct ConfigWatcher {
    _watcher: RecommendedWatcher,
    rx: mpsc::Receiver<PathBuf>,
}

impl ConfigWatcher {
    /// Starts watching `config_path` for write/rename events.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Watch`] if the OS file watcher cannot be initialized.
    pub fn start(config_path: PathBuf) -> Result<Self, ConfigError> {
        let (tx, rx) = mpsc::channel();
        let target_name = config_path.file_name().map(ToOwned::to_owned);
        let watch_dir = config_path
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);

        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                let matches = event
                    .paths
                    .iter()
                    .any(|p| p.file_name() == target_name.as_deref());
                if matches && (event.kind.is_modify() || event.kind.is_create()) {
                    let _ = tx.send(config_path.clone());
                }
            }
        })?;

        if watch_dir.exists() {
            watcher.watch(&watch_dir, RecursiveMode::NonRecursive)?;
        }

        Ok(Self {
            _watcher: watcher,
            rx,
        })
    }

    /// Drains any pending reload notifications, returning `true` if a reload was triggered.
    pub fn poll_changed(&self) -> bool {
        let mut changed = false;
        while self.rx.try_recv().is_ok() {
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_valid_rhai_config_and_custom_layout() -> Result<(), ConfigError> {
        let script = r"
            fn layout_columns(windows, area, gap) {
                let n = windows.len();
                let w = area.width / n;
                let out = [];
                for (win, i) in windows {
                    out.push(#{ window: win, x: area.x + i * w, y: area.y, width: w, height: area.height });
                }
                out
            }

            #{
                outer_gap: 12,
                inner_gap: 6,
                bar: #{ enabled: true, height: 32 },
                decoration: #{ titlebar_enabled: true, border_width: 3 },
            }
        ";

        let loaded = load_from_str("main.rhai", script)?;
        assert_eq!(loaded.config.outer_gap, 12);
        assert_eq!(loaded.config.inner_gap, 6);
        assert_eq!(loaded.config.bar.height, 32);
        assert_eq!(loaded.config.decoration.border_width, 3);

        let custom = loaded
            .compute("columns", &[1, 2], LayoutParams::default())
            .unwrap_or_default();
        assert_eq!(custom.len(), 2);
        assert_eq!(custom[0].rect.width, 960);
        assert_eq!(custom[1].rect.x, 960);
        Ok(())
    }

    #[test]
    fn reports_ariadne_diagnostic_on_syntax_error() {
        let bad_script = "let x = #{ a: 1, ; };";
        let res = load_from_str("main.rhai", bad_script);
        assert!(res.is_err());
        if let Err(err) = res {
            let rendered = err.to_string();
            assert!(rendered.contains("ShakeWM Rhai configuration error"));
            assert!(rendered.contains("main.rhai"));
        }
    }

    #[test]
    fn window_rule_matching_is_case_insensitive() {
        let rule = WindowRule {
            class: Some("pavucontrol".to_owned()),
            title: None,
            workspace: Some(3),
            floating: Some(true),
        };
        assert!(rule.matches("Pavucontrol", "Volume Control"));
        assert!(!rule.matches("Firefox", "Volume Control"));
    }
}
