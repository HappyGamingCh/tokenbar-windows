// Popup colors: follow Windows, or force one. Both themes are declared in
// App.css twice — under `prefers-color-scheme` and under `[data-theme]`.
export type Theme = "system" | "light" | "dark";

const KEY = "tokenbar.theme";

export const THEMES: { key: Theme; label: string }[] = [
  { key: "system", label: "System" },
  { key: "light", label: "Light" },
  { key: "dark", label: "Dark" },
];

/** Mirrored in localStorage so the first paint of the next launch is already
 *  the right theme; the settings file stays the source of truth. */
export function applyTheme(theme: Theme): void {
  const root = document.documentElement;
  if (theme === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", theme);
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    /* restricted profile */
  }
}

export function storedTheme(): Theme {
  try {
    const v = localStorage.getItem(KEY);
    if (v === "system" || v === "light" || v === "dark") return v;
  } catch {
    /* restricted profile */
  }
  return "system";
}
