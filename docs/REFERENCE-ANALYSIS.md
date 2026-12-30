# Reference Analysis — OpenCode Desktop & DeepSeek Harness Desktop

> เอกสารนี้คือผลการอ่าน/แกะไฟล์จริงจาก **แอปที่ติดตั้งในเครื่อง + source code จริงของ OpenCode** (ไม่ได้เดาจากชื่อฟีเจอร์)
> วันที่สำรวจ: 2026-12-30
> วัตถุประสงค์: ระบุให้ชัดว่า reference แต่ละตัว "มีอะไรจริง" เพื่อใช้เป็นเกณฑ์พัฒนา WOR ให้เทียบชั้น
> หมายเหตุ: เอกสารนี้เป็น **การวิเคราะห์** ไม่ใช่คำประกาศว่า WOR ทำได้แล้ว

> **แก้ไขข้อมูลสำคัญ (2026-12-30):** ก่อนหน้านี้เอกสารนี้ระบุว่า OpenCode Desktop เป็น "Tauri/WebView2" ซึ่ง **ผิด**
> หลังอ่าน source `anomalyco/opencode` (commit `841da0c`, v2.7.0) และตรวจ binary ที่ติดตั้งแล้ว ยืนยันว่า OpenCode Desktop (OpenCode Rune) เป็น
> **Rust ล้วนบน Rune renderer ของตัวเอง — ไม่ใช่ Electron, ไม่ใช่ Tauri/WebView, ไม่มี DOM/Chromium** (รายละเอียด §2.1)
> สตริง `src-tauri/icons` ที่เจอก่อนหน้าเป็นเพียง string ใน `crates/project-icon/src/find.rs` ที่ใช้ตรวจหา project icon ของโปรเจกต์ผู้ใช้ ไม่ใช่สถาปัตยกรรมของแอป

---

## 0. แหล่งข้อมูลที่ใช้จริง

| Reference | Version | ที่มา / Path ที่ตรวจ |
|---|---|---|
| DeepSeek Harness Desktop | `0.4.0-rc.2` | `%LOCALAPPDATA%\Programs\DeepSeek Harness\resources\app.asar` (248,415,934 bytes) + `resources/app-update.yml` |
| OpenCode Desktop (installed) | CLI `2.7.0` / exe metadata `1.1.1` | `%LOCALAPPDATA%\Programs\ai.opencode.desktop` (`opencode-desktop.exe` 343 KB, `opencode-desktop.dll` 174,027,144 bytes, `opencode-cli.exe` 276,827,016 bytes, `i18n/` 126 files) |
| OpenCode source (monorepo) | `2.7.0`, commit `841da0cba986d505f2c78aab717b32d780ac29c5` | `https://github.com/anomalyco/opencode` — clone ไว้ที่ `%TEMP%\opencode\opencode-src` |

### DeepSeek Harness — ตัวเลขที่ตรวจจริง
- `app.asar` มี **23,579 ไฟล์**
- เป็น **Electron** จริง: มี `resources/app.asar`, `LICENSE.electron.txt`, `chrome_100_percent.pak`, `v8_context_snapshot.bin`; `app-update.yml` ใช้ `electron-updater` (`provider: generic`, `url: https://download.deepseek.com/dsh-desk/feeds/win-x64/`)
- เป็น **Cordis** plugin framework
- มี package ใต้ `@deepseek-ai/*` **394 packages** (นับจาก package.json ใน asar)
- เป็น **client UI packages `dsh-client-ui-*` 75 packages** — UI ทั้งหมดประกอบจาก plugin เหล่านี้
- แต่ละ package มี `README.md` ของตัวเอง + `locale/{en,zh,de,es,fr,ja,pt,ru}.json` + `src/` + `lib/`
- UI ใช้ **React + TanStack Virtual** (`dsh-client-ui-react`) + pure primitives (`dsh-client-ui-primitives`) + slot/factory registry (`dsh-client-ui-slots`) + `CSS Modules`
- UI theme ใช้ token `--dsw-*` และมีฟอนต์ brand `Montserrat` (light/regular/medium woff2)

### OpenCode Desktop — ตัวเลขที่ตรวจจริง
- **Rune native Rust app**: `opencode-desktop.exe` เป็น thin launcher ที่โหลด `opencode-desktop.dll` (library หลัก) + `opencode-cli.exe` (Bun sidecar สำหรับ `opencode serve --service`)
- ไม่มี `resources/`, ไม่มี `app.asar`, ไม่มี `electron*` runtime; ไม่พบ `tauri::`, `wry::`, `WebView2`, `CreateCoreWebView2` ใน binary
- พบ symbol จริงใน `opencode-desktop.dll`: `opencode-kernel`, `opencode-feature_open_in`, `opencode-code-view`, `libghostty-vt`, `windfoil`, `rune::render::CLIP_WGSL`, `psychoscript`
- `opencode-cli.version` = **2.7.0**; repo `package.json` = 2.7.0; `packages/desktop/README.md` ระบุ "rewritten from scratch in Rust on Rune" และ `CHANGELOG.md` มีหัวข้อ **"Goodbye Electron: Native Desktop and Web on Rune"** (OpenCode Desktop + embedded Web UI เปลี่ยนจาก Electron/SolidJS มาเป็น Rune)
- `i18n/` ที่ติดตั้งมี 126 ไฟล์ (คู่ `.txt` + `.spans` ของแต่ละภาษา) รวม `th.txt` (258,248 bytes); source มี **64 locales** (`locales.json`) รวม `th`
- ภาพ UI ที่ผู้ใช้ส่งให้ยืนยันว่า shell เป็น **IDE workbench**: titlebar + code editor + integrated terminal + document/code viewer pane + model picker popover + usage/cost badge (badge `806k · $2.88`)

---

## 1. DeepSeek Harness Desktop 0.4.0-rc.2 — รายละเอียดจริง

### 1.1 สถาปัตยกรรมหลัก (จาก package descriptions จริง)
| ด้าน | Package ที่พบ | สิ่งที่ทำ |
|---|---|---|
| Plugin framework | `cordis`, `dsh-cordis-host-runner`, `dsh-cordis-client-runner`, `dsh-hmr`, `dsh-client-hmr` | โหลด/โหลดใหม่ plugin แบบ hot, แยก host/client runner |
| Host ↔ Client | `dsh-api-gateway` (Typert Remote Host), `dsh-client-connection`, `dsh-client-remote-connection`, `dsh-api-remotes`, `dsh-api-remote-access` | RPC/Remote protocol ระหว่าง UI กับ host + access control ต่อ peer |
| Session transport | `dsh-api-session-controller` | Session Remote commands, cold reads, live control transport |
| Workspace/files | `dsh-api-workspace-controller`, `dsh-api-workspace-files`, `dsh-workspace`, `dsh-workspace-changes`, `dsh-fs`, `dsh-fs-local`, `dsh-fs-patch`, `dsh-fs-sandbox` | workspace reconnect-safe, bounded reads, directory listing, live metadata, file patching, sandbox |
| Terminal | `dsh-api-terminal-controller`, `dsh-terminal`, `dsh-terminal-bash`, `dsh-terminal-panel`, `dsh-tool-terminal` | session-owned interactive terminals, shell discovery, screen recovery, typed Remote control |
| Storage | `dsh-session-persistence-jsonl`, `dsh-session-persistence-sqlite`, `dsh-storage-json`, `dsh-storage-domain`, `dsh-attachment-local` | persistence หลาย backend, attachment content-addressed |
| Versioning | `dsh-session-format`, `dsh-session-format-catalog`, `v0-to-v1`, `v1-to-v2`, `v2-to-v3`, `v3-to-v4` | schema migration ของ session format |
| Protocol/SDK | `dsh-acp`, `dsh-acp-app`, `dsh-sdk-app`, `dsh-sdk-jsonrpc-server`, `dsh-sdk-protocol`, `dsh-typert-protocol` | ACP JSON-RPC stdio, SDK, JSON-RPC server |

### 1.2 Client UI 75 packages — แบ่งตามโดเมน (ชื่อ + คำอธิบายจริงจาก package)

#### A. Shell / Layout / Navigation
| Package | ความสามารถจริง |
|---|---|
| `dsh-client-ui-layout` | "Shell plugin: three-column AppFrame with drag handles, ctx.layout viewing-state service (navigation + panels)" |
| `dsh-client-ui-dockkit` | "Docking layout kit: split-tree engine with invertible operations" — ระบบ split pane/dock ซ้อนได้ |
| `dsh-client-ui-sidebar` | "Sidebar plugin: session multi-level tree, search, grouping, state dots" |
| `dsh-client-ui-sidebar-right` | "Right Sidebar: docking surface's session-bound state, panel and header expand control, navigation service" |
| `dsh-client-ui-entry-customization` | "Customize plugin entries in the left sidebar, conversation views, and right sidebar, and quickly create new plugins" |
| `dsh-client-ui-responsive` | "Window media-query answers and mobile-device detection for every Web Client Slot component" |
| `dsh-client-ui-context-menu` | "Typed, plugin-extensible context menus with captured targets and shared Web presentation" |
| `dsh-client-ui-commands` | "Client command surface: global directory cache, '/' source, three command UI kinds, popupSelect registry" |
| `dsh-client-ui-input-trigger` | "Localized candidate menu for '/' and '@' input triggers" |
| `dsh-client-ui-shortcuts` | "Keyboard shortcut reference, recording, and local preference editing" |
| `dsh-client-ui-theme` | "Theme plugin: Host bootstrap for pre-plugin palette; ThemeRuntime for light/dark/system state and icon replacements; --dsw-* token styles and Appearance settings row" |
| `dsh-client-ui-workspace` | "Workspace picker plugin: one WorkspacePicker registered into the sidebar and empty-state workspace slots" |
| `dsh-client-ui-directory-picker-browse` / `-native` | in-app directory browser + native OS directory chooser |
| `dsh-client-ui-exec-host` | "Workspaces of folders on registered execution hosts" (รัน session บน host อื่นได้) |

#### B. Conversation / Chat / Composer
| Package | ความสามารถจริง |
|---|---|
| `dsh-client-ui-conversation` | "Target-neutral Conversation assembly, shell, composer, queue, and view navigation" |
| `dsh-client-ui-chat` | "Chat Conversation target, node definitions, renderers, and details surface" |
| `dsh-client-ui-session` | "Session Controller adapter for React and session-scoped slots" |
| `dsh-client-ui-session-panel` | "Floating Session panel opened from the Session header ... facts about current Session, such as working folder" |
| `dsh-client-ui-session-status` | "Client Session status table over Host reading records: running state, effective pending interaction, read/unread reminders shared by clients of one Host" |
| `dsh-client-ui-attachment` | "Dynamic attachment presentation plugin for conversation input, message-image, and trajectory image slots" |
| `dsh-client-ui-file-drag` | "Application-owned file drag transfers and localized failure feedback" — ลากไฟล์เข้า composer |
| `dsh-client-ui-file-actions` | "Original-file saving and image clipboard actions" |
| `dsh-client-ui-secret-mask` | "Web display masking for recognized credentials in sent user text" |
| `dsh-client-ui-goal` | "Session goal surface: GoalBar docked above the composer, read from the goal session projection" |
| `dsh-client-ui-plan` | "Plan mode controls, persistent transcript plan cards, and sidebar Markdown previews" |
| `dsh-client-ui-approval` | "Approval composer takeover over the scoped Remote Event waterfall" (ขออนุมัติใน composer) |
| `dsh-client-ui-user-questions` | "ask_user_question composer takeover and plan-review presentation UI" |
| `dsh-client-ui-permission-presets` | "Permission surfaces: a new-session default in General settings and a current-session /permission popup over the permissions projection" |
| `dsh-client-ui-model-selection` | "Model selection over the shared model catalog, Session projection, and session.selectModel" |
| `dsh-client-ui-auxiliary-model` (backend) | "Select a model and reasoning effort for each auxiliary task" |
| `dsh-client-ui-reference` | "Unified Web @file and @session reference source" |
| `dsh-client-ui-message-feedback` | "per-message Like/Dislike in the assistant-message action strip and the feedback dialog ... /feedback" |
| `dsh-client-ui-read-aloud` | "Read assistant replies aloud from the message action row" |
| `dsh-client-ui-deliverables` | "Changed-files card with per-file comparison tabs, delivery cards, and clickable final-response file references" |
| `dsh-client-ui-action-cards` | "Action cards below completed answers: shared card frame, kind bodies, layer that hides answer blocks offering them" |

#### C. Side panels / Viewer / Terminal / Browser / Files
| Package | ความสามารถจริง |
|---|---|
| `dsh-client-ui-sidebar-files` | "workspace files page and one workspace directory tree per pane beside docked and floating file previews, listed lazily over workspaceFiles Remote" |
| `dsh-client-ui-sidebar-documentpreview` | "Extensible Sidebar previews for Office documents, spreadsheets, Markdown, code, images, PDF, HTML, and plain text" + `lib/client.pdf.js` 6.85 MB, `lib/client.excel.js` 5.6 MB, `lib/client.frontmatter-fields.js` |
| `dsh-client-ui-sidebar-terminal` | "Interactive shell tabs for the right Sidebar" + `lib/client.terminal.js` 513 KB |
| `dsh-client-ui-sidebar-browser` | "Sandboxed Web browser tabs for the right Sidebar" (`BrowserController`, `IframeImpl`, `ElectronWebViewImpl`, navigation, persistence) |
| `dsh-client-ui-code-viewer` | "Read-only CodeMirror code viewer: syntax highlighting, search, and copy" |
| `dsh-client-ui-trajectory` | "Trajectory event ledger and timing overview with live tool-result inspection" |
| `dsh-client-ui-tool` | "Client Tool call-tree renderer and keyed per-tool presentation slot" |
| `dsh-client-ui-slots` / `-slot-inspector` | Slot/Factory registry + devtools inspector |
| `dsh-client-ui-office-frame-forwarding` | "Experimental Desktop Office native read-only preview — LibreOffice renders via frame forwarding" |
| `dsh-client-ui-open-in-app` | native opening controls for directories/previewed files |

#### D. Plugins / Market / Skills / Agents
| Package | ความสามารถจริง |
|---|---|
| `dsh-client-ui-plugin-manager` | "sidebar Plugins panel installs, enables, disables, retries, and composes installed plugin packages" |
| `dsh-client-ui-plugin-market` | "Discover tab of Plugins page: browse configured plugin market indexes and install their bundles" |
| `dsh-client-ui-plugin-recommendations` | "Official plugin card body with catalog text and enabling" |
| `dsh-client-ui-connectors` | "Plugins page tab that lists, installs, and opens official connectors and manages custom MCP servers" |
| `dsh-client-ui-connector-account` | "Connector account surfaces ... Plugins page section, title tag, activation prompt, notices" |
| `dsh-client-ui-skill` | "Web skill references and the dedicated skill tool row" |
| `dsh-client-ui-agent-preset` | "Agent-preset surfaces: default for later sessions, this session's seat, and composition editor" |
| `dsh-client-ui-agent-team` | "Web shared task board for a subagent tree" |
| `dsh-client-ui-subagent` | "Subagent conversation catalog, continuation routing UI, and '@' reference source" |
| `dsh-client-ui-worktree` | "New Session option that starts a Session in a Git worktree, creation card, worktree row settings" |
| `dsh-client-ui-schedule` | "Host task management page and Session reminder catalog" |
| `dsh-client-ui-jobs` | "Session panel background-job list with on-demand streaming record panels" |
| `dsh-client-ui-cordis` | dynamic plugin definition card (run/stop switch) |
| `dsh-client-ui-creation-recommendations` | "personalized page card: location choice, creation progress, Undo and Restore" |

#### E. Settings / Account / Onboarding / Help
| Package | ความสามารถจริง |
|---|---|
| `dsh-client-ui-settings` | "Settings domain base plugin: shared configuration forms and canonical settings slot-type contract" |
| `dsh-client-ui-settings-general` | "Settings ownerless-copy and **product onboarding plugin**: General section, shell trigger/header chrome content, settings dictionaries, **versioned welcome notice**" |
| `dsh-client-ui-settings-models` | "Models settings and **shared product-onboarding dialogs** over existing settings and credential joins" |
| `dsh-client-ui-settings-account` | "Manage DeepSeek login and open Platform billing pages" |
| `dsh-client-ui-settings-agent-loop` | parallel tool-call cap |
| `dsh-client-ui-settings-shell` | command timeout, per-stream output cap |
| `dsh-client-ui-settings-subagent` | recursion depth, parallel capacity, default Subagent model |
| `dsh-client-ui-settings-web-search` | Search/Fetch provider menus, DeepSeek Search API result count/billing |
| `dsh-client-ui-settings-session-log` | session-log upload control |
| `dsh-client-ui-device-info` | browser device info on demand |
| `dsh-client-ui-account-notifications` | account notifications + localized refresh |
| `dsh-client-ui-brand-official` | official artwork + click-triggered home background |

#### F. Experimental / Extras ที่พบในรายการ
`experimental-client-ui-stats`, `experimental-client-ui-voice-input`, `experimental-speech-to-text` (+`sensevoice`), `experimental-client-ui-cot-translation`, `experimental-auto-review`, `experimental-forge*`, `experimental-liveshare*`, `experimental-session-search`, `experimental-session-inspector`, `experimental-terminal-bundle`, `experimental-worktree`, `cua` / `cua-mcp` / `cua-windows` / `app-cast` (computer-use + preview หน้าต่าง agent กำลังคุม), `office-kit` + `libreoffice-kit`.

### 1.3 Backend/Agent packages ที่ผู้ใช้ไม่เห็นตรง ๆ แต่เป็นความสามารถจริง
- **Agent loop & prompt**: `dsh-agent`, `dsh-agent-loop`, `dsh-agent-instructions` (อ่าน AGENTS.md/CLAUDE.md), `dsh-agent-default-model`, `dsh-agent-preset*`, `dsh-system-prompt`, `dsh-persona`, `dsh-time-context`, `dsh-latest-reminder`, `dsh-repeat-tool-reminder`
- **Tools**: `dsh-tools`, `dsh-tool-bash`, `dsh-tool-bash-persistent`, `dsh-tool-pwsh`, `dsh-tool-pwsh-persistent`, `dsh-tool-terminal`, `dsh-tool-fs`, `dsh-tool-fs-search`, `dsh-tool-str-replace-editor`, `dsh-tool-todo`, `dsh-tool-web`, `dsh-tool-document`, `dsh-tool-present`, `dsh-tool-ask-user`, `dsh-tool-goal`, `dsh-tool-jobs`, `dsh-tool-schedule`, `dsh-tool-skill`, `dsh-tool-subagent`, `dsh-tool-subagent-control`, `dsh-tool-agent-team`, `dsh-tool-session-control`, `dsh-tool-session-query`, `dsh-tool-workspace-dependencies`, `dsh-tool-cordis`
- **Bash/FS sandbox**: `dsh-bash-local`, `dsh-bash-sandbox`, `dsh-sandbox`, `dsh-sandbox-local`, `dsh-sandbox-policy`, `dsh-sandbox-policy-git`, `dsh-sandbox-windows-acl`, `dsh-fs-sandbox`, `dsh-spill*`
- **Compaction**: `dsh-compaction`, `dsh-compaction-basic`, `dsh-compaction-image-offload`, `dsh-compaction-tool-result-pruner`, `dsh-command-compact`
- **Session**: `dsh-session`, `dsh-session-store`, `dsh-session-data*`, `dsh-session-query-sqlite`, `dsh-session-search-sqlite`, `dsh-session-stats`, `dsh-session-title-*`, `dsh-session-turn-outline`, `dsh-session-auto-resume`, `dsh-session-checkpoint-policy`, `dsh-session-persistence-*`, `dsh-deepseek-chat-import`, `dsh-session-log-export`
- **MCP/auth**: `dsh-mcp-client`, `dsh-mcp-manager`, `dsh-mcp-account`, `dsh-mcp-resources`, `dsh-authorization`, `dsh-credentials*`, `dsh-deepseek-account`, `dsh-deepseek-auth`
- **Skills/plugins**: `dsh-skill`, `dsh-skill-filesystem`, `dsh-skill-office`, `dsh-skill-badge`, `dsh-upstream-skills`, `dsh-plugin-manager`, `dsh-plugin-market`, `dsh-plugin-market-index`, `dsh-plugin-detail`, `dsh-plugin-recommendations`
- **Automation/events**: `dsh-schedule`, `dsh-jobs`, `dsh-jobs-local`, `dsh-progress-updates`, `dsh-timeline`, `dsh-token-meter`, `dsh-output-retention`, `dsh-otel`

### 1.4 UX / Help / Onboarding ที่มีจริงใน DeepSeek Harness (จาก package descriptions + ไฟล์)
- **Product onboarding**: `dsh-client-ui-settings-general` = "product onboarding plugin ... versioned welcome notice"; `settings-models` = "shared product-onboarding dialogs" → onboarding ครั้งแรก + welcome notice ตามเวอร์ชัน + dialog แนะนำตั้งค่าโมเดล
- **Settings ครบทุกส่วน**: General, Models, Account, Agent loop, Shell, Subagent, Web search, Session log + Plugins page
- **Shortcut reference + recording**: `dsh-client-ui-shortcuts` มีหน้า reference, บันทึกคีย์เอง, แก้ preference
- **Terminal Guide**: `TerminalGuide.tsx` / `TerminalGuide.module.css` — มี guide ในแผง terminal
- **Contextual UI**: command `/` และ `@` candidate menu, action cards, recommendation cards (creation/plugin), plan review, approval warning, session panel facts, goal bar, empty workspace picker
- **Theme**: light/dark/system + `--dsw-*` tokens + icon replacements + font family setting

---

## 2. OpenCode Desktop (OpenCode Rune) 2.7.0 — รายละเอียดจาก source จริง

### 2.1 สถาปัตยกรรม (ยืนยันจาก source + binary ที่ติดตั้ง)
- **Native Rust บน Rune** — README: *"OpenCode Desktop, rewritten from scratch in Rust on Rune. 10-100x faster and lighter. Native on macOS, Windows, and Linux — and the same app in the browser over WebGPU."*
  - **ไม่มี Electron, ไม่มี DOM, ไม่มี Chromium ตอน startup** (differentiator หลักจาก DeepSeek Harness)
  - Backends: Metal · DX12 · Vulkan · WebGPU
  - **Windfoil GPU text**: วาด glyph coverage จาก vector outline บน GPU → ข้อความคมแม้ zoom/เลื่อน
  - **Browser pane** (`^?B` / `Ctrl+Alt+B`): ดึง CEF sidecar (`apps/browser-engine`) แบบ lazy เมื่อเปิดใช้เท่านั้น; ไม่เปิดก็ไม่เสีย resource
  - **Terminal**: Ghostty-VT (`libghostty-vt`) + PTY WebSocket worker (`crates/terminal`)
  - **Office preview**: sidecar `opencode-office-engine` + protocol, lazy download
  - **Code/diff viewer**: `opencode-code-view` (virtualized syntax highlight + split diff)
  - **Generative UI**: ```` ```ui ```` blocks + vector diagrams (`rune-parts`)
  - **Storage**: SQLite + write-behind + mmap draft journal (`opencode-storage`)
  - **i18n**: 64 locales (source `locales.json`) รวม `th`, RTL
- **หน้าตาแอปเป็น IDE workbench จริง** (ไม่ใช่ SPA ใน WebView): shell ใน `apps/desktop/src/shell/` มี `view/` 80 ไฟล์ ประกอบด้วย `titlebar.rs` (13 KB), `tab_strip.rs` (33 KB), `sidebar.rs` (35 KB), `header.rs` (35 KB), `composer.rs` (33 KB), `home.rs` (38 KB), `session.rs` (37 KB), `settings_window.rs`, `server_unavailable.rs`, `splash.rs`, `location_card.rs`, `location.rs`, `regions.rs`, `narrow.rs` ฯลฯ
- **Packaging**: `opencode-desktop.exe` (thin exe) + `opencode-desktop.dll` (library หลัก) + `opencode-cli.exe` (Bun 2.7.0 sidecar)
  - เปิดแอปแล้วหา local service ใน `service.json` หรือสตาร์ท `opencode serve --service` อัตโนมัติ; ใช้ daemon ร่วมกับ terminal `opencode` CLI เมื่อ version ตรงกัน
  - Auto-update: `ocpatch-v1` delta + full bundle, dev channel, background download
- **สถาปัตยกรรม frontend เก่า (packages/ui)**: SolidJS + Kobalte + Tailwind + `@pierre/diffs` + `@pierre/highlights` + KaTeX + marked + fuzzysort + solid-sonner — ใช้โดย `packages/data/app` (SolidStart data web app) และ `packages/tui`; **ไม่ใช่ UI ของ OpenCode Desktop รุ่น Rune** (Rune ใช้ Rust crate `opencode-ui`) — แต่องค์ประกอบ design token ใน packages/ui ยังเป็น reference ที่ดีของ visual language

### 2.2 โครงสร้าง monorepo `anomalyco/opencode` (v2.7.0)
`packages/`: ai, ai-rs, cli, cli-rs, client, codemode, core, data, desktop, effect-drizzle-sqlite, http-recorder, httpapi-codegen, identity, latex, locale, merman, nav-menus, plugin, plugin-browser, plugins, process-daemon, protocol, schema, script, sdk, server, simulation, theme, tui, ui, util

#### `packages/desktop` — Progressive Disclosure 4 ชั้น
**Tier 1 — `plugins/` (Psychoscript JS, hot reload, embedded ใน binary)**
19 built-in plugins: `browser`, `btw`, `context`, `debug`, `details`, `file`, `goal`, `media`, `microsoft-office`, `pairing`, `review`, `rune-ui`, `sources`, `ssh`, `terminal`, `types`, `updater`, `usage`, `wsl`
- Plugin เป็น CommonJS JS (typed ผ่าน `plugins/opencode.d.ts` + `plugin.schema.json`), reload live ด้วย `--plugin-hot` โดยไม่ต้อง compile Rust
- ตัวอย่าง `plugins/usage`: modal dialog ฯลฯ

**Tier 2 — `features/` 39 Rust crates (zero cross-feature dependencies, `&dyn *Host` boundary)**

| Feature crate | Scope (จาก ARCHITECTURE.md จริง) |
|---|---|
| `annotations` | Timeline/terminal quote toolbar, composer comment cards, floating quote-comment editor, code/diff line comments |
| `automations` | Automations screen, multi-server polling/mutation source, edit/delete dialogs, schedule formatting |
| `browser` | Embedded Chromium pane state, link routing, persistence, previews, extensions, prompts, `experimental.browser` RPC |
| `cold-pack` | Incremental cooldown cold-chunk transcript packing, eligibility inspector, pagination/unpack state machines |
| `composer-input` | Attachments, remote upload runner/toast, file dropzone overlay, suggestions state machine, history popover, slash commands, prompt history |
| `connect` | Provider/integration connect dialog, catalog sync, picker catalog reads, ChatGPT plan welcome |
| `diag` | Privacy-safe `.runecap` v1 diagnostic capture, offline time-travel viewer drawer, live motion log |
| `dictation` | Hex voice dictation state machine, presence watcher, composer toolbar controls |
| `egg` | New-session wordmark easter egg (3D pin board + Brick Breaker + synthesized sound) |
| `export-logs` | Anonymized diagnostic archive builder, log/trace redactor, PKZIP writer |
| `files` | Workspace file tree, file viewer, Markdown/HTML/table/Mermaid/image/video previews, inline-code link resolution, file watcher |
| `find` | Session timeline Find (`Cmd/Ctrl+F`) state machine, incremental transcript search index, match highlighting, find bar |
| `history` | Timeline message navigation, Jump to message dialog, Rewind (`/undo`, `/redo`), Fork from message dialog |
| `inbox` | Session prompt queue strip, drag/edit/rewrite, durable prompt outbox, delivery receipt checks |
| `mcp` | MCP server toggle state machine, MCPs dialog, browser OAuth sign-in dialog |
| `mcp-apps` | Experimental MCP Apps (`io.modelcontextprotocol/ui`) sandboxed loopback host, JSON-RPC bridge, inline/side-panel views |
| `mentions` | Composer `@` mentions popover, search state machine, badges, session chips, wire encoding |
| `narrow` | Narrow-window (`< 768px`) layout mode, view switcher, tabs/More drawers, draggable sheets |
| `notifications` | System notifications, actionable permission/question toasts, coordinator, activation helpers |
| `office` | Word/Excel/PowerPoint previews: lazy office-engine installer/manager, WGPU bitmap compositor, spreadsheet grid |
| `open-in` | External editor/terminal detection/launching, preferred app persistence, URL opening |
| `panels` | Session side/split/bottom panel strip, drag/resize/closing state machines, launchers, menus, persistence |
| `plugin-boot` | Staged plugin boot, on-demand deferred adoption, native pipelined compilation, `wasm32` single-flight, plugin-root watcher |
| `plugin-dormancy` | Plugin dormancy lifecycle, dormant cache, active-window sleep sweeps, page-scoped wake |
| `projects` | Project tracking, Home across servers, session JSON import, sidebar organize/customize/recent state, remote directory picker |
| `restore` | Window state restoration, composer drafts, blob attachments, timeline places, boot previews, offline transcript copies, draft undo |
| `review` | Review changes engine, untracked folder loader, narrow Changes view, focus anchoring, shared file-panel chrome |
| `session-menu` | Session right-click context menus, inline/dialog rename, undoable delete, export, read/mute/hide preferences |
| `settings` | Settings two-pane shell, preferences persistence, search index, built-in settings pages |
| `subagents` | Running-work activity capsule, background shells state machine + output followers, subagent reply bar |
| `switcher` | Command/file/session palette switcher, shared session search index, project/worktree/branch switcher |
| `tab-preview` | Session-tab hover preview card, hover/scroll/floating state machines, native PopupHost bridge |
| `terminal-surface` | Ghostty-VT terminal pane, workspace tabs, persistence, shell integration, inline rename, find, links, paste guard |
| `tick-cadence` | Per-window poll cadence, idle gates, background server cadence, browser dormancy, perf clocks |
| `timeline-extras` | Agent todo pill/list, permission/question reply state machines, live subagent step rows, auto-accept, timeline capture |
| `tips` | Paced one-time onboarding tip queue state machine + persistence |
| `updater` | Release feed, verification, platform update engine (macOS/Windows/Linux) |
| `windows` | Window registry, placement/scale fitting, storage, migration, close policy, taskbar state |
| `workspace-tools` | New-worktree branch picker, per-folder `rune` client MCP hub, Home session search, local SQLite full-text search |

**Tier 3 — `crates/` 33 crates (UI foundation + headless runtime + platform)**
| Crate | Scope |
|---|---|
| `opencode-ui` | **Design system foundation**: `palette`, `themes`, `style` (typography/layout tokens), `dialog`, `focus` ring, `scroller`, `odometer`, `one_line`, `sheet`, `popover`, `provider_mark`, `keymap`, `widgets`, `panel_chrome`, `popup` (menu/search/submenu), `prompt_history`, `toast`, `tab`, `terminal_font`, `theme_swatch`, `glass`, `find_bar`, `keycap`, `tooltip`, `virtual_key`, `video_overlay` — `#![forbid(unsafe_code)]`, zero `session-view` dep |
| `opencode-pickers` | Composer **agent, model, preset, effort, speed, project pickers** + `PickerHost`, catalog streaming cache, chrome knobs; zero `session-view`/`rune-parts` dep (`presets/*` = preset editor/list/details/tune/reorder; `view.rs` 29 KB; `dialog.rs` 22 KB; `flyout.rs` 20 KB; `manage.rs` 23 KB) |
| `session-view` | Embeddable virtualized session timeline (`TimelineHost` + composable sub-traits), re-exports core opencode-ui modules |
| `opencode-code-view` | Virtualized syntax-highlighted code & diff viewers + review, delimited table, label-find data models |
| `terminal` | Ghostty-VT terminal core + PTY WebSocket worker |
| `opencode-i18n` | Desktop message catalogs + compile-time validated keys (`t!`, `plural!`), locale date/number formatting, 64 locales |
| `opencode-kernel` | Shell kernel registries (`StateSlots`/`Slot`, `OverlayStack`/`OverlayDispatcher`, `LifecycleScheduler`, `CommandRegistry`), host traits, `Feature<S>` |
| `opencode-runtime` | Headless runtime state machines: `catalog`, `composer_mode`, `detail`, `draft`, `idle`, `pairing`, `server_machine`, `server_pool`, `window`, `machines/{fork,pages,queue,rewind,send_failed,send_reason}` |
| `opencode-servers` | Multi-server shell machines, registry, window tabs schema, health, home, migration, plugin server, sidecar, resolution, tabs |
| `opencode-storage` | SQLite with write-behind and draft journal on native; localStorage/IndexedDB on wasm |
| `opencode-search` | Full-text, fuzzysort, model search, path index, file ranking, tokenizer, URL query |
| `opencode-kit` | Reusable OpenCode HTTP/SSE/WS client, local `service.json` discovery, servers helpers, session/transcript model |
| `opencode-plugin-runtime` / `-spec` | Psychoscript JS plugin runtime primitives + engine-agnostic contract (`contract.json`), `.d.ts`/schema/codegen |
| `browser-pane` / `browser-policy` / `browser-extensions` | CEF sidecar client, URL policy/CDP allow-list, pure-Rust MV3 extension manager (CRX3, ZIP, permissions) |
| `office-preview` / `office-protocol` | Read-only Word/Excel/PowerPoint layout + Vello display-list engine; versioned stdio protocol |
| `rune-parts` / `rune-drive` | Generative UI ```` ```ui ```` catalog/parser/renderer; simulation frontend protocol + offscreen MP4 recording |
| `hex-client` | Local HTTP/capture client for Hex voice dictation |
| `opencode-platform` | OS/WASM host utilities: wall, telemetry, askpass, web_fetch, host paths/info, storage port |
| `update-delta` / `authenticode` / `win-install` / `tar-zst` | Delta update (`ocpatch-v1`), Windows Authenticode, per-user install identity, streaming tar.zst unpack |
| `project-icon`, `otlp-lite`, `leveldb-ro`, `ureq-web`, `harness-log` | Procedural project icons, OTLP traces, read-only LevelDB, wasm HTTP shim, harness log |

**Tier 4 — `apps/`**
| App | Scope |
|---|---|
| `apps/desktop` | Shared desktop library (`opencode_desktop`) + thin native binary (`src/main.rs`); `lib.rs` 39 KB, `app.rs` 42 KB, `kernel.rs` 48 KB, `tick.rs` 36 KB; modules: `dialogs` (26 files: `mcp.rs`, `model_prefs.rs`), `plugin_host` (206), `session` (171), `shell` (236: `view/` 80, `navigation/` 25, `perf/` 20, `menus/` 13, `tabs/` 15, `appearance/` 13, `chrome/` 12), `stories` (71), `surfaces` (54: `code_view.rs`, `egg.rs`, `office.rs`, `split.rs`, `updater*.rs`), `workspace` (155: `lifecycle`, `projects`, `search`, `servers`, `system`, `windows`) |
| `apps/web` | Thin `wasm32`/WebGPU browser entrypoint depending on `opencode-desktop` (`src/lib.rs`, `web.rs`, `browser_history.rs`) — "same app in the browser over WebGPU" |
| `apps/installer` | Windows per-user setup bootstrapper |
| `apps/desktop-thin` / `apps/desktop-library` | exe + dll packaging (thin exe ↦ library) |
| `apps/browser-engine` | Standalone out-of-process CEF sidecar bundle (`OpenCode Browser Engine`) |
| `apps/office-engine` | Office preview sidecar (WGPU bitmap compositor) |

### 2.3 Routes / หน้าจอ / Workbench shell (จาก source)
`Route` enum (`apps/desktop/src/shell/nav/route.rs`):
- `Home` — empty window / server setup / onboarding
- `Draft(id)` — "New session": หน้าเปล่าที่มี composer
- `Session { server, id }` — session บน server ใดก็ได้ที่ app เก็บ live หลายตัวพร้อมกัน (`/server/<base64 server>/session/<id>`)
- `Automations` — หน้า automations (`/automations`)
- Settings เปิดเป็น overlay/หน้าต่างแยก (`settings_open()`, `settings_window.rs`)

Shell view files ที่มีจริง (`shell/view/`):
`titlebar.rs`, `tab_strip.rs` + `tabs/` (actions 39 KB, navigation, badges, hints, pins, recently_closed, strip_motion, undo_history), `sidebar.rs`, `header.rs` + `header_fit`, `composer.rs`, `home.rs`, `session.rs`, `draft.rs`, `draft_location.rs`, `location.rs`, `location_card.rs`, `regions.rs`, `narrow.rs`, `settings_window.rs`, `server_unavailable.rs`, `splash.rs`, `palette_sync.rs`, `move_recovery.rs`, `peek_story.rs`, `tab_preview.rs`, `window_slots.rs`, `chrome.rs`
- Regions: sidebar / main / right/bottom panel strip (features/panels: dock 22 KB, drag 17 KB, resize 18 KB, tabs 21 KB, persist 21 KB, keys 28 KB, menus 27 KB, width 19 KB, closing)
- Tabs: multi-tab, pin, recently closed, badges, hover preview, narrow-window mode (`< 768px`), window state restore

Settings pages (`features/settings/src/pages/`, 24 modules):
`about`, `appearance`, `chat`, `console_link`, `experimental`, `extensions`, `general`, `go_usage`, `models`, `notifications`, `plugin_update`, `project`, `project_extensions`, `projects`, `providers`, `roles`, `servers`, `shortcuts`, `sidebar_nav`, `terminal`, `theme_picker`, `timeline`, `worktrees`, `mod` (pages shell)
- Settings เป็น two-pane shell + preferences persistence + search index
- **Appearance page** (`appearance.rs` 25 KB): Color scheme, Theme (มี Learn more), UI/Code/Terminal fonts (220pt fields + preview), Zoom, Reduce motion, Smooth timeline, Text rendering, Renderer; default UI `Inter`, code/terminal `OpenMono`; custom terminal font field มี live-resolvable state + commit on blur/Enter
- Theme: default `oc-2` (`opencode_ui::themes::DEFAULT`), light/dark modes, custom themes (`appearance/custom_themes.rs` 22 KB), theme picker + swatches + search/clear filter, background settings (`appearance/background.rs` 30 KB), language (`appearance/language.rs`)

### 2.4 Visual system / Design tokens (จาก source)
**Rune `opencode-ui` crate** (ใช้จริงใน desktop):
- Typography tokens ใน `features/settings/...` และ `crates/opencode-ui/src/style.rs` (37 KB), `focus.rs`, `panel_chrome.rs`, `scroller.rs`, `toast/` (state 23 KB + view 25 KB), `popover/` (mod 35 KB, list 18 KB, nav/motion/pin/slide), `popup/` (menu 30 KB, search, submenu, state 16 KB, view 19 KB)
- Text style examples ใน settings: `TITLE = 15px / 640 / lh 20`, `NAME = 13px / 530 / lh 16`, `BODY = 13px / 440 / lh 20`, `LINE = 13px / 440 / lh 24`, `DESCRIPTION = 13px / 440 / lh 24`
- `glass.rs` (10 KB), `keycap.rs` (20 KB), `drum.rs`/`odometer.rs` (rolling numbers), `provider_mark.rs` (provider logos), `model_paint.rs`

**`packages/ui` design tokens** (SolidJS web/TUI design system — visual language reference):
- Colors: grey scale `--v2-grey-50 #fafafa` → `--v2-grey-1200 #080808`, alpha-dark / alpha-light scale 0–100
- Typography: `--font-family-sans: "Inter", ui-sans-serif, system-ui...`; `--font-family-mono: "OpenMono", ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas...`; sizes small 13 / base 14 / large 16 / x-large 20; weights 440 / 530 / 670; line-height normal 130%, large 150%; tight 12px, compact 16px, base 20px (จาก AGENTS.md)
- Spacing: 4px grid (`--spacing: 0.25rem`); radius xs .125rem, sm .25rem, md .375rem, lg .5rem, xl .625rem; shadows xs/md/lg
- **47 theme JSON files**: alabaster, amoled, aura, ayu, carbonfox, catppuccin (frappe/macchiato/base), cobalt2, cursor, cyberdream, dracula, dune, eink, espresso, everforest, flexoki, github, gruvbox, kanagawa, lucent-orng, material, matrix, mercury, modus, monokai, nightowl, nord, oc-2 (23.6 KB), one-dark, onedarkpro, orng, osaka-jade, oxocarbon, palenight, poimandres, rosepine, sakura, shadesofpurple, solarized, synthwave84, tokyonight, vercel, vesper, vscode, witchhazel, zenburn
- Components: button, icon-button, badge, dialog, menu, checkbox, radio, field, inline-input, keybind, line-comment, loader, progress-circle, avatar, project-avatar, diff-changes, accordion, file-tree.css, scrollbar.css, motion; icon sets: app-icons, file-icons, provider-icons (SVG sprites)
- AGENTS.md กฎเหล็ก: ห้าม hardcode user-visible English (ใช้ i18n key + plural), component lifecycle ต้องเป็น explicit state machine, typography metrics ห้าม copy, `:has()` ต้องไม่ครอบ list ที่ scroll ได้

### 2.5 UX / Help / Onboarding / Tips / Shortcuts (จาก source)
- **Onboarding**: `launch/onboarding` (`eligible_for_onboarding`, `is_pending`) — first-launch onboarding เลือก project/session ก่อน landing; `Route::Home` เป็น fallback
- **One-time tips** (`features/tips`, อิง `packages/app/src/tips/model.ts` + `queue.ts`):
  - persistent toast + ปุ่ม **Install**
  - tip list: **Browse** (browser pane), **Hex** (voice dictation), **Mobile** (mobile pairing) — ตามลำดับ priority
  - pacing: startup delay 2 นาที, first tip 1 ชั่วโมงหลังเห็นแอปครั้งแรก, สูงสุดวันละ 1 ครั้ง; แสดงเฉพาะหน้าต่างที่ focused/visible; เช็คเมื่อมี user action (input/focus/route change) ไม่ใช่ idle timer
  - เก็บ state `tips.queue` ใน `opencode.global.dat` (ตรงกับ Desktop shape)
- **Shortcuts**: settings page `shortcuts.rs` (19 KB) + `opencode-ui/keymap` (38 KB + overrides 20 KB + sequence + view) + `shell/input/shortcuts.rs` + `commands/*` + `type_to_compose.rs` + `switcher` (command/file/session palette)
- **Composer**: `composer-input` (attachments, upload toast, dropzone overlay, suggestions state machine, history popover, slash commands, prompt history), `mentions` (`@` popover), `inbox` (queue strip + durable outbox + delivery receipts), `shell/input/key_sequence.rs` (29 KB), `composer_mode` state machine + `opencode-pickers` (agent/model/preset/effort/speed/project)
- **Empty/onboarding-adjacent surfaces**: Home (`view/home.rs` 37 KB) + workspace picker + recent/session search; `server_unavailable.rs` (16 KB) + `splash.rs` (27 KB) + `move_recovery.rs` (23 KB) = error/recovery states จริง
- **Settings > About** (`about.rs` 27 KB), **Help & feedback** string (`settings.helpFeedback`), bug report/forum/feedback links, update check, diagnostics `.runecap` capture (`diag.rs`), export logs (`export-logs`)
- **Contextual help**: provider connect dialog (`connect`), model picker details, onboarding/welcome for ChatGPT plan, permission/question toasts, CLI service status
- **Notifications + sounds**: settings page notifications; system notifications with actionable toasts; attention sounds; terminal guide? (terminal settings page 6.9 KB + `terminal-surface` find/links/paste guard)
- **Dictionary/Localization**: i18n keys compile-time validated (`opencode_i18n::t!`, `plural!`), `th` translation 1,244 keys, 64 locales

### 2.6 Human-visible features จาก i18n ไทยจริง (`i18n/th.txt` — installed)
#### Shell / Workspace / Tabs
- "สลับแถบด้านข้าง", "สลับแผงด้านล่าง", "สลับเทอร์มินัล", "แถบด้านข้าง", "แท็บใหม่ในแผง", "ปิดแท็บ", "ปิดแท็บอื่น", "จัดกลุ่ม / ส่วน / ย้ายไปยังส่วน", "ย้ายไปทำงานเบื้องหลัง", "โหมดเต็มหน้าจอ"
- "เลือกหน้าเพื่อดูตัวอย่างสถานะต่าง ๆ", "กลับไปที่แอป / โปรเจกต์ / การตั้งค่า", "เปิดโปรเจกต์หรือเซสชัน", "หน้าต่างใหม่"
- "เลย์เอาต์: เลือกการทำงานที่จะแสดงเมื่อชี้เมาส์บนเซสชัน / ...", "แถบแนวตั้ง", "ซูม / ย่อ / รีเซ็ตการซูม", "แบบอักษร UI"
- "ดูการใช้งาน / ดูโควตา OpenCode Go และงบประมาณ Console ของคุณ"

#### Session / Chat
- "ค้นหาเซสชัน", "เซสชันใหม่ / ถัดไป / ก่อนหน้า", "เซสชันที่ยังไม่อ่าน", "เปลี่ยนชื่อเซสชัน", "สร้างชื่อเซสชันใหม่จากการสนทนาที่ผ่านมา", "ส่งออกเซสชัน / นำเข้าเซสชัน", "บีบอัดเซสชัน / สรุปเซสชันเพื่อลดขนาดบริบท", "แตกแขนงจากข้อความ / สร้างเซสชันใหม่จากข้อความก่อนหน้า", "ทำซ้ำ (redo)", "เลิกทำ", "ค้นหาพรอมต์ที่ส่งในเซสชันนี้", "ข้ามไปยังข้อความ", "โหลดประวัติทั้งหมด"
- "แนบไฟล์ / รูปภาพและไฟล์ / สื่อสำหรับ {{files}} / ไฟล์แนบ / ย่อข้อความ / วาง (paste) / ...", "ส่ง / คิว / ส่งอีกแบบ (ชี้นำหรือเข้าคิว) / ส่งโดยไม่เลื่อนลงด้านล่าง", "โหมดเชลล์", "เอเจนต์", "เลือกโมเดล", "ความพยายามในการคิด (reasoning effort)", "ความเร็วแบบเร็ว (fast mode)", "สลับความเร็วโมเดล", "สลับโหมด / เปลี่ยนเอเจนต์", "ปุ่มลัด", "ยอมรับสิทธิ์โดยอัตโนมัติ / สำหรับโปรเจกต์นี้", "ขออนุมัติสิทธิ์ (allow once/always/deny)", "พิมพ์ด้วยเสียงผ่าน Hex", "อ่านออกเสียง", "แสดงตัวอย่าง / ซูม / พอดี"

#### Models / Providers / Accounts
- "ผู้ให้บริการ / ผู้ให้บริการ {{count}} ราย / เชื่อมต่อผู้ให้บริการ / ลงชื่อเข้าใช้ OpenCode Go, OpenCode Console หรือผู้ให้บริการโมเดลอื่น", "เพิ่มในรายการโปรด", "จัดการโมเดล", "ล่าสุด", "ค้นหาโมเดล", "นำทางเลือก", "ดูผู้ให้บริการเพิ่มเติมกว่า 70 ราย", "งบประมาณต่อโมเดล / ต่อเดือน", "ราคาต่ออินพุต 1M", "{{vendors}} ตั้งแต่ {{price}} ต่ออินพุต 1M", "ถึงขีดจำกัดฟรีแล้ว / รีเซ็ตเวลา {{time}}"
- "การตรวจสอบสิทธิ์ผู้ให้บริการล้มเหลว / ตรวจสอบการกำหนดค่า (opencode.json) / ข้อผิดพลาด API / สาเหตุ / คำแนะนำ"

#### MCP / Tools / Permissions
- "เซิร์ฟเวอร์ MCP / เพิ่มเซิร์ฟเวอร์ / แก้ไขเซิร์ฟเวอร์ / ลบ / ซ่อนจากรายการโปรเจกต์ / การลงชื่อเข้าใช้เซิร์ฟเวอร์นี้ไม่ถูกต้องอีกต่อไป วางลิงก์จับคู่ใหม่ หรือป้อนรหัสผ่าน / ลงชื่อเข้าใช้ {{name}} / เบราว์เซอร์จะเปิดขึ้น... / วาง URL ที่ถูกเปลี่ยนเส้นทาง / กำลังลงชื่อเข้าใช้ / จัดการบัญชี / MCP account"
- "สิทธิ์ (permission) / อนุญาตเสมอ / อนุญาตครั้งเดียว / ปฏิเสธ"
- Tools: Bash, Pwsh, Read, Write, Glob, Grep, Web Fetch, Web Search, Task (subagent), TodoWrite, Skill, Patch, Worktree

#### Terminal / Browser / Files / Docs
- Terminal: "เทอร์มินัล / ปิดแท็บด้านล่าง / เปิดแท็บที่ปิดไปอีกครั้ง / Terminal guide / คำสั่งล่าสุด / คัดลอกเอาต์พุต / ล้าง / หยุด / ประวัติคำสั่ง"
- Browser: "เบราว์เซอร์ / แท็บ / เปิดรูปภาพในแท็บใหม่ / ย้อนกลับไปข้างหน้า / โหลดใหม่ / หน้าเว็บฝัง / ส่วนขยาย / Chrome Web Store หรือ Edge Add-ons / สิทธิ์กล้อง ไมโครโฟน ตำแหน่ง การแจ้งเตือน"
- Files/Docs: "ไฟล์ / โฟลเดอร์ / เลือกไฟล์ / บันทึกไฟล์ / ไฟล์ไบนารี / เนื้อหาไฟล์ / กำลังโหลดไฟล์ / เปิดโฟลเดอร์ / โปรเจกต์ / worktree / checkout / สร้าง checkout แยก / ใช้ checkout หลัก"; "ภาพรวม / มุมมองพื้นที่ทำงาน / แผงด้านล่าง / แผงด้านข้าง / หน้าต่าง / แท็บแนวตั้ง / สลับแผนผังไฟล์"

#### Automation / Notifications / Settings / Help
- Automations: "การทำงานอัตโนมัติ / ทริกเกอร์ / กำหนดเวลา / ทุกวัน เวลา / ทุก {{days}} / ทุก {{interval}} / ทุกชั่วโมง ที่นาที / วันธรรมดา / สุดสัปดาห์ / ครั้งเดียว / รันล่าสุด / รันถัดไป / หน้าต่างเซสชันใหม่ / ส่งพรอมต์ไปยังเซสชัน / เรียกใช้เซสชัน / ปลุกเซสชัน / รันสคริปต์และส่งข้อความ / `send` token"
- Notifications/sound: "การแจ้งเตือน / ระบบเสียง / เอฟเฟกต์ / เล่นเสียงเมื่อเอเจนต์เสร็จสิ้นหรือต้องการความสนใจ / เมื่อเกิดข้อผิดพลาด / ระดับเสียง"
- Settings: "การตั้งค่า / ทั่วไป / รูปลักษณ์ / ธีม / ฟอนต์ UI / แท็บแนวตั้ง / ระดับความหนาแน่น / ซูม / ภาษา / ตัวสะกด / เครื่องมือเพิ่มเติม / หน้าต่าง / เบราว์เซอร์ / ผู้ให้บริการ / โมเดล / MCP / ปลั๊กอิน / ทักษะ / เอเจนต์ / เซิร์ฟเวอร์ / การอัปเดต"
- Help/Onboarding strings: "เรียนรู้เพิ่มเติม", "รายงานข้อผิดพลาด", "ส่งข้อคิดเห็น", "ฟอรัมสนับสนุน", "รายงานข้อบกพร่อง", "เริ่มการทำงานใหม่", "ตรวจสอบการอัปเดต", "คู่มือ terminal", "ไม่พบผลลัพธ์", "ลากไฟล์มาวาง", "ลากเพื่อจัดกลุ่ม", "ลงชื่อเข้าใช้ / ยกเลิก / ไม่ใช่ตอนนี้", "การเปลี่ยนแปลงที่คุณทำไว้อาจไม่ได้รับการบันทึก", "คัดลอกข้อผิดพลาด", "ลองอีกครั้ง"

#### Diagnostics / Advanced
- "ตัวแสดงการจับข้อมูลวินิจฉัย / บันทึกการใช้งาน / ไฟล์ .runecap / เปิดการจับข้อมูลวินิจฉัย / ไฟล์นี้มีขนาดเกิน / แท็บแนวตั้ง / ล้างตัวกรอง / ค้นหา / ธีม / กลับไปที่แอป / กลับไปที่โครงการ / กลับไปที่การตั้งค่า"
- "ขยาย / ย่อ / เต็มหน้าจอ / สลับแถบด้านข้าง / สลับเทอร์มินัล / สลับเครื่องมือสำหรับนักพัฒนา / สลับแผนผังไฟล์ / เปิดการตั้งค่าในหน้าต่างใหม่"
- "มีผู้ให้บริการ {{count}} ราย / เชื่อมต่อจากตัวแปรสภาพแวดล้อมของคุณ / การตั้งค่าผู้ให้บริการจะสามารถกำหนดค่าได้ที่นี่"

### 2.7 วิธี verify ของ OpenCode Rune (น่าสนใจ)
- `packages/desktop/README.md`: โดยนโยบาย workspace นี้ **ไม่มี automated tests หรือ mocks** — *"Application code is truth"*
- Binary render scene ใดก็ได้ offscreen เป็น PNG (`--snap`), dump live element tree (`--tree`), replay scripted input (`--script`), มี **111 story views** (`apps/desktop/src/stories/`)
- Plugin hot reload `--plugin-hot` โดยไม่ต้อง compile
- (ไม่ใช่คำสั่งให้ WOR ไม่มี test — แต่เป็นหลักฐานว่า reference ตรวจ UI ด้วยภาพ/ interaction จริง ไม่ใช่ mock test)

### 2.8 สิ่งที่เห็นจากภาพหน้าจอผู้ใช้ (IDE workbench)
- **Titlebar**: ชื่อ workspace/project + ชื่อ session + branch + ปุ่ม controls, badge `806k · $2.88` (context/token usage + estimated cost), ปุ่ม model/agent
- **Split panes หลายชั้น**: code editor (tab ไฟล์ `ChatThread.svelte +23`, line numbers, syntax highlight/diff) + integrated terminal ด้านล่าง + right pane document viewer (`FEATURES.md` tab + outline/preview + icon toolbar)
- **Model picker popover**: grouped provider list (`DeepSeek V4.1 Flash 1214 High · DeepSeek`, `OpenCode API`, `Nemotron 3.5 Super VL (free) · OpenRouter`, `GitHub Copilot`, `Auto`, `Google`), description + provider, effort segmented control (`None / Low / High / Max`), model info card (`ผู้ให้บริการ Google`, `บริษัท 1,048,576`, capabilities checklist)
- **Context menus**: icons + keyboard hints
- **Typography/visual**: dark neutral, hairline borders, radius 8–10px, compact line-height, monospace code; SVG icons; ไทย/อังกฤษปนกันได้

---

## 3. สรุปสิ่งที่ WOR ยังขาด (เทียบของจริง)

> คะแนนด้านล่างเป็นการประเมินตามตรงจากสิ่งที่ผู้ใช้เห็น/แกะ source (ไม่ใช่ตัวเลขจาก checklist ของ WOR)

| ด้าน | DeepSeek Harness | OpenCode Desktop (Rune 2.7.0) | WOR ตอนนี้ | สถานะ |
|---|---|---|---|---|
| Shell/Workbench | 3-column AppFrame + drag handles + dockkit split-tree + entry customization | titlebar + tab strip (pin/hover preview/recently closed) + sidebar + header + composer + split/bottom/side panel dock + narrow mode + multi-window | SPA 3 คอลัมน์ (rail + chat + side panel) | ❌ ห่างมาก |
| Layout/Theme system | `--dsw-*` tokens, light/dark/system, font family, icon replacement | `opencode-ui` design-system crate (palette/themes/style/keymap/popover/popup/toast/panel_chrome) + custom themes + light/dark + 3 font slots + zoom/reduce motion/text rendering/renderer; default theme `oc-2` | ชุดสี dark เดียว + theme preset + custom accent/density | ⚠️ พื้นฐานมี แต่ไม่ใช่ design system จริง |
| Model selection | shared catalog + session projection + session.selectModel + auxiliary model/effort | `opencode-pickers`: agent/model/preset/effort/speed/project pickers + catalog streaming cache + preset editor + flyout/dialog + manage models | `<select>` ธรรมดา + mock catalog | ❌ |
| Usage/cost | token-meter, session stats, billing pages | usage/cost badge `806k · $2.88` + Go usage/quota + provider budgets/price per 1M + console link | Usage rail tab (ต้องกดเข้าไปดู) | ⚠️ บางส่วน |
| Chat/composer | composer takeover, queue, @file/@session, goal bar, action cards, secret mask, plan cards, approval takeover, ask_user_question | composer-input (attachments/dropzone/suggestions/history/slash), mentions `@`, inbox queue strip + durable outbox + delivery receipts, history (Jump/Rewind/Fork), find in timeline, annotations, plan/approval/permission states | chat + composer + plan card + approvals + attachments | ⚠️ มีพื้นฐาน แต่ขาดของจริงหลายอย่าง |
| Code/Editor/Terminal | CodeMirror code viewer, interactive terminal tabs + screen recovery, deliverables changed-files card | `opencode-code-view` virtualized syntax highlight + split diff + review; Ghostty-VT terminal tabs + shell integration + find/links/paste guard; `review` changes engine; `open-in` external editor | ไม่มี editor; terminal รันคำสั่งทีละครั้ง; ไม่มี changed-files diff card | ❌ |
| Document preview | Office/PDF/Excel/Markdown/Code/Image/HTML/Text preview (LibreOffice + pdf + excel bundles) | `features/files`: file tree, Markdown/HTML/table/Mermaid/image/video previews + watcher; `features/office` sidecar Word/Excel/PPT (spreadsheet grid) | PDF/DOCX/XLSX/PPTX extract ข้อความ (ไม่มี renderer/preview จริง), MD/JSON/HTML/text | ⚠️ ข้อความเท่านั้น |
| Browser | Sandboxed browser tabs (iframe/ElectronWebView), navigation/persistence | Embedded CEF Chromium pane (lazy sidecar) + extensions (CRX3/MV3) + URL policy + previews | browser.fetch + browser.automate (headless CDP) | ⚠️ automation มี, UI tab browser จริงยังไม่เท่า |
| MCP/Connectors | MCP manager/resources/account + connectors page + OAuth | MCP dialog + OAuth via browser + MCP Apps sandboxed loopback host | MCP list/add/test/tools/call + OAuth login/account | ✅ พื้นฐานใกล้เคียง (แต่ UX ยังไม่เท่า) |
| Agents/Teams/Worktree | Agent presets, subagents + shared task board DAG, worktree, trajectory, jobs | agent presets + subagents (activity capsule, background shells, reply bar) + worktree branch picker + team features + trajectory/timeline ledger? (`session-view`/`timeline-extras`) | team parallel+scratchpad+reviewer, worktree panel, subagents | ⚠️ concept คล้าย แต่ UI ยังไม่ใช่ |
| Automations | Schedule + Session reminder catalog + cron-ish triggers | `features/automations` screen + multi-server polling + schedule formatting (daily/interval/cron/webhook/send token) | schedules every_secs/in_secs (มี background ticker) | ⚠️ ขาด trigger types/UX |
| Skills/Plugins/Market | skill tool + plugin manager/market/detail/recommendations + Cordis dynamic plugins | Psychoscript JS hot-reload plugins (19 built-in) + Rune plugin contract + HMR + WASM? + plugin dormancy | SKILL.md + plugin marketplace registry + prompt templates | ⚠️ มี แต่ไม่ลึกเท่า |
| Session memory/search | SQLite search, stats, titles, turn outline, auto-resume, checkpoint, format migrations | SQLite FTS message search + Home session search + rewind/fork/export + restore drafts/offline transcript + multi-server tabs | memory/session search (local+remote embeddings), export json/md/html | ⚠️ บางส่วน |
| Help/Onboarding | product onboarding + versioned welcome notice + onboarding dialogs + settings sections + shortcut recording + terminal guide + action/recommendation cards | first-launch onboarding + paced tips (Browse/Hex/Mobile toast)+ 24 settings pages + shortcut reference/recording + search index + contextual errors/recovery + "Help & feedback" + diagnostics `.runecap`/export logs | แทบไม่มี: tooltip สั้น, shortcut list, empty state 3 ปุ่ม, hardcode ไทย/อังกฤษปนกัน | ❌ ห่างมาก |
| Multi-window/live sync | Client Session status shared by clients of one Host, remote access control | multi-window + multi-server + window state restore + shared daemon service.json | SSE presence/draft/command fan-out | ✅ มีของจริง (แต่ออกแบบ UX ยังไม่เหมือน) |
| Packaging/update | Electron updater, channel, update indicator, current version row | thin exe + dll + Bun sidecar 2.7.0 + `ocpatch-v1` delta + background update + lazy CEF/office engines | package-desktop zip + update check/download + --update-check | ⚠️ พื้นฐานมี |

### คะแนนตามจริง (ประเมินจากสิ่งที่เห็น/แกะได้)
- **WOR vs OpenCode/DeepSeek Harness ตอนนี้: ประมาณ 1.5–2.5 / 10** ในฐานะผลิตภัณฑ์ (ไม่ใช่ 10/10)
- จุดที่พอเทียบได้: backend/command coverage, tests headless, MCP OAuth, git tools, semantic search, collab SSE
- จุดที่ห่างมาก: **workbench layout, design system, model picker/usage UX, code/doc/terminal viewers, help/onboarding/i18n**

---

## 4. บทเรียน "พื้นฐาน" จาก source จริง (เอามาใช้กับ WOR ได้ ไม่ต้อง copy Rune)

> WOR เป็น **Tauri/WebView2 + Svelte** ไม่ใช่ Rune — จึงเลียนแบบ **information architecture, design tokens, state machines, และคุณภาพ UX** ไม่ใช่ renderer

1. **แยก UI foundation เป็นชั้นของตัวเองก่อน** (`opencode-ui`): palette/themes → style tokens → focus/scroll → primitives (popover/popup/toast/keycap/tooltip) → widgets → panel_chrome; feature ต้องไม่ import ข้าม feature
2. **ทุก state ที่มี lifecycle ซับซ้อนเป็น explicit state machine** (composer_mode, queue, rewind, send_failed, panel drag/resize/closing, onboarding tips, picker catalog streaming) — ไม่ใช่ boolean flag ราย component
3. **Design tokens + theme จริง**: grey scale 50–1200, alpha scale, Inter/OpenMono (หรือฟอนต์คู่ sans/mono), 4px grid, radius 2/4/6/8/10, type scale 13/14/16/20 weights 440/530/670, light/dark/custom themes
4. **Workbench layout เป็นแกน**: titlebar + tab strip (pin/badge/hover preview/recently closed) + sidebar + main header + composer + resizable dock panels (side/split/bottom, persist) + narrow mode + settings overlay
5. **Composer เป็นศูนย์กลาง**: attachments/dropzone/slash/history/suggestions, queue strip + durable outbox, `@` mentions, model/agent/effort/speed pickers, approvals/questions takeover
6. **i18n เป็นกฎเหล็ก**: ห้าม hardcode ข้อความ, compile-time/typed keys, plural, ไทยเป็น locale เต็ม (OpenCode `th` มี 1,244 keys)
7. **Help/Onboarding ต้องมีจริง**: first-run onboarding, paced tips toast, settings pages ที่ค้นหาได้, shortcut reference/recording, error recovery (server unavailable/splash/move recovery), diagnostics export
8. **Verify ด้วยภาพ/ของจริง**: offscreen snapshot + element tree + scripted input (OpenCode) — ของ WOR ควรทำ screenshot before/after, journey test, real provider, accessibility เพิ่มจาก headless checks เดิม

### ลำดับงานที่ต้องทำถ้าจะไป 10/10 จริง (ยังไม่ทำ)
1. **M1 — Workbench shell + design system**
   - tokens.css (light/dark/custom, grey/alpha scale, typography, spacing, radius, shadow) + primitives + SVG icon set
   - AppShell: TitleBar (project/session/branch/usage-cost/model chip) + Rail + Sidebar tree (search/group/state dots) + TabStrip + Main pane + resizable RightDock (side/split/bottom tabs) + StatusBar + narrow mode
   - persisted layout state, keyboard shortcuts/keymap
2. **M2 — Core chat UX**
   - composer takeover states (approval/question/plan), queue + outbox, `/` & `@` triggers, attachments drag/drop, goal bar, secret mask
   - model picker popover (provider groups/favorites/search/description/effort/speed/price/provider count) + session model state
   - real-time usage/cost chip in titlebar + usage/quota page
3. **M3 — Viewer/tooling**
   - code viewer (syntax highlight + split diff + search + copy), review changes / changed-files card
   - right dock: lazy file tree, document preview (PDF/Office/Markdown/code/image/HTML/text), interactive terminal tabs (xterm), browser tabs
4. **M4 — Help/onboarding/i18n**
   - first-run onboarding + welcome; settings 2-pane shell + search + Appearance (theme/fonts/zoom/reduce motion)/Models/Shortcuts/Notifications/Providers/Servers/About
   - paced tips, shortcut reference/recording, error recovery states, diagnostics export, Thai/English i18n เต็ม
5. **M5 — Verification แบบจริง**
   - screenshot before/after เทียบ reference, user journey จริง, real provider checks, accessibility

---

## 5. หลักฐานดิบที่ตรวจ (summary)

### DeepSeek Harness
- `app.asar` header: `files` JSON 6,167,230 bytes; total **23,579 files**; base offset `8 + headerSize`
- `@deepseek-ai/*` package.json count **394**; `dsh-client-ui-*` count **75**
- Electron proof: `LICENSE.electron.txt`, `chrome_100_percent.pak`, `v8_context_snapshot.bin`, `resources/app-update.yml`
- ไฟล์จริง: `dsh-client-ui-sidebar-documentpreview/lib/client.pdf.js` (6.85 MB), `lib/client.excel.js` (5.6 MB), `dsh-client-ui-sidebar-terminal/lib/client.terminal.js` (513 KB), `dsh-client-ui-theme/lib/styles/montserrat-*.woff2`, `dsh-client-ui-model-selection/src/client/ModelSelect.tsx` (31,811 bytes), `dsh-client-ui-shortcuts/src/client/Reference.tsx` (13,151 bytes)

### OpenCode (installed + source)
- Installed: `opencode-desktop.exe` 343,432 bytes; `opencode-desktop.dll` 174,027,144 bytes; `opencode-cli.exe` 276,827,016 bytes; `opencode-cli.version` = `2.7.0`; `i18n/` 126 files; `th.txt` 258,248 bytes; `th.spans` 9,208 bytes
- Binary symbols (latin1 scan): `opencode-kernel` @ 134,202,031; `opencode_feature_open_in` @ 134,005,189; `opencode-code-view` @ 133,799,759; `libghostty-vt` @ 151,581,185; `windfoil` @ 7,679,040; `rune::render::CLIP_WGSL` @ 145,254,985; `psychoscript` @ 134,212,954; **ไม่พบ** `tauri::`, `wry::`, `WebView2`, `CreateCoreWebView2`
- Source repo: `anomalyco/opencode` HEAD `841da0cba986d505f2c78aab717b32d780ac29c5` (2026-12-30), version `2.7.0`
- `packages/desktop`: **39 feature crates**, **33 crates**, **19 built-in Psychoscript plugins**; `apps/desktop/src/shell/view/` 80 files, `shell/` 236 files; `stories/` 71 files
- `features/settings/src/pages/`: 24 page modules; `features/tips`: tips = Browse/Hex/Mobile, interval 24h, first delay 1h, startup delay 2 min
- `crates/opencode-i18n/locales/locales.json`: 64 locales (en, zh, zht, ko, de, es, fr, da, ja, pl, ru, uk, bs, ar, he, no, br, th, tr, hi, nl, id, vi, it, ur, pa, az, fi, sv, am, bg, bn, ca, cs, dv, dz, el, et, fa, fo, hr, hu, hy, is, ka, kab, km, lo, lt, lv, mk, mn, ms, my, ne, ro, si, sk, sl, sq, sr, tg, tk, uz); `th.json` 1,244 keys
- `packages/ui`: SolidJS + Kobalte + Tailwind; 47 theme JSONs incl. default `oc-2`; tokens grey `#fafafa`–`#080808`, alpha scales, Inter/OpenMono, 13/14/16/20px, weights 440/530/670, radius .125/.25/.375/.5/.625rem, spacing 4px
- `CHANGELOG.md`: "Goodbye Electron: Native Desktop and Web on Rune"; `packages/desktop/README.md`: Rust on Rune, Windfoil GPU text, zero Chromium at startup, Ghostty-VT terminal, no automated tests by policy (offscreen `--snap`/`--tree`/`--script`, 111 stories)
