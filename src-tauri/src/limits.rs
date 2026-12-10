//! Plan rate limits (the same buckets as `/usage` in Claude Code).
//!
//! Primary source: the usage endpoint Claude Code itself calls, using the
//! login token from ~/.claude/.credentials.json. The file is read-only for us,
//! the token never leaves this module, and the only host contacted is
//! api.anthropic.com. Second source: the status-line feed (see status.rs),
//! which only carries the 5-hour and weekly buckets and only updates while a
//! Claude Code session is running. Each window is taken from whichever source
//! has the most recent reading of it (see `merge`).

use std::time::Duration;

use chrono::DateTime;
use serde::Serialize;

use crate::status::{Status, Window};

const URL: &str = "https://api.anthropic.com/api/oauth/usage";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Two readings whose reset times are this close describe the same window
/// (the sources round differently).
const SAME_WINDOW_SECS: i64 = 120;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Limits {
    /// Source of the oldest window on show ("api" or "statusline").
    pub source: &'static str,
    /// The oldest reading among the windows on show, so freshness is never
    /// overstated; each window also carries its own `as_of`.
    pub updated_at: i64,
    /// Rolling 5-hour window.
    pub session: Option<Window>,
    /// Weekly, all models.
    pub weekly: Option<Window>,
    /// Weekly, the plan's premium-model bucket (api source only).
    pub weekly_scoped: Option<Window>,
    /// Spend limit behind a gateway (statusline source only).
    pub spend: Option<Window>,
    /// The plan has no 5-hour window at all, e.g. Ultra (api source only).
    pub no_session: bool,
    /// The model `weekly_scoped` is for, as the API names it, e.g. "Fable".
    pub scoped_model: Option<String>,
}

impl Limits {
    /// None when the status line carried no bucket at all (every window
    /// null), so it never outranks a real API result.
    pub fn from_status(s: &Status) -> Option<Self> {
        let r = s.rate_limits.as_ref()?;
        let stamp = s.limits_updated_at.unwrap_or(s.updated_at);
        let tag = |w: &Option<Window>| {
            w.clone().map(|mut w| {
                if w.as_of == 0 {
                    w.as_of = stamp;
                    w.estimated = true;
                }
                w.source = "statusline";
                w
            })
        };
        Self {
            session: tag(&r.five_hour),
            weekly: tag(&r.seven_day),
            spend: tag(&r.spend_limit),
            ..Self::default()
        }
        .finish()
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

    /// The window the tray ring shows: the 5-hour one, or the weekly one on
    /// plans without a 5-hour window. None while it doesn't apply.
    pub fn ring(&self, now: i64) -> Option<&Window> {
        let w = if self.no_session {
            &self.weekly
        } else {
            &self.session
        };
        w.as_ref().filter(|w| w.is_current(now))
    }

    /// Sets `updated_at`/`source` from the windows; None if there are none.
    fn finish(mut self) -> Option<Self> {
        let now = crate::now_secs();
        let (at, source) = {
            let all: Vec<&Window> = self.windows().into_iter().map(|(_, w)| w).collect();
            let current: Vec<&Window> = all.iter().copied().filter(|w| w.is_current(now)).collect();
            let pick = if current.is_empty() {
                all.into_iter().max_by_key(|w| w.as_of)
            } else {
                current.into_iter().min_by_key(|w| w.as_of)
            }?;
            (pick.as_of, pick.source)
        };
        self.updated_at = at;
        self.source = source;
        Some(self)
    }
}

/// One window from two sources. A window that still applies beats one that
/// has reset. Two readings of the same window: the clearly fresher one wins
/// (even lower: a plan upgrade lowers the percentage); when that can't be
/// told, the higher one (usage only rises inside a window). Otherwise the
/// later window supersedes the earlier one. So an idle session replaying old
/// numbers through the status line can't override a newer reading.
fn pick(a: Option<Window>, b: Option<Window>, now: i64) -> Option<Window> {
    let (a, b) = match (a, b) {
        (None, w) | (w, None) => return w,
        (Some(a), Some(b)) => (a, b),
    };
    if a.is_current(now) != b.is_current(now) {
        return Some(if a.is_current(now) { a } else { b });
    }
    if (a.resets_at - b.resets_at).abs() <= SAME_WINDOW_SECS {
        let fresher = |x: &Window, y: &Window| !x.estimated && !y.estimated && x.as_of > y.as_of + 60;
        if fresher(&a, &b) {
            return Some(a);
        }
        if fresher(&b, &a) {
            return Some(b);
        }
        let as_of = a.as_of.max(b.as_of);
        let a_wins = a.used_percentage > b.used_percentage
            || (a.used_percentage == b.used_percentage && a.as_of >= b.as_of);
        let mut w = if a_wins { a } else { b };
        w.as_of = as_of;
        return Some(w);
    }
    Some(if a.resets_at > b.resets_at { a } else { b })
}

/// Merges the API result with the status-line feed, window by window.
pub fn merge(api: Option<Limits>, status: Option<Limits>, now: i64) -> Option<Limits> {
    let (a, s) = match (api, status) {
        (None, s) => return s,
        (a, None) => return a,
        (Some(a), Some(s)) => (a, s),
    };
    Limits {
        session: pick(a.session, s.session, now),
        weekly: pick(a.weekly, s.weekly, now),
        weekly_scoped: pick(a.weekly_scoped, s.weekly_scoped, now),
        spend: pick(a.spend, s.spend, now),
        no_session: a.no_session,
        scoped_model: a.scoped_model,
        ..Limits::default()
    }
    .finish()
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

/// Seconds from a Retry-After header ("120"), kept between a minute and an
/// hour; 60 when absent or in the HTTP-date form.
fn retry_after(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(60)
        .clamp(60, 3600)
}

/// One request. Buckets missing from the response (or with a null reset
/// time, e.g. no active 5-hour window) are carried over from `prev` with
/// their original reading time.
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
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .get(URL)
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("anthropic-version", "2023-06-01")
        .header(
            "User-Agent",
            concat!("tokenbar-windows/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| FetchError::Offline(e.to_string()))?;
    match resp.status().as_u16() {
        200..=299 => {}
        401 | 403 => return Err(FetchError::Unauthorized),
        429 => {
            let header = resp.headers().get("retry-after").and_then(|v| v.to_str().ok());
            return Err(FetchError::RateLimited(retry_after(header)));
        }
        code => return Err(FetchError::Offline(format!("HTTP {code}"))),
    }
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
            as_of: now,
            source: "api",
            estimated: false,
        })
    };
    let keep = |fresh: Option<Window>, old: Option<&Window>| fresh.or_else(|| old.cloned());
    // A plan with a 5-hour window reports it even while it's idle (null
    // reset time); a plan without one (e.g. Ultra) leaves it out entirely.
    let no_session = body["five_hour"].is_null() && !entries.iter().any(|e| e["kind"] == "session");
    let scoped_model = entries
        .iter()
        .find(|e| e["kind"] == "weekly_scoped")
        .and_then(|e| e["scope"]["model"]["display_name"].as_str())
        .map(str::to_string)
        .or_else(|| prev.and_then(|p| p.scoped_model.clone()));
    let l = Limits {
        session: keep(find("session"), prev.and_then(|p| p.session.as_ref())),
        weekly: keep(find("weekly_all"), prev.and_then(|p| p.weekly.as_ref())),
        weekly_scoped: keep(find("weekly_scoped"), prev.and_then(|p| p.weekly_scoped.as_ref())),
        no_session,
        scoped_model,
        ..Limits::default()
    };
    // A well-formed answer with no dated window (nothing used lately) is
    // still a successful reading.
    let empty = Limits {
        source: "api",
        updated_at: now,
        no_session,
        ..Limits::default()
    };
    Ok(l.finish().unwrap_or(empty))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(pct: f64, resets_at: i64, as_of: i64, source: &'static str) -> Option<Window> {
        Some(Window {
            used_percentage: pct,
            resets_at,
            as_of,
            source,
            estimated: false,
        })
    }

    #[test]
    fn a_current_window_beats_a_reset_one_and_same_window_keeps_the_max() {
        let now = 10_000;
        // Newer status line replays an expired window: the API's current one stays.
        let got = pick(
            w(60.0, now + 3600, now - 7200, "api"),
            w(92.0, now - 60, now, "statusline"),
            now,
        );
        assert_eq!(got.unwrap().used_percentage, 60.0);
        // Same window (1 s apart), readings a few seconds apart: the higher.
        let got = pick(
            w(60.0, now + 3600, now - 5, "api"),
            w(55.0, now + 3601, now, "statusline"),
            now,
        )
        .unwrap();
        assert_eq!((got.used_percentage, got.as_of, got.source), (60.0, now, "api"));
        // Same window, clearly fresher and lower (plan upgrade): the fresher.
        let got = pick(
            w(20.0, now + 3600, now, "api"),
            w(100.0, now + 3600, now - 900, "statusline"),
            now,
        );
        assert_eq!(got.unwrap().used_percentage, 20.0);
        // ...unless the other side's time is only estimated (an older hook).
        let mut old_hook = w(100.0, now + 3600, now - 900, "statusline").unwrap();
        old_hook.estimated = true;
        let got = pick(w(20.0, now + 3600, now, "api"), Some(old_hook), now);
        assert_eq!(got.unwrap().used_percentage, 100.0);
        // A later window supersedes an earlier one.
        let got = pick(
            w(80.0, now + 100, now, "api"),
            w(5.0, now + 18000, now - 5, "statusline"),
            now,
        );
        assert_eq!(got.unwrap().used_percentage, 5.0);
    }

    #[test]
    fn merged_freshness_is_the_oldest_window_on_show() {
        let now = crate::now_secs();
        let api = Limits {
            session: w(60.0, now + 3600, now - 7200, "api"),
            weekly_scoped: w(10.0, now + 86400, now - 7200, "api"),
            ..Limits::default()
        }
        .finish();
        let status = Limits {
            weekly: w(40.0, now + 86400, now, "statusline"),
            ..Limits::default()
        }
        .finish();
        let m = merge(api, status, now).unwrap();
        assert_eq!((m.updated_at, m.source), (now - 7200, "api"));
        assert_eq!(m.weekly.unwrap().used_percentage, 40.0);
    }

    #[test]
    fn ring_shows_weekly_only_on_plans_without_a_5_hour_window() {
        let now = 10_000;
        let mut l = Limits {
            session: w(30.0, now - 60, now - 3600, "api"),
            weekly: w(75.0, now + 86400, now, "api"),
            ..Limits::default()
        };
        // A plan with a 5-hour window: an idle one leaves the ring empty, as before.
        assert!(l.ring(now).is_none());
        l.session = w(30.0, now + 3600, now, "api");
        assert_eq!(l.ring(now).unwrap().used_percentage, 30.0);
        // No 5-hour window on the plan: the weekly one.
        l.no_session = true;
        assert_eq!(l.ring(now).unwrap().used_percentage, 75.0);
        // The API's verdict survives merging in the status line.
        let status = Limits {
            weekly: w(76.0, now + 86400, now, "statusline"),
            ..Limits::default()
        };
        assert!(merge(Some(l), Some(status), now).unwrap().no_session);
    }

    #[test]
    fn retry_after_is_parsed_and_clamped() {
        assert_eq!(retry_after(Some("120")), 120);
        assert_eq!(retry_after(Some("5")), 60);
        assert_eq!(retry_after(Some("Wed, 21 Oct 2026 07:28:00 GMT")), 60);
        assert_eq!(retry_after(None), 60);
        assert_eq!(retry_after(Some("99999")), 3600);
    }
}
