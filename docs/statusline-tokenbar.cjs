#!/usr/bin/env node
// Optional Claude Code status line for TokenBar.
//
// Claude Code passes session JSON on stdin every time the status line updates.
// This script prints a one-line status and also writes
// ~/.claude/tokenbar-status.json, which TokenBar reads for:
//   - the running session (model, project, context %, cost)
//   - rate limits, as a fallback when the usage API is unavailable
//
// Install: save this file, then in ~/.claude/settings.json set
//   "statusLine": { "type": "command", "command": "node C:/Users/<you>/.claude/statusline-tokenbar.cjs" }
// Already have a status line? Copy the block between the markers into it.

const fs = require("fs");
const os = require("os");
const path = require("path");

let input = "";
process.stdin.on("data", (c) => (input += c));
process.stdin.on("end", () => {
  let data = {};
  try {
    data = JSON.parse(input);
  } catch {}

  const model = (data.model && (data.model.display_name || data.model.id)) || "Claude";
  const cwd = (data.workspace && data.workspace.current_dir) || data.cwd || process.cwd();
  const folder = path.basename(cwd);
  const usedPct = data.context_window && data.context_window.used_percentage != null ? data.context_window.used_percentage : null;

  // --- TokenBar hook: begin ---------------------------------------------------
  // Rate limits are absent until the session's first API response, so keep the
  // previous values in that case instead of wiping them.
  try {
    const out = path.join(os.homedir(), ".claude", "tokenbar-status.json");
    const now = Math.floor(Date.now() / 1000);
    let prev = {};
    try {
      prev = JSON.parse(fs.readFileSync(out, "utf8"));
    } catch {}
    const payload = {
      updated_at: now,
      rate_limits: data.rate_limits || prev.rate_limits || null,
      limits_updated_at: data.rate_limits ? now : prev.limits_updated_at || null,
      session: {
        id: data.session_id || null,
        model,
        project: folder,
        context_used_pct: usedPct,
        cost_usd: data.cost && data.cost.total_cost_usd != null ? data.cost.total_cost_usd : null,
      },
    };
    const tmp = `${out}.${process.pid}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify(payload));
    fs.renameSync(tmp, out); // atomic: TokenBar never sees a half-written file
  } catch {}
  // --- TokenBar hook: end -----------------------------------------------------

  const ctx = usedPct == null ? "" : ` | ${Math.round(usedPct)}% ctx`;
  process.stdout.write(`${model} | ${folder}${ctx}`);
});
