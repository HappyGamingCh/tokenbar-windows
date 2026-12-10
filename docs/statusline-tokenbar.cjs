#!/usr/bin/env node
// Optional Claude Code status line for TokenBar.
//
// Claude Code passes session JSON on stdin every time the status line updates.
// This script prints a one-line status and also writes
// ~/.claude/tokenbar-status.json, which TokenBar reads for:
//   - the running session (model, project, context %, cost)
//   - rate limits, merged window by window with the usage API
//
// Install: save this file as ~/.claude/statusline-tokenbar.cjs, then in
// ~/.claude/settings.json set (keep the quotes around the path):
//   "statusLine": { "type": "command", "command": "node \"C:/Users/<you>/.claude/statusline-tokenbar.cjs\"" }
//
// Already have a Node status line? Paste the function between the markers
// into it and call tokenbarHook(data) with the JSON your script parsed from
// stdin. It needs nothing else from your script. (In an ES module, replace the
// three require() calls with `import` statements at the top of your file.)

// --- TokenBar hook: begin -----------------------------------------------------
function tokenbarHook(data) {
  try {
    const fs = require("fs");
    const os = require("os");
    const path = require("path");
    const out = path.join(os.homedir(), ".claude", "tokenbar-status.json");
    const now = Math.floor(Date.now() / 1000);
    let prev = {};
    try {
      prev = JSON.parse(fs.readFileSync(out, "utf8"));
    } catch {}

    // Several sessions share this file, and a session replays the limits it
    // last saw whenever its status line redraws, even hours later. A session
    // whose cost went up since its last redraw has just had an API response,
    // so its limits are a real reading; anything else may be a replay. So,
    // window by window: a window that has reset is dropped, an earlier window
    // never replaces a later one, and a possible replay can only raise the
    // percentage (usage only rises inside a window). `as_of` records when each
    // window last got a real reading.
    const costs = prev.session_costs || {};
    const cost = data.cost && data.cost.total_cost_usd;
    const sid = data.session_id;
    // A session seen for the first time can't be told from a replay yet.
    const fresh = !!sid && cost != null && !!costs[sid] && cost > costs[sid].cost;
    const merge = (incoming, old) => {
      const live = (w) => (w && w.resets_at > now ? w : null);
      const inc = live(incoming);
      const was = live(old);
      if (!inc) return was;
      if (!was || inc.resets_at > was.resets_at + 120) return { ...inc, as_of: now };
      if (inc.resets_at < was.resets_at - 120) return was;
      if (fresh) return { ...inc, as_of: now };
      if (inc.used_percentage <= was.used_percentage) return was;
      return { ...inc, as_of: now };
    };
    const incoming = data.rate_limits || {};
    const old = prev.rate_limits || {};
    const rate_limits = {
      five_hour: merge(incoming.five_hour, old.five_hour),
      seven_day: merge(incoming.seven_day, old.seven_day),
      spend_limit: merge(incoming.spend_limit, old.spend_limit),
    };
    const changed = JSON.stringify(rate_limits) !== JSON.stringify(old);
    // Last cost seen per session, for the check above; a day is plenty.
    const session_costs = {};
    for (const [id, v] of Object.entries(costs)) if (v && now - v.t < 86400) session_costs[id] = v;
    if (sid && cost != null) session_costs[sid] = { cost, t: now };

    const cwd = (data.workspace && data.workspace.current_dir) || data.cwd || process.cwd();
    const payload = {
      updated_at: now,
      rate_limits,
      limits_updated_at: changed ? now : prev.limits_updated_at || null,
      session_costs,
      session: {
        id: data.session_id || null,
        model: (data.model && (data.model.display_name || data.model.id)) || null,
        project: path.basename(cwd),
        context_used_pct:
          data.context_window && data.context_window.used_percentage != null ? data.context_window.used_percentage : null,
        cost_usd: data.cost && data.cost.total_cost_usd != null ? data.cost.total_cost_usd : null,
      },
    };
    const tmp = `${out}.${process.pid}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify(payload));
    try {
      fs.renameSync(tmp, out); // atomic: TokenBar never sees a half-written file
    } catch (e) {
      // Windows refuses the rename now and then (another session replacing
      // the file at the same moment); don't leave the copy behind.
      fs.rmSync(tmp, { force: true });
      throw e;
    }
  } catch (e) {
    // Never break the status line; leave a trace for debugging.
    process.stderr.write(`tokenbar hook: ${e && e.message}\n`);
  }
}
// --- TokenBar hook: end -------------------------------------------------------

const path = require("path");

let input = "";
process.stdin.on("data", (c) => (input += c));
process.stdin.on("end", () => {
  let data = {};
  try {
    data = JSON.parse(input);
  } catch {}

  tokenbarHook(data);

  const model = (data.model && (data.model.display_name || data.model.id)) || "Claude";
  const cwd = (data.workspace && data.workspace.current_dir) || data.cwd || process.cwd();
  const usedPct = data.context_window && data.context_window.used_percentage != null ? data.context_window.used_percentage : null;
  const ctx = usedPct == null ? "" : ` | ${Math.round(usedPct)}% ctx`;
  process.stdout.write(`${model} | ${path.basename(cwd)}${ctx}`);
});
