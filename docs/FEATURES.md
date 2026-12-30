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
| 5 | Composer with new chat, Mode, Model, send (DeepSeek `conversation`; wireframe) | `+` new chat, Mode `Ask/Plan`, Model `Auto / WOR Rules`, Enter-to-send, prompt chips | Done | Browser check |
| 6 | Real AI chat with OpenAI-compatible models (OpenCode/DeepSeek model selection) | `chat` command + `wor-agent/src/llm.rs` using `ureq`; config `ai.base_url`, `ai.model`, `ai.api_key_env`; keys read from env only | Done | Mock provider integration test + live Groq `openai/gpt-oss-120b` check (`2+2` → `4`) |
| 7 | Multi-turn conversation memory per session (OpenCode sessions, DeepSeek workspace sessions) | `memory sessions/show/rename/fork/clear`; chat history stored in `context.json` | Done | `scripts/verify-workspace.mjs` + Rust system test |
| 8 | Session management: search, new, rename, fork, archive, export JSON, clear | Side panel `Sessions` tab; archive list persisted in `localStorage`; fork via `memory fork` | Done (archive is client-side) | Browser check (rename/fork), checker script |
| 9 | Right side panel tabs: Context / Sessions / Terminal / Events (DeepSeek `sidebar-right`, `dockkit`) | Nested ui-sdk `Tabs` in side panel | Done | Browser check: Terminal `echo hello-wor-terminal` printed output |
| 10 | Terminal panel executing real shell commands (OpenCode terminal toggle) | Right panel Terminal tab calls `run shell.exec`; command history ↑/↓ | Done | Browser check + checker `shell.exec` step |
| 11 | Command palette `Ctrl/Cmd+K` (OpenCode command palette) | ui-sdk `Dialog` + `Command`: navigate tabs, new chat, focus composer, refresh, toggle panel, switch sessions | Done | Browser check: `Ctrl+K` → search `Reading` → Enter switched tab |
| 12 | Appearance themes / font preferences (DeepSeek `theme`) | Ocean/Violet/Emerald/Sunset accent presets persisted in `localStorage` | Done (accent presets; font size not yet) | Browser check (`theme: violet`) |
| 13 | Events/log inspection | Right panel `Events` tab + full Events page | Done | Existing core events tests |
| 14 | Plan review / tool cards / approvals (DeepSeek `plan`, `approval`, `tool`, `action-cards`) | Plan steps rendered as cards in chat; approval workflow not yet implemented | Partial | Chat plan step check |
| 15 | Files/browser/document sidebar panels (DeepSeek sidebar files/terminal/browser/documentpreview) | Terminal + **Files** tab implemented: workspace folder input, directory tree navigation (Up/Refresh), text preview, editable file content with Save/Reset. Backed by embedded `files.list` / `files.read` / `files.write` capabilities with workspace confinement (rejects absolute paths, `..`, and escaping symlinks, hides `.git`/`node_modules`/`target` by default, skips binary previews, caps read/write sizes). Browser/Document preview tabs not yet implemented | Partial (Files done) | Rust unit tests in `crates/command/src/files.rs` + checker steps + browser test (open folder → list `docs`/`hello.txt` → open `hello.txt` → edit → Save → disk content `edited by WOR UI`; navigate `docs` → Up) |
| 16 | Automations / schedules / jobs (DeepSeek `schedule`, `jobs`; OpenCode automations) | Backend scheduler not yet implemented | Not yet | — |
| 17 | Subagents / agent teams / worktrees / plugins / skills manager (DeepSeek `subagent`, `worktree`, `plugin-manager`) | Not yet implemented | Not yet | — |
| 18 | Message feedback / read aloud / token usage footer (DeepSeek `message-feedback`, `read-aloud`) | Not yet implemented | Not yet | — |

## Automated end-to-end checker

`scripts/verify-workspace.mjs` spawns:

1. a mock OpenAI-compatible provider on a random local port,
2. a real `wor-server` process with a temporary data directory and env-based AI config,
3. then checks 20 steps: boot/health, 4 healthy embedded backends, AI config detection, 24 concurrent requests (regression for the Windows non-blocking socket bug), static UI + assets, capabilities, detailed `astro.reading`, rule path `math.evaluate`, AI `chat` path, message persistence, rename, fork, shell exec, clear, and files backend (`files.write` creates a file, `files.read` returns its content, `files.list` lists the directory, path traversal is rejected).

Run:

```sh
cargo build -p wor-web --bin wor-server
node scripts/verify-workspace.mjs
```

Latest result: `ALL 20 CHECKS PASSED`.

## Other verification commands

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
cd apps/web/ui && npm run check && npm run build
```
