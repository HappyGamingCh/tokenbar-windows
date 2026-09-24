import { useLayoutEffect, useRef, useState } from "react";

type Props = {
  /** Anchor x (center) and y (bottom of the tooltip), in the parent's coordinates. */
  x: number;
  y: number;
  /** Width of the parent, for clamping. */
  bound: number;
  /** How far above the parent's top edge the tooltip may extend (px). */
  headroom?: number;
  /** Measure `y` up from the parent's top edge instead of its bottom. */
  above?: boolean;
  title: string;
  body?: string;
  caption?: string;
};

/** Data tooltip chrome (spec §9.4). Parent must be `position:relative`. */
export default function Tooltip({ x, y, bound, headroom = 0, above = false, title, body, caption }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: 0, bottom: y });
  useLayoutEffect(() => {
    const el = ref.current;
    const w = el?.offsetWidth ?? 0;
    const h = el?.offsetHeight ?? 0;
    const parentH = el?.parentElement?.offsetHeight ?? 0;
    setPos({
      left: Math.max(0, Math.min(bound - w, x - w / 2)),
      // Never float above the parent (plus headroom): tall columns would
      // otherwise push the tooltip over the section title.
      bottom: Math.min(above ? parentH + y : y, parentH + headroom - h),
    });
  }, [x, y, bound, headroom, above, title, body, caption]);
  return (
    <div ref={ref} className="tooltip" style={{ left: pos.left, bottom: pos.bottom }} aria-hidden>
      <div className="tooltip-title">{title}</div>
      {body && <div className="tooltip-body">{body}</div>}
      {caption && <div className="tooltip-caption">{caption}</div>}
    </div>
  );
}
