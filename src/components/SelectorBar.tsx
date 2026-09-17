import { useEffect, useLayoutEffect, useRef, useState } from "react";

type Item<K extends string> = { key: K; label: string };

type Props<K extends string> = {
  items: Item<K>[];
  value: K;
  onChange: (key: K) => void;
};

/** WinUI SelectorBar: text items with one sliding 16×3 accent indicator. */
export default function SelectorBar<K extends string>({ items, value, onChange }: Props<K>) {
  const refs = useRef<Map<K, HTMLButtonElement>>(new Map());
  const [x, setX] = useState<number | null>(null);

  const measure = () => {
    const el = refs.current.get(value);
    if (el) setX(el.offsetLeft + el.offsetWidth / 2 - 8);
  };
  useLayoutEffect(measure, [value, items]);
  useEffect(() => {
    document.fonts?.ready.then(measure);
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value]);

  const onKey = (e: React.KeyboardEvent) => {
    const i = items.findIndex((it) => it.key === value);
    let next = i;
    if (e.key === "ArrowRight") next = Math.min(items.length - 1, i + 1);
    else if (e.key === "ArrowLeft") next = Math.max(0, i - 1);
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = items.length - 1;
    else return;
    e.preventDefault();
    onChange(items[next].key);
    refs.current.get(items[next].key)?.focus();
  };

  return (
    <div className="selector" role="tablist" onKeyDown={onKey}>
      {items.map((it) => (
        <button
          key={it.key}
          role="tab"
          aria-selected={it.key === value}
          tabIndex={it.key === value ? 0 : -1}
          className={it.key === value ? "selected" : ""}
          ref={(el) => {
            if (el) refs.current.set(it.key, el);
            else refs.current.delete(it.key);
          }}
          onClick={() => onChange(it.key)}
        >
          {it.label}
        </button>
      ))}
      {x !== null && <div className="selector-indicator" style={{ transform: `translateX(${x}px)` }} />}
    </div>
  );
}
