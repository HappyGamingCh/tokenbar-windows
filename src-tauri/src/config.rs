//! User settings, stored as JSON beside the executable for a portable copy and
//! in the app config directory for an installed one.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

/// Light or dark, or whatever Windows is set to.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    /// Fetch rate limits with the Claude Code login token (see limits.rs).
    pub use_login_token: bool,
    /// Which colors the popup uses.
    pub theme: Theme,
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
            theme: Theme::System,
            notify: true,
            pinned: false,
            position: None,
        }
    }
}

/// True for a folder a portable copy may write into: an installed copy has the
/// NSIS uninstaller next to it, and a read-only folder (Program Files, a
/// locked-down share) can't hold the settings at all.
fn is_portable_dir(dir: &Path) -> bool {
    if dir.join("uninstall.exe").exists() {
        return false;
    }
    let probe = dir.join(format!(".tokenbar-write-test-{}", std::process::id()));
    if std::fs::write(&probe, b"").is_err() {
        return false;
    }
    let _ = std::fs::remove_file(&probe);
    true
}

/// Settings file of a portable copy, so it can live in any folder or on a USB
/// stick and carry them along. `None` when this copy is installed instead.
fn portable_file() -> Option<&'static Path> {
    static FILE: OnceLock<Option<PathBuf>> = OnceLock::new();
    FILE.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        is_portable_dir(dir).then(|| dir.join("tokenbar-config.json"))
    })
    .as_deref()
}

fn installed_file(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|d| d.join("config.json"))
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    portable_file()
        .map(Path::to_path_buf)
        .or_else(|| installed_file(app))
}

/// Defaults on first run. A portable copy that hasn't saved anything yet starts
/// from the installed copy's settings, if this PC has one; from its first save
/// on it only uses its own file. A file that exists but cannot be parsed fails
/// closed: credential use stays off until the user turns it on again.
pub fn load(app: &AppHandle) -> Config {
    let candidates = [portable_file().map(Path::to_path_buf), installed_file(app)];
    for p in candidates.into_iter().flatten() {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        return serde_json::from_str(&text).unwrap_or(Config {
            use_login_token: false,
            ..Config::default()
        });
    }
    Config::default()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_folder_is_portable_and_keeps_no_probe_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_portable_dir(dir.path()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_install_folder_is_not_portable() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("uninstall.exe"), b"").unwrap();
        assert!(!is_portable_dir(dir.path()));
    }

    #[test]
    fn a_missing_folder_is_not_portable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_portable_dir(&dir.path().join("gone")));
    }
}
