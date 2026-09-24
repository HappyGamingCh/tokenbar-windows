import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, useClock, useLive, type Config, type LimitsView, type Range } from "./api";
import { apiProblem, Footer, LimitsCard, ModelsCard, NoLogsCard, ProjectsCard, RANGE_LABEL, STALE_MIN, UsageCard } from "./cards";
import Segmented from "./components/Segmented";
import SelectorBar from "./components/SelectorBar";
import { fmtTimeSec, relTime } from "./format";
import { Back, Clock, External, Gear, Mark, Pin, Refresh, Spinner } from "./icons";
import { applyTheme, storedTheme, THEMES } from "./theme";
import "./App.css";

const RANGES = (Object.keys(RANGE_LABEL) as Range[]).map((key) => ({ key, label: RANGE_LABEL[key] }));

function loadRange(): Range {
  try {
    const v = localStorage.getItem("tokenbar.range");
    if (v && v in RANGE_LABEL) return v as Range;
  } catch {
    /* restricted profile */
  }
  return "today";
}

/** Freshness chip content (spec §5). */
function chip(view: LimitsView | null, now: number): { kind: "live" | "aged" | "stale" | "none" | "loading"; text: string; title: string } {
  if (!view) return { kind: "loading", text: "Reading…", title: "Reading plan limits" };
  const l = view.limits;
  if (!l) {
    const text: Record<string, string> = {
      pending: "Reading…",
      disabled: "Sign-in off",
      no_token: "Sign in via Claude Code",
      unauthorized: "Sign in via Claude Code",
      offline: "Offline",
      rate_limited: "Rate limited",
      ok: "No data",
    };
    return { kind: view.api_state === "pending" ? "loading" : "none", text: text[view.api_state] ?? "No data", title: "No rate-limit data yet" };
  }
  const source = l.source === "api" ? "Claude plan API" : "Claude Code status line";
  const ageMin = (now / 1000 - l.updated_at) / 60;
  const problem = ageMin > STALE_MIN ? apiProblem(view) : null;
  const title = `Source: ${source} · ${fmtTimeSec(l.updated_at)}${problem ? ` · ${problem}` : ""}`;
  const liveWindow = l.source === "api" ? 6 : 2;
  if (ageMin <= liveWindow) return { kind: "live", text: "Live", title };
  if (ageMin <= STALE_MIN) return { kind: "aged", text: relTime(l.updated_at, now), title };
  return { kind: "stale", text: `Stale · ${ageMin >= 120 ? `${Math.floor(ageMin / 60)} h` : `${Math.round(ageMin)} min`}`, title };
}

export default function App() {
  const [range, setRangeState] = useState<Range>(loadRange);
  const [view, setView] = useState<"main" | "settings">("main");
  const [spinning, setSpinning] = useState(false);
  const [scrolled, setScrolled] = useState(false);
  const [pinned, setPinnedState] = useState(false);
  const pinnedRef = useRef(false);
  pinnedRef.current = pinned;
  const mainRef = useRef<HTMLElement>(null);
  const now = useClock(30_000);

  useEffect(() => {
    api
      .config()
      .then((c) => {
        setPinnedState(c.pinned);
        applyTheme(c.theme);
      })
      .catch(() => {});
    const p = listen<boolean>("pin-changed", (e) => setPinnedState(e.payload));
    return () => {
      p.then((off) => off());
    };
  }, []);

  // The backend applies the pin even when it can't be saved (and says so on
  // "pin-changed"), so a failed save is no reason to flip the button back.
  const setPinned = (v: boolean) => {
    setPinnedState(v);
    api.setPinned(v).catch((e) => console.warn("pin not saved:", e));
  };

  // Drag the popup by its header. Moving it pins it, so it stays where it
  // was put instead of snapping back above the tray on the next open; a
  // plain click (say, on the freshness chip) does neither.
  const onHeaderMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
    e.preventDefault();
    const [x0, y0] = [e.clientX, e.clientY];
    const done = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", done);
    };
    const move = (ev: MouseEvent) => {
      if (!(ev.buttons & 1)) return done();
      if (Math.hypot(ev.clientX - x0, ev.clientY - y0) < 4) return;
      done();
      if (!pinnedRef.current) setPinned(true);
      getCurrentWindow()
        .startDragging()
        .catch(() => {});
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", done);
  };

  const fetchSummary = useCallback(() => api.summary(range), [range]);
  const summary = useLive(fetchSummary, ["usage-updated", "popup-shown"]);
  const limits = useLive(api.limits, ["limits-updated", "popup-shown"]);
  const status = useLive(api.status, ["status-updated", "popup-shown"]);

  const setRange = (r: Range) => {
    setRangeState(r);
    try {
      localStorage.setItem("tokenbar.range", r);
    } catch {
      /* restricted profile */
    }
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // A pinned popup stays up; close it from the tray or unpin it first.
      if (e.key === "Escape" && !pinnedRef.current) getCurrentWindow().hide().catch(() => {});
    };
    const onMenu = (e: Event) => e.preventDefault();
    window.addEventListener("keydown", onKey);
    document.addEventListener("contextmenu", onMenu);
    return () => {
      window.removeEventListener("keydown", onKey);
      document.removeEventListener("contextmenu", onMenu);
    };
  }, []);

  // Entrance animation + reset on every open; never replayed on data updates.
  useEffect(() => {
    const p = listen("popup-shown", () => {
      setView("main");
      const m = mainRef.current;
      if (!m) return;
      m.scrollTop = 0;
      m.classList.remove("enter");
      void m.offsetWidth;
      m.classList.add("enter");
      m.focus();
      // Longer than the slowest entrance animation (last chart column: 116ms
      // stagger + 250ms), so nothing is cut off mid-way.
      setTimeout(() => m.classList.remove("enter"), 600);
    });
    return () => {
      p.then((off) => off());
    };
  }, []);

  const refresh = () => {
    setSpinning(true);
    api.refreshLimits().catch(() => {});
    setTimeout(() => setSpinning(false), 500);
  };

  const c = chip(limits, now);

  return (
    <div id="root-shell">
      <main
        ref={mainRef}
        tabIndex={-1}
        onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 0)}
      >
        <header
          className={`header ${scrolled ? "scrolled" : ""}`}
          onMouseDown={onHeaderMouseDown}
          title={pinned ? "Drag to move" : "Drag to move and pin"}
        >
          {view === "settings" ? (
            <button className="icon-btn" onClick={() => setView("main")} title="Back" aria-label="Back">
              <Back />
            </button>
          ) : (
            <Mark className="mark" />
          )}
          <span className="t-title">{view === "settings" ? "Settings" : "TokenBar"}</span>
          {view === "main" && (
            <>
              <span className={`chip chip-${c.kind}`} title={c.title}>
                {c.kind === "live" && <span className="dot good" />}
                {(c.kind === "aged" || c.kind === "stale") && <Clock />}
                {c.kind === "loading" && <Spinner />}
                {c.text}
              </span>
              <button
                className={`icon-btn ${spinning ? "spinning" : ""}`}
                onClick={refresh}
                title="Refresh limits and re-read logs"
                aria-label="Refresh"
              >
                <Refresh />
              </button>
              <button className="icon-btn" onClick={() => setView("settings")} title="Settings" aria-label="Settings">
                <Gear />
              </button>
            </>
          )}
          <button
            className={`icon-btn pin-btn ${pinned ? "pinned" : ""} ${view === "settings" ? "push-right" : ""}`}
            onClick={() => setPinned(!pinned)}
            title={pinned ? "Unpin (close when clicking elsewhere)" : "Pin (keep open)"}
            aria-label={pinned ? "Unpin" : "Pin"}
            aria-pressed={pinned}
          >
            <Pin filled={pinned} />
          </button>
        </header>

        {view === "settings" ? (
          <Settings />
        ) : (
          <>
            <LimitsCard view={limits} status={status} now={now} />
            <SelectorBar items={RANGES} value={range} onChange={setRange} />
            {summary && !summary.has_any ? (
              <NoLogsCard />
            ) : (
              <>
                <UsageCard summary={summary} range={range} />
                <ModelsCard summary={summary} range={range} />
                <ProjectsCard summary={summary} />
              </>
            )}
            <Footer summary={summary} />
          </>
        )}
      </main>
    </div>
  );
}

// ---------------------------------------------------------------- settings

type ToggleProps = { on: boolean | null; onChange: (v: boolean) => void; label: string; hint?: string };

/** Fluent toggle switch; disabled (and off) until its value has loaded. */
function Toggle({ on, onChange, label, hint }: ToggleProps) {
  return (
    <label className="setting">
      <span className="setting-text">
        <span className="t-body">{label}</span>
        {hint && <span className="t-caption ink-3">{hint}</span>}
      </span>
      <button
        role="switch"
        aria-checked={on ?? false}
        disabled={on === null}
        className={`switch ${on ? "on" : ""}`}
        onClick={() => onChange(!on)}
      >
        <span className="knob" />
      </button>
    </label>
  );
}

function Settings() {
  const [config, setConfig] = useState<Config | null>(null);
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    // Functional updates: a toggle flipped before these resolve wins.
    api
      .config()
      .then((c) => setConfig((cur) => cur ?? c))
      .catch(() => {});
    api
      .autostart()
      .then((a) => setAutostart((cur) => cur ?? a))
      .catch(() => {});
    // The tray menu can change it too.
    const p = listen<boolean>("autostart-changed", (e) => setAutostart(e.payload));
    return () => {
      p.then((off) => off());
    };
  }, []);
  const update = (patch: Partial<Config>) => {
    if (!config) return;
    const next = { ...config, ...patch };
    setConfig(next);
    setError(null);
    // The backend applies the change in memory even if saving to disk fails.
    api.setConfig(next).catch((e) => setError(`${e}. The change applies until TokenBar restarts.`));
  };
  const openRepo = async () => {
    try {
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl("https://github.com/HappyGamingCh/tokenbar-windows");
    } catch {
      /* opener unavailable */
    }
  };
  return (
    <>
      <section className="card settings">
        <div className="card-title-row">
          <span className="card-title">General</span>
        </div>
        <div className="setting setting-stack">
          <span className="setting-text">
            <span className="t-body">Appearance</span>
            <span className="t-caption ink-3">Follow the Windows theme, or pick one.</span>
          </span>
          <Segmented
            label="Appearance"
            items={THEMES}
            value={config ? config.theme : storedTheme()}
            disabled={!config}
            onChange={(theme) => {
              applyTheme(theme);
              update({ theme });
            }}
          />
        </div>
        <Toggle
          on={autostart}
          onChange={(v) => {
            setAutostart(v);
            setError(null);
            // "autostart-changed" reports the state that actually resulted.
            api.setAutostart(v).catch((e) => setError(String(e)));
          }}
          label="Launch at startup"
          hint="Start TokenBar when you sign in to Windows."
        />
        <Toggle
          on={config ? config.notify : null}
          onChange={(v) => update({ notify: v })}
          label="Notify at 80% and 95%"
          hint="A Windows notification when a rate-limit window gets close."
        />
      </section>
      <section className="card settings">
        <div className="card-title-row">
          <span className="card-title">Rate limits</span>
        </div>
        <Toggle
          on={config ? config.use_login_token : null}
          onChange={(v) => update({ use_login_token: v })}
          label="Use the Claude Code sign-in"
          hint="Reads ~/.claude/.credentials.json (read-only) and asks api.anthropic.com for your plan's limits every 5 minutes, even when Claude Code is closed, for as long as that sign-in is valid. Off: limits come from the Claude Code status line only."
        />
      </section>
      {error && <p className="t-caption settings-error">{error}</p>}
      <section className="card settings about">
        <div className="card-title-row">
          <span className="card-title">About</span>
          <span className="t-small ink-3 tabular">v{__APP_VERSION__}</span>
        </div>
        <p className="t-caption ink-2">
          Token counts come from Claude Code's own session logs in ~/.claude/projects and stay on this PC. The only network
          request is the one above, to api.anthropic.com for your plan limits.
        </p>
        <button className="link t-caption" onClick={openRepo}>
          GitHub <External />
        </button>
      </section>
    </>
  );
}
