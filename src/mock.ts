// Dev-only: `npm run dev` then open http://localhost:1420/?mock in a browser
// to work on the UI without Tauri. Data comes from /mock.json, produced by
// `cargo run --example dump` in src-tauri. Never bundled in release builds.
type Handler = (args: Record<string, unknown>) => unknown;

export async function installMock(): Promise<void> {
  const data = await fetch("/mock.json").then((r) => r.json());
  const params = new URLSearchParams(location.search);
  // ?mock&five=87&week=41 overrides the rate-limit percentages for state checks.
  const override = (key: "session" | "weekly" | "weekly_scoped", param: string) => {
    const v = params.get(param);
    if (v !== null && data.limits.limits?.[key]) data.limits.limits[key].used_percentage = Number(v);
  };
  override("session", "five");
  override("weekly", "week");
  override("weekly_scoped", "premium");
  if (params.get("state")) data.limits.api_state = params.get("state");
  if (params.has("nolimits")) data.limits.limits = null;

  const state = {
    config: {
      use_login_token: true,
      theme: "system",
      notify: true,
      pinned: false,
      position: null as [number, number] | null,
    },
    autostart: false,
  };
  const handlers: Record<string, Handler> = {
    get_summary: ({ range }) => data.summary[range as string],
    get_status: () => data.status,
    get_limits: () => data.limits,
    refresh_limits: () => undefined,
    get_config: () => state.config,
    set_config: ({ config }) => void (state.config = config as typeof state.config),
    get_autostart: () => state.autostart,
    set_autostart: ({ enabled }) => void (state.autostart = enabled as boolean),
    set_pinned: ({ pinned }) => void (state.config.pinned = pinned as boolean),
    "plugin:window|start_dragging": () => undefined,
    "plugin:window|hide": () => undefined,
    "plugin:event|listen": () => 0,
    "plugin:event|unlisten": () => undefined,
  };
  let callbackId = 0;
  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
    transformCallback: () => ++callbackId,
    invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
      // ?slow holds every response for 4s to check the loading skeleton.
      if (params.has("slow")) await new Promise((r) => setTimeout(r, 4000));
      const h = handlers[cmd];
      if (!h) throw new Error(`mock: unknown command ${cmd}`);
      return h(args);
    },
  };
}
