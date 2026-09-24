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

/// The highest threshold already announced for one rate-limit window, kept
/// across restarts so a window at 85% doesn't toast again at every logon.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Notified {
    pub label: String,
    pub resets_at: i64,
    pub level: f64,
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
    /// Toasts already shown, per window (see `notify_thresholds`).
    pub notified: Vec<Notified>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            use_login_token: true,
            theme: Theme::System,
            notify: true,
            pinned: false,
            position: None,
            notified: Vec::new(),
        }
    }
}

impl Config {
    /// What a settings file that exists but can't be used turns into:
    /// credential use stays off until the user turns it on again.
    fn fail_closed() -> Self {
        Self {
            use_login_token: false,
            ..Self::default()
        }
    }
}

/// An installed copy has the NSIS uninstaller next to it.
fn has_uninstaller(dir: &Path) -> bool {
    dir.join("uninstall.exe").exists()
}

/// A read-only folder (Program Files, a locked-down share, a write-protected
/// stick) can't take the settings file.
fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".tokenbar-write-test-{}", std::process::id()));
    if std::fs::write(&probe, b"").is_err() {
        return false;
    }
    let _ = std::fs::remove_file(&probe);
    true
}

struct Portable {
    /// tokenbar-config.json beside the executable.
    file: PathBuf,
    /// Whether that folder can be written; if not, saves go to %APPDATA%.
    writable: bool,
}

/// `Some` for a portable copy: an executable with no uninstaller beside it.
fn portable() -> Option<&'static Portable> {
    static P: OnceLock<Option<Portable>> = OnceLock::new();
    P.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        (!has_uninstaller(dir)).then(|| Portable {
            file: dir.join("tokenbar-config.json"),
            writable: is_writable(dir),
        })
    })
    .as_ref()
}

/// A copy that was not installed (it may still keep its settings in
/// %APPDATA% when its own folder is read-only).
pub fn is_portable() -> bool {
    portable().is_some()
}

fn installed_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("config.json"))
}

/// Where saves go.
fn path(app: &AppHandle) -> Option<PathBuf> {
    match portable() {
        Some(p) if p.writable => Some(p.file.clone()),
        _ => installed_file(app),
    }
}

/// Files to read, most authoritative first.
/// - Portable, writable folder: its own file, else the installed copy's
///   settings on this PC (so a first run picks those up).
/// - Portable, read-only folder: saves land in %APPDATA%, so that file holds
///   the later edits; its own file still applies until the first save.
/// - Installed: %APPDATA% only.
fn candidates(app: &AppHandle) -> Vec<PathBuf> {
    let installed = installed_file(app);
    match portable() {
        Some(p) if p.writable => [Some(p.file.clone()), installed].into_iter().flatten().collect(),
        Some(p) => [installed, Some(p.file.clone())].into_iter().flatten().collect(),
        None => installed.into_iter().collect(),
    }
}

/// Reads the first settings file that exists. A missing file is skipped; one
/// that exists but can't be read or parsed fails closed and reports `false`
/// so automatic saves don't overwrite it before the user changes something.
pub fn load(app: &AppHandle) -> (Config, bool) {
    load_from(&candidates(app))
}

fn load_from(paths: &[PathBuf]) -> (Config, bool) {
    for p in paths {
        match std::fs::read_to_string(p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return (Config::fail_closed(), false),
            // Notepad may add a byte-order mark when the file is edited by hand.
            Ok(text) => match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
                Ok(c) => return (c, true),
                Err(_) => return (Config::fail_closed(), false),
            },
        }
    }
    (Config::default(), true)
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
    fn a_plain_folder_is_writable_and_keeps_no_probe_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_writable(dir.path()));
        assert!(!has_uninstaller(dir.path()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_install_folder_has_the_uninstaller() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("uninstall.exe"), b"").unwrap();
        assert!(has_uninstaller(dir.path()));
    }

    #[test]
    fn a_missing_folder_is_not_writable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_writable(&dir.path().join("gone")));
    }

    #[test]
    fn load_skips_missing_files_and_fails_closed_on_bad_ones() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        let good = dir.path().join("good.json");
        let bad = dir.path().join("bad.json");
        std::fs::write(&good, "\u{feff}{\"use_login_token\": false, \"theme\": \"dark\"}").unwrap();
        std::fs::write(&bad, [0xff, 0xfe, b'{', 0]).unwrap();

        let (c, ok) = load_from(&[missing.clone(), good.clone()]);
        assert!(ok && !c.use_login_token && c.theme == Theme::Dark);

        let (c, ok) = load_from(&[bad, good]);
        assert!(!ok && !c.use_login_token, "unreadable file fails closed");

        let (c, ok) = load_from(&[missing]);
        assert!(ok && c.use_login_token, "no file: defaults");
    }
}
