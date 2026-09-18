//! User settings, stored as JSON in the app config directory.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    /// Fetch rate limits with the Claude Code login token (see limits.rs).
    pub use_login_token: bool,
    /// Windows toasts when a rate-limit window reaches 80% and 95%.
    pub notify: bool,
    /// Pinned: the popup stays open (no hide on focus loss) at `position`,
    /// and opens on launch.
    pub pinned: bool,
    /// Top-left corner of the pinned popup, in physical screen pixels.
    pub position: Option<(i32, i32)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            use_login_token: true,
            notify: true,
            pinned: false,
            position: None,
        }
    }
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("config.json"))
}

/// Defaults on first run. A config file that exists but cannot be parsed
/// fails closed: credential use stays off until the user turns it on again.
pub fn load(app: &AppHandle) -> Config {
    let Some(p) = path(app) else {
        return Config::default();
    };
    match std::fs::read_to_string(p) {
        Err(_) => Config::default(),
        Ok(text) => serde_json::from_str(&text).unwrap_or(Config {
            use_login_token: false,
            ..Config::default()
        }),
    }
}

/// Atomic write (temp file + rename), so a crash never leaves a truncated file.
pub fn save(app: &AppHandle, config: &Config) -> std::io::Result<()> {
    let Some(p) = path(app) else { return Ok(()) };
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(config)?)?;
    std::fs::rename(&tmp, &p)
}
