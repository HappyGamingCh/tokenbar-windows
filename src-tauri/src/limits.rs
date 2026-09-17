//! Plan rate limits (the same buckets as `/usage` in Claude Code).
//!
//! Primary source: the usage endpoint Claude Code itself calls, using the
//! login token from ~/.claude/.credentials.json. The file is read-only for us,
//! the token never leaves this module, and the only host contacted is
//! api.anthropic.com. Fallback source: the status-line feed (see status.rs),
//! which only carries the 5-hour and weekly buckets and only updates while a
//! Claude Code session is running.

use std::time::Duration;

use chrono::DateTime;
use serde::Serialize;

use crate::status::{Status, Window};

const URL: &str = "https://api.anthropic.com/api/oauth/usage";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, Serialize)]
pub struct Limits {
    /// "api" or "statusline"
    pub source: &'static str,
    pub updated_at: i64,
    /// Rolling 5-hour window.
    pub session: Option<Window>,
    /// Weekly, all models.
    pub weekly: Option<Window>,
    /// Weekly, the plan's premium-model bucket (api source only).
    pub weekly_scoped: Option<Window>,
    /// Spend limit behind a gateway (statusline source only).
    pub spend: Option<Window>,
}

impl Limits {
    /// None when the status line carried no bucket at all (every window
    /// null), so it never outranks a real API result.
    pub fn from_status(s: &Status) -> Option<Self> {
        let r = s.rate_limits.as_ref()?;
        if r.five_hour.is_none() && r.seven_day.is_none() && r.spend_limit.is_none() {
            return None;
        }
        Some(Self {
            source: "statusline",
            updated_at: s.limits_updated_at.unwrap_or(s.updated_at),
            session: r.five_hour.clone(),
            weekly: r.seven_day.clone(),
            weekly_scoped: None,
            spend: r.spend_limit.clone(),
        })
    }

    /// Every window with a human label, in display order.
    pub fn windows(&self) -> Vec<(&'static str, &Window)> {
        [
            ("5-hour", &self.session),
            ("Weekly", &self.weekly),
            ("Weekly (premium)", &self.weekly_scoped),
            ("Spend", &self.spend),
        ]
        .into_iter()
        .filter_map(|(l, w)| w.as_ref().map(|w| (l, w)))
        .collect()
    }
}

#[derive(Debug)]
pub enum FetchError {
    /// No credentials file or no access token in it.
    NoToken,
    /// Token rejected; Claude Code refreshes it when it next runs.
    Unauthorized,
    /// Too many requests; retry after this many seconds.
    RateLimited(u64),
    /// Network down or unexpected response.
    Offline(String),
}

fn read_token() -> Option<String> {
    let path = dirs::home_dir()?.join(".claude").join(".credentials.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    Some(v["claudeAiOauth"]["accessToken"].as_str()?.to_string())
}

/// One request. Buckets missing from the response (or with a null reset
/// time, e.g. no active 5-hour window) are filled from `prev`.
pub fn fetch(now: i64, prev: Option<&Limits>) -> Result<Limits, FetchError> {
    let token = read_token().ok_or(FetchError::NoToken)?;
    // Trust the Windows certificate store, so TLS-inspecting corporate
    // proxies with a locally installed root CA still work.
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .tls_config(tls)
        .build()
        .into();
    let mut resp = agent
        .get(URL)
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("anthropic-version", "2023-06-01")
        .header("User-Agent", "tokenbar-windows/0.1")
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(401) | ureq::Error::StatusCode(403) => FetchError::Unauthorized,
            ureq::Error::StatusCode(429) => FetchError::RateLimited(60),
            e => FetchError::Offline(e.to_string()),
        })?;
    let body: serde_json::Value = resp
        .body_mut()
        .read_json()
        .map_err(|e| FetchError::Offline(e.to_string()))?;
    let Some(entries) = body.get("limits").and_then(|l| l.as_array()) else {
        return Err(FetchError::Offline("unexpected response shape".into()));
    };

    let find = |kind: &str| -> Option<Window> {
        let e = entries.iter().find(|e| e["kind"] == kind)?;
        let used_percentage = e["percent"].as_f64()?;
        let resets_at = DateTime::parse_from_rfc3339(e["resets_at"].as_str()?)
            .ok()?
            .timestamp();
        Some(Window {
            used_percentage,
            resets_at,
        })
    };
    let keep = |fresh: Option<Window>, old: Option<&Window>| fresh.or_else(|| old.cloned());
    Ok(Limits {
        source: "api",
        updated_at: now,
        session: keep(find("session"), prev.and_then(|p| p.session.as_ref())),
        weekly: keep(find("weekly_all"), prev.and_then(|p| p.weekly.as_ref())),
        weekly_scoped: keep(find("weekly_scoped"), prev.and_then(|p| p.weekly_scoped.as_ref())),
        spend: None,
    })
}
