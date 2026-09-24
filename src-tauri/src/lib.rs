pub mod autostart;
pub mod config;
pub mod limits;
pub mod pricing;
pub mod status;
pub mod tray;
pub mod usage;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, State, WebviewWindow, WindowEvent,
    Wry,
};
use tauri_plugin_notification::NotificationExt as _;

use config::{Config, Notified};
use limits::{FetchError, Limits};
use status::Status;
use usage::{Range, Scanner, Summary};

const TICK: Duration = Duration::from_secs(2);
const LOG_REFRESH: Duration = Duration::from_secs(10);
/// The summary is pushed at least this often, so "Today", "Last 5 h" and the
/// chart roll over with the clock even while no logs change.
const USAGE_PUSH: Duration = Duration::from_secs(60);
const API_REFRESH: Duration = Duration::from_secs(300);
/// Minimum gap between API requests, including manual refreshes.
const API_COOLDOWN: Duration = Duration::from_secs(30);
/// 429 retry ladder, seconds.
const API_BACKOFF: [u64; 4] = [60, 300, 900, 1800];
/// Rate-limit thresholds that trigger a toast, once per reset window.
const NOTIFY_AT: [f64; 2] = [80.0, 95.0];
/// Readings older than this show as stale (matches STALE_MIN in cards.tsx).
const STALE_SECS: i64 = 3600;
/// Two reset times this close belong to the same window (sources round
/// differently).
const SAME_WINDOW_SECS: i64 = 120;
/// Popup size in logical pixels; the height shrinks to fit small work areas
/// (the page scrolls).
const POPUP_WIDTH: f64 = 380.0;
const POPUP_HEIGHT: f64 = 660.0;
const POPUP_MARGIN: f64 = 12.0;
/// A tray click this soon after the popup hid itself on focus loss is the
/// click that took the focus away.
const REOPEN_GUARD: Duration = Duration::from_millis(300);

#[derive(Clone, Default, Serialize)]
pub struct LimitsView {
    pub limits: Option<Limits>,
    /// "ok" | "no_token" | "unauthorized" | "rate_limited" | "offline" | "disabled" | "pending"
    pub api_state: &'static str,
    pub api_checked_at: Option<i64>,
    /// Network/TLS error text for the "offline" state (never contains the token).
    pub api_error: Option<String>,
}

/// State shared between the UI commands and the two background threads.
struct Shared {
    config: Config,
    /// The settings file exists but couldn't be read: automatic saves (pinned
    /// position, toast memory) wait until the user saves something.
    config_load_failed: bool,
    /// Latest successful API result (kept across failures).
    api: Option<Limits>,
    api_state: &'static str,
    api_checked_at: Option<i64>,
    api_error: Option<String>,
    /// Set by the UI / popup to ask for an API refresh; cleared when served.
    api_requested: bool,
    /// Set by the Refresh button to rescan the logs now.
    rescan_requested: bool,
    /// The config changed in the background and should be written to disk.
    config_dirty: bool,
    /// Merged view the UI reads.
    limits: LimitsView,
    today: usage::Totals,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            config: Config::default(),
            config_load_failed: false,
            api: None,
            api_state: "pending",
            api_checked_at: None,
            api_error: None,
            api_requested: false,
            rescan_requested: false,
            config_dirty: false,
            limits: LimitsView {
                limits: None,
                api_state: "pending",
                api_checked_at: None,
                api_error: None,
            },
            today: usage::Totals::default(),
        }
    }
}

struct AppState {
    scanner: Arc<Mutex<Scanner>>,
    shared: Arc<Mutex<Shared>>,
    /// The tray menu's "Launch at startup" check item, kept in sync with the UI toggle.
    autostart_item: Mutex<Option<CheckMenuItem<Wry>>>,
    /// When the popup last hid itself on focus loss.
    last_hidden: Mutex<Option<Instant>>,
    /// Whether the popup was open when the left button went down on the tray
    /// icon; the release then closes it, however long the press was.
    tray_down_open: Mutex<bool>,
    /// The release that ends a double-click: already handled.
    skip_tray_up: Mutex<bool>,
}

/// Async so a scan in progress on the background thread never blocks the
/// main thread; the mutex is only held while building the summary.
#[tauri::command]
async fn get_summary(range: Range, state: State<'_, AppState>) -> Result<Summary, ()> {
    Ok(state.scanner.lock().unwrap().summary(range))
}

#[tauri::command]
fn get_status() -> Option<Status> {
    status::read()
}

#[tauri::command]
fn get_limits(state: State<AppState>) -> LimitsView {
    state.shared.lock().unwrap().limits.clone()
}

#[tauri::command]
fn refresh_limits(state: State<AppState>) {
    let mut s = state.shared.lock().unwrap();
    s.api_requested = true;
    s.rescan_requested = true;
}

#[tauri::command]
fn get_config(state: State<AppState>) -> Config {
    state.shared.lock().unwrap().config.clone()
}

/// Writes the settings the user just changed, and on success lets the
/// automatic saves run again.
fn save_config(app: &AppHandle, config: &Config) -> Result<(), String> {
    config::save(app, config).map_err(|e| format!("Couldn't save settings: {e}"))?;
    app.state::<AppState>().shared.lock().unwrap().config_load_failed = false;
    Ok(())
}

/// Settings-page options only; pin state and position are owned by
/// `set_pinned` and window moves, so a stale settings view can't reset them.
#[tauri::command]
fn set_config(config: Config, app: AppHandle, state: State<AppState>) -> Result<(), String> {
    // Apply in memory first: turning credential use off must take effect
    // even if the settings file cannot be written.
    let merged = {
        let mut shared = state.shared.lock().unwrap();
        if config.use_login_token && !shared.config.use_login_token {
            shared.api_requested = true;
        }
        shared.config.use_login_token = config.use_login_token;
        shared.config.notify = config.notify;
        shared.config.theme = config.theme;
        shared.config.clone()
    };
    // The frame is painted by DWM, not by the page, so it follows separately.
    #[cfg(windows)]
    if let Some(w) = app.get_webview_window("main") {
        style_frame(&w, is_dark(&w, merged.theme));
    }
    save_config(&app, &merged)
}

/// Pins or unpins the popup. Pinning remembers where the window is now. The
/// change applies even if it can't be saved; the error says so.
#[tauri::command]
fn set_pinned(pinned: bool, app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let position = app
        .get_webview_window("main")
        .and_then(|w| w.outer_position().ok())
        .map(|p| (p.x, p.y));
    let config = {
        let mut shared = state.shared.lock().unwrap();
        shared.config.pinned = pinned;
        if pinned && position.is_some() {
            shared.config.position = position;
        }
        shared.config_dirty = false;
        shared.config.clone()
    };
    let _ = app.emit("pin-changed", pinned);
    save_config(&app, &config)
}

#[tauri::command]
fn get_autostart() -> bool {
    autostart::is_enabled()
}

/// Mirrors the actual startup state onto the tray tick and the Settings
/// switch (which may be showing a stale value).
fn sync_autostart(app: &AppHandle) {
    let actual = autostart::is_enabled();
    if let Some(item) = app.state::<AppState>().autostart_item.lock().unwrap().as_ref() {
        let _ = item.set_checked(actual);
    }
    let _ = app.emit("autostart-changed", actual);
}

#[tauri::command]
fn set_autostart(enabled: bool, app: AppHandle) -> Result<(), String> {
    let result = autostart::set(enabled);
    sync_autostart(&app);
    result.map_err(|e| format!("Couldn't change the startup setting: {e}"))
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// "842", "12.9K", "1.0M", "2.35B". The unit is chosen after rounding, so
/// 999,999 reads "1.0M", not "1000.0K".
fn format_tokens(n: u64) -> String {
    if n < 1_000 {
        return n.to_string();
    }
    for (unit, suffix, decimals) in [(1e3, "K", 1), (1e6, "M", 1), (1e9, "B", 2)] {
        let s = format!("{:.*}", decimals, n as f64 / unit);
        if suffix == "B" || s.parse::<f64>().unwrap_or(0.0) < 1000.0 {
            return s + suffix;
        }
    }
    unreachable!()
}

/// Local "HH:MM" for a Unix time.
fn clock(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// Tray icon pixel size for the primary monitor's scale (16px at 100%).
fn tray_icon_size(app: &AppHandle) -> u32 {
    let scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    ((16.0 * scale).round() as u32).max(16)
}

/// Windows 11 rounds the corners of decorated windows only; ask DWM to do
/// the same for our undecorated popup so it matches system flyouts.
///
/// DWM keeps drawing the top edge itself — that one line of the frame sits
/// over the page's own 1px ring, and left to the system it is the light
/// border of an active window, a white seam above dark content. So it gets
/// painted in the ring's color instead, for whichever theme the popup shows.
#[cfg(windows)]
fn style_frame(window: &WebviewWindow, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    let Ok(hwnd) = window.hwnd() else { return };
    let set = |attr: i32, value: u32| unsafe {
        DwmSetWindowAttribute(
            hwnd.0 as _,
            attr as u32,
            &value as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    };
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32);
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    // COLORREF, 0x00bbggrr: App.css's --window-border over --plane, per theme.
    set(DWMWA_BORDER_COLOR, if dark { 0x0030_3131 } else { 0x00da_dcdc });
}

/// Which palette the popup is showing: the choice from Settings, or, for
/// `System`, whatever Windows is set to.
#[cfg(windows)]
fn is_dark(window: &WebviewWindow, theme: config::Theme) -> bool {
    match theme {
        config::Theme::Dark => true,
        config::Theme::Light => false,
        // Unknown: the page's own default, which is the light palette.
        config::Theme::System => window.theme().map(|t| t == tauri::Theme::Dark).unwrap_or(false),
    }
}

/// Browser shortcuts (Ctrl+P print, Ctrl+F find, F5 reload, F7 caret
/// browsing...) make no sense in a flyout. Editing keys keep working.
#[cfg(windows)]
fn disable_browser_keys(window: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
    use windows_core::Interface as _;
    let _ = window.with_webview(|wv| unsafe {
        let settings = wv.controller().CoreWebView2().and_then(|c| c.Settings());
        if let Ok(s) = settings.and_then(|s| s.cast::<ICoreWebView2Settings3>()) {
            let _ = s.SetAreBrowserAcceleratorKeysEnabled(false);
        }
    });
}

/// Windows only shows toasts for an app ID it knows. The installer's Start
/// menu shortcut registers ours; a portable copy has no shortcut, so it
/// registers the ID for the current user (name and icon, nothing else).
#[cfg(windows)]
fn register_toast_identity(app: &AppHandle) -> std::io::Result<()> {
    use winreg::enums::HKEY_CURRENT_USER;
    if !config::is_portable() {
        return Ok(());
    }
    let icon = app
        .path()
        .app_local_data_dir()
        .map_err(std::io::Error::other)?
        .join("toast-icon.png");
    if !icon.exists() {
        std::fs::create_dir_all(icon.parent().unwrap_or(&icon))?;
        std::fs::write(&icon, include_bytes!("../icons/128x128.png"))?;
    }
    let path = format!(r"Software\Classes\AppUserModelId\{}", app.config().identifier);
    let (key, _) = winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(path)?;
    key.set_value("DisplayName", &"TokenBar")?;
    key.set_value("IconUri", &icon.display().to_string())
}

fn hide_popup(window: &tauri::Window) {
    let _ = window.hide();
    *window.state::<AppState>().last_hidden.lock().unwrap() = Some(Instant::now());
}

fn popup_open(window: &WebviewWindow) -> bool {
    window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
}

/// The monitor a saved rectangle belongs to: the one it overlaps most, else
/// the nearest, so a popup dragged partly off-screen stays on its monitor.
fn monitor_for_rect(app: &AppHandle, (x, y): (i32, i32), size: PhysicalSize<u32>) -> Option<Monitor> {
    let (x0, y0) = (x as i64, y as i64);
    let (x1, y1) = (x0 + size.width as i64, y0 + size.height as i64);
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let score = |m: &Monitor| {
        let (p, s) = (m.position(), m.size());
        let (mx0, my0) = (p.x as i64, p.y as i64);
        let (mx1, my1) = (mx0 + s.width as i64, my0 + s.height as i64);
        let overlap = (x1.min(mx1) - x0.max(mx0)).max(0) * (y1.min(my1) - y0.max(my0)).max(0);
        let dx = (mx0 - cx).max(cx - mx1).max(0);
        let dy = (my0 - cy).max(cy - my1).max(0);
        (overlap, -(dx * dx + dy * dy))
    };
    app.available_monitors().ok()?.into_iter().max_by_key(score)
}

/// Which corner of the work area the tray is in: from the click point when
/// there is one, else from the side the taskbar takes up. Bottom-right when
/// neither tells (an auto-hidden taskbar).
fn tray_corner(monitor: &Monitor, at: Option<PhysicalPosition<f64>>) -> (bool, bool) {
    let area = monitor.work_area();
    if let Some(p) = at {
        let mid_x = area.position.x as f64 + area.size.width as f64 / 2.0;
        let mid_y = area.position.y as f64 + area.size.height as f64 / 2.0;
        return (p.x < mid_x, p.y < mid_y);
    }
    let m = monitor.position();
    (area.position.x > m.x, area.position.y > m.y)
}

/// Sizes and positions the popup. Unpinned: in the work-area corner next to
/// the tray. Pinned: at the saved position, pulled back inside its monitor.
/// The height fits the work area (the page scrolls below the design height).
/// Returns the size it asked for.
fn place(
    app: &AppHandle,
    window: &WebviewWindow,
    at: Option<PhysicalPosition<f64>>,
) -> Option<PhysicalSize<u32>> {
    let pinned_at = {
        let s = app.state::<AppState>().shared.lock().unwrap().config.clone();
        s.position.filter(|_| s.pinned)
    };
    let current = window.outer_size().unwrap_or_default();
    let monitor = pinned_at
        .and_then(|p| monitor_for_rect(app, p, current))
        .or_else(|| at.and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten()))
        .or_else(|| app.primary_monitor().ok().flatten());
    let monitor = monitor?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let (left, top) = (area.position.x, area.position.y);
    let (right, bottom) = (left + area.size.width as i32, top + area.size.height as i32);
    let margin = (POPUP_MARGIN * scale).round() as i32;
    let width = ((POPUP_WIDTH * scale).round() as i32)
        .min(area.size.width as i32)
        .max(1);
    let height = ((POPUP_HEIGHT * scale).round() as i32)
        .min(area.size.height as i32 - 2 * margin)
        .max(1);
    let (x, y) = match pinned_at {
        Some((x, y)) => (
            x.clamp(left, (right - width).max(left)),
            y.clamp(top, (bottom - height).max(top)),
        ),
        None => {
            let (at_left, at_top) = tray_corner(&monitor, at);
            let x = if at_left {
                left + margin
            } else {
                right - width - margin
            };
            let y = if at_top {
                top + margin
            } else {
                bottom - height - margin
            };
            (x.max(left), y.max(top))
        }
    };
    // Move first: arriving on a monitor with another scale rescales the
    // window, so the size is set after that, then the corner once more.
    let pos = PhysicalPosition::new(x, y);
    let size = PhysicalSize::new(width as u32, height as u32);
    let _ = window.set_position(pos);
    let _ = window.set_size(size);
    let _ = window.set_position(pos);
    Some(size)
}

/// Opens the popup, or brings an open one to the front. `activate` is false
/// for the launch at logon, which must not take the keyboard from the app
/// the user is typing in.
fn show_popup(app: &AppHandle, at: Option<PhysicalPosition<f64>>, activate: bool) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let was_open = popup_open(&window);
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let mut wanted = None;
    if !was_open {
        wanted = place(app, &window, at);
        app.state::<AppState>().shared.lock().unwrap().api_requested = true;
    }
    let _ = window.show();
    if activate {
        let _ = window.set_focus();
    }
    if !was_open {
        // A monitor with another scale may only rescale the window once it
        // is visible there, leaving it the wrong size: place it once more.
        let off = |a: u32, b: u32| a.abs_diff(b) > 2;
        if let (Some(w), Ok(got)) = (wanted, window.inner_size()) {
            if off(w.width, got.width) || off(w.height, got.height) {
                place(app, &window, at);
            }
        }
        let _ = app.emit("popup-shown", ());
    }
}

fn close_popup(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

/// Tray left button: a click opens or closes the popup; a double-click
/// always leaves it open.
fn on_tray_left(app: &AppHandle, state: MouseButtonState, at: PhysicalPosition<f64>) {
    let s = app.state::<AppState>();
    match state {
        MouseButtonState::Down => {
            let open = app.get_webview_window("main").is_some_and(|w| popup_open(&w));
            // Focus loss may already have hidden it for this very press.
            let just_hidden = s
                .last_hidden
                .lock()
                .unwrap()
                .is_some_and(|t| t.elapsed() < REOPEN_GUARD);
            *s.tray_down_open.lock().unwrap() = open || just_hidden;
        }
        MouseButtonState::Up => {
            if std::mem::take(&mut *s.skip_tray_up.lock().unwrap()) {
                return;
            }
            if std::mem::take(&mut *s.tray_down_open.lock().unwrap()) {
                close_popup(app);
            } else {
                show_popup(app, Some(at), true);
            }
        }
    }
}

/// Tray tooltip text. Windows caps tooltips at 127 characters, so the lines
/// stay short.
fn tooltip(limits: Option<&Limits>, today: &usage::Totals, now: i64) -> String {
    let mut tip = String::from("TokenBar");
    if let Some(l) = limits {
        let mut shown = false;
        for (label, w) in [
            ("5h", &l.session),
            ("Week", &l.weekly),
            ("Premium", &l.weekly_scoped),
        ] {
            if let Some(w) = w.as_ref().filter(|w| w.is_current(now)) {
                shown = true;
                tip += &format!(
                    "\n{label} {:.0}% · {} left",
                    w.used_percentage,
                    tray::fmt_until(w.resets_at - now)
                );
            }
        }
        if shown && now - l.updated_at > STALE_SECS {
            tip += &format!("\nLimits as of {}", clock(l.updated_at));
        }
    }
    tip += &format!("\nToday {} · ${:.2}", format_tokens(today.tokens()), today.cost);
    tip
}

/// Toasts when a window first crosses a threshold. `notified` remembers the
/// highest threshold announced per window (kept in the settings, so a
/// restart doesn't repeat it). Returns whether it changed.
fn notify_thresholds(app: &AppHandle, limits: &Limits, notified: &mut Vec<Notified>, now: i64) -> bool {
    let before = notified.clone();
    notified.retain(|n| n.resets_at + SAME_WINDOW_SECS > now);
    for (label, w) in limits.windows() {
        if !w.is_current(now) {
            continue;
        }
        let known = notified.iter().position(|n| n.label == label);
        let done = match known.map(|i| &notified[i]) {
            Some(n) if (n.resets_at - w.resets_at).abs() <= SAME_WINDOW_SECS => n.level,
            // An older window replayed by a stale source.
            Some(n) if w.resets_at < n.resets_at => continue,
            _ => 0.0,
        };
        let Some(&level) = NOTIFY_AT
            .iter()
            .rev()
            .find(|&&t| w.used_percentage >= t && t > done)
        else {
            continue;
        };
        let entry = Notified {
            label: label.to_string(),
            resets_at: w.resets_at,
            level,
        };
        match known {
            Some(i) => notified[i] = entry,
            None => notified.push(entry),
        }
        let _ = app
            .notification()
            .builder()
            .title(format!("{label} limit at {:.0}%", w.used_percentage))
            .body(format!("Resets in {}", tray::fmt_until(w.resets_at - now)))
            .show();
    }
    *notified != before
}

/// Polls the usage API on its own thread, so a slow request (up to the 30s
/// timeout) never delays the status/log refresh loop.
fn api_loop(shared: Arc<Mutex<Shared>>) {
    let mut next = Instant::now();
    let mut last_attempt: Option<Instant> = None;
    // After a 429, requests from the popup or the Refresh button wait too.
    let mut blocked_until: Option<Instant> = None;
    let mut backoff = 0usize;
    loop {
        let (enabled, requested, prev) = {
            let s = shared.lock().unwrap();
            (s.config.use_login_token, s.api_requested, s.api.clone())
        };
        if !enabled {
            let mut s = shared.lock().unwrap();
            s.api = None;
            s.api_state = "disabled";
            s.api_error = None;
            s.api_requested = false;
        } else {
            let cooled = last_attempt.is_none_or(|t| t.elapsed() >= API_COOLDOWN);
            let blocked = blocked_until.is_some_and(|t| Instant::now() < t);
            // A request made during the cooldown or a 429 block stays
            // pending until it can be served.
            if (requested && cooled && !blocked) || Instant::now() >= next {
                shared.lock().unwrap().api_requested = false;
                last_attempt = Some(Instant::now());
                let now = now_secs();
                // Network call outside the lock.
                let result = limits::fetch(now, prev.as_ref());
                let (state, wait) = match &result {
                    Ok(_) => ("ok", API_REFRESH),
                    Err(FetchError::NoToken) => ("no_token", Duration::from_secs(120)),
                    Err(FetchError::Unauthorized) => ("unauthorized", Duration::from_secs(120)),
                    Err(FetchError::RateLimited(secs)) => {
                        let wait = API_BACKOFF[backoff.min(API_BACKOFF.len() - 1)].max(*secs);
                        backoff += 1;
                        ("rate_limited", Duration::from_secs(wait))
                    }
                    Err(FetchError::Offline(_)) => ("offline", Duration::from_secs(60)),
                };
                blocked_until = (state == "rate_limited").then(|| Instant::now() + wait);
                let mut s = shared.lock().unwrap();
                s.api_error = match &result {
                    Err(FetchError::Offline(detail)) => Some(detail.clone()),
                    _ => None,
                };
                if let Ok(l) = result {
                    s.api = Some(l);
                    backoff = 0;
                }
                s.api_state = state;
                s.api_checked_at = Some(now);
                next = Instant::now() + wait;
            }
        }
        std::thread::sleep(TICK);
    }
}

/// The main background loop: reads the status file and the session logs,
/// merges them with the API result, and pushes changes to the tray and UI.
fn background(app: AppHandle, scanner: Arc<Mutex<Scanner>>, shared: Arc<Mutex<Shared>>) {
    let mut status: Option<Status> = None;
    let mut status_mtime: Option<SystemTime> = None;
    let mut last_log_scan: Option<Instant> = None;
    let mut last_usage_push = Instant::now();
    let mut last_limits = String::new();
    let mut last_icon: Option<(u32, Option<i64>, bool)> = None;
    let mut last_tip = String::new();

    loop {
        // Status-line feed (tiny file; re-read only when it changes).
        let mtime = status::modified();
        if mtime != status_mtime {
            status_mtime = mtime;
            status = status::read();
            let _ = app.emit("status-updated", ());
        }

        // Session logs. "Today" is recomputed on every scan so the tooltip
        // rolls over at midnight even when nothing new was written.
        let mut usage_changed = false;
        let rescan = std::mem::take(&mut shared.lock().unwrap().rescan_requested);
        if rescan || last_log_scan.is_none_or(|t| t.elapsed() >= LOG_REFRESH) {
            last_log_scan = Some(Instant::now());
            let mut s = scanner.lock().unwrap();
            usage_changed = s.refresh();
            let today = s.summary(Range::Today).total;
            drop(s);
            shared.lock().unwrap().today = today;
        }

        let now = now_secs();
        let (config, api, api_state, api_checked, api_error, today) = {
            let s = shared.lock().unwrap();
            (
                s.config.clone(),
                s.api.clone(),
                s.api_state,
                s.api_checked_at,
                s.api_error.clone(),
                s.today.clone(),
            )
        };
        let effective = limits::merge(api, status.as_ref().and_then(Limits::from_status), now);
        if let (Some(l), true) = (&effective, config.notify) {
            let mut notified = config.notified.clone();
            if notify_thresholds(&app, l, &mut notified, now) {
                let mut s = shared.lock().unwrap();
                s.config.notified = notified;
                s.config_dirty = true;
            }
        }

        // Persist background config changes (a dragged pinned position
        // arrives many times a second; writing once per tick is enough).
        let dirty_config = {
            let mut s = shared.lock().unwrap();
            let dirty = std::mem::take(&mut s.config_dirty) && !s.config_load_failed;
            dirty.then(|| s.config.clone())
        };
        if let Some(c) = dirty_config {
            let _ = config::save(&app, &c);
        }

        // Everything the limits card renders, so a state change without new
        // numbers (signed out, offline) still reaches it.
        let stamp = serde_json::to_string(&(&effective, api_state, &api_error)).unwrap_or_default();
        let limits_changed = stamp != last_limits;
        last_limits = stamp;
        shared.lock().unwrap().limits = LimitsView {
            limits: effective.clone(),
            api_state,
            api_checked_at: api_checked,
            api_error,
        };

        if usage_changed || rescan || last_usage_push.elapsed() >= USAGE_PUSH {
            last_usage_push = Instant::now();
            let _ = app.emit("usage-updated", ());
        }
        if limits_changed {
            let _ = app.emit("limits-updated", ());
        }

        // Tray: redraw the ring only when the rounded percentage, its
        // freshness or the DPI changes, and the tooltip only when its text
        // changes.
        if let Some(tray) = app.tray_by_id("main") {
            let session = effective
                .as_ref()
                .and_then(|l| l.session.as_ref())
                .filter(|w| w.is_current(now));
            let pct = session.map(|w| w.used_percentage);
            let stale = session.is_some_and(|w| now - w.as_of > STALE_SECS);
            let icon_size = tray_icon_size(&app);
            let icon_key = (icon_size, pct.map(|p| p.round() as i64), stale);
            if last_icon != Some(icon_key) {
                last_icon = Some(icon_key);
                let _ = tray.set_icon(Some(tray::ring_icon(icon_size, pct, stale)));
            }
            let tip = tooltip(effective.as_ref(), &today, now);
            if tip != last_tip {
                let _ = tray.set_tooltip(Some(&tip));
                last_tip = tip;
            }
        }

        std::thread::sleep(TICK);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let scanner = Arc::new(Mutex::new(Scanner::new()));
    let shared = Arc::new(Mutex::new(Shared::default()));

    tauri::Builder::default()
        // A second launch opens the popup of the running instance, except
        // the one Windows starts at logon (installed and portable copies
        // can both be registered).
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|a| a == autostart::ARG) {
                show_popup(app, None, true);
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState {
            scanner: scanner.clone(),
            shared: shared.clone(),
            autostart_item: Mutex::new(None),
            last_hidden: Mutex::new(None),
            tray_down_open: Mutex::new(false),
            skip_tray_up: Mutex::new(false),
        })
        .invoke_handler(tauri::generate_handler![
            get_summary,
            get_status,
            get_limits,
            refresh_limits,
            get_config,
            set_config,
            get_autostart,
            set_autostart,
            set_pinned
        ])
        .setup(move |app| {
            let (theme, pinned) = {
                let mut s = shared.lock().unwrap();
                let (config, ok) = config::load(app.handle());
                s.config = config;
                s.config_load_failed = !ok;
                (s.config.theme, s.config.pinned)
            };
            autostart::migrate();

            let window = app.get_webview_window("main").expect("main window");
            #[cfg(windows)]
            {
                style_frame(&window, is_dark(&window, theme));
                let _ = register_toast_identity(app.handle());
                if !cfg!(debug_assertions) {
                    disable_browser_keys(&window);
                }
            }
            #[cfg(not(windows))]
            let _ = (&window, theme);

            let open = MenuItem::with_id(app, "open", "Open TokenBar", true, None::<&str>)?;
            let autostart = CheckMenuItem::with_id(
                app,
                "autostart",
                "Launch at startup",
                true,
                autostart::is_enabled(),
                None::<&str>,
            )?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[
                    &open,
                    &PredefinedMenuItem::separator(app)?,
                    &autostart,
                    &PredefinedMenuItem::separator(app)?,
                    &quit,
                ],
            )?;
            *app.state::<AppState>().autostart_item.lock().unwrap() = Some(autostart.clone());

            TrayIconBuilder::with_id("main")
                .icon(tray::ring_icon(tray_icon_size(app.handle()), None, false))
                .tooltip("TokenBar — loading…")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => show_popup(app, None, true),
                    "autostart" => {
                        // The menu has already flipped the tick: that is what
                        // the user asked for.
                        let state = app.state::<AppState>();
                        let want = {
                            let item = state.autostart_item.lock().unwrap();
                            item.as_ref().and_then(|i| i.is_checked().ok())
                        };
                        if let Some(want) = want {
                            let _ = set_autostart(want, app.clone());
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    let app = tray.app_handle();
                    match event {
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state,
                            position,
                            ..
                        } => on_tray_left(app, button_state, position),
                        TrayIconEvent::DoubleClick {
                            button: MouseButton::Left,
                            position,
                            ..
                        } => {
                            *app.state::<AppState>().skip_tray_up.lock().unwrap() = true;
                            show_popup(app, Some(position), true);
                        }
                        // Task Manager may have changed it since the last look.
                        TrayIconEvent::Click {
                            button: MouseButton::Right,
                            button_state: MouseButtonState::Down,
                            ..
                        } => sync_autostart(app),
                        _ => {}
                    }
                })
                .build(app)?;

            let handle = app.handle().clone();
            let (scanner, shared_bg, shared_api) = (scanner.clone(), shared.clone(), shared.clone());
            std::thread::spawn(move || api_loop(shared_api));
            std::thread::spawn(move || background(handle, scanner, shared_bg));

            // A pinned popup is always on screen, so it opens on launch too
            // (and in dev builds, always) — without taking the focus.
            if pinned || cfg!(debug_assertions) {
                show_popup(app.handle(), None, false);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            let state = window.state::<AppState>();
            let pinned = || state.shared.lock().unwrap().config.pinned;
            match event {
                WindowEvent::Focused(false) if !pinned() => hide_popup(window),
                // Windows switched between light and dark under a popup that
                // follows it: repaint the frame to match.
                #[cfg(windows)]
                WindowEvent::ThemeChanged(theme)
                    if state.shared.lock().unwrap().config.theme == config::Theme::System =>
                {
                    if let Some(w) = window.app_handle().get_webview_window("main") {
                        style_frame(&w, *theme == tauri::Theme::Dark);
                    }
                }
                // Minimizing reports (-32000, -32000); that's no place to reopen at.
                WindowEvent::Moved(p)
                    if pinned()
                        && window.is_visible().unwrap_or(false)
                        && !window.is_minimized().unwrap_or(false)
                        && p.x > -32000 =>
                {
                    let mut s = state.shared.lock().unwrap();
                    if s.config.position != Some((p.x, p.y)) {
                        s.config.position = Some((p.x, p.y));
                        s.config_dirty = true;
                    }
                }
                // Alt+F4 on the popup hides it; the tray app keeps running.
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    hide_popup(window);
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_units_roll_over_after_rounding() {
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1_000), "1.0K");
        assert_eq!(format_tokens(999_949), "999.9K");
        assert_eq!(format_tokens(999_950), "1.0M");
        assert_eq!(format_tokens(999_999), "1.0M");
        assert_eq!(format_tokens(999_949_999), "999.9M");
        assert_eq!(format_tokens(999_950_000), "1.00B");
        assert_eq!(format_tokens(2_346_000_000), "2.35B");
    }
}
