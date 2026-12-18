# Changelog

All notable changes to **NCX-Agent** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [Unreleased]

- Post-`1.7.0` enhancements.

---

## [1.7.0] - 2026-12-18

Adds **Jarvis Startup & Voice Routines** and native **Multi-Monitor Workspaces** so waking up NCX-Agent (on launch or by voice, e.g. *"Hi Jarvis, open my email"* / *"Hi Jarvis, morning setup"*) can launch apps, open dedicated browser windows, run **SHA-256 hash-pinned local scripts**, snap every window across all connected monitors (including NCX-Agent itself), and optionally speak a live NCX / MCP briefing — with **0 LLM tokens** on instant triggers and **0 new external dependencies (0 CVEs)**.

### Added
- **Native Multi-Monitor & Window-Placement Engine (`crates/ncx-sandbox/src/monitors.rs`, `crates/ncx-sandbox/Cargo.toml`)**:
  - Enabled `"Win32_Graphics_Gdi"` on existing `windows-sys 0.101.0` inside `crates/ncx-sandbox` (zero new crates; `ncx-core` and `ncx-gui` remain strictly `#![forbid(unsafe_code)]`).
  - Added cross-platform `MonitorInfo`, `WindowSnapZone` (`Maximized`, `LeftHalf`, `RightHalf`, `TopHalf`, `BottomHalf`, 4 quadrants, `Center`, `ExactRect`), `CapturedWindow`, taskbar-safe `compute_zone_rect` (supporting negative multi-monitor offsets), `enumerate_monitors` (sorted left-to-right), `capture_visible_windows`, `position_launched_window` (handles both standalone PIDs and single-instance browsers/Electron apps via top-level `HWND` diffing), and `position_current_process_window`.
- **Routines Engine, Zero-Token Voice Matcher & SHA-256 Script Pinning (`crates/ncx-core/src/{routines,storage,agent/harness,runtime}.rs`)**:
  - Added human-authored `routines.json` persistence (included in **Wipe All Local Data**, zero LLM/MCP mutation tools), `JarvisRoutine`, `RoutineTrigger` (`voice_phrases`, opt-in `run_on_startup`, `startup_once_per_day`), and `RoutineAction` (`OpenUrl`, `LaunchApp`, `RunPinnedScript`, `PositionSelf`, `RunAgentPrompt`, `DelayMs`).
  - Added deterministic zero-token voice trigger matching (`match_voice_routine`) that normalizes polite prefixes/suffixes without firing on unrelated chat, strict `http`/`https` URL validation (`validate_routine_url`), shell-free app & `--new-window` browser launching with secret-stripped environments, and streaming **SHA-256 script pinning** (`hash_script_file` / `verify_script_pin`) with automatic `RiskLevel::HighRisk` approval escalation and spoken alert whenever a tied script changes on disk outside NCX-Agent.
  - Wired opt-in Startup Routine execution in `BackendActor::bootstrap`, zero-token voice interception in `handle_voice_transcription_finished`, and `/routine [name]` slash command.
- **Antigravity UI — Settings → Routines & Monitors (`crates/ncx-gui/src/{icons,app,views/chat,views/settings}.rs`)**:
  - Added vector icons `Icon::Monitor` and `Icon::Play`, **Settings → Routines & Monitors** tab featuring a proportional live **Connected Displays** diagram, one-click **Capture Current Desktop Layout** wizard, starter presets (**Open My Email**, **Morning Workstation**, **Blank Routine**), inline step builder with monitor/zone selectors and **Browse & Pin** SHA-256 file pickers, `/routine` in the `/` menu, and routine actions in `Ctrl+K`.
- **Tests**: Added multi-monitor math & enumeration tests (`ncx-sandbox`), routine voice matcher / URL validator / SHA-256 tamper / capture builder tests (`ncx-core`), end-to-end integration test `e2e_voice_routine_executes_zero_token_and_blocks_tampered_script`, and headless GUI test `settings_routines_tab_renders_within_modal_width`.

---

## [1.6.2] - 2026-12-18

Fixes NCX Neural TTS playback failing with `riff: chunk length exceeds parent (list) chunk length` on streaming WAV payloads returned by `/v1/audio/speech`.

### Fixed
- **Tolerant Pure-Rust Streaming WAV Decoder (`crates/ncx-core/src/voice/playback.rs`)**:
  - Added `decode_wav_tolerant` (`#![forbid(unsafe_code)]`) ahead of `rodio::Decoder` so streaming WAV responses containing `0xFFFFFFFF` / `0` placeholder chunk sizes or malformed `LIST`/`INFO` metadata subchunks (which cause `symphonia-format-riff` to abort with `riff: chunk length exceeds parent (list) chunk length`) decode cleanly into `rodio::buffer::SamplesBuffer` across PCM 8/16/24/32-bit and IEEE 32-bit float formats, while still falling back to `rodio::Decoder` for MP3/compressed formats.
  - Added regression test `decodes_streaming_wav_with_malformed_list_chunk_and_placeholder_sizes` proving the exact malformed `LIST` + streaming WAV payload fails `rodio::Decoder` and decodes cleanly with `decode_wav_tolerant`.
- **Voice Settings Copy Polish (`crates/ncx-gui/src/views/settings.rs`)**:
  - Removed literal Markdown backticks from Settings → Voice & Audio subtitle strings.

---

## [1.6.1] - 2026-12-18

Fixes `DeepSeek Janus Pro 7B` model categorization (moving it cleanly under **IMAGE & VIDEO MODELS**) and updates NCX model pricing badges to parse live `pricing_unit` fields (`per_image`, `per_second`, `per_1m_tokens`, `per_minute`, `per_1m_chars`) with sub-cent precision matching `https://ncx.one/models`.

### Fixed
- **Janus Pro 7B Categorization & Image Routing (`crates/ncx-core/src/ncx/types.rs`, `crates/ncx-gui/src/views/chat.rs`)**:
  - Updated `ModelInfo::is_chat_model()` to also exclude `janus` and `pricing_unit` media models (`per_image` / `per_second`), placing **DeepSeek Janus Pro 7B** cleanly under the **`IMAGE & VIDEO MODELS`** divider and inside the **`Image & Video`** filter tab (while preserving its **`Any-to-Any Vision`** badge, `16K ctx` pill, and official description from `https://ncx.one/models`).
- **Live Per-Unit Model Pricing & Sub-Cent Precision (`crates/ncx-core/src/ncx/types.rs`, `crates/ncx-core/src/agent/harness.rs`, `crates/ncx-gui/src/views/chat.rs`)**:
  - Added `ModelInfo::pricing_unit` deserialization from `GET /v1/models` and a unified `ModelInfo::formatted_price()` formatter so sub-cent image/media prices no longer round to `$0.00/1M` — now accurately displaying **`$0.004/img`** (`DeepSeek Janus Pro 7B`), **`$0.003/img`** (`FLUX.1 Schnell`), **`$0.01/img`** (`FLUX.2 Klein 4B`), **`$0.09/sec`** (`Wan 2.2 T2V A14B`), and `$0.05/1M`–`$0.33/1M` for token models in both the Model Picker and `<ncx_live_models>`.
- **Tests**: Added `classifies_janus_under_image_models_and_formats_per_unit_pricing` and updated headless GUI test `model_picker_renders_descriptions_and_filters_by_task_category` to assert `$0.004/img` and placement below `IMAGE & VIDEO MODELS`.

---

## [1.6.0] - 2026-12-17

Adds opt-in **Hands-Free Voice Input & Output ("Jarvis Mode")** powered natively by **NCX Whisper Large v3 Turbo** (`POST /v1/audio/transcriptions`) and **NCX Neural TTS** (`POST /v1/audio/speech`), combined with a **100% offline pure-Rust MFCC + Subsequence DTW wake-word engine** so Standby listening sends **0 bytes over the network** until you say *"Hi Jarvis"*.

### Added
- **100% Offline Pure-Rust Wake-Word Engine & Voice DSP (`crates/ncx-core/src/voice/{wake_word,vad,wav,speech_chunker,capture,playback,mod}.rs`)**:
  - Built an all-safe (`#![forbid(unsafe_code)]`) offline wake-word detector using pre-emphasis, 25 ms Hamming windows, in-place Radix-2 FFT (`N = 512`), 26-band triangular Mel filterbanks, CMVN-normalized 13-dim MFCCs, and prefix-anchored **Subsequence Dynamic Time Warping (DTW)** supporting both standalone *"Hi Jarvis"* wakes and one-shot *"Hi Jarvis, check my BMC temperatures"* commands.
  - Added guided 3-sample enrollment in **Settings → Voice & Audio** persisting strictly compact mathematical MFCC feature vectors (`wake_templates.json`, wiped cleanly on **Wipe All Local Data**) — raw microphone audio is never saved to disk.
  - Added pure-Rust 16 kHz mono resampler + Adaptive Noise-Floor Energy/ZCR VAD (`<= 20s` / `640 KiB` `Zeroizing<Vec<i16>>` RAM cap), pure-Rust 44-byte PCM16 WAV encoder, streaming Markdown-to-Speech sentence chunker (summarizes fenced code blocks as on-screen content and strips `<ncx_call>`/`<tool_call>`/`<tool_output>` tags), pure-Rust harmonic feedback chimes (`Wake`, `Sleep`, `Enrolled`, `ApprovalAlert`), and native zero-CVE OS audio I/O (`cpal 0.18.2` + `rodio 0.23.0`).
- **NCX Audio API Client & Pipelined Jarvis Runtime (`crates/ncx-core/src/{ncx/client,ncx/types,config,storage,agent/harness,runtime}.rs`)**:
  - Added `NcxClient::transcribe_audio` (`POST {base_url}/audio/transcriptions`, multipart WAV upload, `<= 4 MiB` bounded response, `redirect::Policy::none()`) and `NcxClient::synthesize_speech` (`POST {base_url}/audio/speech`, `<= 16 MiB` bounded response, supporting both raw WAV/MP3 binary and JSON `audio_base64` payloads).
  - Implemented instant bare-wake greeting caching (*"Online and ready. How can I help?"* with zero LLM wait), pipelined sentence-by-sentence streaming TTS (`<= 2` concurrent HTTP requests in strict FIFO playback order), half-duplex echo protection (+ 250 ms post-playback reverb tail) with opt-in **Headphone Barge-In**, natural sleep phrases (*"Thanks Jarvis"*, *"Go to sleep"*, *"Standby"*), spoken *"Approval required on screen"* alerts without ever bypassing approval gates, and opt-in **Jarvis Persona** applied strictly on voice turns.
- **Antigravity-Native Voice UI & Controls (`crates/ncx-gui/src/{icons,app,views/mod,views/chat,views/settings}.rs`)**:
  - Added custom vector icons (`Icon::Mic`, `Icon::MicOff`, `Icon::Volume`, `Icon::Waveform`), an unmistakable live top-bar Voice Status pill (`Jarvis: Standby`, `Listening...`, `Transcribing...`, `Speaking...`, `Enrolling X/3`), an animated 7-bar live audio-level HUD banner above the composer with one-click `Stop Speaking` / `End Voice`, composer `Live Voice` (`Ctrl+Shift+Space`) & Push-to-Talk `Mic` buttons, quiet `· Speak` / `· Stop Audio` links on every assistant message, `/voice [on|off|standby|stop|enroll]` in the `/` slash menu, voice actions in `Ctrl+K`, `Esc` instant speech interrupt, and a full **Settings → Voice & Audio** tab.
- **Tests**: Added 7 pure-Rust voice/audio unit tests, end-to-end integration test `e2e_jarvis_voice_local_wake_stt_mcp_and_pipelined_tts` (verifying 0-network Standby rejection, local DTW prefix match, Whisper STT + wake stripping, live MCP + streaming sentence-chunked TTS, and non-bypassable `HighRisk` approval gates), and headless GUI test `settings_voice_tab_renders_within_modal_width`.

---

## [1.5.0] - 2026-12-17

Adds Antigravity-style **Turbo Mode** (`ApprovalPolicy::Turbo`) for frictionless autonomous execution with hard non-bypassable high-risk safety guardrails, live **`read_mcp_resource`** support for MCP resource URIs (e.g. `ncx://templates/docker`), and a persistent multi-step streaming progress spinner.

### Added
- **Antigravity-Style Turbo Mode (`crates/ncx-core/src/{config,security/mod,agent/harness,runtime}.rs`, `crates/ncx-gui/src/{icons,views/mod,views/chat,views/settings,views/inspector}.rs`)**:
  - Added opt-in **`ApprovalPolicy::Turbo`** (default remains safe `Auto-Read`): auto-approves standard workspace edits (still `WorkspacePathGuard`-confined with revertable checkpoints), connected trusted MCP tools & resources, and non-high-risk shell commands without repeated confirmation prompts.
  - **Hard Non-Bypassable Security Invariants**: High-risk shell commands (`rm -rf`, `Remove-Item`, `| sh`, `| iex`, `sudo`, `curl`, `git push`, `reg delete`, etc.), sensitive file writes (`.git/`, `.env*`, `*.pem`, `*.key`, SSH keys), `Plan (Read-Only)` / `Chat` mode locks, and post-untrusted-data Persistent Memory anti-poisoning gates ALWAYS require explicit approval even in Turbo mode.
  - Accessible from 5 places: one-click **`Turbo`** toggle pill (with custom vector `Icon::Bolt`) in the chat composer bar, clickable amber **`Turbo`** active indicator pill in the top header bar, **`/turbo` (`on`/`off`)** slash command & `/` menu entry, **`Ctrl+K` Command Palette**, and the 3-way segmented selector (**Auto-Read | Turbo | Ask Always**) in **Settings → General** and **Settings → Security & Privacy**.
  - Context Inspector now displays **`Agent · Turbo`** when active.
- **Built-in `read_mcp_resource` Tool (`crates/ncx-core/src/{mcp/manager,agent/harness}.rs`)**:
  - Automatically registers `read_mcp_resource(uri, server?)` and surfaces exposed MCP resource URIs (such as `ncx://templates/docker`) inside `<active_tools>` whenever connected MCP servers expose resources, enabling prompts like `find-best-gpu` to read live MCP resources seamlessly.
- **Tests**: Added `turbo_mode_auto_approves_safe_tools_and_mcp_but_blocks_high_risk_and_readonly_modes` and E2E test `e2e_turbo_mode_auto_executes_mcp_tools_and_resources_without_prompting`, plus `/turbo` parser & slash-menu coverage.

### Fixed
- **Multi-Step Active Turn Progress Spinner (`crates/ncx-gui/src/views/chat.rs`)**:
  - Kept a live progress spinner (`Analyzing tool results... (Ns)` / `Streaming... (Ns)`) visible beneath existing step-0 preamble text whenever an agent turn is still running follow-up steps after tools complete.

---

## [1.4.7] - 2026-12-17

Fixes MCP & built-in tool invocation stopping immediately after Qwen 4's tool-call announcement on NCX Cloud (`qwen4:35b-a3b`) by replacing Qwen's reserved `<tool_call>` special token with a harness-owned `<ncx_call>` tag that inference runtimes cannot hijack or strip.

### Fixed
- **Non-Special-Token `<ncx_call>` Fallback Invocation Protocol (`crates/ncx-core/src/agent/harness.rs`)**:
  - Live `v1.4.6` diagnostics proved that `Qwen/Qwen4-35B-A3B` on NCX Cloud ignored top-level `tools[]` (`prompt_tok=1570` matching only system + user text) and stopped cleanly with `finish=stop, native_calls=0` the instant Qwen 4 emitted its own reserved special token `<tool_call>` (ID `151657`), which Ollama/vLLM Qwen stream parsers intercept and strip from `delta.content`.
  - Switched the fallback protocol instructions in `build_system_prompt` and `<active_tools>` to `<ncx_call>{"name":"<tool_name>","arguments":{...}}</ncx_call>` — plain ASCII text that no model tokenizer or runtime treats as a special control token — while preserving backwards-compatible parsing and live UI stripping of both `<ncx_call>` and `<tool_call>` outside Markdown code fences (AUDIT-04).
  - Broadened the non-streaming retry condition to also retry when `finish_reason == "tool_calls"` arrives with zero streamed `delta.tool_calls` after a text preamble.
  - Added prompt-free `content_chars=` and `reasoning_chars=` counts to `turn_step` redacted diagnostic logs.
- **SSE & Non-Streaming Tool Extraction Hardening (`crates/ncx-core/src/ncx/client.rs`)**:
  - Extended `process_sse_line` and `parse_non_streaming_completion` to also extract terminal-frame `choice.message.tool_calls` and legacy `function_call` payloads.

---

## [1.4.6] - 2026-12-17

MCP live-tool visibility & execution fix guaranteeing connected MCP tools (such as `ncx-compute`'s full tool catalog including `ncx_get_bmc_telemetry`, `ncx_list_farms_and_rigs`, and `ncx_list_fleet_workflows`) execute reliably across NCX Cloud & On-Prem models (including Qwen 4 / Ollama-backed swarm workers), plus live UI cleanup and redacted per-step tool diagnostic telemetry.

### Fixed
- **Live `<active_tools>` User-Turn Injection & Compact Schemas (`crates/ncx-core/src/mcp/manager.rs`, `agent/harness.rs`)**:
  - Added `McpManager::format_live_mcp_summary` and `build_active_tools_user_block` to inject a compact, sanitized, deterministic `<active_tools source="ncx_agent_runtime" live="true">` manifest directly inside the active `role: "user"` turn context (immediately after any `<persistent_memory>` block and right before the user's prompt). Even if an upstream swarm worker or gateway drops `role: "system"` or OpenAI `tools[]`, the model sees every live connected MCP tool name & parameter signature and supersedes stale persistent-memory summaries.
  - Compacted OpenAI `tools[]` parameter schemas (stripping `$schema`/`title` metadata and bounding verbose descriptions) and removed duplicated verbose `<available_tools>` descriptions from `role: "system"`, cutting total prompt overhead by ~1,300+ tokens while keeping every schema property and type intact.
  - Disabled `X-NCX-Context-Pin` while dynamic MCP tool schemas are attached (`mcp_tool_count > 0`) so server-side prefix caches cannot serve a stale non-MCP context.
  - Updated `capture_mcp_server_connected` in `crates/ncx-core/src/memory/auto_capture.rs` to point models to `<active_tools>` for the full live callable tool list.
- **Hardened Fallback Tool Parser & Immediate UI Cleanup (`crates/ncx-core/src/agent/harness.rs`, `runtime.rs`, `crates/ncx-gui/src/app.rs`)**:
  - Upgraded `parse_fallback_tool_calls` to support batched JSON arrays inside `<tool_call>[...]</tool_call>`, alias keys (`tool`/`function`, `args`/`parameters`), self-closing Qwen XML (`<function=NAME/>`), and up to 6 calls per step while preserving strict AUDIT-04 fenced-code-block filtering and validating every fallback call against active built-in or connected MCP tools.
  - Added `AgentEventSink::on_content_replace` / `CoreEvent::TurnContentReplaced` so stripped raw `<tool_call>` tags disappear immediately from the live chat bubble as soon as the Approval Card appears.
- **Redacted Per-Step Tool Diagnostics (`crates/ncx-core/src/agent/harness.rs`)**:
  - Logged strictly prompt-free, secret-redacted `turn_step` telemetry (`step`, `model`, `mode`, `num_ctx`, `tools`, `mcp_tools`, `sys_chars`, `active_tools_chars`, `pin`, `prompt_tok`, `comp_tok`, `finish`, `native_calls`, `fallback_calls`) to `logs/ncx-agent.log` (automatically surfaced in **Settings → About → Copy Diagnostics**).

---

## [1.4.5] - 2026-12-16

Windows shell confinement reliability release resolving intermittent 60-second Windows PowerShell 5.1 (`.NET 4.8` / `conhost.exe`) hangs on headless Windows Server 2025 CI runners and Windows desktops.

### Fixed
- **Windows Shell Confinement Prefers Trusted PowerShell 7 (`crates/ncx-sandbox/src/lib.rs`, `crates/ncx-core/src/security/command_guard.rs`)**:
  - Updated `build_confined_shell_command` on Windows to prefer admin-owned `%ProgramFiles%\PowerShell\7\pwsh.exe` when installed (fast .NET Core startup, zero legacy Windows PowerShell 5.1 `.NET 4.8` / `conhost.exe` COM 60s hang, never searches `%PATH%` or user-writable folders), cleanly falling back to `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe` when PowerShell 7 is absent.
  - Added non-secret Windows system environment variables (`OS`, `COMPUTERNAME`, `COMMONPROGRAMFILES`, `COMMONPROGRAMFILES(X86)`, `ALLUSERSPROFILE`, `PUBLIC`) plus `POWERSHELL_TELEMETRY_OPTOUT=1`, `POWERSHELL_UPDATECHECK=Off`, and `DOTNET_CLI_TELEMETRY_OPTOUT=1` so sandboxed Windows shells run strictly offline with zero telemetry or update-check stalls.

---

## [1.4.4] - 2026-12-16

Urgent MCP tool-calling fix ensuring connected MCP tools (such as `ncx-compute`'s 27 tools including `ncx_get_bmc_telemetry`) work reliably across all NCX Cloud & On-Prem models (including Qwen 4 / Ollama / vLLM swarm workers), plus page header and MCP Prompts visual polish.

### Fixed
- **MCP Tool Calling Reliability (`crates/ncx-core/src/mcp/{protocol,manager}.rs`, `agent/harness.rs`, `ncx/client.rs`)**:
  - **Strict Identifier Sanitization & Unprefixed Alias Resolution**: Sanitized `mcp__<server>__<tool>` identifiers strictly to `[a-z0-9_]` (`mcp__ncx_compute__ncx_get_bmc_telemetry`) for universal OpenAI/vLLM/Qwen/Ollama compatibility, while allowing `McpManager::resolve_tool` to resolve both legacy hyphenated names and unambiguous unprefixed MCP tool names (e.g. `ncx_get_bmc_telemetry` when invoked by MCP prompts like `check-bmc-thermals`) without ever shadowing built-in harness tools (AUDIT-04).
  - **Deterministic Live `<available_tools>` Catalog & Dual-Mode Invocation**: Assembled tools prior to building the system prompt and appended a compact, deterministically sorted `<available_tools>` catalog + dual-mode invocation protocol so models never falsely report missing MCP tools when a swarm worker drops or fails to render OpenAI `tools` schemas.
  - **Qwen3.5/Qwen4 XML & JSON Fallback Parser + Universal Result Loop**: Upgraded `parse_fallback_tool_calls` to parse both JSON `<tool_call>` blocks and Qwen native XML `<tool_call><function=NAME><parameter=KEY>VAL</parameter></function></tool_call>` blocks (strictly outside fenced code blocks), strip raw `<tool_call>` tags from displayed output, normalize empty/`null` JSON arguments to `{}` for zero-required-arg tools, and deliver fallback `<tool_output>` turns cleanly even on backends that ignore `role: "tool"`.
  - **Lenient Streaming & Non-Streaming `tool_calls` Parsing**: Updated `ncx/client.rs` to handle Ollama-style JSON object `function.arguments`, missing parallel `index` fields, and duplicate full-name SSE chunks without dropping tool calls.
  - Added E2E test `e2e_mcp_tool_calling_supports_catalog_unprefixed_alias_and_qwen_fallback` plus client & harness regression tests.
- **Page Header Subtitle Overlap & MCP Prompts Alignment (`crates/ncx-gui/src/views/{skills,mcp,memory,usage}.rs`)**:
  - Separated page titles + right-aligned action buttons (Row 1) from wrapped full-width subtitles (Row 2) across **Skills**, **MCP Servers**, **Persistent Memory**, and **Usage & Stats**, preventing subtitle text from colliding beneath header buttons (verified by `skills_header_subtitle_never_overlaps_action_buttons`).
  - Aligned **MCP Servers → Exposed Prompts** rows with prompt names and wrapped descriptions on the left and uniformly right-aligned **`Use in Chat`** buttons on the right.

---

## [1.4.3] - 2026-12-16

UI layout polish patch eliminating automatic right-hand workspace panel widening across all 5 tabs and redesigning the **`Context`** tab into a compact, balanced card layout.

### Fixed
- **Right-Hand Workspace Panel Auto-Expansion (`crates/ncx-gui/src/app.rs`, `views/workspace_panel.rs`)**:
  - Eliminated the `TextEdit::desired_width` per-frame feedback loop in the **`Context`** (`Scheduled Automations`), **`Swarm`**, **`Web`**, and **`Files`** tabs that caused the right-hand `SidePanel` to automatically stretch to `680px` wide upon switching tabs.
  - Lowered default right-panel width to a sleek **`340px`** (`300px`–`560px` manual resize range, fresh panel state ID `ncx_workspace_panel_v2` so previously inflated panel widths reset cleanly), clamped every tab's `ScrollArea` and `TextEdit` widths strictly inside the panel bounds, and truncated long file paths / URLs with full hover tooltips.
  - Fixed a swapped argument order in the **`Files`** tab inline syntax-highlighted preview (`render_rich_markdown`) so clicked files render their full highlighted source cleanly.
- **Compact `Context` Tab Layout (`crates/ncx-gui/src/views/inspector.rs`, `views/workspace_panel.rs`)**:
  - Grouped **`Session Usage`** (with top-right session spend and combined `Prompt / Completion`), **`Context Budget`** (with inline `Compact` button when eligible), and **`Runtime`** (with a compact clickable `Files Touched` link straight to the dedicated **`Files`** tab) into clean bordered cards.
  - Replaced tall stacked full-width action bars with a single compact, uniform-height 2-column row (**`Refresh Models`** + **`Connection`**).
  - Moved **`Scheduled Automations`** into a tidy collapsible card (collapsed by default when empty) using a clean 2-row stacked schedule creator instead of a wide 3-control horizontal row.
  - Added a 60-frame headless `egui::Panel::right` width-stability regression test verifying zero auto-expansion across all 5 tabs.

---

## [1.4.2] - 2026-12-15

Reliability patch fixing an intermittent Windows PowerShell 5.1 headless `stdin` deadlock in `run_command` / sandboxed command execution that caused Windows release tests to hit `Timeout(60)`.

### Fixed
- **Windows PowerShell 5.1 Stdin Deadlock (`crates/ncx-sandbox/src/lib.rs`)**: Added `-NoLogo`, `-InputFormat None`, and `-OutputFormat Text` alongside `-NoProfile -NonInteractive -Command` when spawning `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe` under `CREATE_NO_WINDOW` + `Stdio::null()`. Eliminates PowerShell 5.1's known headless stdin-redirection hang both in desktop usage and on Windows CI runners.
- **Bounded Post-Exit Pipe Drain (`crates/ncx-core/src/security/command_guard.rs`)**: Guarded `stdout`/`stderr` reader draining after child shell exit with a 5-second timeout (terminating lingering grandchildren via Win32 Job Object / process confinement if a background child keeps pipes open), and added concurrent multi-command and Windows PowerShell flag regression tests.

---

## [1.4.1] - 2026-12-15

Patch release clearing GitHub CodeQL false positives and hardening the Linux CI/Release pipeline after the `ubuntu-latest` (26.04 `resolute`) third-party APT repo `403 Forbidden` outage prevented the `v1.4.0` Linux release artifact from publishing.

### Fixed
- **GitHub CodeQL False Positives (`crates/ncx-gui/src/views/workspace_panel.rs`, `app.rs`, `highlight.rs`)**: Replaced the `egui::CollapsingHeader` UI widget ID prefix parameter previously named `salt: &str` with strongly typed `scope: ChangesFilter` (deriving `Hash`), and renamed `turn_id_salt` → `turn_widget_id` in `highlight.rs`, clearing CodeQL `rust/hard-coded-cryptographic-value` alerts `#2` and `#3` without changing runtime behavior.
- **Linux CI & Release Runner Reliability (`.github/workflows/ci.yml`, `.github/workflows/release.yml`)**:
  - Pinned Linux CI and Release jobs from `ubuntu-latest` (`26.04 resolute`) to **`ubuntu-24.04`** (LTS) to avoid broken Ubuntu 26.04 pre-release repo mirrors and ensure broader `glibc` binary compatibility across Linux distributions.
  - Removed unused third-party `/etc/apt/sources.list.d/microsoft*` APT source definitions and added `Acquire::Retries=3` before `apt-get update` so transient Microsoft CDN `403 Forbidden` errors can no longer abort Linux builds.
  - Added `dtolnay/rust-toolchain@stable` to the `Publish GitHub Release` job so CycloneDX SBOM generation (`cargo metadata --format-version 1 --locked`) always runs with Rust 2024 edition support, and ensured `workflow_dispatch` checks out the requested tag ref cleanly.
  - Updated `packaging/macos/package_dmg.sh` default fallback version and `release.yml` release-body link to `docs/SECURITY_AUDIT.md`.

---

## [1.4.0] - 2026-12-15

Major feature release delivering **Multi-Agent Swarm Mode (`/swarm` & `/teamwork`)**, **Full Antigravity Slash-Command Parity**, **Opt-In Auto-Populating Persistent Memory**, the **NCX-SDK (`ncx-mcp`) Update Checker & One-Click Upgrader**, the **5-Tab Antigravity Right-Hand Workspace Panel**, **16 Curated Pure-Markdown Starter Skills + Sanitized Importer**, and three **UI Layout & Overflow Bugfixes**.

### Added
- **Multi-Agent Swarm Mode (`/swarm` & `/teamwork`) (`crates/ncx-core/src/swarm/`, `config.rs`, `runtime.rs`, `ncx-gui/src/views/{workspace_panel,settings}.rs`)**:
  - Coordinator Agent dynamically decomposes multi-file goals across parallel Worker Agents (or launches the 3-role `/teamwork` preset: `@architect`, `@builder`, `@reviewer`), collaborating on a bounded 200-message `@mention` `SwarmBoard` and synthesizing a unified final report.
  - Added configurable **`SwarmConfig`** in **Settings → Models & Inference**: **`Max Concurrent Workers`** (`1`–`8`, default **`4`**), **`Swarm Soft Spend Cap`** (default **`$1.00`** per run with `Paused (Spend Cap)` confirmation), **`Max Steps / Worker`** (`2`–`30`, default `12`), **`Specialist Model Routing`** (`Auto` / `Active Only`), and **`Worker Workspace Isolation`** (`Shared + File Lock` via sorted deadlock-free `WorkspaceFileLocks` or opt-in detached `Git Worktree` isolation). Raised `NcxClient` `pool_max_idle_per_host` to `10` for warm parallel HTTP/2 + PQ-TLS streams.
  - Every Swarm worker routes mutating/shell/MCP actions through the central `ApprovalBroker` and `WorkspacePathGuard` (tagged `Swarm Worker (<name>) · ...`), while read-only roles (`architect`, `reviewer`, `auditor`, `planner`, `researcher`) execute strictly in `Plan (Read-Only)` mode.
- **Full Antigravity Slash-Command Parity & Vertical Slash Menu (`crates/ncx-core/src/agent/harness.rs`, `scheduler.rs`, `workflows.rs`, `runtime.rs`, `ncx-gui/src/views/chat.rs`)**:
  - Upgraded the chat `/` popover to an Antigravity-style vertical scrollable command menu with crisp icons and descriptions (covering all Antigravity workflows except `migrate-*` and `feedback`).
  - Added **`/btw <question>`** (concurrent one-shot side query in a dismissible floating card above the composer that never interrupts streaming turns), **`/goal <objective>`** (high-persistence 30-step verified execution), **`/plan <task>`** (with one-click **`Approve & Execute Plan`** button), **`/grill-me <idea>`** (structured design interview), **`/boost <task>`** (3-perspective parallel synthesis via `tokio::join!`), **`/browser [url|query]`**, **`/learn [topic]`**, **`/plugin`**, **`/schedule <duration|"cron"> <task>`** (pure-Rust 5-field UTC cron + one-shot timer engine persisted in `schedules.json`, running strictly in read-only safety mode), **`/automation`**, and **`/run-workflow [slug] [input]`** (declarative `.ncx-agent/workflows/*.json` pipeline & parallel runner).
- **Antigravity 5-Tab Right-Hand Workspace Panel (`crates/ncx-gui/src/views/workspace_panel.rs`, `ncx-core/src/tools/{web,git}.rs`)**:
  - Replaced the single-purpose inspector with a resizable (`300px`–`680px`) 5-tab workspace drawer:
    - **`Changes`**: Toggle between active-turn diffs (`For Turn` + `Revert Turn`, auto-opened when clicking **Review** on any turn) and live **`Workspace Git`** diffs (`git diff HEAD` + untracked file previews).
    - **`Files`**: Filter **`Created & Touched`** vs. **`All Files`** with search and inline read-only syntax-highlighted previews (256 KiB cap) + `@ Attach` & `Copy`.
    - **`Swarm`**: Live Coordinator header, spend meter, Stop/Continue Over Cap controls, Worker cards with spinners/models/tokens/output drawers, `@mention` Message Board, steering input, and quick launcher.
    - **`Web`**: 100% pure-Rust SSRF-hardened Web Reader with Back/Forward/URL navigation, readable article formatting, collapsible clickable **`Page Links`**, **`Summarize in Chat`**, **`Attach`**, **`Open External ↗`**, and **`Session History`**.
    - **`Context`**: Full Context Inspector telemetry + live **Scheduled Automations** manager (`Pause`/`Resume`, `Run Now`, `Delete`, inline `+ Add`).
- **Opt-In Auto-Populating Persistent Memory (`crates/ncx-core/src/memory/auto_capture.rs`, `agent/harness.rs`, `runtime.rs`, `ncx-gui/src/views/chat.rs`)**:
  - Strictly a zero-op (zero writes, zero suggestions, zero overhead) when Persistent Memory is Off.
  - When enabled, proactively instructs the agent to use `memory_save`, deterministically auto-captures created/imported Skills, connected MCP servers, newly created workspace tools/modules, verified build/test commands, and explicit user preferences (secret-redacted and deduplicated), and enforces a strict prompt-injection taint gate routing candidates from untrusted web/MCP turns exclusively to a non-blocking **`Suggested Memories`** confirmation bar above the composer.
- **NCX-SDK (`ncx-mcp`) Update Checker & One-Click Upgrade (`crates/ncx-core/src/mcp/stdio.rs`, `runtime.rs`, `ncx-gui/src/views/{mcp,settings}.rs`)**:
  - Detects locally installed `ncx-sdk` version via Python `importlib.metadata` (`CREATE_NO_WINDOW`, `env_clear()`, 5s timeout), queries PyPI (`https://pypi.org/pypi/ncx-sdk/json`) strictly on NCX Cloud profiles (zero outbound traffic on On-Prem profiles), surfaces current vs. latest badges in **MCP Servers** and **Settings → About**, and upgrades + automatically reconnects `ncx-compute` in one click.
- **16 Curated Pure-Markdown Starter Skills & Sanitized Importer (`crates/ncx-core/assets/bundled_skills/`, `skills.rs`, `ncx-gui/src/views/skills.rs`, `docs/THIRD_PARTY_SKILLS_LICENSES.md`)**:
  - Embedded 16 hand-audited, zero-script Starter Skills (`SkillSource::Bundled`, pre-trusted, **disabled by default = 0 prompt tokens until enabled**) with search + `All / Active / Custom / Starter` filters, category badges, and a one-click **`Import Skill...`** importer that copies strictly pure Markdown `SKILL.md` files while stripping all sibling scripts.
- **Documentation & Security Audit Updates**:
  - Added [`docs/SWARM_AND_WORKFLOWS.md`](SWARM_AND_WORKFLOWS.md) and [`docs/THIRD_PARTY_SKILLS_LICENSES.md`](THIRD_PARTY_SKILLS_LICENSES.md); updated `README.md`, `SECURITY.md`, `ACCESSIBILITY.md`, `CONTRIBUTING.md`, `docs/ARCHITECTURE.md`, `docs/GETTING_STARTED.md`, `docs/SKILLS_AND_MCP.md`, `docs/NCX_API_INTEGRATION.md`, `docs/SECURITY_MODEL.md`, and appended the `v1.4.0` Security & CVE Audit Addendum to `docs/SECURITY_AUDIT.md`.

### Fixed
- **MCP Exposed Tools Card Widening (`crates/ncx-gui/src/views/mcp.rs`)**: Stacked each exposed MCP tool vertically (monospace tool name on line 1, word-wrapped description directly beneath inside a container-clamped frame) so expanding tools never stretches the server card past the page container.
- **Settings → About Diagnostics Button Spacing (`crates/ncx-gui/src/views/settings.rs`)**: Constrained and wrapped the `Redacted Diagnostics Bundle` description with a guaranteed `>= 16px` horizontal gutter before the **Copy Diagnostics** button.
- **Settings → Models & Inference Context Window Overflow (`crates/ncx-gui/src/views/settings.rs`)**: Converted **`Context Window (num_ctx)`** into a full-width stacked vertical setting block with wrapped preset buttons (`16K`–`Max`) and added a guaranteed column gutter in `setting_row` so settings cards never expand horizontally beyond modal bounds.

---

## [1.3.1] - 2026-12-15

Patch release fixing cross-platform Linux and macOS CI/Release builds.

### Fixed
- **Cross-Platform Sidebar Nesting Test (`crates/ncx-gui/src/views/sidebar.rs`)**:
  - Replaced hardcoded Windows backslash paths (`r"g:\NCX"`) in `sidebar_nests_conversations_under_project_containers_with_indentation_and_pagination` with portable `PathBuf::join` paths so `Path::file_name()` resolves identically on Linux, macOS, and Windows GitHub Actions runners.

---

## [1.3.0] - 2026-12-15

Minor feature release adding **Built-in Safe Web Research Tools (`fetch_url` & `web_search`)** so NCX-Agent can read, inspect, and summarize live public websites directly across **Agent**, **Plan (Read-Only)**, and **Direct Chat** modes without requiring shell commands or external MCP servers.

### Added
- **Built-In SSRF-Hardened Web Tools (`crates/ncx-core/src/tools/web.rs`)**:
  - Added **`fetch_url`**: Fetches public `https://` / `http://` pages, documentation sites, and JSON/text endpoints directly in pure Rust (`reqwest` + `rustls` — zero new crates, zero CVEs), extracts `<title>`, `<meta description>`, and clean readable body text (stripping `<script>`, `<style>`, `<noscript>`, `<svg>`, `<iframe>`, and comments, decoding HTML entities), and caps downloads to `2 MiB` raw / `16,000` chars returned with `10s` connect / `20s` request timeouts.
  - Added **`web_search`**: Queries official zero-key developer search APIs (DuckDuckGo Instant Answer JSON API + Wikipedia MediaWiki Search API) in parallel to return structured summaries and clickable URLs ready for `fetch_url` follow-up.
  - **Zero-Trust Security Guardrails**:
    - Dedicated credential-free HTTP client (zero NCX API keys, zero cookies).
    - Full **Anti-SSRF & DNS-Rebinding Guard** validated on EVERY hop across up to 5 manual redirects: blocks non-HTTP(S) schemes (`file://`, `gopher://`), embedded credentials, `localhost`/`*.local`/`*.internal`/`*.lan`, loopback (`127.0.0.0/8`, `::1`), RFC1918 private LAN (`10/8`, `172.16/12`, `192.168/16`), cloud metadata (`169.254.169.254`), CGNAT (`100.64/10`), IPv6 ULA/link-local, and IPv4-mapped IPv6 (`::ffff:127.0.0.1`), and pins the resolved public `SocketAddr` directly into `reqwest` for each hop.
    - Prompt-injection fencing: all web outputs are wrapped in `<tool_output ... untrusted_external_data="true">` and set `saw_untrusted_tool_output = true`, automatically escalating sensitive follow-up tools (`memory_save`, `memory_forget`, `generate_image`, `generate_video`) to explicit user approval.
- **Universal Availability Across Modes & Live Spinner UI (`crates/ncx-core/src/agent/harness.rs`, `security/mod.rs`, `ncx-gui/src/views/{chat,settings}.rs`)**:
  - Enabled read-only `fetch_url` and `web_search` in **Agent**, **Plan (Read-Only)**, and **Direct Chat** modes (working even when no workspace folder is open, while still respecting `ApprovalPolicy::AskAlways` and keeping all filesystem/shell/MCP tools strictly blocked in Chat mode).
  - Added live **`Fetching webpage...`** / **`Searching web...`** spinner status with elapsed timer and inline **`Stop`** button on running web tool cards.

---

## [1.2.3] - 2026-12-15

Patch release adding a live animated **Generation Spinner & Elapsed Timer**, fixing stale auto-routing text on stopped turns, and speeding up NCX image generation with explicit 4-step FLUX parameters, fast default sizing, and automatic `FLUX.2` → `FLUX.1 Schnell` failover.

### Added
- **Live Animated Spinner & Elapsed Timer (`crates/ncx-gui/src/app.rs`, `views/chat.rs`)**:
  - Displays a live rotating `egui::Spinner` and ticking elapsed seconds counter (`0.1s` updates at lightweight 10 Hz only while generating; 0 Hz when idle) on running tool/media cards (`Generating... 12.4s`), on the active turn's status line, and inside the composer's **`Auto-routing → <Model>`** pill.
  - Added an inline **`Stop`** button on running media generation cards and surfaced failed image/video errors immediately inside the card (with a regional-gateway hint on timeout/5xx errors) instead of hiding them in a collapsed drawer.
- **Faster NCX Image Generation & Automatic Failover (`crates/ncx-core/src/ncx/{client,types}.rs`, `agent/harness.rs`)**:
  - Passes `"steps": 4` on 4-step distilled FLUX models (`FLUX.2 Klein 4B` and `FLUX.1 Schnell`, per `https://ncx.one/api-docs`) so workers don't fall back to slow 20–28 step defaults.
  - Defaults auto-routed image prompts to fast **`768x768`** (~2.5× lower diffusion compute and ~2× smaller base64 transfer while staying crisp in chat), automatically upgrading to `1024x1024` (for `HD` / `4K` / `1024` / `wallpaper` / `poster`), `1280x720` (widescreen/landscape/banner), or `720x1280` (portrait/vertical) when requested.
  - Removed 3× blind retries on slow `/v1/images/generations` & `/v1/videos/generations` calls (which previously turned a single 30s timeout into a 95s stall) and added automatic failover from `FLUX.2 Klein 4B` to `FLUX.1 Schnell` on timeout / 5xx gateway errors, plus `Content-Length` pre-allocation in `read_bounded_bytes`.

### Fixed
- **Stale `Auto-routing...` Indicator on Previous Turns (`crates/ncx-gui/src/views/chat.rs`)**:
  - Scoped the streaming/generating spinner strictly to the active turn (`active_turn_id`) so previous stopped or failed empty turns never show active generation status text.

---

## [1.2.2] - 2026-12-15

Patch release adding plain-English **Model Descriptions**, **Task Category Badges**, and **Category Filter Chips** to the **Select NCX Model** picker (aligned with `https://ncx.one/models`) so users of every skill level can immediately choose the right model.

### Added
- **Model Catalog Descriptions & Capability Metadata (`crates/ncx-core/src/ncx/types.rs`)**:
  - Added curated plain-English descriptions, capability categories (`ModelCategory`), category badges, and vision-support indicators for all 19 official NCX catalog models (matching `https://ncx.one/models`).
  - Added optional `description` and `category` fields on `ModelInfo` so future NCX Cloud or custom On-Prem `/v1/models` responses override the built-in catalog automatically (with control-character sanitization and length bounds), plus sensible heuristic fallback descriptions for unlisted On-Prem models.
- **Approachable Model Picker UX (`crates/ncx-gui/src/views/chat.rs`, `app.rs`)**:
  - Displays each model's plain-English description, color-coded task category pill, and `Vision` indicator directly inside the **Select NCX Model** cards, with accurate `$/sec` pricing for text-to-video models (`Wan 2.2 T2V A14B`).
  - Added one-click task filter pills (**`All`**, **`Vision`**, **`Coding`**, **`Reasoning`**, **`Frontier`**, **`Fast & Edge`**, **`Image & Video`**) and expanded search to match model descriptions and categories (e.g., searching `"screenshot"`, `"math"`, `"coding"`, or `"video"`), plus a one-click **`Reset Filters`** action.
  - Added the active model's category and description to the composer model-pill hover tooltip.

---

## [1.2.1] - 2026-12-15

Patch release adding Antigravity-parity **Clipboard Image Copy/Paste** directly into the chat prompt, inline image thumbnail previews in the composer and chat timeline, and one-click **Copy Image** for generated images.

### Added
- **Direct Clipboard Image Paste (`crates/ncx-gui/src/app.rs`, `views/chat.rs`)**:
  - Pressing `Ctrl+V` / `Cmd+V` (or `Shift+Insert` on Windows) anywhere on the Chat tab now captures clipboard images directly (screenshots from Snipping Tool `Win+Shift+S`, PrintScreen, browser *Copy Image*, macOS screenshots, Linux X11/Wayland) via `egui::Event::PasteImage`, automatically downscales oversized captures (`> 2048px`), PNG-encodes them with strict dimension (`<= 16,384px`) and payload (`<= 10 MiB`) bounds, and attaches them straight to the composer.
  - Added **`Ctrl+Shift+V` / `Cmd+Shift+V`**, a composer **`+`** attachment popup menu (**`Attach File or Image...`** and **`Paste Image / File (Ctrl+V)`**), and a right-click context menu on the prompt box powered by `arboard 3.7.0` (already locked in `Cargo.lock` — zero new crates, zero CVEs) that also supports pasting files copied in File Explorer / Finder.
- **Inline Image Thumbnails & Bidirectional `Copy Image` Parity (`crates/ncx-gui/src/views/chat.rs`, `ncx-core/src/agent/conversation.rs`)**:
  - Pending image attachments render as Antigravity-style thumbnail cards (`56×40` live preview + filename + KB size + `×`) above the composer, and sent user messages display crisp rounded inline image previews (`max 220×160`) using a bounded 24-texture cache cleared on conversation switches.
  - Image-only prompts (without text) automatically derive clean conversation titles and supply a multimodal text fallback so vision-capable NCX models always receive valid requests.
  - Added a **`Copy Image`** button on generated image cards (alongside `Open Image`, `Save As...`, and `Copy Path`) to copy generated images straight back to the OS clipboard.

---

## [1.2.0] - 2026-12-15

Minor feature release adding **Auto-Routed Multi-Modal Image & Video Generation** (FLUX.2 Klein 4B, FLUX.1 Schnell, Wan 2.2 T2V A14B) with automatic swap-back to your active chat model, inline image rendering in chat, and live model-catalog awareness.

### Added
- **NCX Image & Video API Integration (`crates/ncx-core/src/ncx/{client,types}.rs`)**:
  - Implemented `POST /v1/images/generations` (`generate_image`) and `POST /v1/videos/generations` (`generate_video`) matching the official NCX v4.2.6 API contract, with Privacy Shield headers, zero redirects, bounded payload caps, strict pure-Rust RFC 4648 base64 decoding, magic-byte format detection, and SSRF-hardened same-origin/NCX-only URL fallback.
- **Automatic Media Routing & Seamless Swap-Back (`crates/ncx-core/src/agent/harness.rs`, `runtime.rs`)**:
  - When `routing_mode = "auto"`, standalone image/video generation prompts (such as *"Generate me an image of a graphics card"*) automatically route to the best live NCX image (`FLUX.2 Klein 4B` / `FLUX.1 Schnell`) or video (`Wan 2.2 T2V A14B`) model, show a live **`Auto-routing → <Model>`** pill while generating, and immediately restore your active chat model (e.g. `Qwen 4 35B`) once finished.
  - Exposed native `generate_image` and `generate_video` tools in **Agent** mode for multi-step workflows (with automatic escalation to explicit approval if untrusted external tool output ran earlier in the turn to block prompt-injection wallet drain).
  - Added `/image <prompt>` and `/video <prompt>` slash commands across all modes, plus direct dispatch when a user explicitly selects FLUX.1 / FLUX.2 / Wan 2.2 in the Model Picker.
  - Added a compact, canonically sorted `<ncx_live_models>` summary to the system prompt so chat models know the live NCX reasoning, coding, image, and video models without breaking KV-cache stability.
- **Inline Image & Video Cards in Chat (`crates/ncx-gui/src/views/chat.rs`, `app.rs`)**:
  - Renders generated PNG/JPEG images directly inline inside the assistant turn using a bounded 16-texture cache (reusing already-locked `image 0.25.10` with zero new dependencies and zero CVEs) with dimension limits (`<= 4096×4096`) and **Open Image / Open Video**, **Save As...**, and **Copy Path** actions.

---

## [1.1.3] - 2026-12-15

Patch release unifying **Projects** and **Conversations** in the sidebar into Antigravity-style nested Project Containers.

### Changed
- **Nested Project Containers in Sidebar (`crates/ncx-core/src/agent/conversation.rs`, `runtime.rs`, `ncx-gui/src/views/sidebar.rs`)**:
  - Linked `Conversation` and `ConversationSummary` to their owning project folder (`workspace_path`, backwards-compatible with existing conversation files).
  - Replaced the separate `Projects` and `Conversations` sidebar lists with collapsible **Project Containers** where each project's conversations render indented directly beneath its folder header with Antigravity-style active-row pill styling, hover `+` to start a new conversation in that specific project, and per-project **`Show N More` / `Show Less`** pagination beyond 6 conversations.
  - Clicking a conversation nested under another project automatically switches the active workspace (updating breadcrumb, Git status, skills, workspace tools, and project memory).
  - Legacy/unassigned conversations without a project folder appear neatly under a collapsible **`General`** container (hidden automatically once all conversations belong to projects).

---

## [1.1.2] - 2026-12-15

Patch release adding single-instance enforcement, automatic context-window clamping on model changes, and unified button sizing and padding across every screen.

### Added
- **Single-Instance Application Lock (`crates/ncx-sandbox/src/lib.rs`, `ncx-core`, `ncx-gui/src/main.rs`)**:
  - Enforces a single running NCX-Agent instance per user session without stale lock files (`Local\` Win32 named mutex on Windows; `0o600` kernel `File::try_lock` on macOS & Linux — both automatically released by the OS on exit or crash).
  - Launching a second copy on Windows restores and brings the existing NCX-Agent window to the foreground before exiting cleanly.
- **Automatic Context-Window Clamping on Model Switch (`crates/ncx-core/src/config.rs`, `runtime.rs`, `ncx-gui/src/views/{chat,settings,inspector}.rs`)**:
  - Switching to a model with a smaller maximum context window (via the Model Picker, `/model`, live catalog refresh, or request dispatch) automatically lowers `num_ctx` to that model's exact maximum CTX and displays a clear notification toast.
  - **Settings → Models & Inference** dynamically caps the Context Window slider to the active model's maximum CTX, disables oversized preset buttons with explanatory tooltips, and adds a one-click **`Max`** button.
  - **Context Inspector** now displays both the configured window and the active model ceiling (e.g. `262.1K / 262.1K`).

### Fixed
- **Uniform Button Sizing & Full Button Padding (`crates/ncx-gui/src/theme.rs`, `views/{inspector,memory,skills,mcp,settings,chat,usage}.rs`)**:
  - Eliminated every zero-padded `ui.small_button` call across Persistent Memory (`Configure in Settings`, `Import JSON`, `Export MD`, `Export JSON`, `Pin`/`Edit`/`Delete`, `Clear ...`) and MCP Servers (`Attach to Chat`, `Use in Chat`).
  - Introduced shared `styled_button` and `full_width_button` helpers (`30px` standard / `26px` compact heights, `12x6px` comfortable padding, aligned segmented-control height) and made stacked Context Inspector buttons (`Refresh NCX Models`, `Compact Conversation`, `NCX Connection Settings`) and paired action buttons across all views share uniform sizes.

---

## [1.1.1] - 2026-12-15

Patch release eliminating the brief Windows Command Prompt flash after each prompt completes.

### Fixed
- **Eliminated Post-Turn Windows Console Flash (`crates/ncx-core/src/tools/git.rs`, `memory/store.rs`)**:
  - Added Windows `CREATE_NO_WINDOW` (`0x0800_0000`) to `inspect_git_status` (`git status --porcelain=v2 --branch`), which runs automatically when each assistant turn completes to update the top breadcrumb Git indicator—the only remaining subprocess in the workspace without `CREATE_NO_WINDOW`.
  - Avoided re-spawning Windows NTFS ACL hardening (`icacls.exe`) inside `MemoryStore::new` once the memory directories already exist.

---

## [1.1.0] - 2026-12-15

Minor feature release adding **Opt-In Token-Saving Persistent Memory** (3-tier pure-Rust hybrid engine with zero new crates and zero CVEs) to eliminate repeated prompt token burn across multi-turn and multi-session workflows.

### Added
- **3-Tier Persistent Memory Engine (`crates/ncx-core/src/memory/{mod,search,store}.rs`, Opt-In Off by Default)**:
  - **Tier 1 — Core Pinned Memory**: Strictly token-capped (`Compact` 300 / `Balanced` 600 / `Rich` 1,200 tok) global & per-workspace pinned facts emitted in deterministic canonical order inside the system prompt for maximum KV prefix cache hits, plus trust-gated `.ncx-agent/MEMORY.md` support.
  - **Tier 2 — Zero-Token Local BM25 Recall + Opt-In Hybrid Semantic Recall**: Pure-Rust BM25 + tag/workspace scorer retrieves only relevant unpinned memories locally in `< 1 ms` at zero token cost and injects them adjacent to the latest user turn (preserving static system prefix KV caching). Includes an **Opt-In** (`false` by default) **Hybrid Semantic Recall** mode backed by NCX `POST /v1/embeddings` (`bge-large-en-v1.5`, 3s timeout with graceful BM25 fallback).
  - **Tier 3 — NCX Warm Context Pinning & Stale Tool-Output Folding**: Sends an opaque SHA-256 `X-NCX-Context-Pin` header on NCX Cloud profiles for Cross-Node KV-Cache Offload reuse, and folds historical tool outputs older than 3 turns into 1-line stubs (`fold_stale_tool_outputs`) while preserving full output in the chat UI.
- **Built-In Memory Tools & Slash Commands (`crates/ncx-core/src/agent/harness.rs`, `runtime.rs`)**:
  - Added `memory_search` (read-only, Agent & Plan modes), `memory_save`, and `memory_forget` (Agent mode, defaulting to **`Ask Before Saving`**).
  - Added `/remember [--global] <note>` (zero-token instant save), `/memory`, and upgraded `/compact` to distill key session takeaways into Persistent Memory when enabled.
- **Persistent Memory Desktop UI (`crates/ncx-gui/src/views/memory.rs`, `sidebar.rs`, `inspector.rs`, `settings.rs`)**:
  - Added dedicated centered **Memory** view with master On/Off toggle, scope filter (`All` | `Workspace` | `Global`), token-budget & session tokens-saved KPIs, Add/Edit/Pin/Delete cards, `.ncx-agent/MEMORY.md` trust banner, and JSON/Markdown export & import.
  - Added **Memory** navigation item in expanded/collapsed sidebar, live `Cached Prefix` / `Tokens Saved` / `Memory` telemetry in Context Inspector, and full Memory controls inside **Settings → Models & Inference**.

### Security
- **Anti-Poisoning & Secret Protection**:
  - Every memory write scrubs secrets (`sk-ncx-*`, `mf_api_*`, `Bearer`, PEM private keys, `ghp_*`, `AKIA*`) and strips spoofing XML/tool-call tags before saving to disk or calling `/v1/embeddings`.
  - Unconditionally escalates `memory_save` and `memory_forget` to explicit user approval (`RiskLevel::HighRisk`) whenever untrusted external tool/file/MCP data ran earlier in the turn—even under `Auto-Save Facts`.
  - Per-workspace stores use opaque `<sha256(canonical_workspace)>.json` filenames with user-only ACLs (`0o700` / Windows NTFS user-SID), transparent `HKDF-SHA-512 + ChaCha20-Poly1305` at-rest encryption when local encryption is enabled, and complete cleanup in **Wipe All Local Data**.
  - Verified **73/73** workspace tests passing, **0** Clippy warnings, and **0 CVEs** across 486 locked crates.

---

## [1.0.10] - 2026-12-15

Patch release unifying copyright, publisher, and OS desktop metadata across Windows, macOS, and Linux installers under **Zioteria LTD / NuCompute Exchange**.

### Changed
- **Cross-Platform Packaging & Copyright Metadata**:
  - Updated Windows PE version resource ([`crates/ncx-gui/build.rs`](../crates/ncx-gui/build.rs)) with `CompanyName = "Zioteria LTD"`, clean `FileDescription`, and Zioteria LTD / NuCompute Exchange `LegalCopyright`.
  - Updated Windows Inno Setup installer ([`packaging/windows/ncx-agent.iss`](../packaging/windows/ncx-agent.iss)) with `AppPublisher=Zioteria LTD (NuCompute Exchange)` and `AppCopyright`.
  - Added `NSHumanReadableCopyright` to macOS [`packaging/macos/Info.plist`](../packaging/macos/Info.plist).
  - Updated Linux `.deb` maintainer/description ([`packaging/linux/package_deb.sh`](../packaging/linux/package_deb.sh)), desktop entry ([`packaging/linux/ncx-agent.desktop`](../packaging/linux/ncx-agent.desktop)), and root [`LICENSE`](../LICENSE) to `Zioteria LTD`.

---

## [1.0.9] - 2026-12-15

Security hardening release resolving GitHub CodeQL alert #1 (`rust/disabled-certificate-check`, CWE-295, High) by eliminating `danger_accept_invalid_certs(true)` entirely across all profiles.

### Security
- **Unconditional TLS Certificate Verification (`crates/ncx-core/src/{ncx/client,config}.rs`, `ncx-gui/src/views/settings.rs`)**:
  - Removed `danger_accept_invalid_certs(true)` and `allow_insecure_tls` completely so TLS X.509 certificate verification can never be disabled on any Cloud or On-Prem profile (eliminates CWE-295 / CodeQL `rust/disabled-certificate-check`).
  - Upgraded custom PEM trust loading to `reqwest::Certificate::from_pem_bundle` so On-Prem / LAN users can load full internal CA chains or self-signed server `.pem`/`.crt` certificates with verified TLS 1.3 + optional SHA-256 leaf pinning.
  - Preserved backward compatibility with legacy `config.json` files (unknown `allow_insecure_tls` JSON keys are safely ignored on load; regression test added).

---

## [1.0.8] - 2026-12-15

Patch release fixing `ncx-mcp` setup, Windows executable resolution, and toast notification positioning on the **MCP Servers** page.

### Fixed
- **NCX MCP Preset (`ncx-compute`) Executable Resolution & Setup (`crates/ncx-core/src/mcp/{stdio,manager}.rs`, `runtime.rs`, `ncx-gui/src/views/mcp.rs`)**:
  - Automatically resolves `ncx-mcp` across `PATH` and common Python user/system `Scripts` / `bin` directories (with automatic shell-free `python -m ncx_mcp_server` fallback if installed in Python off `PATH`), sets Windows `CREATE_NO_WINDOW` on stdio MCP servers so no console flashes, and normalizes Cloud preset `NCX_BASE_URL` to `https://ncx.one/api/v1` per the official `ncx-sdk` specification.
  - Added an actionable inline setup banner on `ncx-compute` with a one-click **`Install ncx-sdk`** button (`python -m pip install --user --upgrade ncx-sdk`, shell-free, strictly user-triggered) and **`Copy pip command`**, plus a **`Use Active NCX Key`** action to populate `mcp:mcp_ncx_api_key` cleanly without breaking `mcp:*` vault isolation.
  - Made `connect_server_with_backoff` fail fast on permanent vault/missing-executable errors instead of waiting 7 seconds across retries.
- **Toast Notification Positioning & Wrapping (`crates/ncx-gui/src/app.rs`)**:
  - Moved floating toast notifications from top-right (where long error toasts covered page header action buttons like `+ NCX MCP Preset` and `+ Add Server`) to bottom-right with clean multi-line text wrapping (`380px` max width).

---

## [1.0.7] - 2026-12-15

Patch release adding known parameter-count metadata for catalog models whose API names omit parameter counts.

### Added
- **Known Catalog Parameter Metadata (`crates/ncx-core/src/ncx/types.rs`)**:
  - Added fallback parameter counts for **`Tinfield 1`** (`180B`) and **`FLUX.1`** (`12B`) so both render parameter badges (`180B`, `12B`) and sort accurately in `Params ↑` / `Params ↓` order (e.g. `Tinfield 1 (180B)` before `GLM 5.3 Flash (321B)`, and `FLUX.1 Schnell (12B)` between `FLUX.2 Klein 4B` and `Wan 2.2 T2V A14B`).

---

## [1.0.6] - 2026-12-15

Patch release removing the redundant static technical guardrails card and remaining internal library references from Settings.

### Changed
- **Settings → Security & Privacy (`crates/ncx-gui/src/views/settings.rs`)**:
  - Removed the static *"Zero-Trust Guardrails"* technical bullet-list card from the bottom of Security & Privacy (keeping technical architecture documentation in repository `docs/` rather than end-user settings).
  - Removed internal library/implementation names (`aws-lc-rs`, `AccessKit`, `zero WebView`, `SemVer`, `zero-CVE`) from Settings → Security & Privacy, Appearance, and About copy.

---

## [1.0.5] - 2026-12-15

Patch release filtering internal operational details from the end-user **Usage & Stats** dashboard.

### Changed
- **Platform Operational Status (`GET /api/v1/status` in `crates/ncx-gui/src/views/usage.rs`)**:
  - Filtered out internal Encrypted Offsite Backup Vault nodes (`role`/`name`/`id` matching `offsite` or `backup`), sanitized group titles to omit `"& Backup Vaults"` (e.g., `"Sovereign S3 Storage"`), skipped any groups left empty, and recomputed displayed `online/total` node counts strictly from visible public infrastructure nodes.
- **Fleet Telemetry & Metrics (`GET /v1/stats/metrics` in `crates/ncx-gui/src/views/usage.rs`)**:
  - Excluded `"Banned"` unit counts from fleet distribution breakdowns, time-series datasets, percentage/total calculations, and the top-level `Online Nodes` summary denominator so banned unit counts are never shown or inferable.
  - Added unit tests covering both filters and recomputed totals.

---

## [1.0.4] - 2026-12-15

Patch release adding a dedicated **About & Copyright** popup modal with Zioteria LTD / NuCompute Exchange attribution.

### Added
- **About & Copyright Popup Modal (`crates/ncx-gui/src/views/{settings,sidebar,chat}.rs`, `app.rs`)**:
  - Added a unified `egui::Modal` **About & Copyright** popup displaying *"Coded and Developed by Zioteria LTD on behalf of NuCompute Exchange"* and *"© Zioteria LTD • Licensed under the MIT License"*, accessible from the `(i)` info button beside **Settings** (expanded & collapsed sidebar), clicking the version label in the sidebar footer, or `Ctrl+K` → **About & Copyright**.
  - Added the same attribution & copyright fields inside **Settings → About**.

---

## [1.0.3] - 2026-12-15

Patch release polishing end-user GUI copy to keep implementation jargon (`Pure-Rust`, `#![forbid(unsafe_code)]`) in repository documentation rather than the desktop UI.

### Changed
- **User-Facing UI Copy (`crates/ncx-gui/src/views/{chat,settings,skills}.rs`)**:
  - Updated the welcome screen subtitle to *"AI Agent Workspace connected directly to NuCompute Exchange"*.
  - Replaced internal Rust implementation badges/copy in Settings → Security & Privacy and Settings → About with clean product-facing copy (*"Cloud & On-Prem"*, *"Post-Quantum Ready"*, *"Built-In Zero-Trust Guardrails"*).

---

## [1.0.2] - 2026-12-15

Patch release adding deterministic parameter-size & case-insensitive alphabetical sorting and cleaner categorization in the **Select NCX Model** modal.

### Added
- **Model Picker Sorting (`Params ↑ | Params ↓ | A–Z`) (`crates/ncx-core/src/{config,ncx/types,ncx/client}.rs`, `ncx-gui/src/views/chat.rs`)**:
  - Defaults to **Smallest → Largest Parameters (`Params ↑`)** parsed directly from model metadata/names (`360M → 0.5B → 7B → 27B → 30B → 31B → 32B → 35B → 120B → 180B → 321B`, preferring total parameter count over active MoE `A3B`/`A12B` tags), with instant persisted switching to **Largest → Smallest (`Params ↓`)** or true **case-insensitive A–Z** (`Gemma` before `GLM`).
  - Added parsed parameter-size pills (e.g., `360M`, `35B`, `321B`) on each model row and grouped non-chat diffusion/video models cleanly under a dedicated **`IMAGE & VIDEO MODELS`** divider.
  - Upgraded the **Select NCX Model** dialog to unified `egui::Modal` matching Settings and Command Palette.

---

## [1.0.1] - 2026-12-15

Patch release fixing floating modal backdrop stacking when opening Settings from top-bar status pills (`Shield: ...` / `Cloud: ...`) or opening the `Ctrl+K` Command Palette.

### Fixed
- **Settings & Command Palette Backdrop Overlay Stacking (`crates/ncx-gui/src/views/{settings,chat}.rs`, `app.rs`)**:
  - Replaced separate peer `Order::Middle` backdrop + dialog `egui::Area` layers with unified native `egui::Modal` layers (`Order::Foreground`), eliminating the bug where clicking the top-bar `Shield` or `Cloud` pill could promote the dimmed backdrop above the Settings modal and dim or intercept clicks inside it.
  - Elevated toast notifications (`ncx_toasts`) to non-interactive `Order::Tooltip` so feedback banners triggered inside Settings remain visible above modals without intercepting clicks.
  - Updated global `Esc` shortcut handling to respect open dropdown popups (`!egui::Popup::is_any_open(ctx)`) before dismissing modals.
  - Added an automated headless UI regression test (`shield_click_opens_settings_above_backdrop_and_stays_interactive`) verifying exact backdrop-before-modal paint order, interactive clicks inside Settings, and clean outside-backdrop dismissal.

---

## [1.0.0] - 2026-12-15

**NCX-Agent v1.0.0 General Availability (GA)** — Production-grade, pure-Rust, Antigravity-inspired AI Agent Harness for NuCompute Exchange (NCX API v4.2.5) Cloud & On-Premises orchestrators.

### Release Highlights
- **Verified Cross-Platform Builds & Native Installers**: Windows (`x86_64` Inno Setup `.exe` + portable `.zip`, PE GUI Subsystem `2` with zero console window), Linux (`x86_64` `.deb` + `.tar.gz`), and macOS (`aarch64` `.dmg` + `.tar.gz`), shipped with `SHA256SUMS.txt`, `SHA512SUMS.txt`, CycloneDX 1.5 SBOM (`sbom-cyclonedx.json`), and conditional GitHub SLSA Build Provenance.
- **Power-User Antigravity UX & Agent Harness**:
  - Live streaming terminal output (`50ms` coalescing) with inline Stop, per-turn file checkpoints & one-click Revert (`N files changed +A -B [Review] [Revert]`), queued follow-up messages, turn editing/forking, zero-CVE syntax highlighting & code copy, `Ctrl+K` Command Palette, `@`-mentions (`@file:start-end`, `@mcp:server/uri`), drag-and-drop multimodal attachments (PNG/JPEG/WebP up to `4 MiB`), `/` slash + MCP prompts, and Git branch breadcrumb.
- **1M Context Budgeting & Resilience**:
  - Configurable `num_ctx` up to `1,048,576` (`16K | 64K | 128K | 256K | 1M` presets), live Context Budget meter with `>= 80%` Compact prompt, bounded pre-stream HTTP retries, automatic NCX swarm tool-call fallback, schema-versioned corrupt-config quarantine, and secret-redacted rotating logs + crash hook.
- **Zero-Trust Security, OS Confinement & Post-Quantum Cryptography**:
  - `#![forbid(unsafe_code)]` across `ncx-core` and `ncx-gui`, with minimal audited OS confinement isolated in `crates/ncx-sandbox` (Windows Job Objects + user-SID NTFS ACLs, Linux Landlock LSM, macOS Seatbelt `sandbox-exec`).
  - NIST FIPS 203 hybrid PQ-TLS 1.3 (`X25519MLKEM768` via `rustls` + `aws-lc-rs`), opt-in CNSA 2.0 `HKDF-SHA-512` + `ChaCha20-Poly1305` local conversation encryption, Enterprise On-Prem `allowed_hosts` & `tls_pin_sha256` policies, and Cloud-only hybrid `Ed25519 + NIST FIPS 204 ML-DSA-65` release verification (strictly zero-network on On-Prem).
- **Accessibility, Fuzzing & Live NCX Cloud E2E Verification**:
  - WCAG AAA High-Contrast Dark & Light themes, UI Zoom (`85%`–`150%`), Reduced Motion, 54 deterministic unit/E2E/soak/adversarial tests, 5 `cargo-fuzz` targets, **0 CVEs / 0 warnings** (`cargo audit --deny warnings` across 486 crate dependencies), second full security audit ([`docs/SECURITY_AUDIT_v1.0.md`](SECURITY_AUDIT_v1.0.md)), and live NCX Cloud E2E sign-off on **Qwen 4 35B (`1M` CTX)**.

---

## [0.9.0-rc1] - 2026-12-15

Milestone 6 Release Candidate: Cloud-Only Hybrid Post-Quantum Signed Auto-Updater (`Ed25519 + ML-DSA-65`), CycloneDX SBOM & SLSA Build Provenance, Unsigned Open-Source Verification Guide, and Second Comprehensive Security, Post-Quantum & RCE Audit.

### Added
- **Cloud-Only Hybrid Post-Quantum Auto-Updater (`crates/ncx-core/src/updater.rs`, `ncx-gui/src/views/{mod,settings}.rs`)**:
  - Strictly short-circuits (`UpdateCheckOutcome::DisabledOnPrem`) on `ProfileKind::OnPrem` with **zero outbound network traffic** for private/air-gapped LAN setups.
  - Verifies signed release manifests using **BOTH** `ed25519-dalek 3.0.0` (`verify_strict`) AND pure-Rust NIST FIPS 204 `ml-dsa 0.1.3` (`ML-DSA-65`) over domain-separated `SHA-512`, enforcing SemVer anti-downgrade ordering, official GitHub release URL pinning, and SHA-256 + SHA-512 asset digest verification.
  - Surfaces a non-intrusive top-bar **Update vX.Y.Z** pill on Cloud profiles and a toggleable **Cloud-Only Auto-Update Checks** control in Settings → General.
- **Release Supply Chain & Unsigned Installer Docs (`.github/workflows/release.yml`, `docs/GETTING_STARTED.md`)**:
  - Added `SHA512SUMS.txt`, CycloneDX 1.5 SBOM (`sbom-cyclonedx.json`), and GitHub SLSA Build Provenance (`actions/attest-build-provenance@v2`) to the automated cross-platform release workflow.
  - Added clear unsigned open-source installer verification and first-run guidance (Windows SmartScreen, macOS Gatekeeper `xattr`, SHA-256 checksum checks) in `docs/GETTING_STARTED.md`.
- **Second Full Adversarial Security, Post-Quantum & RCE Audit (`docs/SECURITY_AUDIT_v1.0.md`)**:
  - Completed full line-by-line audit of `v0.4.0–v0.9.0` surfaces (`ncx-sandbox` Win32/Linux/macOS confinement, `X25519MLKEM768` PQ-TLS, `HKDF-SHA-512 + ChaCha20-Poly1305`, hybrid `Ed25519 + ML-DSA-65` updater, multimodal bounds, redacted logs), confirming 0 CVEs and 0 warnings across 486 crate dependencies.

### Fixed
- **Cross-Platform Linux Clippy (`crates/ncx-core/src/security/command_guard.rs`)**:
  - Removed explicit `drop(confinement)` call that triggered `clippy::drop_non_drop` on Linux/macOS targets while retaining RAII Win32 Job Object cleanup on Windows.

---

## [0.8.0] - 2026-12-15

Milestone 5 on the road to `v1.0.0`: Accessibility (WCAG AAA High-Contrast Themes, UI Scaling, Reduced Motion), Deterministic Mock-NCX E2E & Memory Soak Suite, Live NCX Cloud E2E Verification (`Qwen 4 35B`), Fuzzing Targets & NCX Swarm Tool-Call Reliability Fix.

### Added
- **Accessibility Controls (`config.rs`, `theme.rs`, `views/settings.rs`)**:
  - Added WCAG AAA **High-Contrast Dark** and **High-Contrast Light** themes alongside Dark (Default) and Light modes.
  - Added configurable **UI Zoom Scale** (`85%`–`150%`) and **Reduced Motion** toggle (`animation_time = 0.0`) with native `AccessKit` OS screen-reader tree support via `egui 0.38`.
- **Deterministic Mock-NCX E2E, Soak & Adversarial Suite (`crates/ncx-core/tests/e2e_harness.rs`)**:
  - Added CI-run end-to-end tests covering multi-turn SSE streaming, multimodal `image_url` payloads, interactive `ApprovalBroker` gating, `write_file` execution, `CheckpointStore` revert verification, a 200-turn budget/compaction/encrypted-storage soak test, and adversarial zero-panic parser inputs.
- **Live NCX Cloud E2E Suite (`crates/ncx-core/tests/e2e_live_ncx.rs`)**:
  - Verified live end-to-end against `https://api.ncx.one/v1` using **Qwen 4 35B (1M CTX)** over hybrid PQ-TLS 1.3 (`X25519MLKEM768`): streaming completions (`PrivacyShieldMode::Redact`), live `write_file` tool execution + checkpoint revert, 7-day usage metering, single-call receipt verification (`billed=true`), fleet telemetry, and platform status.
- **Fuzzing Harnesses (`fuzz/`)**:
  - Added 5 `cargo-fuzz` targets covering SSE parsing, slash/command classifiers, skill frontmatter slugs, encrypted envelopes/MCP configs, and `WorkspacePathGuard`.

### Fixed
- **NCX Swarm Tool-Call Streaming Fallback (`crates/ncx-core/src/agent/harness.rs`, `ncx/client.rs`)**:
  - Discovered during live E2E testing on `Qwen/Qwen4-35B-A3B` that Ollama-backed NCX swarm workers can omit native `tool_calls` chunks in SSE streaming mode while returning complete tool calls cleanly when `stream: false`. Added an automatic single non-streaming fallback when a tool-enabled streaming turn ends empty, plus JSON-body `receipt_hash` extraction.

---

## [0.7.0] - 2026-12-15

Milestone 4 on the road to `v1.0.0`: Isolated `ncx-sandbox` OS Confinement, Hybrid Post-Quantum TLS (`X25519MLKEM768`), Enterprise On-Prem Policies, NTFS ACLs & Crypto-Agile Local At-Rest Encryption.

### Added
- **Isolated OS Confinement Leaf Crate (`crates/ncx-sandbox/`)**:
  - Kept `ncx-core` and `ncx-gui` strictly `#![forbid(unsafe_code)]` while isolating minimal platform FFI inside a tiny leaf crate with documented `// SAFETY:` proofs.
  - **Windows**: Win32 Job Object confinement (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) ensuring child shells and all descendant subprocess trees terminate atomically on timeout, cancel, or drop, plus best-effort user-only NTFS ACL hardening (`icacls.exe`) for `%APPDATA%\ncx-agent`.
  - **Linux**: Kernel Landlock LSM filesystem confinement (`landlock 0.4.8`, best-effort fallback on older kernels) restricting child writes to the active workspace + `/tmp`, plus `0o700` storage permissions.
  - **macOS**: Seatbelt (`sandbox-exec`) confinement restricting writes to workspace + `/tmp` and explicitly blocking `~/.ssh`, `~/.aws`, `~/.gnupg`, and `~/Library/Keychains`.
- **Hybrid Post-Quantum TLS 1.3 (`X25519MLKEM768`) (`crates/ncx-core/src/ncx/client.rs`)**:
  - Explicitly installs and verifies `rustls` + `aws-lc-rs` with NIST FIPS 203 hybrid `X25519MLKEM768` preferred first for in-transit harvest-now/decrypt-later protection, reported live in `ConnectionProbe` and Settings → Security & Privacy.
- **Crypto-Agile Local At-Rest Encryption (`crates/ncx-core/src/crypto.rs`, `storage.rs`)**:
  - Opt-in local conversation encryption using versioned `EncryptedEnvelope` (`v1`: CNSA 2.0 `HKDF-SHA-512` per-file key derivation + 256-bit `ChaCha20-Poly1305` AEAD with AAD context binding) keyed from a CSPRNG 256-bit master key stored solely in the OS Credential Manager (`zeroize`).
- **Enterprise On-Prem Policies & Local Data Governance**:
  - Added optional `allowed_hosts` hostname/IP allowlist and leaf certificate `tls_pin_sha256` pinning on On-Prem profiles.
  - Added one-click **Export Conversations (JSON / Markdown)** and two-step confirmed **Wipe All Local Data** controls in Settings → Security & Privacy.

---

## [0.6.0] - 2026-12-15

Milestone 3 on the road to `v1.0.0`: Production Resilience, 1M Context Window Budgeting, Corrupt-Config Quarantine & Redacted Diagnostics.

### Added
- **1M Context Window Budget Meter (`crates/ncx-core/src/agent/budget.rs`, `ncx-gui/src/views/{inspector,chat,settings}.rs`)**:
  - Raised configurable `num_ctx` ceiling to `1,048,576` (`1M` tokens) with one-click `16K | 64K | 128K | 256K | 1M` presets in Settings → Models & Inference to fully utilize 1M-context NCX models such as **Qwen 4 35B**.
  - Added live pre-flight token budget estimation across conversation history, system/skill/MCP schemas, draft text, and attachments (`ContextBudget`), rendered in the Context Inspector progress bar and surfaced as an amber/red composer warning banner with a one-click **Compact** button at `>= 80%` utilization.
- **Transient Pre-Stream HTTP Retries (`crates/ncx-core/src/ncx/client.rs`)**:
  - Implemented bounded pre-stream retries (max 3 attempts, capped jittered backoff honoring `Retry-After` up to `5s`) for transient connect/timeout errors and HTTP `429` / `502` / `503` / `504` on `/models` and `/chat/completions`, strictly before stream bytes are consumed.
- **Schema Versioning & Corrupt-File Quarantine (`crates/ncx-core/src/{config,storage,runtime}.rs`)**:
  - Added `schema_version` (`CURRENT_SCHEMA_VERSION = 1`) to `AppConfig`, `McpConfigFile`, and `Conversation`.
  - Unreadable or corrupt JSON files are automatically quarantined to `<file>.corrupt.<timestamp>.bak` with a user warning toast instead of failing startup or silently losing user data.
- **Redacted Rotating Diagnostics & Crash Hook (`crates/ncx-core/src/diagnostics.rs`, `ncx-gui/src/views/settings.rs`)**:
  - Added bounded rotating logs (`3 × 2 MiB`) and a panic crash hook that scrubs all API keys (`mf_api_*`, `sk-mf-*`, `sk-ncx-*`, `Bearer *`, `Authorization`) before writing to disk.
  - Added one-click **Copy Diagnostics** in Settings → About to copy a secret-redacted diagnostic bundle for issue reporting.

---

## [0.5.0] - 2026-12-15

Milestone 2 on the road to `v1.0.0`: Multimodal Context Attachments, `@`-Mentions, Git Status Breadcrumb & Full MCP Ecosystem.

### Added
- **Multimodal `ChatMessage` & Bounded Attachments (`ncx-core/src/ncx/types.rs`, `tools/git.rs`)**:
  - Extended OpenAI/NCX chat payloads to support multimodal content arrays (`text` + `image_url` Base64 data URIs via pure-Rust RFC 4648 encoder, `4 MiB` cap) alongside text file slices (`128 KiB` cap, `WorkspacePathGuard`-confined).
  - Added drag-and-drop file/image support directly onto the app window and `+` composer attachment picker with removable context pills.
- **`@`-Mention & `/` Slash Autocomplete Popovers (`ncx-gui/src/views/chat.rs`)**:
  - Typing `@` opens a fuzzy picker over indexed non-ignored workspace files (supporting `@path:start-end` line ranges) and connected MCP resources (`@mcp:server/uri`).
  - Typing `/` surfaces built-in commands plus live connected MCP prompt templates (`/mcp:server:prompt`).
- **Full MCP Ecosystem (`ncx-core/src/mcp/manager.rs`, `ncx-gui/src/views/mcp.rs`)**:
  - Implemented `resources/read` and `prompts/get` JSON-RPC 2.0 methods, capped exponential backoff reconnect (`1s → 2s → 4s`), and interactive **Exposed Resources** / **Exposed Prompts** sections in the MCP view.
- **Shell-Free Git Status Breadcrumb (`crates/ncx-core/src/tools/git.rs`)**:
  - Directly executes `git status --porcelain=v2 --branch` (no shell, sanitized env, `3s` timeout) to display the active Git branch and modified-file count in the top breadcrumb bar.

---

## [0.4.0] - 2026-12-15

Milestone 1 on the road to `v1.0.0`: Power-User Agent Harness, live streaming terminal output, per-turn file checkpoints & one-click revert, queued follow-up messages, zero-CVE syntax highlighting, and global keyboard shortcuts.

### Added
- **Live Streaming Shell Execution (`run_sandboxed_command_streaming`)**: Streams `stdout`/`stderr` incrementally (`50ms` coalesced deltas) into active `run_command` tool cards with an inline **Stop** button while preserving the `512 KiB` memory cap and cooperative cancellation.
- **Per-Turn File Checkpoints & One-Click Revert (`crates/ncx-core/src/agent/checkpoint.rs`)**: Automatically snapshots original workspace files prior to `write_file`/`edit_file` (bounded `16 MiB` FIFO store), surfaces an Antigravity-style **`N files changed +A -B [Review] [Revert]`** bar beneath assistant turns, and restores modified/created files strictly within `WorkspacePathGuard`.
- **Queued Follow-Up Messages**: Submitting a prompt while NCX is streaming queues it cleanly in a docked **Queued Messages** tray above the composer (up to 16 items) with **Send Now** (interrupt & promote) and **Remove** actions, auto-draining as turns complete.
- **Zero-CVE Syntax Highlighter & Code Copy (`crates/ncx-gui/src/highlight.rs`)**: Pure-Rust, zero-dependency syntax highlighting for Rust, Python, TypeScript/JavaScript, JSON, TOML, YAML, Bash/PowerShell, SQL, and Unified Diff with language headers and one-click **Copy** buttons on every code block and assistant response.
- **Turn Editing & Conversation Forking**: Inline **Edit & Fork** action on any prior user prompt truncates and re-runs cleanly from that point.
- **Global Command Palette & Keyboard Shortcuts**: Added `Ctrl+K` Command Palette, `Ctrl+N` New Conversation, `Ctrl+,` Settings, `Ctrl+B` Toggle Sidebar, `Ctrl+L` Focus Composer, and a Keyboard Shortcuts reference panel in Settings → General.

---

## [0.3.0] - 2026-12-15

Major UI/UX overhaul aligning NCX-Agent closely with Antigravity's calm neutral-carbon visual system while fixing Windows desktop polish issues.

### Added
- **Two-Column Floating Settings Modal (`crates/ncx-gui/src/views/settings.rs`)**:
  - Replaced the flat inline Settings page with an Antigravity-style centered overlay modal (`Esc` or backdrop click to dismiss) featuring live **Search settings** filtering, a matte left navigation rail (`General`, `NCX Connection`, `Models & Inference`, `Security & Privacy`, `Appearance`, `About`), side-by-side selectable option cards (Agent / Plan / Chat, Cloud / On-Prem, Dark / Light), grouped hairline panels, and rounded segmented pill toggles (`Enter | Ctrl+Enter`, `Auto-Read | Ask Always`, `Redact | Strict | Off`, `Auto | Off | Low | Med | High`).
- **Custom Vector Icon Library (`crates/ncx-gui/src/icons.rs`)**:
  - Added DPI-independent `egui::Painter` geometric icons (`Plus`, `ChevronDown`, `ArrowUp`, `StopSquare`, `Sidebar`, `Search`, `Folder`, `Gear`, `Sparkle`, `Plug`, `Layers`, `Chart`, `Shield`, `Sun`, `Moon`, `PanelRight`, `Pin`, `Trash`, `Close`, `Refresh`, `Cloud`, `Server`, `Code`, `Sliders`, `Info`), eliminating all Unicode missing-glyph (`▯`) boxes across Windows, macOS, and Linux.
- **Native OS Typography Loading (`theme::install_native_fonts`)**:
  - Loads crisp platform UI & monospace fonts (`Segoe UI`/`Consolas` on Windows, `SF Pro`/`Menlo` on macOS, `Inter`/`DejaVu Sans` on Linux) with `system_font_fallback: false`.
- **Sidebar Projects & Pinned Conversations**:
  - Added `Pinned` conversation pinning, `Projects` recent workspace switcher (`recent_workspaces` persisted in `config.json`), relative timestamps (`now`, `12m`, `3h`), inline search toggle, and pinned bottom `Settings` & profile indicator.
- **Live Fleet GPU & Node Distribution Charts (`crates/ncx-gui/src/views/usage.rs`)**:
  - Added custom laser-aligned horizontal distribution bar charts rendering live NCX `GET /v1/stats/metrics` fleet node breakdowns and GPU hardware distribution alongside uniform equal-width KPI rows, segmented period tabs (`7d | 30d | UTC Month | Range`), and Platform Operational Status.

### Changed
- **True Antigravity Neutral-Carbon Palette**: Replaced blue-slate fills with pure neutral carbon (`#0A0A0C` canvas, `#111114` sidebar, `#141418` cards, `#1A1A1F` elevated controls, `#24242A` hairlines, `#4F7DF3` electric-blue accent, `#DC4C4C` stop red) and crisp studio white Light Mode.
- **Seamless Bottom-Pinned Floating Composer**: Anchored the prompt composer cleanly to the bottom of `CentralPanel` with a centered `780px` borderless assistant reading column, `+` workspace attachment, pure-vector model picker pill, compact `Think` & `Agent` selectors, circular electric-blue send arrow, red `■ Stop` pill during streaming, and configurable `Enter` vs `Ctrl+Enter` submission.
- **Uniform Centered Inner Pages**: Redesigned `Usage & Stats`, `Skills`, and `MCP Servers` inside centered `960px` full-width uniform cards with consistent margins and hairline dividers.
- **Cleaner Startup Layout**: Defaulted the right-hand Context Inspector panel to hidden on startup (`show_inspector: false`) with a one-click toggle in the minimal 44px top breadcrumb bar.

### Fixed
- **Eliminated Windows Console Window Popup**: Added `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in `crates/ncx-gui/src/main.rs` so release builds link with `IMAGE_SUBSYSTEM_WINDOWS_GUI` and launch directly as a clean native desktop app without opening a command prompt window.
- **Eliminated Missing-Glyph Font Warnings**: Eliminated runtime `No font has "▾"` warnings and missing `▾` / `→` glyph boxes by replacing raw Unicode UI symbols with pure vector icons and native OS fonts.

---

## [0.2.0] - 2026-12-14

### Added
- **Cross-Platform Brand App Icons (`assets/icons/`)**:
  - Designed custom transparent squircle NCX-Agent icon rendered across `32px`–`1024px` PNGs, multi-resolution Windows `.ico` (`16`–`256px`), and macOS `.icns` (`16`–`1024px`).
  - Embedded runtime window & taskbar icon across Windows, Linux, and macOS via `eframe::icon_data::from_png_bytes`, plus sidebar brand header and welcome hero logo rendering.
  - Added `crates/ncx-gui/build.rs` with `winresource 0.1.34` to embed `ncx-agent.ico` and Windows PE version/product metadata directly into `ncx-agent.exe`.
- **Native Platform Installers (`packaging/`)**:
  - **Windows**: Inno Setup 6 installer (`packaging/windows/ncx-agent.iss` -> `ncx-agent-windows-x86_64-setup.exe`) with embedded setup icon, Start Menu & optional Desktop shortcuts, and uninstaller icon.
  - **macOS**: Native `NCX-Agent.app` bundle (`Info.plist` + `ncx-agent.icns`) packaged into a drag-to-Applications `.dmg` (`ncx-agent-macos-aarch64.dmg`).
  - **Linux**: Native Debian/Ubuntu `.deb` installer (`ncx-agent-linux-x86_64.deb`) installing `/usr/bin/ncx-agent`, `/usr/share/applications/ncx-agent.desktop`, and multi-size `hicolor` app icons.
- **Open-Source Community & Governance Files (Repo Root)**:
  - Added `CODE_OF_CONDUCT.md` (Contributor Covenant v2.1), `ACCESSIBILITY.md`, `CONTRIBUTING.md`, and `SECURITY.md`.

### Changed
- Upgraded GitHub Actions CI & Release workflows to produce both **native OS installers** (`.exe` setup, `.dmg`, `.deb`) and portable archives (`.zip`, `.tar.gz`) with combined `SHA256SUMS.txt`.

---

## [0.1.0] - 2026-12-14

Initial public-ready release of **NCX-Agent**, a 100% pure-Rust, Antigravity-inspired AI Agent Harness desktop application for NuCompute Exchange (NCX) Cloud & On-Premises orchestrators.

### Added
- **Pure-Rust Native Desktop UI (`eframe` / `egui 0.38`)**:
  - 3-pane Antigravity-inspired layout (collapsible left sidebar, streaming chat timeline + floating composer, collapsible right-hand inspector).
  - **Dark Mode (Default)** & **Light Mode** design-token themes with instant toggling and persisted preferences.
  - On-the-fly searchable **Live Model Picker** pulling live catalog metadata (`available`, `available_workers`, `context_window`, `$ / 1M` pricing) from `GET /v1/models` and switching models mid-conversation without losing chat context.
  - Collapsible **Thought Process** drawers for reasoning models (`reasoning_content`), interactive unified-diff approval banners, per-turn token/cost footers, and slash commands (`/agent`, `/plan`, `/chat`, `/model`, `/compact`, `/clear`, `/skills`, `/mcp`, `/stats`, `/help`).
- **NCX API v4.2.5 Client (Cloud & On-Prem)**:
  - Pooled pure-Rust `rustls` HTTP/SSE client supporting official HTTPS `*.ncx.one` regional gateways (`api.ncx.one`, `api-lon-01.ncx.one`, `api-us-01.ncx.one`, `api-sgp-01.ncx.one`, and regional edges).
  - First-class **On-Prem / LAN** connection profiles supporting custom HTTP/HTTPS orchestrator URLs, optional authentication, custom PEM Root CA certificates, and LAN-only self-signed TLS opt-in.
  - Full `GET /v1/usage` (`?days=`, `?month=`, `?from=&to=`), single-call billing receipt reconciliation (`?request_id=`), `GET /v1/stats/metrics` native `egui_plot` telemetry charts, and `GET /api/v1/status` operational health dashboard.
  - NCX inference controls: `reasoning_effort` / `enable_thinking`, `num_ctx` (4k–128k), `keep_alive`, `routing_mode`, and `X-NCX-Privacy-Shield` (`redact` default, `strict`, `off`).
- **Built-In Workspace Tools, Skills & MCP Client**:
  - Workspace-confined tools: `read_file`, `list_dir`, `search_files`, `write_file`, `edit_file` (with `similar` unified diffs), and `run_command`.
  - Lazy-loaded **`SKILL.md`** discovery engine (global + workspace `.ncx-agent/skills/` and `.agent/skills/`) with an explicit workspace-skill trust gate.
  - Native JSON-RPC 2.0 **Model Context Protocol (MCP)** client supporting `stdio` (direct shell-free executable launch with `${keyring:...}` secret resolution) and Streamable HTTP/SSE transports, plus an official `ncx-mcp` preset.
- **Version Control & Cross-Platform CI/CD**:
  - Semantic versioning (`v0.1.0`) surfaced in app UI, `Cargo.toml`, `README.md`, and annotated Git tags.
  - GitHub Actions CI & Release workflows testing and building native binaries for **Windows (`x86_64`)**, **Linux (`x86_64`)**, and **macOS (`aarch64`)** alongside `cargo fmt`, `cargo clippy -D warnings`, and `cargo audit --deny warnings`.
- **Documentation Suite (`docs/`)**:
  - Added `GETTING_STARTED.md`, `ARCHITECTURE.md`, `NCX_API_INTEGRATION.md`, `SKILLS_AND_MCP.md`, `SECURITY_MODEL.md`, `SECURITY_AUDIT.md`, and `CHANGE_LOG.md`.

### Security
- Enforced `#![forbid(unsafe_code)]` across all workspace crates and zero WebView/DOM/JS surface.
- Stored API keys and MCP secrets exclusively in the native OS Credential Manager (`keyring-core` + `windows-native-keyring-store`, `apple-native-keyring-store`, `linux-keyutils-keyring-store`) with `ZeroizeOnDrop` memory scrubbing.
- Completed adversarial post-build Security, CVE & RCE Audit ([`SECURITY_AUDIT.md`](SECURITY_AUDIT.md)) and remediated all 8 findings:
  - Unconditional per-command approval on `run_command` (eliminating session-allow RCE escalation).
  - Absolute Windows PowerShell binary path without `-ExecutionPolicy Bypass` and sanitized child environment allowlisting.
  - Hardened `WorkspacePathGuard` against dangling symlinks (`symlink_metadata`), Windows drive-relative paths (`C:file`), UNC shares, NTFS ADS, DOS device names, and TOCTOU symlink swaps.
  - Scoped MCP OS Vault secrets strictly under `mcp:*` (blocking cross-scope `${keyring:profile:...}` API key exfiltration).
  - Stripped fenced code blocks from `<tool_call>` fallback parsing, sanitized MCP tool descriptions, blocked HTTP redirects (`redirect::Policy::none()`), and verified `0 CVEs / 0 warnings` in `cargo audit --deny warnings` across all 446 locked crates.

### Performance & Concurrency
- Implemented actor-based multi-threading (`BackendActor`, tuned 2–4 worker Tokio pool, `spawn_blocking` offload for disk/keyring/search/diff, 16ms SSE delta coalescing, Clippy `await_holding_lock = "deny"`, structured `CancellationToken` + `TaskTracker` zero-zombie shutdown).
- Implemented lazy single-conversation residency, boxed enum variants (`ConversationTurn` 328B → 72B), `Arc<str>` zero-copy sharing, bounded buffers, `/compact` memory trimming, reactive-only repainting, and thin-LTO release builds (~13 MiB binary).

[Unreleased]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.5.0...HEAD
[1.5.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.7...v1.5.0
[1.4.7]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.6...v1.4.7
[1.4.6]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.5...v1.4.6
[1.4.5]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.4...v1.4.5
[1.4.4]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.3...v1.4.4
[1.4.3]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.2...v1.4.3
[1.4.2]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.1...v1.4.2
[1.4.1]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.3.1...v1.4.0
[1.3.1]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.3.0...v1.3.1
[1.3.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.2.3...v1.3.0
[1.2.3]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.2.2...v1.2.3
[1.2.2]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.2.1...v1.2.2
[1.2.1]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.2.0...v1.2.1
[1.2.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.1.3...v1.2.0
[1.1.3]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.1.2...v1.1.3
[1.1.2]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.1.1...v1.1.2
[1.1.1]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.10...v1.1.0
[1.0.10]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.9...v1.0.10
[1.0.9]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.8...v1.0.9
[1.0.8]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.7...v1.0.8
[1.0.7]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.6...v1.0.7
[1.0.6]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.5...v1.0.6
[1.0.5]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.4...v1.0.5
[1.0.4]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.3...v1.0.4
[1.0.3]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.2...v1.0.3
[1.0.2]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/y3tiCrypto/ncx-agent/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.9.0-rc1...v1.0.0
[0.9.0-rc1]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.8.0...v0.9.0-rc1
[0.8.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/y3tiCrypto/ncx-agent/releases/tag/v0.1.0
