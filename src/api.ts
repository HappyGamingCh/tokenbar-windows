// Typed bridge to the Rust side (src-tauri/src/lib.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Theme } from "./theme";

export type Totals = {
  messages: number;
  input: number;
  output: number;
  cache_write: number;
  cache_read: number;
  cost: number;
};
/** A by-model, by-project or daily row; project rows carry the full folder path. */
export type Named = Totals & { name: string; path?: string };
export type Range = "today" | "week" | "month" | "all";
export type Summary = {
  loaded: boolean;
  has_any: boolean;
  updated_at: string;
  total: Totals;
  today: Totals;
  /** Yesterday up to the current time of day. */
  yesterday_so_far?: Totals;
  /** The 7 days before this week, up to the current time of day. */
  prev_week_so_far?: Totals;
  last_5h: Totals;
  by_model: Named[];
  by_project: Named[];
  daily: Named[];
};

/** `as_of`: when a source last reported this window (Unix seconds). */
export type Window = { used_percentage: number; resets_at: number; as_of?: number; source?: string };
export type Limits = {
  source: "api" | "statusline";
  updated_at: number;
  session: Window | null;
  weekly: Window | null;
  weekly_scoped: Window | null;
  spend: Window | null;
  /** The plan has no 5-hour window at all, e.g. Ultra. */
  no_session?: boolean;
  /** The model `weekly_scoped` is for, as the API names it, e.g. "Fable". */
  scoped_model?: string | null;
};
export type ApiState = "ok" | "no_token" | "unauthorized" | "rate_limited" | "offline" | "disabled" | "pending";
export type LimitsView = {
  limits: Limits | null;
  api_state: ApiState;
  api_checked_at: number | null;
  /** Network/TLS error text for the "offline" state. */
  api_error: string | null;
};

export type Session = {
  id: string | null;
  model: string | null;
  project: string | null;
  context_used_pct: number | null;
  cost_usd: number | null;
};
export type Status = {
  updated_at: number;
  limits_updated_at: number | null;
  session: Session | null;
};

export type Config = {
  use_login_token: boolean;
  theme: Theme;
  notify: boolean;
  pinned: boolean;
  position: [number, number] | null;
};

export const api = {
  summary: (range: Range) => invoke<Summary>("get_summary", { range }),
  status: () => invoke<Status | null>("get_status"),
  limits: () => invoke<LimitsView>("get_limits"),
  refreshLimits: () => invoke<void>("refresh_limits"),
  config: () => invoke<Config>("get_config"),
  setConfig: (config: Config) => invoke<void>("set_config", { config }),
  setPinned: (pinned: boolean) => invoke<void>("set_pinned", { pinned }),
  autostart: () => invoke<boolean>("get_autostart"),
  setAutostart: (enabled: boolean) => invoke<void>("set_autostart", { enabled }),
};

export const tokens = (t: Totals) => t.input + t.output + t.cache_write + t.cache_read;

/** Loads `fetch()` now and again whenever one of `events` fires. */
export function useLive<T>(fetch: () => Promise<T>, events: string[]): T | null {
  const [value, setValue] = useState<T | null>(null);
  // Generation counter: a slow response from an earlier fetch (e.g. the
  // previous range) must not overwrite a newer one.
  const gen = useRef(0);
  const load = useCallback(() => {
    const g = ++gen.current;
    fetch()
      .then((v) => {
        if (g === gen.current) setValue(v);
      })
      .catch(() => {});
  }, [fetch]);
  useEffect(() => {
    load();
    const subs: Promise<UnlistenFn>[] = events.map((e) => listen(e, load));
    return () => {
      gen.current++;
      subs.forEach((p) => p.then((off) => off()));
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [load, events.join(",")]);
  return value;
}

/** Re-renders every `ms`; for countdowns and "x min ago". */
export function useClock(ms = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(id);
  }, [ms]);
  return now;
}
