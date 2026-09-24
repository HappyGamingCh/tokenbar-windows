// Number, date and model-name formatting (spec §12).

const UNITS: [number, string][] = [
  [1e9, "B"],
  [1e6, "M"],
  [1e3, "K"],
];

/** "842", "1.28K", "12.9K", "342K", "100K", "1.2M", "1.28B" — three significant digits. */
export function fmtTokens(n: number): string {
  if (n < 1000) return String(Math.round(n));
  let i = UNITS.findIndex(([u]) => n >= u);
  let v = n / UNITS[i][0];
  let s = v.toFixed(v >= 100 ? 0 : v >= 10 ? 1 : 2);
  // 999,999 rounds to "1000K": roll over to the next unit instead.
  if (Number(s) >= 1000 && i > 0) {
    i -= 1;
    v = n / UNITS[i][0];
    s = v.toFixed(2);
  }
  // Drop a fractional tail of zeros ("20.0" → "20"), never integer zeros ("100" stays).
  if (s.includes(".")) s = s.replace(/\.?0+$/, "");
  return s + UNITS[i][1];
}

export const fmtInt = (n: number) => Math.round(n).toLocaleString();

export function fmtCost(usd: number): string {
  if (usd === 0) return "$0.00";
  if (usd < 0.01) return "<$0.01";
  if (usd >= 1000) return "$" + Math.round(usd).toLocaleString("en-US");
  return "$" + usd.toFixed(2);
}

export const fmtPct = (p: number) => `${Math.round(p)}%`;

/** Share of a total as an integer percent; "<1%" for tiny, "—" for none. */
export function fmtShare(part: number, total: number): string {
  if (total <= 0 || part <= 0) return "—";
  const p = (part / total) * 100;
  return p < 1 ? "<1%" : `${Math.round(p)}%`;
}

const time = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });
const timeSec = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
const weekdayTime = new Intl.DateTimeFormat(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
const dayMonth = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short" });
const weekdayDayMonth = new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short" });
// No weekday: "Sep 29, 6:00 AM" fits a gauge column in 12-hour locales too.
const dayMonthTime = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", hour: "numeric", minute: "2-digit" });
const full = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "medium" });

export const fmtTime = (sec: number) => time.format(new Date(sec * 1000));
export const fmtTimeSec = (sec: number) => timeSec.format(new Date(sec * 1000));
export const fmtDayMonth = (d: Date) => dayMonth.format(d);
export const fmtWeekdayDayMonth = (d: Date) => weekdayDayMonth.format(d);
export const fmtFull = (sec: number) => full.format(new Date(sec * 1000));

/** "just now", "12 min ago", "3 h ago", "Tue 14:32" */
export function relTime(sec: number, nowMs: number): string {
  const diff = Math.max(0, nowMs / 1000 - sec);
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)} min ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)} h ago`;
  return weekdayTime.format(new Date(sec * 1000));
}

export type WindowKind = "session" | "weekly" | "spend";

/** Countdown text per spec §6.4. */
export function countdown(resetsAt: number, nowMs: number, kind: WindowKind): string {
  const left = resetsAt - nowMs / 1000;
  if (kind === "spend") return `Resets ${fmtDayMonth(new Date(resetsAt * 1000))}`;
  if (kind === "weekly" && left > 86400) {
    // Six days or more ahead the weekday can be today's own ("Tue" on a
    // Tuesday), which reads as this morning; the date makes it next week.
    const f = left >= 6 * 86400 ? dayMonthTime : weekdayTime;
    return `Resets ${f.format(new Date(resetsAt * 1000))}`;
  }
  if (left < 60) return "Resets in <1m";
  const h = Math.floor(left / 3600);
  const m = Math.floor((left % 3600) / 60);
  if (h === 0) return `Resets in ${m}m`;
  return kind === "weekly" ? `Resets in ${h}h ${String(m).padStart(2, "0")}m` : `Resets in ${h}h ${m}m`;
}

// --- models ---

export type Family = "opus" | "sonnet" | "haiku" | "fable" | "other";

export function modelFamily(id: string): Family {
  const m = id.toLowerCase().match(/opus|sonnet|haiku|fable|mythos/);
  if (!m) return "other";
  return m[0] === "mythos" ? "fable" : (m[0] as Family);
}

/** "claude-opus-4-8" → "Opus 4.8", "claude-fable-5-1" → "Fable 5.1", unknown ids unchanged. */
export function modelDisplay(id: string): string {
  const stripped = id.replace(/^claude-/, "").replace(/-\d{8}$/, "");
  const m = stripped.match(/^(opus|sonnet|haiku|fable|mythos)-(\d+)(?:-(\d+))?$/);
  if (!m) return id;
  const name = m[1][0].toUpperCase() + m[1].slice(1);
  return `${name} ${m[2]}${m[3] ? "." + m[3] : ""}`;
}

/** Severity from a used percentage (spec §6.3). */
export type Severity = "normal" | "warn" | "critical";
export function severity(pct: number): Severity {
  if (pct >= 95) return "critical";
  if (pct >= 80) return "warn";
  return "normal";
}
export function severityWord(pct: number): string {
  if (pct > 100) return "Over limit";
  if (pct >= 100) return "Limit reached";
  if (pct >= 95) return "Almost out";
  if (pct >= 80) return "Near limit";
  return "";
}
