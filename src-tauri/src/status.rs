//! Rate limits and current-session info, written by the Claude Code status
//! line script (~/.claude/statusline.js) to ~/.claude/tokenbar-status.json.
//! Claude Code only exposes plan limits through the status line, so this is
//! the one place they can come from without touching login credentials.

use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Window {
    pub used_percentage: f64,
    pub resets_at: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct RateLimits {
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
    pub spend_limit: Option<Window>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Session {
    pub id: Option<String>,
    pub model: Option<String>,
    pub project: Option<String>,
    pub context_used_pct: Option<f64>,
    pub cost_usd: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Status {
    /// When the status line last ran (any session).
    pub updated_at: i64,
    /// When `rate_limits` was last refreshed from Claude Code.
    pub limits_updated_at: Option<i64>,
    pub rate_limits: Option<RateLimits>,
    pub session: Option<Session>,
}

pub fn path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".claude")
        .join("tokenbar-status.json")
}

pub fn read() -> Option<Status> {
    let text = std::fs::read_to_string(path()).ok()?;
    serde_json::from_str(&text).ok()
}

/// File mtime, used to skip re-reading an unchanged file.
pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(path()).ok()?.modified().ok()
}

impl Window {
    /// A window whose reset time has passed no longer applies.
    pub fn is_current(&self, now: i64) -> bool {
        self.resets_at > now
    }
}
