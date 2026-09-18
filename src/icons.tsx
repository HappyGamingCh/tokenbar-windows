// Inline SVG icons; all 1.5px strokes, round caps, currentColor.
type P = { size?: number; className?: string };

const base = (size: number, className?: string) => ({
  width: size,
  height: size,
  viewBox: "0 0 16 16",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.5,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  className,
  "aria-hidden": true,
});

/** App mark: three rounded bars. */
export const Mark = ({ size = 16, className }: P) => (
  <svg width={size} height={size} viewBox="0 0 16 16" className={className} aria-hidden>
    <rect x="1" y="9" width="3" height="6" rx="1.5" fill="currentColor" />
    <rect x="6.5" y="3" width="3" height="12" rx="1.5" fill="currentColor" />
    <rect x="12" y="6" width="3" height="9" rx="1.5" fill="currentColor" />
  </svg>
);

export const Refresh = ({ size = 16, className }: P) => (
  <svg {...base(size, className)}>
    <path d="M13.5 8a5.5 5.5 0 0 1-9.6 3.7M2.5 8a5.5 5.5 0 0 1 9.6-3.7" />
    <path d="M12.5 1.8v2.9h-2.9M3.5 14.2v-2.9h2.9" />
  </svg>
);

/** Toothed gear (outline from Tabler Icons, MIT). */
export const Gear = ({ size = 16, className }: P) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2"
    strokeLinecap="round"
    strokeLinejoin="round"
    className={className}
    aria-hidden
  >
    <path d="M10.325 4.317c.426-1.756 2.924-1.756 3.35 0a1.724 1.724 0 0 0 2.573 1.066c1.543-.94 3.31.826 2.37 2.37a1.724 1.724 0 0 0 1.065 2.572c1.756.426 1.756 2.924 0 3.35a1.724 1.724 0 0 0-1.066 2.573c.94 1.543-.826 3.31-2.37 2.37a1.724 1.724 0 0 0-2.572 1.065c-.426 1.756-2.924 1.756-3.35 0a1.724 1.724 0 0 0-2.573-1.066c-1.543.94-3.31-.826-2.37-2.37a1.724 1.724 0 0 0-1.065-2.572c-1.756-.426-1.756-2.924 0-3.35a1.724 1.724 0 0 0 1.066-2.573c-.94-1.543.826-3.31 2.37-2.37c1 .608 2.296.07 2.572-1.065z" />
    <circle cx="12" cy="12" r="3" />
  </svg>
);

/** Push pin; `filled` when the popup is pinned. */
export const Pin = ({ size = 16, className, filled }: P & { filled?: boolean }) => (
  <svg {...base(size, className)}>
    <path
      d="M9.9 1.9 14.1 6.1 12.4 6.8 10.1 9.1 10.4 11.9 9.2 13.1 2.9 6.8 4.1 5.6 6.9 5.9 9.2 3.6Z"
      fill={filled ? "currentColor" : "none"}
    />
    <path d="M6 10 2.2 13.8" />
  </svg>
);

export const Back =({ size = 16, className }: P) => (
  <svg {...base(size, className)}>
    <path d="M9.5 3.5 5 8l4.5 4.5" />
  </svg>
);

export const Clock = ({ size = 12, className }: P) => (
  <svg {...base(size, className)}>
    <circle cx="8" cy="8" r="6" />
    <path d="M8 4.5V8l2.3 1.6" />
  </svg>
);

export const Info = ({ size = 14, className }: P) => (
  <svg {...base(size, className)}>
    <circle cx="8" cy="8" r="6" />
    <path d="M8 7.2v3.6M8 5.2v.1" />
  </svg>
);

export const Warn = ({ size = 12, className }: P) => (
  <svg width={size} height={size} viewBox="0 0 16 16" className={className} aria-hidden>
    <path d="M7.1 2.2a1 1 0 0 1 1.8 0l5.4 9.8a1 1 0 0 1-.9 1.5H2.6a1 1 0 0 1-.9-1.5z" fill="currentColor" />
    <path d="M8 6v3.2M8 11.4v.1" stroke="var(--card)" strokeWidth="1.6" strokeLinecap="round" />
  </svg>
);

export const Critical = ({ size = 12, className }: P) => (
  <svg width={size} height={size} viewBox="0 0 16 16" className={className} aria-hidden>
    <circle cx="8" cy="8" r="7" fill="currentColor" />
    <path d="M8 4.5v4.2M8 11.3v.1" stroke="var(--card)" strokeWidth="1.6" strokeLinecap="round" />
  </svg>
);

export const Search = ({ size = 20, className }: P) => (
  <svg {...base(size, className)}>
    <path d="M9.5 2.5h-5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h3" />
    <path d="M9.5 2.5 12.5 5.5v2" />
    <circle cx="11" cy="11" r="2.3" />
    <path d="m12.7 12.7 1.6 1.6" />
  </svg>
);

export const Spinner = ({ size = 12, className }: P) => (
  <svg {...base(size, className)} className={`spin ${className ?? ""}`}>
    <path d="M13.5 8a5.5 5.5 0 1 1-5.5-5.5" stroke="var(--accent)" />
  </svg>
);

export const External = ({ size = 12, className }: P) => (
  <svg {...base(size, className)}>
    <path d="M7 3H3.5a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V9" />
    <path d="M9.5 2.5h4v4M13.5 2.5 7.5 8.5" />
  </svg>
);
