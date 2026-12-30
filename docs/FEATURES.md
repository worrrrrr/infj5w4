# WOR Workspace — Reverse-engineering notes & feature checklist

Reference targets inspected on this machine:

- **DeepSeek Harness Desktop** `0.4.0-rc.2` (Electron, `resources/app.asar`, 23,579 files / 24,699 graph nodes, 75 `@deepseek-ai/dsh-client-ui-*` packages, Cordis plugin system)
- **OpenCode Desktop** (`opencode-desktop.exe` launcher + native `opencode-desktop.dll` x64 PE + Bun `opencode-cli.exe`, i18n bundles including `th.txt`)

Evidence bundles from REA CLI inspection are saved under the system temp directory (`rea-deepseek-inventory.json`, `rea-opencode-dll.json`).

## Implementation steps

| # | Feature (reference) | WOR implementation | Status | Verification |
|---|---|---|---|---|
| 1 | Three-column desktop shell: left navigation, center conversation, right side panel (DeepSeek `layout`, `sidebar`, `sidebar-right`) | `.app-shell` grid: rail + topbar/main + context panel | Done | UI build + browser check |
| 2 | Collapsible 56px navigation rail with icons, task badge, help/settings (DeepSeek `sidebar`, OpenCode sidebar) | ui-sdk vertical `Tabs` rail, collapse toggle, persisted state | Done | Browser check (`collapsed: true`) |
| 3 | Resizable sidebars with persisted widths (DeepSeek `layout` drag handles) | `.resize-handle` pointer drag for rail and side panel, `localStorage` persistence | Done | Code + build; manual drag check |
| 4 | Workspace chat with session history, user/assistant bubbles, plan steps (DeepSeek `chat`, `conversation`) | `Workspace` tab loads `memory show <session>`, bubbles, copy/regenerate, plan step cards, typing state | Done | Browser check: `calculate 2+2` → `math.evaluate — succeeded: 4` |
| 5 | Composer controls (DeepSeek: `+` opens the same command menu as `/` with Add section `File, Goal, Plan, Feedback` + Commands section `Compact, Permission, Model, Export`; Plan chip in composer; Mode presets Standard/Chat/Creator + OpenCode Build/Plan; model seat with search + effort submenu) | `+` opens a two-section menu: **Add** (File attach ≤256 KB text, Plan mode toggle, New chat) and **Commands** (Models refresh, Export JSON, Clear, Status). Mode = `Build` (rules planner executes tools), `Chat` (real model), `Plan` (plan only, blue Plan chip). Model = real provider catalog + Effort selector; Enter-to-send; prompt chips | Done | Browser check: menu 7 items, Plan toggle sets chip + disables Model, attach file chip, live chat with effort `high` replies using attachment content; `scripts/verify-workspace.mjs` |
| 6 | Real AI chat with OpenAI-compatible models + provider model catalog + reasoning effort (DeepSeek `ui-model-selection`: provider-grouped catalog, model + effort seat; OpenCode model picker) | `chat` command (`--model=`, `--effort=`) + `models` command + `wor-agent/src/llm.rs` using `ureq` (`GET /models`, `POST /chat/completions`, `reasoning_effort`); config `ai.base_url`, `ai.model`, `ai.api_key_env`; keys read from env only; composer `Model` lists real provider catalog and `Effort` sends `low/medium/high` | Done | Rust integration tests (mock server checks catalog, model override, effort), checker steps, live Groq check via browser (`openai/gpt-oss-120b`, effort `high`, attachment question answered) |
| 7 | Multi-turn conversation memory per session (OpenCode sessions, DeepSeek workspace sessions) | `memory sessions/show/rename/fork/clear`; chat history stored in `context.json` | Done | `scripts/verify-workspace.mjs` + Rust system test |
| 8 | Session management: search, new, rename, fork, archive, export JSON, clear | Side panel `Sessions` tab; archive list persisted in `localStorage`; fork via `memory fork` | Done (archive is client-side) | Browser check (rename/fork), checker script |
| 9 | Right side panel tabs: Context / Sessions / Terminal / Events (DeepSeek `sidebar-right`, `dockkit`) | Nested ui-sdk `Tabs` in side panel | Done | Browser check: Terminal `echo hello-wor-terminal` printed output |
| 10 | Terminal panel executing real shell commands (OpenCode terminal toggle) | Right panel Terminal tab calls `run shell.exec`; command history ↑/↓ | Done | Browser check + checker `shell.exec` step |
| 11 | Command palette `Ctrl/Cmd+K` (OpenCode command palette) | ui-sdk `Dialog` + `Command`: navigate tabs, new chat, focus composer, refresh, toggle panel, switch sessions | Done | Browser check: `Ctrl+K` → search `Reading` → Enter switched tab |
| 12 | Appearance themes / font preferences (DeepSeek `theme`) | Ocean/Violet/Emerald/Sunset accent presets persisted in `localStorage` | Done (accent presets; font size not yet) | Browser check (`theme: violet`) |
| 13 | Events/log inspection | Right panel `Events` tab + full Events page | Done | Existing core events tests |
| 14 | Plan review / tool cards / approvals (DeepSeek `ui-plan`: plans open for review, approve/reject before execution; `approval`, `tool`, `action-cards`) | `plan` now stores the reviewed plan per session; `approve --session=...` executes exactly that plan and consumes it; `reject --session=...` discards it. Plan messages render a review card with plan meta (planner, steps, รอตรวจสอบ/อนุมัติแล้ว/ปฏิเสธแล้ว), step list and **อนุมัติ & รัน** / **ปฏิเสธ** buttons; approve result renders as normal execution report with tool cards; decision is recorded in session memory. Tool-call permission prompts for arbitrary tools are still pending | Done (plan approval flow); partial for tool-level approvals | Rust tests (`plan_is_pending_and_approve_or_reject_controls_execution`), checker steps (plan → approve → consumed → reject → cannot approve), browser test (plan `calculate 2+2` → อนุมัติ & รัน → `succeeded: 4`, `อนุมัติแล้ว`; plan `calculate 3*3` → ปฏิเสธ → `ปฏิเสธแล้ว` + rejection message) |
| 15 | Files/browser/document sidebar panels (DeepSeek sidebar files/terminal/browser/documentpreview) | Terminal + **Files** tab implemented: workspace folder input, directory tree navigation (Up/Refresh), text preview, editable file content with Save/Reset. Backed by embedded `files.list` / `files.read` / `files.write` capabilities with workspace confinement (rejects absolute paths, `..`, and escaping symlinks, hides `.git`/`node_modules`/`target` by default, skips binary previews, caps read/write sizes). Browser/Document preview tabs not yet implemented | Partial (Files done) | Rust unit tests in `crates/command/src/files.rs` + checker steps + browser test (open folder → list `docs`/`hello.txt` → open `hello.txt` → edit → Save → disk content `edited by WOR UI`; navigate `docs` → Up) |
| 16 | Automations / schedules / jobs (DeepSeek `schedule`, `jobs`; OpenCode automations) | Backend scheduler not yet implemented | Not yet | — |
| 17 | Subagents / agent teams / worktrees / plugins / skills manager (DeepSeek `subagent`, `worktree`, `plugin-manager`) | Not yet implemented | Not yet | — |
| 18 | Message feedback / read aloud / token usage footer (DeepSeek `message-feedback`, `read-aloud`) | Not yet implemented | Not yet | - |
| 19 | Native desktop app shell (DeepSeek Electron; OpenCode Desktop native window + Svelte UI) | `wor-desktop` default mode starts an in-process loopback HTTP API/static server and opens the built WOR workspace UI in a native WebView window (`tao` + `wry`: WebView2 on Windows, WebKitGTK on Linux, WKWebView on macOS). Legacy egui UI kept behind `--egui`; `--check-workspace` verifies the shell headlessly without creating a window; `--static-dir`/`WOR_STATIC_DIR` select the UI build | Done | Rust tests (`workspace::resolves_ui_dir_priority`, CLI `--check-workspace` with temp static dir), headless checker `node scripts/verify-desktop.mjs` (16 checks, no window): 4 server/static checks + headless Edge CDP driving the real UI against `wor-desktop --serve-workspace` (load workspace, Build chat `succeeded: 42`, Plan review approve `succeeded: 4`, permission Full-access confirmation gate + Read Only Terminal block + Workspace Write allow, Automations add/tick output `42`/remove, Files list + open `README.md`, Reading 4 sections, zero page exceptions/console errors). `--serve-workspace` added as windowless server mode for tests |
| 21 | Permission presets per session (DeepSeek `ui-permission-presets`: Read Only, Workspace Write, Full access with risk acknowledgement; composer access-mode control and `/permission`) | `permission list/show/set/reset` commands; presets `read_only`, `workspace_write` (default), `full_access` (requires `--confirm`); persisted per session in redb KV; enforced on `run`/`submit` capability calls, agent steps (`ask`/`approve`), Terminal and Files panel commands (which pass the session id); UI `Permission` select in composer with inline Full-access risk confirmation and revert on failure; emits `permission_updated` events | Done | Rust tests (`permission_presets_gate_capabilities_and_require_confirmation`, `session_permission_preset_blocks_agent_tool_execution`, `permissions::tests`), checker steps (10 permission checks), headless desktop UI checks (confirmation gate, Read Only terminal block, Workspace Write allow) |
| 20 | Automations / schedules / jobs (DeepSeek `schedule`, `jobs`; OpenCode automations) | `schedule add <name> {"command":"...","every_secs":N}` / `in_secs` one-shot, `schedule list`, `schedule run <name>`, `schedule remove <name>`; persisted in redb KV across restarts; core background ticker executes commands as local admin, records `last_ok`/`last_output`/`runs`, disables one-shots, emits `schedule_triggered` events; recursion blocked; UI **Automations** side-panel tab (add, list, run now, remove) | Done | Rust tests (`schedule_commands_manage_one_shot_and_recurring_automations`, `schedule_ticker_runs_one_shot_and_recurring_schedules`), checker steps (8 schedule checks), UI build/browser |

## Automated end-to-end checker

`scripts/verify-workspace.mjs` spawns:

1. a mock OpenAI-compatible provider on a random local port,
2. a real `wor-server` process with a temporary data directory and env-based AI config,
3. then checks 46 steps: boot/health, 4 healthy embedded backends, AI config detection, 24 concurrent requests (regression for the Windows non-blocking socket bug), static UI + assets, capabilities, detailed `astro.reading`, rule path `math.evaluate`, plan review (`plan` pending → `approve` executes → consumed; re-plan → `reject` → cannot approve), permission presets (defaults, list, read_only blocks shell/files.write but allows math, full_access requires `--confirm`, reset restores workspace_write, workspace_write allows shell), automations (`schedule list/add/remove/run`, recursion rejection, background ticker firing one-shot with recorded output), AI `chat` path, provider `models` catalog, `chat --model --effort` override, message persistence (4 messages), rename, fork, shell exec, clear, and files backend (`files.write` creates a file, `files.read` returns its content, `files.list` lists the directory, path traversal is rejected).

The web UI is split into components (`apps/web/ui/src/lib/components/`) and shared utilities (`src/lib/types.ts`, `src/lib/format.ts`); the route file only orchestrates layout/state/API calls.

`scripts/verify-desktop.mjs` now asserts 16 windowless checks: 4 server/static checks and 12 headless Edge/Chrome CDP steps driving the built workspace UI served by `wor-desktop --serve-workspace` (load, Build chat, Plan review approve, Full access confirmation gate, Read Only block / Workspace Write allow in Terminal, Automations add/tick/remove, Files list + open `README.md`, Reading 4 sections, zero page exceptions).

Run:

```sh
cargo build -p wor-web --bin wor-server
node scripts/verify-workspace.mjs
```

Latest result: `ALL 46 CHECKS PASSED`.

## Other verification commands

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
cd apps/web/ui && npm run check && npm run build
```
