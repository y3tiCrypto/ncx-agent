# Changelog

All notable changes to **NCX-Agent** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [Unreleased]

- Future enhancements and post-v0.2.0 improvements will be tracked here.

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

[Unreleased]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/y3tiCrypto/ncx-agent/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/y3tiCrypto/ncx-agent/releases/tag/v0.1.0
