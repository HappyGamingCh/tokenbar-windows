import { useRef } from "react";

type Item<K extends string> = { key: K; label: string };

type Props<K extends string> = {
  items: Item<K>[];
  value: K;
  onChange: (key: K) => void;
  /** Names the group for screen readers. */
  label: string;
  disabled?: boolean;
};

/** One choice out of a few, as a Fluent segmented control (a radio group:
 *  Tab reaches the selected item, arrows move between them). */
export default function Segmented<K extends string>({ items, value, onChange, label, disabled }: Props<K>) {
  const refs = useRef<Map<K, HTMLButtonElement>>(new Map());

  const onKey = (e: React.KeyboardEvent) => {
    const i = items.findIndex((it) => it.key === value);
    let next = i;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") next = (i + 1) % items.length;
    else if (e.key === "ArrowLeft" || e.key === "ArrowUp") next = (i - 1 + items.length) % items.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = items.length - 1;
    else return;
    e.preventDefault();
    if (disabled) return;
    onChange(items[next].key);
    refs.current.get(items[next].key)?.focus();
  };

  return (
    <div className="segmented" role="radiogroup" aria-label={label} onKeyDown={onKey}>
      {items.map((it) => (
        <button
          key={it.key}
          role="radio"
          aria-checked={it.key === value}
          tabIndex={it.key === value ? 0 : -1}
          disabled={disabled}
          ref={(el) => {
            if (el) refs.current.set(it.key, el);
            else refs.current.delete(it.key);
          }}
          onClick={() => onChange(it.key)}
        >
          {it.label}
        </button>
      ))}
    </div>
  );
}
