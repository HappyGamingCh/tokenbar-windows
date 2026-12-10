import { useState } from "react";
import { tokens, type LimitsView, type Named, type Range, type Status, type Summary, type Window } from "./api";
import Chart from "./components/Chart";
import Meter from "./components/Meter";
import Tooltip from "./components/Tooltip";
import {
  countdown,
  fmtCost,
  fmtFull,
  fmtInt,
  fmtPct,
  fmtShare,
  fmtTime,
  fmtTokens,
  modelDisplay,
  modelFamily,
  severity,
  severityWord,
  type WindowKind,
} from "./format";
import { Critical, Info, Search, Warn } from "./icons";

export const RANGE_LABEL: Record<Range, string> = { today: "Today", week: "7 days", month: "30 days", all: "All time" };

/** Minutes after which limit data counts as stale (spec §5). */
export const STALE_MIN = 60;

const StatusIcon = ({ pct }: { pct: number }) => {
  const sev = severity(pct);
  if (sev === "normal") return null;
  return sev === "warn" ? <Warn className="status-icon warn" /> : <Critical className="status-icon critical" />;
};

// ---------------------------------------------------------------- limits

type GaugeProps = { label: string; window: Window | null; kind: WindowKind; now: number; stale: boolean; skeleton?: boolean };

function Gauge({ label, window: w, kind, now, stale, skeleton }: GaugeProps) {
  if (skeleton || !w) {
    return (
      <div className="gauge">
        <div className="gauge-label">{label}</div>
        <div className="gauge-value ink-3">—</div>
        <Meter pct={null} skeleton={skeleton} />
        <div className="gauge-meta ink-3">{skeleton ? "" : "No data"}</div>
      </div>
    );
  }
  const reset = now / 1000 >= w.resets_at;
  const pct = w.used_percentage;
  const word = severityWord(pct);
  const cd = countdown(w.resets_at, now, kind);
  return (
    <div
      className="gauge"
      role="meter"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={reset ? 0 : Math.round(pct)}
      aria-label={reset ? `${label} window has reset` : `${label} window, ${fmtPct(pct)} used, ${cd.toLowerCase()}`}
      title={reset ? `${label} window reset` : `${fmtPct(pct)} used · ${cd} · ${fmtFull(w.resets_at)}`}
    >
      <div className="gauge-label">
        <span>{label}</span>
        {!reset && word && (
          <span className="gauge-status">
            <StatusIcon pct={pct} />
            {word}
          </span>
        )}
      </div>
      {reset ? (
        <div className="gauge-value ink-3">—</div>
      ) : (
        <div className={`gauge-value ${stale ? "ink-2" : ""}`}>
          {Math.round(pct)}
          <span className="gauge-unit">%</span>
        </div>
      )}
      <Meter pct={reset ? null : pct} stale={stale} />
      <div className={`gauge-meta ${!reset && pct >= 95 ? "strong" : ""}`}>
        {reset ? `Window reset · was ${fmtPct(pct)}` : cd}
      </div>
    </div>
  );
}

type CompactProps = { label: string; window: Window; kind: WindowKind; now: number; stale: boolean };

function CompactRow({ label, window: w, kind, now, stale }: CompactProps) {
  const reset = now / 1000 >= w.resets_at;
  const pct = w.used_percentage;
  return (
    <div className={`compact-row ${stale ? "stale" : ""}`} title={`${fmtPct(pct)} used · ${fmtFull(w.resets_at)}`}>
      <div className="compact-head">
        <span className="t-caption-strong ink-2">{label}</span>
        <span className="compact-right">
          <span className={`tabular ${!reset && pct >= 95 ? "t-caption-strong" : "t-small ink-3"}`}>
            {reset ? "Window reset" : countdown(w.resets_at, now, kind)}
          </span>
          <span className="t-body-strong tabular">
            {!reset && <StatusIcon pct={pct} />}
            {reset ? "—" : fmtPct(pct)}
          </span>
        </span>
      </div>
      <Meter pct={reset ? null : pct} size={4} stale={stale} />
    </div>
  );
}

/** Why the usage API isn't delivering, for when older numbers are on show. */
export function apiProblem(view: LimitsView | null): string | null {
  switch (view?.api_state) {
    case "no_token":
    case "unauthorized":
      return "Sign-in needed — open Claude Code to refresh it.";
    case "rate_limited":
      return "The usage API is rate-limiting requests; retrying with backoff.";
    case "offline":
      return `Couldn't reach api.anthropic.com${view.api_error ? ` (${view.api_error})` : ""}.`;
    default:
      return null;
  }
}

function limitsHint(view: LimitsView): string {
  switch (view.api_state) {
    case "no_token":
    case "unauthorized":
      return "Sign-in needed — open Claude Code once and the limits will appear here.";
    case "rate_limited":
      return "The usage API is rate-limiting requests; retrying with backoff.";
    case "disabled":
      return "The Claude Code sign-in is turned off in Settings, so limits come from the status line only — none seen yet.";
    case "offline":
      return `Couldn't reach api.anthropic.com${view.api_error ? ` (${view.api_error})` : ""}. Retrying every minute.`;
    default:
      return "Reading your plan limits…";
  }
}

type LimitsProps = { view: LimitsView | null; status: Status | null; now: number };

export function LimitsCard({ view, status, now }: LimitsProps) {
  const limits = view?.limits ?? null;
  // Each window is as fresh as its own last reading.
  const stale = (w: Window | null) => !!w && (now / 1000 - (w.as_of || limits!.updated_at)) / 60 > STALE_MIN;
  const anyStale = !!limits && [limits.session, limits.weekly, limits.weekly_scoped, limits.spend].some(stale);
  const problem = anyStale ? apiProblem(view) : null;
  const scopedLabel = `7-day · ${limits?.scoped_model ?? "premium models"}`;
  // The running-session strip only depends on the status line being recent.
  const session = status?.session && now / 1000 - status.updated_at < 3600 ? status.session : null;
  const family = session?.model ? modelFamily(session.model) : "other";
  // "Opus 5 (1M context)" → "Opus 5"
  const modelName = session?.model?.replace(/\s*\(.*?\)\s*$/, "") ?? "—";
  return (
    <section className="card limits">
      <div className="card-title-row">
        <span className="card-title">Rate limits</span>
        {limits && (
          <span className="t-small ink-3 tabular" title={fmtFull(limits.updated_at)}>
            {fmtTime(limits.updated_at)}
          </span>
        )}
      </div>
      {view && !limits ? (
        <div className="limits-missing">
          <Info className="ink-3" />
          <span className="t-caption ink-2">{limitsHint(view)}</span>
        </div>
      ) : limits?.no_session ? (
        // No 5-hour window on this plan: its two weekly buckets make the pair.
        <div className="gauge-pair">
          <Gauge label="7-day" window={limits.weekly} kind="weekly" now={now} stale={stale(limits.weekly)} />
          {limits.weekly_scoped && (
            <Gauge label={scopedLabel} window={limits.weekly_scoped} kind="weekly" now={now} stale={stale(limits.weekly_scoped)} />
          )}
        </div>
      ) : (
        <div className="gauge-pair">
          <Gauge label="5-hour" window={limits?.session ?? null} kind="session" now={now} stale={stale(limits?.session ?? null)} skeleton={!view} />
          <Gauge label="7-day" window={limits?.weekly ?? null} kind="weekly" now={now} stale={stale(limits?.weekly ?? null)} skeleton={!view} />
        </div>
      )}
      {limits?.weekly_scoped && !limits.no_session && (
        <CompactRow label={scopedLabel} window={limits.weekly_scoped} kind="weekly" now={now} stale={stale(limits.weekly_scoped)} />
      )}
      {limits?.spend && <CompactRow label="Spend limit" window={limits.spend} kind="spend" now={now} stale={stale(limits.spend)} />}
      {problem && (
        <div className="limits-missing limits-note">
          <Info className="ink-3" />
          <span className="t-caption ink-2">{problem}</span>
        </div>
      )}
      {session && (
        <div className="session-strip">
          <span className={`swatch fam-${family}`} />
          <span className="t-body-strong nowrap" title={session.model ?? undefined}>
            {modelName}
          </span>
          <span className="ink-3">·</span>
          <span className="t-body ink-2 ellipsis" title={session.project ?? undefined}>
            {session.project ?? "—"}
          </span>
          <span className="session-right" title="Context window used by the running session">
            <Meter pct={session.context_used_pct} size={4} threshold={false} className="context-meter" />
            <span className="t-caption ink-2 tabular">
              {session.context_used_pct !== null ? fmtPct(session.context_used_pct) : "—"}
            </span>
            <span className="ink-3">·</span>
            <span className="t-body-strong tabular" title="Cost of the running session">
              {session.cost_usd !== null ? fmtCost(session.cost_usd) : "—"}
            </span>
          </span>
        </div>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- usage

const COMPOSITION: { key: "cache_read" | "input" | "cache_write" | "output"; label: string }[] = [
  { key: "cache_read", label: "Cache read" },
  { key: "input", label: "Input" },
  { key: "cache_write", label: "Cache write" },
  { key: "output", label: "Output" },
];
/** Card content width: 348 - 2 × 1px border - 2 × 12px padding. */
const BAR_W = 322;

/** Change against the same span ending at this time of day (a morning isn't
 *  compared with all of yesterday). */
function delta(s: Summary, range: Range): { up: boolean; text: string } | null {
  const sum = (from: number, to: number) => s.daily.slice(from, to).reduce((a, d) => a + tokens(d), 0);
  let cur: number, prev: number, vs: string;
  if (range === "today" && s.yesterday_so_far) [cur, prev, vs] = [sum(29, 30), tokens(s.yesterday_so_far), "this time yesterday"];
  else if (range === "week" && s.prev_week_so_far) [cur, prev, vs] = [sum(23, 30), tokens(s.prev_week_so_far), "the week before"];
  else return null;
  if (!prev) return null;
  const pct = Math.round(((cur - prev) / prev) * 100);
  return { up: pct >= 0, text: `${Math.abs(pct)}% vs ${vs}` };
}

export function UsageCard({ summary, range }: { summary: Summary | null; range: Range }) {
  const [hover, setHover] = useState<string | null>(null);
  if (!summary) {
    return (
      <section className="card usage">
        <div className="total-row">
          <div className="sk" style={{ width: 140, height: 28 }} />
          <div className="sk" style={{ width: 72, height: 22, marginLeft: "auto" }} />
        </div>
        <div className="sk" style={{ width: BAR_W, height: 6, marginTop: 26 }} />
        <div className="legend">
          {COMPOSITION.map((c) => (
            <div key={c.key}>
              <div className="sk" style={{ width: 56, height: 12 }} />
              <div className="sk" style={{ width: 48, height: 16, marginTop: 4 }} />
            </div>
          ))}
        </div>
        <Chart daily={[]} range={range} loading />
      </section>
    );
  }
  const t = summary.total;
  const total = tokens(t);
  const d = delta(summary, range);

  const parts = COMPOSITION.map((c) => ({ ...c, value: t[c.key] })).filter((p) => p.value > 0);
  const avail = BAR_W - 2 * Math.max(0, parts.length - 1);
  let widths = parts.map((p) => (p.value / total) * avail);
  let deficit = 0;
  widths = widths.map((w) => (w < 3 ? ((deficit += 3 - w), 3) : w));
  if (deficit > 0 && widths.length) {
    const i = widths.indexOf(Math.max(...widths));
    widths[i] -= deficit;
  }
  const centers: Record<string, number> = {};
  let x = 0;
  parts.forEach((p, i) => {
    centers[p.key] = x + widths[i] / 2;
    x += widths[i] + 2;
  });
  // Only drawn segments can be hovered; a zero-value legend cell does nothing.
  const hovered = hover ? parts.find((p) => p.key === hover) : null;

  return (
    <section className="card usage">
      <div className="total-row">
        <span className="t-figure">{fmtTokens(total)}</span>
        <span className="t-body ink-2 total-unit">tokens</span>
        <span
          className="total-cost"
          title="What this usage would have cost on the pay-per-token API. Subscription usage is not billed this way."
        >
          <span className="t-figure-sm">{fmtCost(t.cost)}</span>
          <span className="t-small ink-3">API-equiv.</span>
        </span>
      </div>
      <div className="t-caption ink-2 tabular total-sub">
        {fmtInt(t.messages)} responses
        {d && (
          <>
            {" · "}
            <svg width="8" height="8" viewBox="0 0 8 8" className="delta-arrow" aria-hidden>
              <path d={d.up ? "M4 1 7.5 7h-7z" : "M4 7 .5 1h7z"} fill="currentColor" />
            </svg>{" "}
            {d.text}
          </>
        )}
      </div>

      <div className={`composition ${hover ? "hovering" : ""}`} onMouseLeave={() => setHover(null)}>
        <div className="comp-bar">
          {parts.map((p, i) => (
            <div
              key={p.key}
              className={`seg seg-${p.key} ${hovered && hover !== p.key ? "dim" : ""}`}
              style={{ width: widths[i] }}
              onMouseEnter={() => setHover(p.key)}
            />
          ))}
        </div>
        {hovered && (
          // Above the bar, so the hovered segment and the legend stay visible.
          <Tooltip
            x={centers[hovered.key] ?? 0}
            y={6}
            above
            headroom={80}
            bound={BAR_W}
            title={hovered.label}
            body={`${fmtInt(t[hovered.key])} tokens`}
            caption={`${fmtShare(t[hovered.key], total)} of tokens`}
          />
        )}
        <div className="legend">
          {COMPOSITION.map((c) => (
            <div
              key={c.key}
              className={`legend-cell ${hovered && hover !== c.key ? "dim" : ""}`}
              onMouseEnter={() => setHover(t[c.key] > 0 ? c.key : null)}
            >
              <div className="legend-label">
                <span className={`swatch seg-${c.key}`} />
                <span className="t-small ink-3">{c.label}</span>
              </div>
              <div className="legend-value">
                <span className="t-body-strong tabular">{fmtTokens(t[c.key])}</span>
                <span className="t-small ink-3 tabular">{fmtShare(t[c.key], total)}</span>
              </div>
            </div>
          ))}
        </div>
      </div>

      <Chart daily={summary.daily} range={range} />
    </section>
  );
}

// ---------------------------------------------------------------- lists

const MAX_ROWS = 5;

function rowTitle(m: Named, total: number): string {
  return `${fmtShare(tokens(m), total)} of tokens · In ${fmtTokens(m.input)} · Out ${fmtTokens(m.output)} · Cache write ${fmtTokens(m.cache_write)} · Cache read ${fmtTokens(m.cache_read)} · ${fmtInt(m.messages)} responses`;
}

export function ModelsCard({ summary, range }: { summary: Summary | null; range: Range }) {
  const rows = summary?.by_model ?? [];
  const total = summary ? tokens(summary.total) : 0;
  return (
    <section className="card">
      <div className="card-title-row">
        <span className="card-title">By model</span>
        <span className="t-small ink-3">{RANGE_LABEL[range]}</span>
      </div>
      <div role="list" className="rows">
        {!summary && [0, 1, 2].map((i) => <div key={i} className="sk row-sk" />)}
        {summary && rows.length === 0 && <div className="row-empty t-caption ink-3">No usage in this range</div>}
        {rows.slice(0, MAX_ROWS).map((m) => (
          <div key={m.name} role="listitem" className="row model-row" title={rowTitle(m, total)}>
            <div className="row-head">
              <span className={`swatch fam-${modelFamily(m.name)}`} />
              <span className="t-body ellipsis">{modelDisplay(m.name)}</span>
              <span className="row-figures tabular">
                <span className="t-caption ink-2">{fmtTokens(tokens(m))}</span>
                <span className="ink-3">·</span>
                <span className="t-body-strong">{fmtCost(m.cost)}</span>
              </span>
            </div>
            <div className="bar">
              <div
                className={`bar-fill fam-${modelFamily(m.name)}`}
                style={{ width: `${total ? (tokens(m) / total) * 100 : 0}%` }}
              />
            </div>
          </div>
        ))}
        {rows.length > MAX_ROWS && <div className="row-more t-small ink-3">+{rows.length - MAX_ROWS} more</div>}
      </div>
    </section>
  );
}

export function ProjectsCard({ summary }: { summary: Summary | null }) {
  const rows = summary?.by_project ?? [];
  const total = summary ? tokens(summary.total) : 0;
  const rest = rows.slice(MAX_ROWS);
  return (
    <section className="card">
      <div className="card-title-row">
        <span className="card-title">Top projects</span>
        <span className="t-small ink-3">Top {MAX_ROWS}</span>
      </div>
      <div role="list" className="rows rows-tight">
        {!summary && [0, 1, 2].map((i) => <div key={i} className="sk row-sk" />)}
        {summary && rows.length === 0 && <div className="row-empty t-caption ink-3">No usage in this range</div>}
        {rows.slice(0, MAX_ROWS).map((p) => (
          <div key={p.path ?? p.name} role="listitem" className="row" title={`${p.path ?? p.name} · ${rowTitle(p, total)}`}>
            <div className="row-head">
              <span className="t-body ellipsis">{p.name}</span>
              <span className="row-figures tabular">
                <span className="t-caption ink-2">{fmtTokens(tokens(p))}</span>
                <span className="ink-3">·</span>
                <span className="t-body-strong">{fmtCost(p.cost)}</span>
              </span>
            </div>
            <div className="bar">
              <div className="bar-fill accent" style={{ width: `${total ? (tokens(p) / total) * 100 : 0}%` }} />
            </div>
          </div>
        ))}
        {rest.length > 0 && (
          <div className="row-more t-small ink-3 tabular">
            +{rest.length} more · {fmtTokens(rest.reduce((a, p) => a + tokens(p), 0))}
          </div>
        )}
      </div>
    </section>
  );
}

export function NoLogsCard() {
  return (
    <section className="card no-logs">
      <Search className="ink-3" />
      <div className="t-body-strong">No Claude Code logs found</div>
      <div className="t-caption ink-2 selectable">Looking in %USERPROFILE%\.claude\projects</div>
    </section>
  );
}

export function Footer({ summary }: { summary: Summary | null }) {
  const five = summary?.last_5h;
  return (
    <footer className="footer t-small tabular">
      <span className="ink-2" title="Rolling five hours from local logs">
        {five ? `Last 5 h · ${fmtTokens(tokens(five))} tokens · ${fmtCost(five.cost)}` : "Last 5 h · —"}
      </span>
      <span className="ink-3">
        Logs read {summary ? fmtTime(new Date(summary.updated_at).getTime() / 1000) : "—"}
      </span>
    </footer>
  );
}
