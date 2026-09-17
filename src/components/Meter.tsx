import { severity } from "../format";

type Props = {
  /** 0–100+ ; null draws an empty neutral track. */
  pct: number | null;
  /** 6 for the two gauges, 4 for compact rows. */
  size?: 6 | 4;
  /** Draw the 80% threshold tick (hidden once the fill passes it). */
  threshold?: boolean;
  /** Fill at reduced opacity when the data is stale. */
  stale?: boolean;
  skeleton?: boolean;
  className?: string;
};

/** Track + fill + optional 80% tick, colored by severity (spec §6.1/§6.3). */
export default function Meter({ pct, size = 6, threshold = true, stale, skeleton, className = "" }: Props) {
  const sev = pct === null ? "none" : severity(pct);
  const width = pct === null ? 0 : Math.max(0, Math.min(100, pct));
  return (
    <div className={`meter meter-${size} sev-${sev} ${skeleton ? "sk" : ""} ${className}`}>
      {pct !== null && pct > 0 && (
        <div className="meter-fill" style={{ width: `${width}%`, opacity: stale ? 0.55 : 1 }} />
      )}
      {threshold && pct !== null && pct < 80 && <div className="meter-tick" />}
    </div>
  );
}
