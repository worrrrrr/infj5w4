# How we measure "better"

Counting features or checkmarks is not enough on its own. WOR is measured on four independent axes; every change should move at least one of them **with evidence**, and never regress another.

Run `node scripts/scoreboard.mjs --full --write` to regenerate `docs/SCORECARD.md`.

## 1. Reference parity coverage (what is still missing)

Source: `docs/FEATURES.md`, which lists features observed in the reference apps (DeepSeek Harness 0.4.0-rc.2 packages and OpenCode Desktop i18n/native shell) with implementation + verification evidence.

- Score = `(Done + 0.5 × Partial) / Total tracked rows × 100`
- A row is only `Done` when it has an implementation pointer **and** a verification entry (Rust test, checker step, or headless UI check).
- Baseline (2026-12-30): **100.0%** = 42 Done / 0 Partial / 0 Not yet of the expanded 42-row inventory. Row #42 custom theme/accent editor & density controls (backend `ui_accent`/`ui_density` settings, Appearance controls, CSS variable/density application, reload persistence) is now Done; every tracked reference-app row has Rust tests, checker steps and headless UI coverage.
- Limitation: the denominator is our *tracked* inventory, not every one of DeepSeek's ~75 UI packages or OpenCode's full surface. New reference features must be added to the table before claiming coverage. This metric says "closes the tracked gap", not "identical to the reference app".

## 2. Verification depth (does it actually work)

Source: headless checkers that start real processes and drive real UI, no manual claims:

| Check | What it proves | Baseline |
|---|---|---|
| `cargo test --workspace` | Rust unit/integration tests against the real core/backends | 202 passed / 0 failed |
| `node scripts/verify-workspace.mjs` | real `wor-server` + mock OpenAI/MCP/plugin-registry providers: HTTP/API, commands, backends, persistence, subagents/teams (parallel + scratchpad + reviewer), worktrees/skills/plugins + marketplace search/install/sha256, prompt templates (CRUD/render), usage analytics (global/scope/errors), git status/diff/stage/commit/log/branches/checkout, voice transcription (multipart upload), collaboration SSE presence/draft/command fan-out, update check/verified download, desktop packaging bundle+zip, MCP connectors + OAuth, session import/export (JSON + Markdown/HTML transcript export), semantic session search (local + remote /embeddings), settings (custom instructions + ui_accent/ui_density normalization/validation/reset), vision images, image generation, PDF/DOCX preview, headless browser automation, permissions, approvals, schedules, browser/files, feedback, usage; prints timing summary | 190 checks; timing summary printed per run |
| `node scripts/verify-desktop.mjs` | `wor-desktop --check*` + `--update-check` + windowless `--serve-workspace` driven by headless Edge/Chrome CDP (chat, collaboration presence + live session sync, plan review, usage/feedback/read-aloud, voice dictation, vision image, Docs PDF/DOCX preview, MCP OAuth login/logout, permissions, approvals, subagents/teams parallel+reviewer, worktrees, plugins/skills + marketplace, MCP, session import, settings + update check + prompt templates, usage dashboard, automations, files, docs, browser + automation, images, git history/branch checkout, Sessions Markdown export + semantic search, custom accent + compact density reload persistence, reading) | 64 checks |
| `node scripts/verify-uat.mjs` | headless desktop user journey: save custom instructions → Chat reply reflects them + usage footer → like → attach file → read-aloud → Reading | 8 steps (writes `docs/UAT.md`) |
| `node scripts/verify-live.mjs --write` | real provider keys from env: `models` + `chat` latency/tokens | Groq PASS: models 11 in 364 ms, chat 544 ms, 151/63/214 tokens, reply `4`; Gemini SKIP (chat endpoint unreachable from this environment; writes `docs/LIVE-CHECK.md`) |

Rules:
- A new UI feature needs a **headless browser** assertion (DOM/state), not just a build success.
- A new backend feature needs a Rust test or a checker step with observable output.
- A new command must be exercised through `/api/commands` (the same path the UI uses).

## 3. Quality gates (does it stay healthy)

- `cargo fmt --all -- --check` → pass/fail
- `cargo clippy --workspace --all-targets -- -D warnings` → 0 warnings
- `npm run check` (svelte-check) → 0 errors / 0 warnings
- `npm run build` → static UI build succeeds
- Headless UI check asserts **zero uncaught page exceptions / console errors**

Any red gate blocks calling a change "better".

## 4. User-facing outcome (does it feel better / faster)

Not fully automated yet; the targets to track next:
- **Task success on real requests**: e.g. Build (`calculate 6*7`), Plan review → approve, Chat with attachment + effort, Reading from date/time/city, Automations tick, Docs/Browser preview — all currently covered in headless checks.
- **Latency**: time-to-first-token / chat response time (needs timing capture in `verify-workspace` / live provider script).
- **UI responsiveness**: no long blocking calls; polling intervals documented (4 s refresh, 3 s approvals/automations).
- **Live model quality**: compare real-provider answers against a fixed prompt set using an optional `verify-live` script (planned; requires `GROQ_API_KEY` / `GEMINI_API_KEY`).
- **Your acceptance**: whether a person using the desktop window can complete the task without falling back to CLI.

## What counts as an improvement

1. Parity score ↑ (and remaining list shrinks), **and**
2. headless verification count ↑ with the new behavior asserted (not just refactored), **and**
3. all quality gates stay green, **and**
4. if possible, a live-provider/manual UAT check is recorded.

A change that only increases code size or checkmarks without a new asserted behavior does **not** count as progress.
