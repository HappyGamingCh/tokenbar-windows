import { useMemo, useState } from "react";
import { tokens, type Named, type Range } from "../api";
import { fmtCost, fmtDayMonth, fmtInt, fmtTokens, fmtWeekdayDayMonth } from "../format";
import Tooltip from "./Tooltip";

/** Card content width (see BAR_W in cards.tsx). */
const W = 322;
const H = 72;
const SLOT = W / 30;
const COL = 7;
const BASE = 71.5;
const MAX_H = 58;

/** Smallest of {1,2,5}×10ⁿ that is ≥ max. */
function niceMax(max: number): number {
  if (max <= 0) return 1;
  const exp = Math.floor(Math.log10(max));
  for (const m of [1, 2, 5, 10]) {
    const v = m * 10 ** exp;
    if (v >= max) return v;
  }
  return 10 ** (exp + 1);
}

/** Column with 3px rounded top corners, square at the baseline. */
function columnPath(x: number, h: number): string {
  const r = Math.min(3, h);
  const y = BASE - h;
  return `M${x} ${BASE} V${y + r} Q${x} ${y} ${x + r} ${y} H${x + COL - r} Q${x + COL} ${y} ${x + COL} ${y + r} V${BASE} Z`;
}

const inRangeCount: Record<Range, number> = { today: 1, week: 7, month: 30, all: 30 };

type Props = { daily: Named[]; range: Range; loading?: boolean };

/** 30-day daily token columns with hover/keyboard tooltip (spec §8.3). */
export default function Chart({ daily, range, loading }: Props) {
  const [hover, setHover] = useState<number | null>(null);
  const values = daily.map(tokens);
  const max = Math.max(0, ...values);
  const top = niceMax(max);
  const empty = max === 0;
  const avg = values.reduce((a, b) => a + b, 0) / Math.max(1, values.length);
  const firstIn = 30 - inRangeCount[range];

  const dates = useMemo(() => daily.map((d) => new Date(d.name + "T00:00:00")), [daily]);
  const slotCenter = (i: number) => i * SLOT + SLOT / 2;

  const onMove = (e: React.MouseEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    setHover(Math.max(0, Math.min(29, Math.floor((e.clientX - rect.left) / SLOT))));
  };
  const onKey = (e: React.KeyboardEvent) => {
    // First key press selects today; later presses move from there.
    if (hover === null) {
      if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) {
        e.preventDefault();
        setHover(e.key === "Home" ? 0 : 29);
      }
      return;
    }
    const i = hover;
    let next = i;
    if (e.key === "ArrowRight") next = Math.min(29, i + 1);
    else if (e.key === "ArrowLeft") next = Math.max(0, i - 1);
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = 29;
    else return;
    e.preventDefault();
    setHover(next);
  };

  const d = hover !== null ? daily[hover] : null;
  const isToday = hover === 29;
  const hoverH = hover !== null ? (values[hover] / top) * MAX_H : 0;

  // What a screen reader announces for the selected day (today until an
  // arrow key moves it): the same text the tooltip shows.
  const sel = hover ?? 29;
  const selText =
    empty || !daily[sel]
      ? "No usage in the last 30 days"
      : [
          sel === 29 ? "Today so far" : fmtWeekdayDayMonth(dates[sel]),
          values[sel] > 0 ? `${fmtTokens(values[sel])} tokens` : "no usage",
          values[sel] > 0 ? `${fmtCost(daily[sel].cost)}, ${fmtInt(daily[sel].messages)} responses` : "",
        ]
          .filter(Boolean)
          .join(", ");

  return (
    <div className="chart">
      <div className="card-title-row">
        <span className="card-title">Daily tokens</span>
        <span className="t-small ink-3 tabular">{empty ? "" : `avg ${fmtTokens(avg)}/day`}</span>
      </div>
      <div className="chart-plot">
        <svg width={W} height={H} aria-hidden>
          {hover !== null && !empty && (
            <rect className="chart-band" x={hover * SLOT} y={10} width={SLOT} height={H - 10} rx={3} />
          )}
          <g className="chart-grid">
            <line x1={0} x2={W} y1={13.5} y2={13.5} />
            <line x1={0} x2={W} y1={42.5} y2={42.5} />
          </g>
          <line className="chart-baseline" x1={0} x2={W} y1={BASE} y2={BASE} />
          {!empty && (
            <g className="chart-ticks">
              <text x={0} y={11.5}>
                {fmtTokens(top)}
              </text>
              <text x={0} y={40.5}>
                {fmtTokens(top / 2)}
              </text>
            </g>
          )}
          {empty ? (
            !loading && (
              <text className="chart-empty" x={W / 2} y={44} textAnchor="middle">
                No usage in the last 30 days
              </text>
            )
          ) : (
            values.map((v, i) => {
              const x = i * SLOT + (SLOT - COL) / 2;
              const h = v > 0 ? Math.max(2, (v / top) * MAX_H) : 0;
              const cls = i === hover ? "hover" : i >= firstIn || i === 29 ? "in" : "out";
              if (h === 0 && i !== 29) return null;
              return (
                <path
                  key={i}
                  className={`chart-col ${cls}`}
                  d={h === 0 ? columnPath(x, 2) : columnPath(x, h)}
                  style={{ animationDelay: `${i * 4}ms` }}
                />
              );
            })
          )}
        </svg>
        <div
          className="chart-overlay"
          tabIndex={loading ? -1 : 0}
          role="slider"
          aria-label="Daily tokens, last 30 days. Arrow keys pick a day."
          aria-valuemin={0}
          aria-valuemax={29}
          aria-valuenow={sel}
          aria-valuetext={selText}
          onMouseMove={onMove}
          onMouseLeave={() => setHover(null)}
          onKeyDown={onKey}
          onBlur={() => setHover(null)}
        />
        {d && !empty && (
          <Tooltip
            x={slotCenter(hover!)}
            y={Math.max(hoverH, 0) + 8 + (H - BASE)}
            bound={W}
            headroom={20}
            title={isToday ? "Today · so far" : fmtWeekdayDayMonth(dates[hover!])}
            body={values[hover!] > 0 ? `${fmtTokens(values[hover!])} tokens` : "No usage"}
            caption={values[hover!] > 0 ? `${fmtCost(d.cost)} · ${fmtInt(d.messages)} responses` : undefined}
          />
        )}
      </div>
      <div className="chart-axis t-small ink-3 tabular">
        <span>{dates[0] ? fmtDayMonth(dates[0]) : ""}</span>
        <span style={{ left: slotCenter(10) }}>{dates[10] ? fmtDayMonth(dates[10]) : ""}</span>
        <span style={{ left: slotCenter(20) }}>{dates[20] ? fmtDayMonth(dates[20]) : ""}</span>
        <span className="today">Today</span>
      </div>
    </div>
  );
}
