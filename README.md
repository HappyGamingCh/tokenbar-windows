# TokenBar for Windows

Claude Code token usage and plan rate limits, in the Windows system tray.

The tray icon is a live ring of your 5-hour window. Click it for a Windows 11–style flyout with the 5-hour and weekly limits (with reset countdowns), today's tokens and API-equivalent cost, a 30-day chart, and a breakdown by model and project. Token counts are read from files Claude Code already keeps on your PC and stay there; the only network request is to `api.anthropic.com` for your plan limits, and you can turn that off.

<p align="center">
  <img src="docs/light.png" alt="TokenBar popup, light theme" width="300">
  <img src="docs/dark.png" alt="TokenBar popup, dark theme" width="300">
  <img src="docs/near-limit.png" alt="TokenBar popup near a rate limit, with a chart tooltip" width="300">
</p>

Inspired by [TokenBar](https://github.com/Techit-Kakaew/token-bar) for macOS. This is the Windows edition, built from scratch with Tauri.

## Features

- **Rate limits** – 5-hour, weekly and weekly-premium windows as percentages with "resets in…" countdowns. Amber at 80 %, red at 95 %, with an optional Windows notification.
- **Live tray icon** – a ring gauge of the 5-hour window, colored by how close you are. Hover for a summary.

  <img src="docs/tray-ring.png" alt="Tray icon: no data, 23%, 67%, 91% on dark and light taskbars" width="288">

- **Usage** – tokens split into input / output / cache write / cache read, for today, 7 days, 30 days or all time, plus what that usage would have cost on the pay-per-token API.
- **30-day chart** – daily tokens with hover and keyboard navigation.
- **By model and by project** – where the tokens went.
- **Running session** – the model, project, context-window usage and cost of the Claude Code session that last updated its status line.
- **Native feel** – Fluent-style flyout anchored above the taskbar, rounded corners, light/dark following Windows, closes on focus loss or `Esc`, 4 MB executable, ~50 MB RAM.
- **Private** – no telemetry, no accounts, no cloud. The only network request goes to `api.anthropic.com`, and only if you leave that setting on.

## Install

From the [latest release](https://github.com/HappyGamingCh/tokenbar-windows/releases/latest), either:

- **Installer** — `TokenBar_x.y.z_x64-setup.exe`. Per-user, no admin needed; adds a Start-menu entry and an uninstaller.
- **Portable** — `TokenBar_x.y.z_x64_portable.exe`. One file: put it in any folder (or on a USB stick) and double-click. Nothing is installed, and it keeps its settings in `tokenbar-config.json` beside itself, so they travel with it. The first run picks up the settings of an installed copy, if this PC has one.

Then look for the ring icon in the tray — you may need to click **^** next to the clock and drag the icon out to keep it visible. Right-click it for **Launch at startup** (a portable copy registers the path it is sitting in, so re-tick it if you move the file).

Windows SmartScreen may warn because neither file is code-signed. Choose *More info → Run anyway*, or build from source below. Both need the WebView2 runtime, which Windows 11 already has; on Windows 10 the installer fetches it, while the portable build wants it [installed once](https://developer.microsoft.com/microsoft-edge/webview2/).

## Where the data comes from

| Data | Source | Notes |
|---|---|---|
| Token counts, cost, models, projects | `~/.claude/projects/**/*.jsonl` (Claude Code's own session logs) | Read-only, incremental (only new lines are parsed), de-duplicated by `message.id` + `requestId`. Totals match [ccusage](https://github.com/ryoppippi/ccusage). |
| Rate limits | `https://api.anthropic.com/api/oauth/usage`, the same endpoint Claude Code's `/usage` uses, authenticated with the login token in `~/.claude/.credentials.json` | Every 5 minutes. The file is read-only for TokenBar, the token is sent to `api.anthropic.com` only, and it never reaches the UI or any log. Turn it off in Settings if you prefer. |
| Rate limits (fallback) and the running session | `~/.claude/tokenbar-status.json`, written by an optional status-line hook | See below. Used when the API is off, unauthorized or offline. |

"API-equivalent cost" is what the same tokens would cost at public API list prices. Subscriptions are not billed that way; it is a yardstick, not a bill.

### Optional: status-line hook

Claude Code can run a script on every status update and hand it session JSON, including rate limits and context usage. TokenBar reads a tiny file that script writes.

- New to status lines: copy [`docs/statusline-tokenbar.cjs`](docs/statusline-tokenbar.cjs) to `~/.claude/` and set in `~/.claude/settings.json`:

  ```json
  "statusLine": { "type": "command", "command": "node C:/Users/<you>/.claude/statusline-tokenbar.cjs" }
  ```

- Already have one: paste the block between the `TokenBar hook` markers from that file into your script.

Without the hook, everything still works; you just won't see the "running session" strip.

## Settings

Click the gear in the popup.

- **Appearance** – System (follows the Windows theme), Light or Dark.
- **Launch at startup** – adds a Run key for the current user (same as the tray menu item).
- **Notify at 80 % and 95 %** – one toast per threshold per window.
- **Use the Claude Code sign-in** – the rate-limit API call described above. Off = status-line hook only.

Settings live in `%APPDATA%\com.msi.tokenbar\config.json`, or in `tokenbar-config.json` next to the executable for a portable copy.

## Build from source

Requirements: Node 22+, Rust (stable) and the Visual Studio C++ build tools (the [Tauri prerequisites](https://tauri.app/start/prerequisites/)).

```powershell
npm install
npm run tauri dev      # run with hot reload (the popup opens on launch in dev builds)
npm run tauri build    # produces src-tauri/target/release/bundle/nsis/*-setup.exe
```

Useful while working on the UI:

```powershell
cd src-tauri; cargo run --release --example dump   # snapshot your real data to public/mock.json
npm run dev                                         # then open http://localhost:1420/?mock in a browser
```

`?mock&five=87&week=96` overrides the limit percentages, `?mock&nolimits&state=unauthorized` shows the empty state.

Tests: `cd src-tauri; cargo test` · Lint: `cargo clippy --all-targets -- -D warnings` and `npx tsc --noEmit`.

## How it is built

- [Tauri 2](https://tauri.app) — Rust backend, WebView2 frontend.
- Rust: incremental JSONL scanner, pricing table, usage-API client (`ureq`), tray ring renderer, DWM rounded corners via `windows-sys`.
- React 19 + one CSS file, no UI or chart libraries. Design tokens follow the Windows 11 Fluent guidelines; chart colors are a validated colorblind-safe palette.

## Credits

- [TokenBar](https://github.com/Techit-Kakaew/token-bar) (macOS) for the concept and the calm design.
- [WhereMyTokens](https://github.com/jeongwookie/WhereMyTokens) for showing the status-line approach on Windows.
- [ccusage](https://github.com/ryoppippi/ccusage) for the de-duplication rules used to verify the numbers.

## License

MIT — see [LICENSE](LICENSE).

---

## ภาษาไทย

TokenBar for Windows แสดงจำนวน token ที่ใช้กับ Claude Code และ limit ของแพลนคุณไว้ใน system tray

- ไอคอนใน tray เป็นวงแหวนแสดง % ของรอบ 5 ชั่วโมงแบบสด คลิกซ้ายเพื่อเปิดหน้าต่าง คลิกขวาเพื่อเปิดเมนู
- ในหน้าต่างมี limit รอบ 5 ชั่วโมง / รายสัปดาห์ พร้อมเวลานับถอยหลังถึงรอบ reset, token วันนี้ / 7 วัน / 30 วัน / ทั้งหมด, ค่าใช้จ่ายเทียบเท่า API, กราฟ 30 วัน, แยกตาม model และ project
- ข้อมูลทั้งหมดอ่านจากไฟล์ที่ Claude Code เก็บไว้ในเครื่องอยู่แล้ว ไม่ส่งอะไรออกไปที่อื่น ยกเว้นการถาม limit จาก `api.anthropic.com` ด้วย token ที่ Claude Code login ไว้ (ปิดได้ใน Settings)
- เลือกธีมได้ใน Settings: System (ตามธีมของ Windows) / Light / Dark
- ปักหมุด (pin) ให้หน้าต่างเปิดค้างไว้ และลากย้ายไปวางตรงไหนก็ได้ ตำแหน่งจะถูกจำไว้
- ติดตั้ง: ดาวน์โหลดไฟล์ `-setup.exe` จากหน้า Releases แล้วรัน ถ้าอยากให้เปิดเองตอนเปิดเครื่อง คลิกขวาที่ไอคอน → **Launch at startup**
- ไม่อยากติดตั้ง: ดาวน์โหลดไฟล์ `_portable.exe` วางไว้โฟลเดอร์ไหนก็ได้ (หรือใน flash drive) แล้วดับเบิลคลิกได้เลย การตั้งค่าจะเก็บเป็นไฟล์ `tokenbar-config.json` ไว้ข้างๆ ตัวโปรแกรม ย้ายไปเครื่องอื่นก็ติดไปด้วย
