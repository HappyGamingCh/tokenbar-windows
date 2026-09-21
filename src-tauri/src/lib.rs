pub mod config;
pub mod limits;
pub mod pricing;
pub mod status;
pub mod tray;
pub mod usage;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow, WindowEvent, Wry,
};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_notification::NotificationExt as _;

use config::Config;
use limits::{FetchError, Limits};
use status::Status;
use usage::{Range, Scanner, Summary};

const TICK: Duration = Duration::from_secs(2);
const LOG_REFRESH: Duration = Duration::from_secs(10);
const API_REFRESH: Duration = Duration::from_secs(300);
/// Minimum gap between API requests, including manual refreshes.
const API_COOLDOWN: Duration = Duration::from_secs(30);
/// 429 retry ladder, seconds.
const API_BACKOFF: [u64; 4] = [60, 300, 900, 1800];
/// Rate-limit thresholds that trigger a toast, once per reset window.
const NOTIFY_AT: [f64; 2] = [80.0, 95.0];
/// Popup size in logical pixels; the height shrinks on small work areas.
const POPUP_WIDTH: f64 = 380.0;
const POPUP_MIN_HEIGHT: f64 = 560.0;
const POPUP_MARGIN: f64 = 12.0;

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
    /// Latest successful API result (kept across failures).
    api: Option<Limits>,
    api_state: &'static str,
    api_checked_at: Option<i64>,
    api_error: Option<String>,
    /// Set by the UI / popup to ask for an API refresh; cleared when served.
    api_requested: bool,
    /// Set by the Refresh button to rescan the logs now.
    rescan_requested: bool,
    /// The pinned position changed and should be written to disk.
    config_dirty: bool,
    /// Merged view the UI reads.
    limits: LimitsView,
    today: usage::Totals,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            config: Config::default(),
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
    /// When the popup last hid itself on focus loss. A tray click right after
    /// that is the same click that stole focus, so it should not reopen it.
    last_hidden: Mutex<Option<Instant>>,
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

/// Settings-page options only; pin state and position are owned by
/// `set_pinned` and window moves, so a stale settings view can't reset them.
#[tauri::command]
fn set_config(config: Config, app: AppHandle, state: State<AppState>) -> Result<(), String> {
    // Apply in memory first: turning credential use off must take effect
    // even if the settings file cannot be written.
    let merged = {
        let mut shared = state.shared.lock().unwrap();
        shared.config.use_login_token = config.use_login_token;
        shared.config.notify = config.notify;
        shared.config.theme = config.theme;
        shared.api_requested = true;
        shared.config.clone()
    };
    // The frame is painted by DWM, not by the page, so it follows separately.
    #[cfg(windows)]
    if let Some(w) = app.get_webview_window("main") {
        style_frame(&w, is_dark(&w, merged.theme));
    }
    config::save(&app, &merged).map_err(|e| format!("Couldn't save settings: {e}"))
}

/// Pins or unpins the popup. Pinning remembers where the window is now.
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
    config::save(&app, &config).map_err(|e| format!("Couldn't save settings: {e}"))
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

/// Enables or disables the Run-key entry and mirrors the *actual* resulting
/// state onto the tray check item.
#[tauri::command]
fn set_autostart(enabled: bool, app: AppHandle) -> Result<(), String> {
    let launcher = app.autolaunch();
    let result = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
    let actual = launcher.is_enabled().unwrap_or(false);
    if let Some(item) = app.state::<AppState>().autostart_item.lock().unwrap().as_ref() {
        let _ = item.set_checked(actual);
    }
    result.map_err(|e| format!("Couldn't change startup setting: {e}"))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_tokens(n: u64) -> String {
    match n {
        n if n >= 1_000_000_000 => format!("{:.2}B", n as f64 / 1e9),
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.1}K", n as f64 / 1e3),
        n => n.to_string(),
    }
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

fn hide_popup(window: &tauri::Window) {
    let _ = window.hide();
    *window.state::<AppState>().last_hidden.lock().unwrap() = Some(Instant::now());
}

/// Shows the popup. Unpinned: at the bottom-right of the work area of the
/// monitor under `at` (the tray click), or the primary monitor. Pinned: at
/// the saved position, pulled back inside a monitor if that monitor is gone
/// or the resolution changed. The height is clamped to the work area so the
/// header is always reachable.
fn toggle_popup(app: &AppHandle, at: Option<PhysicalPosition<f64>>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        return;
    }
    let state = app.state::<AppState>();
    if let Some(t) = *state.last_hidden.lock().unwrap() {
        if t.elapsed() < Duration::from_millis(300) {
            return;
        }
    }
    let pinned_at = {
        let s = state.shared.lock().unwrap();
        s.config.position.filter(|_| s.config.pinned)
    };
    let monitor = pinned_at
        .and_then(|(x, y)| app.monitor_from_point(x as f64, y as f64).ok().flatten())
        .or_else(|| at.and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten()))
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(monitor) = monitor {
        let scale = monitor.scale_factor();
        let area = monitor.work_area();
        let (left, top) = (area.position.x, area.position.y);
        let (right, bottom) = (left + area.size.width as i32, top + area.size.height as i32);
        let margin = (POPUP_MARGIN * scale).round() as i32;
        let width = (POPUP_WIDTH * scale).round() as u32;
        let full = (660.0 * scale).round() as i32;
        let min = (POPUP_MIN_HEIGHT * scale).round() as i32;
        let height = full.min(area.size.height as i32 - 2 * margin).max(min) as u32;
        let _ = window.set_size(PhysicalSize::new(width, height));
        let (x, y) = match pinned_at {
            Some((x, y)) => (
                x.clamp(left, (right - width as i32).max(left)),
                y.clamp(top, (bottom - height as i32).max(top)),
            ),
            None => (
                right - width as i32 - margin,
                (bottom - height as i32 - margin).max(top + margin),
            ),
        };
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
    state.shared.lock().unwrap().api_requested = true;
    let _ = window.show();
    let _ = window.set_focus();
    let _ = app.emit("popup-shown", ());
}

/// Tray tooltip text. Windows caps tooltips at 127 characters, so the lines
/// stay short.
fn tooltip(limits: Option<&Limits>, today: &usage::Totals, now: i64) -> String {
    let mut tip = String::from("TokenBar");
    if let Some(l) = limits {
        for (label, w) in [
            ("5h", &l.session),
            ("Week", &l.weekly),
            ("Premium", &l.weekly_scoped),
        ] {
            if let Some(w) = w.as_ref().filter(|w| w.is_current(now)) {
                tip += &format!(
                    "\n{label} {:.0}% · {} left",
                    w.used_percentage,
                    tray::fmt_until(w.resets_at - now)
                );
            }
        }
    }
    tip += &format!("\nToday {} · ${:.2}", format_tokens(today.tokens()), today.cost);
    tip
}

/// Toasts when a window first crosses a threshold. `notified` remembers the
/// highest threshold already announced per (window, reset time).
fn notify_thresholds(app: &AppHandle, limits: &Limits, notified: &mut HashMap<String, f64>) {
    let now = now_secs();
    for (label, w) in limits.windows() {
        if !w.is_current(now) {
            continue;
        }
        let key = format!("{label}:{}", w.resets_at);
        let done = notified.get(&key).copied().unwrap_or(0.0);
        let Some(&level) = NOTIFY_AT
            .iter()
            .rev()
            .find(|&&t| w.used_percentage >= t && t > done)
        else {
            continue;
        };
        notified.insert(key, level);
        let _ = app
            .notification()
            .builder()
            .title(format!("{label} limit at {:.0}%", w.used_percentage))
            .body(format!("Resets in {}", tray::fmt_until(w.resets_at - now)))
            .show();
    }
    notified.retain(|k, _| {
        k.rsplit(':')
            .next()
            .and_then(|t| t.parse::<i64>().ok())
            .is_some_and(|t| t > now)
    });
}

/// Polls the usage API on its own thread, so a slow request (up to the 30s
/// timeout) never delays the status/log refresh loop.
fn api_loop(shared: Arc<Mutex<Shared>>) {
    let mut next = Instant::now();
    let mut last_attempt: Option<Instant> = None;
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
            s.api_requested = false;
        } else {
            let cooled = last_attempt.is_none_or(|t| t.elapsed() >= API_COOLDOWN);
            // A request made during the cooldown stays pending until it can be served.
            if (requested && cooled) || Instant::now() >= next {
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

/// Merges the two sources window by window: each window comes from the
/// fresher source that has it, so an API-only bucket (premium weekly) is
/// never wiped out by a newer status-line update, and vice versa.
fn merge_limits(api: Option<Limits>, status: Option<Limits>) -> Option<Limits> {
    match (api, status) {
        (None, s) => s,
        (a, None) => a,
        (Some(a), Some(s)) => {
            let (newer, older) = if s.updated_at > a.updated_at {
                (s, a)
            } else {
                (a, s)
            };
            Some(Limits {
                source: newer.source,
                updated_at: newer.updated_at,
                session: newer.session.or(older.session),
                weekly: newer.weekly.or(older.weekly),
                weekly_scoped: newer.weekly_scoped.or(older.weekly_scoped),
                spend: newer.spend.or(older.spend),
            })
        }
    }
}

/// The main background loop: reads the status file and the session logs,
/// merges them with the API result, and pushes changes to the tray and UI.
fn background(app: AppHandle, scanner: Arc<Mutex<Scanner>>, shared: Arc<Mutex<Shared>>) {
    let mut status: Option<Status> = None;
    let mut status_mtime: Option<SystemTime> = None;
    let mut last_log_scan: Option<Instant> = None;
    let mut notified = HashMap::new();
    let mut last_effective = String::new();
    let mut last_icon: Option<(u32, Option<i64>)> = None;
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

        // Persist a dragged pinned position (moves arrive many times a second
        // while dragging; writing once per tick is enough).
        let dirty_config = {
            let mut s = shared.lock().unwrap();
            std::mem::take(&mut s.config_dirty).then(|| s.config.clone())
        };
        if let Some(c) = dirty_config {
            let _ = config::save(&app, &c);
        }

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
        let effective = merge_limits(api, status.as_ref().and_then(Limits::from_status));
        if let Some(l) = &effective {
            if config.notify {
                notify_thresholds(&app, l, &mut notified);
            }
        }
        let stamp = serde_json::to_string(&effective).unwrap_or_default();
        let limits_changed = stamp != last_effective;
        last_effective = stamp;
        shared.lock().unwrap().limits = LimitsView {
            limits: effective.clone(),
            api_state,
            api_checked_at: api_checked,
            api_error,
        };

        if usage_changed {
            let _ = app.emit("usage-updated", ());
        }
        if limits_changed {
            let _ = app.emit("limits-updated", ());
        }

        // Tray: redraw the ring only when the rounded percentage (or the DPI)
        // changes, and the tooltip only when its text changes.
        if let Some(tray) = app.tray_by_id("main") {
            let now = now_secs();
            let pct = effective
                .as_ref()
                .and_then(|l| l.session.as_ref())
                .filter(|w| w.is_current(now))
                .map(|w| w.used_percentage);
            let icon_size = tray_icon_size(&app);
            let icon_key = (icon_size, pct.map(|p| p.round() as i64));
            if last_icon != Some(icon_key) {
                last_icon = Some(icon_key);
                let _ = tray.set_icon(Some(tray::ring_icon(icon_size, pct)));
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
        // A second launch just opens the popup of the running instance.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            toggle_popup(app, None)
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(AppState {
            scanner: scanner.clone(),
            shared: shared.clone(),
            autostart_item: Mutex::new(None),
            last_hidden: Mutex::new(None),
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
            let theme = {
                let mut s = shared.lock().unwrap();
                s.config = config::load(app.handle());
                s.config.theme
            };

            let window = app.get_webview_window("main").expect("main window");
            #[cfg(windows)]
            style_frame(&window, is_dark(&window, theme));

            let open = MenuItem::with_id(app, "open", "Open TokenBar", true, None::<&str>)?;
            let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);
            let autostart = CheckMenuItem::with_id(
                app,
                "autostart",
                "Launch at startup",
                true,
                autostart_on,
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
                .icon(tray::ring_icon(tray_icon_size(app.handle()), None))
                .tooltip("TokenBar — loading…")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => toggle_popup(app, None),
                    "autostart" => {
                        let enabled = !app.autolaunch().is_enabled().unwrap_or(false);
                        let _ = set_autostart(enabled, app.clone());
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        position,
                        ..
                    } = event
                    {
                        toggle_popup(tray.app_handle(), Some(position));
                    }
                })
                .build(app)?;

            let handle = app.handle().clone();
            let (scanner, shared_bg, shared_api) = (scanner.clone(), shared.clone(), shared.clone());
            std::thread::spawn(move || api_loop(shared_api));
            std::thread::spawn(move || background(handle, scanner, shared_bg));

            // A pinned popup is always on screen, so it opens on launch too
            // (and in dev builds, always).
            let pinned = shared.lock().unwrap().config.pinned;
            if pinned || cfg!(debug_assertions) {
                toggle_popup(app.handle(), None);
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
                WindowEvent::Moved(p) if pinned() && window.is_visible().unwrap_or(false) => {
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
