# WOR

WOR is a modular, local-first orchestration system written in Rust. It combines a capability-based task scheduler, isolated backends, embedded persistence, role-based security, an optional planning agent, and multiple frontends (CLI/TUI, HTTP + web UI, and a native desktop app) on top of one shared core.

## Features

- **Capability-based backends** - embedded math, astrology, shell, files and browser backends, plus external `process` and `remote` backends speaking a JSON-lines RPC protocol.
- **Task scheduler** — queued/running task lifecycle, worker pool, timeouts, cancellation of queued work, round-robin routing and per-capability preferred backends.
- **Failure isolation** — failing initialization, backend errors and panics are contained and reported as health state instead of crashing the system.
- **Embedded persistence** — tasks, events, configuration, tokens and agent memory survive restarts using `redb` and JSON files.
- **Security** — API tokens with `viewer`, `operator` and `admin` roles; configurable anonymous role (including `none` to require a token).
- **Agent** — deterministic rule-based planner that turns natural-language goals into capability steps. Can optionally delegate planning to an external command, with fallback to rules.
- **Multiple frontends** — `wor` CLI and interactive TUI, `wor-server` HTTP/JSON API with a SvelteKit web UI, and `wor-desktop` built with eframe/egui.
- **Built-in command language** — `run`, `submit`, `task`, `events`, `config`, `token`, `memory`, `ask`, `plan`, and more, shared by every interface.

## Workspace layout

| Path | Crate / app | Description |
| --- | --- | --- |
| `crates/model` | `wor-model` | Shared domain models (capabilities, tasks, principals, health) |
| `crates/event` | `wor-event` | In-process event bus and typed system events |
| `crates/config` | `wor-config` | Configuration loading, validation, env overrides and persistence |
| `crates/storage` | `wor-storage` | Embedded `redb` storage for tasks, events and key-value data |
| `crates/security` | `wor-security` | Token authentication and role-based permissions |
| `crates/context` | `wor-context` | Session memory and conversation context |
| `crates/interface` | `wor-interface` | Backend contracts, JSON-lines RPC protocol and HTTP API |
| `crates/command` | `wor-command` | Command language parser and shell execution backend |
| `crates/calc` | `wor-calc` | Math evaluation backend (`math.evaluate`) |
| `crates/astro` | `wor-astro` | Low-precision astrology backend (`astro.*`) |
| `crates/core` | `wor-core` | Registry, scheduler, routing, commands and system API |
| `crates/agent` | `wor-agent` | Goal planning and execution layer |
| `crates/console` | `wor-console` | Interactive terminal UI and scripted console |
| `apps/cli` | `wor-cli` | `wor` CLI/TUI/server command and `wor-worker` backend process |
| `apps/web` | `wor-web` | `wor-server` HTTP/JSON server and static host for the web UI |
| `apps/web/ui` | `wor-ui` | SvelteKit single-page web UI |
| `apps/desktop` | `wor-desktop` | Native desktop app: WebView window hosting the WOR workspace UI (`tao` + `wry`), legacy egui UI via `--egui` |

## Requirements

- Rust **1.85+** (the workspace uses the 2024 edition)
- Node.js **22+** and npm (only needed to build or check the web UI)
- Linux desktop builds may need X11/Wayland/GL development packages (the CI workflow installs them)

## Quick start

Build the workspace:

```sh
cargo build --release
```

Run a capability from the CLI:

```sh
cargo run -p wor-cli --bin wor -- run math.evaluate expression=6*7
cargo run -p wor-cli --bin wor -- run astro.sun '{"date":"2024-04-08"}'
cargo run -p wor-cli --bin wor -- run shell.exec command="echo hello"
```

Ask the agent to plan and execute a goal:

```sh
cargo run -p wor-cli --bin wor -- ask "what is the moon phase on 2024-04-08?"
cargo run -p wor-cli --bin wor -- plan "compute 12 * (3 + 4)"
```

Explore the system:

```sh
wor status
wor health --refresh
wor backends
wor capabilities
wor help
wor tui
```

All commands accept `--json` for machine-readable output, plus global `--config <path>` and `--data-dir <path>` options.

### HTTP server and web UI

Build the web UI, then start the server:

```sh
cd apps/web/ui
npm ci
npm run build
cd ../../..

cargo run -p wor-web --bin wor-server -- --addr 127.0.0.1:8787
```

The server probes its own API when given `--check`:

```sh
cargo run -p wor-web --bin wor-server -- --check
```

Web UI development uses Vite with `/api` proxied to `http://127.0.0.1:8787`:

```sh
cd apps/web/ui
npm run dev
```

### Desktop app

Build the web UI first (`npm run build` in `apps/web/ui`, or point `--static-dir` / `WOR_STATIC_DIR` at a built directory), then launch the native desktop workspace:

```sh
cargo run -p wor-desktop --bin wor-desktop
```

`wor-desktop` opens a native window (WebView2 on Windows, WebKitGTK on Linux, WKWebView on macOS) hosting the in-process workspace API + the built WOR workspace UI — chat with real models, Reading, Files, Automations, Terminal and the rest of the web UI. The core, HTTP server and webview run in one process; the server binds an ephemeral loopback port.

Options:
- `--data-dir <path>` / `--config <path>` — same data/config as other frontends (default: shared WOR data directory).
- `--static-dir <path>` — serve a specific built UI directory instead of `apps/web/ui/build`.
- `--egui` — use the legacy egui interface (Overview, Reading, Backends, Capabilities, Tasks, Events, Command, Agent) if the WebView runtime is unavailable.
- `--check-workspace` — headless check of the desktop shell: starts the embedded server and verifies `GET /` returns the built UI and `/api/status` returns WOR status (supports `--json`). Never opens a window.
- `--serve-workspace [--addr 127.0.0.1:PORT]` — run the same embedded workspace server headlessly (prints the URL, blocks) for UI tests/debugging. Never opens a window.

Headless startup checks (no window or display server required):

```sh
cargo run -p wor-desktop --bin wor-desktop -- --check --json
cargo run -p wor-desktop --bin wor-desktop -- --check-workspace --json
```

Neither `--check`, `--check-workspace` nor `--serve-workspace` creates a window or WebView. The automated desktop headless checker verifies the embedded server + built UI + custom `--static-dir`, then starts `--serve-workspace` (with a mock OpenAI-compatible provider in its config) and drives the built workspace UI through a **headless Edge/Chrome (CDP)** browser: Build-mode chat (`succeeded: 42`), Plan review approve (`succeeded: 4`), Chat-mode reply with token usage footer, message feedback like→dislike, read-aloud control, permission confirmation + Read Only block / Workspace Write allow in Terminal, tool-approval Ask mode + Approvals allow, Subagents tab child-session run + agent team run, Worktrees tab create/remove, Plugins tab skill toggle + plugin install + alias run, MCP tab add + Test + OAuth login/complete/logout + remove, image attachment thumbnail + vision reply, Docs PDF/DOCX preview, Sessions JSON import, Settings config load + custom instructions save + shortcuts, Automations add/tick/remove, Files list + open `README.md`, Docs Markdown preview, Browser tab fetch + headless automation (Run JS and fill/click/eval steps), Images tab generation preview, Git tab status/diff/stage/commit against a temp repo, Settings update check against a mock release manifest, Plugin marketplace search + verified install, Voice input dictation through a mock Web Speech API, collaboration presence 1→2→1 + live cross-window session sync, prompt template creation in Settings + `/summarize` slash expansion in Chat mode, Usage dashboard aggregation, Git commit history + branch switching, Sessions Markdown export + semantic session search, custom accent `#ff8800` + compact density applied and restored after reload, and Reading (4 sections) - no visible window opens:

```sh
cargo build -p wor-desktop
node scripts/verify-desktop.mjs
# ALL 64 DESKTOP HEADLESS CHECKS PASSED (no window opened)
```

## Built-in capabilities

| Capability | Backend | Input | Notes |
| --- | --- | --- | --- |
| `math.evaluate` | `embedded.calc` | `{"expression": "6 * 7"}` | Arithmetic, functions and constants; division by zero and parse errors fail the task cleanly |
| `astro.sun` | `embedded.astro` | `{"date": "YYYY-MM-DD[THH:MM[:SS][Z\|±HH:MM]]"}` | Sun sign and longitude; defaults to now |
| `astro.moon` | `embedded.astro` | same as above | Moon position, phase, illumination |
| `astro.planets` | `embedded.astro` | same as above | Mercury through Neptune |
| `astro.chart` | `embedded.astro` | same as above | Combined chart |
| `astro.western` | `embedded.astro` | `{"date": "...", "latitude": 13.75, "longitude": 100.5, "house_system": "porphyry"}` | Detailed tropical natal chart: 10 planets + nodes, Asc/MC/IC/DSC, Porphyry/Equal/Whole-Sign houses, dignities, aspects with orbs and applying/separating, element/modality/hemisphere balance, chart ruler, Moon phase |
| `astro.vedic` | `embedded.astro` | same as above + optional `"as_of": "YYYY-MM-DD"` | Detailed sidereal/Jyotish chart: approximate Lahiri ayanamsa, rashis, 27 nakshatras with padas, navamsa (D9), whole-sign bhavas, dignity, Vimshottari mahadashas/antardashas |
| `astro.bazi` | `embedded.astro` | same as above + optional `"gender": "male\|female"`, `"solar_time": true`, `"day_boundary": "zi\|midnight"` | Detailed Four Pillars: solar-term year/month pillars, day/hour pillars, hidden stems, Ten Gods, Na Yin, five-element balance, day-master strength, favorable elements, 10-year luck pillars |
| `astro.humandesign` | `embedded.astro` | same as above | Detailed Human Design bodygraph: Personality and Design (Sun 88° arc) activations for 13 bodies, 64-gate mapping with line/color/tone/base, complete channels, defined centers, type, strategy, authority, profile, definition, incarnation cross, not-self theme |
| `astro.reading` | `embedded.astro` | same as `astro.bazi` (accepts all options) | Combined detailed reading of BaZi, Vedic, Western and Human Design with structured charts plus Thai interpretation sections; also exposed as the **ดูดวง / Reading** tab in the web UI and desktop app |
| `shell.exec` | `embedded.shell` | `{"command": "..."}` | Runs a shell command with captured stdout/stderr |
| `files.list` | `embedded.files` | `{"path": ".", "root": "optional workspace dir"}` | Lists workspace entries (dirs first, hides `.git`/`node_modules`/`target` by default) |
| `files.read` | `embedded.files` | `{"path": "README.md", "max_bytes": 262144}` | Reads a text file (binary detection, truncation flag); path traversal is rejected |
| `files.write` | `embedded.files` | `{"path": "notes/todo.txt", "content": "..."}` | Writes a UTF-8 file inside the workspace, creating parent directories |
| `document.preview` | `embedded.files` | `{"path": "docs/fixtures/sample.pdf", "max_chars": 60000}` | Extracts plain text from PDF, DOCX, XLSX and PPTX documents inside the workspace (20 MB limit, truncation flag) |
| `browser.fetch` | `embedded.browser` | `{"url": "https://example.com", "max_bytes": 262144}` | Fetches an HTTP(S) page (256 KB default, 15 s timeout) and returns status, title, readable text (scripts/styles stripped), raw content and truncation flag |
| `browser.automate` | `embedded.browser` | `{"url": "http://127.0.0.1:8080/", "actions": [{"type": "fill", "selector": "#name", "value": "WOR"}, {"type": "click", "selector": "#go"}, {"type": "eval", "expression": "document.querySelector('#out').textContent"}]}` | Drives a real headless Edge/Chrome over CDP: actions `eval`, `click`, `fill`, `wait`, `wait_for`, `text`, `html`, `title`, `url`; returns `final_url`, `title`, per-action results and page text (blocked in `read_only`) |

Detailed reading inputs are simple: pass `date` (`YYYY-MM-DD`), `time` (`HH:MM`) and `city` (a Thai province or major world city). The built-in lookup covers all 77 Thai provinces plus major cities worldwide with approximate coordinates and IANA time zones (DST-aware via `chrono-tz`). You can still pass explicit ISO datetimes with UTC offsets and `latitude`/`longitude` for full control, or `timezone` / `utc_offset_minutes` to override the city timezone. If no location can be resolved, 0°/0° is assumed and `location.assumed = true`.

The astronomy engine is low-precision (Sun/Moon/planets from standard truncated series; approximate Lahiri ayanamsa and mean lunar node), suitable for chart exploration rather than precision ephemerides.

Example detailed readings:

```sh
wor --json run astro.reading '{"date":"1992-08-08","time":"16:49","city":"ยะลา","gender":"male"}'
wor --json run astro.reading '{"date":"1990-05-15","time":"14:30","city":"Tokyo"}'
wor --json run astro.bazi '{"date":"1990-05-15T14:30:00+07:00","gender":"male","latitude":13.75,"longitude":100.5}'
wor --json run astro.vedic '{"date":"1990-05-15","time":"14:30","city":"Bangkok"}'
wor --json run astro.western '{"date":"1990-05-15","time":"14:30","city":"London"}'
wor --json run astro.humandesign '{"date":"1990-05-15T14:30:00+07:00","latitude":13.75,"longitude":100.5}'
```

`astro.reading` (ไม่ใส่ `--json`) จะพิมพ์คำทำนายภาษาไทยแบบอ่านง่าย ส่วน `--json` จะได้ทั้ง 4 charts และ interpretation sections แบบเต็ม

CLI shorthand accepts either `key=value` arguments or an inline JSON object.

## Command reference

```text
help [command]                      List commands or describe one
status | health [--refresh]         System overview and backend health
backends | capabilities             Inspect registered backends/capabilities
run <capability> [input...]         Execute a capability synchronously
submit <capability> [input...]      Queue a capability in the background
task list|show|wait|cancel ...      Inspect and control tasks
events [--limit=N]                  Show recent events
config show|get|set|init|path ...   Inspect or update configuration
token create|list|revoke ...        Manage API tokens (admin)
memory sessions|show|rename|fork|clear ...  Inspect, rename, fork or clear agent memory
schedule list|add|run|remove ...      Manage persisted automations (every_secs / in_secs)
permission list|show|set|reset ...    Manage per-session presets: read_only / workspace_write / full_access
approvals list|mode|allow|deny ...    Tool-level approvals: auto/ask mode; allow or deny pending shell.exec / files.write
feedback set|list|clear ...           Record/list/clear thumbs up/down feedback for a session message index
subagent spawn|list|show ...          Run a goal in an isolated child session (subagent) and inspect results
team spawn|list|show ...              Run multiple subagents as a team (goals separated by ';;') with aggregated results
worktree list|create|remove ...       Manage per-session git worktrees (branch wor/<name>, data_dir/worktrees/<name>)
skills list|show|enable|disable|install|remove ...  Discover/install/toggle/remove SKILL.md bundles
plugin list|show|enable|disable|install|remove ...  Manage command-alias plugins (manifest commands map)
session export|import ...             Export a session as JSON or import session JSON (--session, --replace)
settings get|set|shortcuts ...         Custom instructions (injected into AI chat prompts) and keyboard shortcuts
mcp list|add|test|tools|call|login|complete|account|logout|remove|enable|disable ...  Manage MCP HTTP connectors (OAuth PKCE login + account storage) and call their tools
ask <goal> [--session=name]         Plan and execute a goal with the agent
plan <goal> [--session=name]        Show the agent's plan without executing; kept pending for review
approve [--session=name]            Execute the pending plan created by `plan`
reject [--session=name]             Discard the pending plan created by `plan`
chat <message> [--session=] [--model=] [--effort=] [--image=path|data-url] [--images=url1|url2]  Chat with an OpenAI-compatible model (images for vision models)
models                              List models from the configured AI provider
image generate <prompt> [--model=] [--size=WxH] [--output=path]  Generate an image via OpenAI-compatible /images/generations (b64_json or URL)
voice transcribe <audio-path|data-url> [--model=] [--language=]  Transcribe audio via OpenAI-compatible /audio/transcriptions (multipart upload)
git <status|diff|stage|unstage|commit|log|branches|checkout> ... [--repo=path]  Inspect history/branches, switch branches and stage or commit changes
prompt <list|show|set|remove|render> ...  Manage persisted prompt templates / custom slash commands (`{args}` expansion)
usage [summary] [--session=id]      Aggregate token usage and estimated cost across sessions/models/days
session search <query> [--provider=local|remote] [--model=] [--limit=5]  Rank sessions by embedding similarity (local hashed or OpenAI-compatible /embeddings)
update <check|download> [--manifest=url] [--output=path]  Check a release manifest for updates or download + SHA-256 verify an artifact
version | whoami                    Version and current principal
tui                                 Interactive terminal interface
serve                               Start the HTTP/JSON API and web UI server
```

## Web Workspace UI

The Svelte web UI provides a three-column workspace modeled after modern agent desktops:

- **Left rail** — Workspace, ดูดวง / Reading, Command, Tasks (badge = currently queued/running tasks only, hidden when idle), Capabilities, Backends, Events, Overview; collapsible and resizable with persisted widths.
- **Appearance** - Context panel → Appearance offers Ocean/Violet/Emerald/Sunset theme presets plus a custom accent color (`#rrggbb`, Apply/Reset) and Comfortable/Compact density; values persist in localStorage and backend settings (`ui_accent`, `ui_density`), restore across reload via an `appearanceReady` hydration guard, and compact density tightens panel/composer/topbar spacing.
- **Real-time collaboration** - every window opens an SSE stream (`/api/collaboration/stream?client=...&session=...`) for presence, shared drafts (`POST /api/collaboration/draft`) and command fan-out; the topbar shows a `N windows` presence chip, and a command executed by another window for the active session (e.g. `chat ... --session=web`) refreshes this window's messages in real time. Own commands are tagged with `X-Wor-Client` and ignored so local plan cards/usage stay intact.
- **Workspace chat** - conversation history per session, plan steps, copy / regenerate message actions, prompt chips and attachments (text files ≤256 KB and **images** PNG/JPG/WebP/GIF ≤3 MB via the `+` → File / Image menu; images show a thumbnail chip and are sent as OpenAI vision `image_url` content parts in Chat mode). A microphone **Voice input** button dictates speech into the composer via the Web Speech API (`th-TH`, interim/final results); `voice transcribe <audio-path|data-url>` provides server-side transcription through OpenAI-compatible `/audio/transcriptions` multipart uploads. `Mode` is `Build` (execute tools with the rules planner), `Chat` (real OpenAI-compatible model) or `Plan` (plan only, no execution). In Plan mode the returned plan is held pending and shown as a review card with **อนุมัติ & รัน** (`approve --session=...`) and **ปฏิเสธ** (`reject --session=...`) buttons. `Permission` selects the session preset — `Read Only` (math/astro/files.list/files.read only), `Workspace Write` (embedded tools incl. `shell.exec` and `files.*`) or `Full access` (any capability incl. external backends; the composer shows an inline risk-acknowledgement step and the backend requires `--confirm`). Presets are enforced for `run`/`submit`, Terminal, Files and agent steps (`ask`/`approve`), persisted per session, and reset per new chat. `Model` is populated from the provider's real `GET /models` catalog and `Effort` (`Auto`/`Low`/`Medium`/`High`) is sent as `reasoning_effort` to the provider. Assistant replies from Chat mode show a **token usage footer** (in / out / total) from the provider's `usage` field (also persisted in message metadata), plus **👍 ถูกใจ / 👎 ไม่ถูกใจ** feedback buttons persisted per session message via `feedback set/clear` and a **🔊 อ่านออกเสียง** read-aloud button using the Web Speech API (`th-TH` for Thai text, `en-US` otherwise).
- **Usage analytics** - the rail **Usage** tab calls `usage summary` and shows request count, prompt/completion/total tokens, average tokens per request, estimated USD cost from a built-in per-model price table, daily usage bars, and per-session/per-model tables; `usage summary --session=<id>` scopes analytics to one session.
- **Prompt templates / slash commands** - Settings → Prompt templates creates/edits/deletes persisted templates (`prompt set <name> <body> [--title= --description= --tags=]`); typing `/name args` in the composer renders the template through `prompt render <name> --args=...` (expands `{{args}}`/`{args}`, or appends args when no placeholder) before sending, with a clear error for unknown templates.
- **Composer `+` menu** — `Add`: File (attach a text file ≤ 256 KB into the message), Plan mode (toggle, with a blue Plan chip), New chat; `Commands`: Models (refresh catalog), Export JSON, Clear, Status.
- **Side panel** - Context (system status, appearance themes, quick actions, API token), Sessions (search, **Semantic search (embeddings)** card ranking all sessions by meaning with score/snippet/Open via `session search <query>`, rename, fork, archive, export JSON, **Export MD** (`session export <id> --format=markdown`, downloads `wor-session-<id>.md`; `--format=html` also available), **Import JSON** file picker that restores a session and its messages, clear), **Files** (workspace folder picker, directory navigation, text preview, editor with Save/Reset backed by `files.list`/`files.read`/`files.write`), **Docs** (open a workspace file and preview Markdown/JSON/HTML or raw source; PDF, DOCX, XLSX and PPTX are extracted to text via `document.preview` — fixtures in `docs/fixtures/`), **Browser** (fetch an HTTP(S) URL through `browser.fetch`; title, status, readable text and sandboxed HTML preview; plus **Automation** via `browser.automate` — Run JS expression or multi-step actions JSON `eval`/`click`/`fill`/`wait`/`wait_for` in a real headless Edge/Chrome with per-action results), **Images** (prompt + optional model + size select → `image generate` through the provider's OpenAI-compatible `/images/generations`; previews the PNG/JPEG/GIF/WebP with mime/model/size/bytes metadata), **Git** (optional repo path, refresh status with branch/clean/upstream badges, branch selector + Switch (`git checkout`), change list with Stage/Unstage, unified diff viewer, commit message + Commit, and Commit history with short hash/subject/author/date/ref badges; backed by the `git` command), **Automations** (add one-shot/recurring `schedule` entries, Run now, Remove; state refreshes automatically), **Approvals** (per-session `Auto` / `Ask before tools` mode; pending `shell.exec` / `files.write` requests with Allow & run / Deny and recent decision history), **Subagents** (spawn a goal in an isolated child session that inherits the session's permission preset and approval mode; list history with status/steps/summary; run an **agent team** by putting one goal per line, aggregated as completed/partial/failed — with **Parallel members**, shared **scratchpad** notes (`--scratchpad`, persisted via `team scratchpad <id>`), and **Reviewer synthesis** (`--review`: deterministic rule reviewer or configured AI reviewer, shown with reviewer badge, summary and recommendations)), **Worktrees** (create a git worktree under `data_dir/worktrees/<name>` on branch `wor/<name>` for the current session; list managed + git worktrees; remove deletes the checkout and branch), **Plugins** (discover `SKILL.md` skills from `skills/`, `.agents/skills/` and the data dir; enable/disable/install/remove; install command-alias plugins from a JSON manifest and enable/disable/remove them; **Plugin marketplace** card searches a remote registry with `plugin search [query] --registry=...` and installs `plugin install <name> --registry=...` with manifest URL resolution + optional SHA-256 verification), **MCP** (add HTTP MCP servers with optional API-key env var; Test runs the MCP `initialize` + `tools/list` handshake and shows remote tools; enable/disable/remove), Terminal (`shell.exec` with command history), and Events.
- **Settings** - rail gear / Settings tab: system + config paths, **custom instructions** (persisted via `settings set custom_instructions` and injected into every AI Chat system prompt), AI provider config form loaded from `config show` and saved through `config set ai.base_url|model|api_key_env|enabled` (needs an admin token), the keyboard shortcuts reference, and an **Updates** card that checks a release manifest (`update check --manifest=...`) and shows current vs latest version/channel/notes. `wor-desktop --update-check --manifest=<url>` runs the same check headlessly.
- **Command palette** - `Ctrl/Cmd+K` to jump to any page/session or run actions (new chat, focus composer, refresh, toggle side panel).
- **Themes** — Ocean, Violet, Emerald and Sunset accent presets persisted in `localStorage`.
- **Structure** — the UI is split into Svelte components under `apps/web/ui/src/lib/components/` (`Composer`, `ChatThread`, `ReadingPanel`, `FilesPanel`, `TerminalPanel`, `ContextPanel`, `SessionsPanel`, `CommandPanel`, `OverviewPanel`, `CommandPalette`) plus utilities `#lib/types.ts` and `#lib/format.ts`; `routes/+page.svelte` keeps layout, state and API orchestration.

## HTTP API

The server binds to `127.0.0.1:8787` by default and serves the built web UI (or an explicit `--static-dir`) alongside the API.

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/health[?refresh=1]` | Overall and per-backend health |
| `GET` | `/api/status` | System status overview |
| `GET` | `/api/backends` | Registered backends and stats |
| `GET` | `/api/capabilities` | Capabilities and their providers |
| `GET` | `/api/tasks?limit=N` | Recent tasks |
| `GET` | `/api/tasks/{id}` | One task |
| `POST` | `/api/tasks[?wait=true]` | Submit a task |
| `POST` | `/api/tasks/{id}/wait` | Wait for a task |
| `POST` | `/api/tasks/{id}/cancel` | Cancel a queued task |
| `POST` | `/api/commands` | Execute a command line (`{"input":"status"}`) |
| `GET` | `/api/events?limit=N` | Recent persisted events |

Send `Authorization: Bearer <token>` to act with a token's role. Tokens are created with:

```sh
wor token create ci --role=operator
```

By default unauthenticated callers get the `operator` role. Set `security.anonymous_role` to `viewer`, `operator`, `admin` or `none` (token required for every remote call) as needed.

## Configuration

Data lives in `~/.wor` by default (overridable with `WOR_DATA_DIR` or `--data-dir`). The config file is `<data_dir>/config.json` unless `WOR_CONFIG` or `--config` is given. Precedence from lowest to highest: built-in defaults, config file, environment variables, explicit CLI flags.

Main sections include:

- `logging.level`
- `scheduler.workers`, `scheduler.task_timeout_ms`
- `routing.preferred.<capability>` — preferred backend id per capability
- `ai.enabled`, `ai.command`, `ai.args`, `ai.timeout_ms`, `ai.session_window`, `ai.fallback_to_rules`
- `server.addr`, `server.static_dir`, `server.cors_origin`
- `security.anonymous_role`
- `storage.event_history`
- `external_backends` — list of process/remote backend definitions

Environment variables: `WOR_CONFIG`, `WOR_DATA_DIR`, `WOR_LOG_LEVEL`, `WOR_API_ADDR`, `WOR_STATIC_DIR`, `WOR_CORS_ORIGIN`, `WOR_ANONYMOUS_ROLE`, `WOR_AI_ENABLED`, `WOR_AI_COMMAND`.

### External backends

External backends speak the JSON-lines RPC protocol and are configured in `config.json`:

```json
{
  "external_backends": [
    {
      "id": "process.shell",
      "strategy": "process",
      "endpoint": "path/to/wor-worker",
      "args": [],
      "enabled": true,
      "timeout_ms": 2000
    }
  ]
}
```

`strategy` is `process` (long-lived worker over stdin/stdout) or `remote` (stateless TCP endpoint `host:port`). The bundled `wor-worker` binary serves the shell backend over this protocol. A worker crash, hang or protocol error only affects that backend; the core isolates and reports it.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
```

End-to-end workspace checker (starts a mock AI provider + real `wor-server` and asserts 190 steps, including subagents, agent teams (sequential + `--parallel --review --scratchpad` with reviewer synthesis and persistent scratchpad notes), git worktrees, git source control (status/stage/diff/commit/unstage, log/branches/checkout round-trip, invalid/missing branch + empty repo, traversal/non-repo/unknown-action rejection), skills/plugins + marketplace (search, sha256-verified registry install, tampered manifest rejection), MCP connectors, MCP OAuth PKCE login/refresh/logout, session import/export (JSON round-trip + Markdown/HTML transcript rendering with escaping), semantic session search (local embeddings ranking, limit/empty/validation, remote /embeddings mock), settings (custom instructions + ui_accent/ui_density normalize/persist/validate/reset), vision image attachments, image generation (b64 PNG saved to disk, URL response, provider HTTP error, validation), PDF/DOCX document preview, voice transcription (multipart wav upload, data URL + model override, provider error/validation), real-time collaboration SSE (presence 1→2→1, shared draft fan-out, command fan-out with session), prompt templates (set/list/show/render placeholder + append/update/remove), usage analytics (global aggregation invariants, session scope, errors), Git history + branch checkout in the Git panel, headless browser automation (eval/fill/click + JS errors + read_only block), plugin marketplace search/registry install/sha256 mismatch rejection, update check/verified download + checksum mismatch rejection + portable desktop packaging (`scripts/package-desktop.mjs` bundle + zip + release.json/update.json/SHA256SUMS), model catalog/overrides, token usage, message feedback, plan review, permission presets, tool approvals, automations, files and browser backends):

```sh
cargo build -p wor-web --bin wor-server
node scripts/verify-workspace.mjs
```

Headless desktop checker (never opens a window; also drives the real workspace UI in headless Edge/Chrome via CDP):

```sh
cargo build -p wor-desktop
node scripts/verify-desktop.mjs
# ALL 64 DESKTOP HEADLESS CHECKS PASSED (no window opened)
```

Headless desktop UAT journey (same windowless `--serve-workspace` + headless Edge CDP; Settings custom instructions → Chat reply → usage footer → like → file attachment → read-aloud → Reading):

```sh
node scripts/verify-uat.mjs --write
# ALL 8 UAT STEPS PASSED (desktop headless, no window opened)
```

Live provider check (uses real `GROQ_API_KEY` / `GEMINI_API_KEY` from the environment, measures latency + token usage, writes `docs/LIVE-CHECK.md`; keys are never stored or printed):

```sh
node scripts/verify-live.mjs --write
# PASS live groq: models=11 (364 ms), chat ok (544 ms), tokens=151 in/63 out/214 total — "4"
```

See `docs/FEATURES.md` for the reference-app reverse-engineering notes and feature checklist, `docs/METRICS.md` for how progress is measured, `docs/LIVE-CHECK.md` for the latest live-provider latency/token results, `docs/UAT.md` for the latest headless desktop journey, and `docs/SCORECARD.md` for the current scoreboard (`node scripts/scoreboard.mjs --full --write`).

Web UI checks:

```sh
cd apps/web/ui
npm ci
npm run check
npm run build
```

CI runs all of the above on pushes to `master`/`main`, pull requests and manual dispatches via `.github/workflows/ci.yml`.

## License

MIT — see [LICENSE](LICENSE).
