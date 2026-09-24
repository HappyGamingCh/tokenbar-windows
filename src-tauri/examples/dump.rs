//! Writes ../public/mock.json from real local data for UI work in a browser
//! (see src/mock.ts). Rate-limit percentages only; no credentials.
use tokenbar_lib::usage::{Range, Scanner};
use tokenbar_lib::{limits, status, LimitsView};

fn main() {
    let mut s = Scanner::new();
    s.refresh();
    let now = chrono::Utc::now().timestamp();
    let (limits, api_state) = match limits::fetch(now, None) {
        Ok(l) => (Some(l), "ok"),
        Err(_) => (
            status::read().as_ref().and_then(limits::Limits::from_status),
            "offline",
        ),
    };
    let out = serde_json::json!({
        "summary": {
            "today": s.summary(Range::Today),
            "week": s.summary(Range::Week),
            "month": s.summary(Range::Month),
            "all": s.summary(Range::All),
        },
        "status": status::read(),
        "limits": LimitsView { limits, api_state, api_checked_at: Some(now), api_error: None },
    });
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../public/mock.json");
    // public/ only holds this git-ignored file, so a fresh clone has none.
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string(&out).unwrap()).unwrap();
    println!("wrote {}", path.display());
}
