<p align="center">
  <img src="assets/icons/ncx-agent-256.png" alt="NCX-Agent App Icon" width="96" height="96" />
</p>

<h1 align="center">NCX-Agent</h1>

<p align="center">
  <strong>A 100% pure-Rust, Antigravity-inspired AI Agent Harness desktop application built for <a href="https://ncx.one/api-docs">NuCompute Exchange (NCX)</a> Cloud and On-Premises orchestrators.</strong>
</p>

<p align="center">
  <a href="docs/CHANGE_LOG.md"><img src="https://img.shields.io/badge/Version-v1.7.0-4F7DF3.svg" alt="Version v1.7.0" /></a>
  <a href="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/ci.yml"><img src="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/release.yml"><img src="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/release.yml/badge.svg" alt="Release" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024%20Edition-orange.svg" alt="Rust 2024" /></a>
  <a href="docs/SECURITY_MODEL.md"><img src="https://img.shields.io/badge/unsafe__code-forbid-brightgreen.svg" alt="unsafe_code forbid" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="MIT License" /></a>
</p>

---

## Highlights

- **Antigravity-Inspired Native UX (`eframe` / `egui` 0.38)**: Single self-contained pure-Rust desktop binary with zero WebView, zero Windows console popup, native OS typography (`Segoe UI` / `SF Pro` / `Inter`), crisp custom vector icons, pure neutral-carbon Dark (Default) & studio white Light palettes, a true bottom-pinned floating composer with an Antigravity vertical slash-command menu, collapsible sidebar with project-nested conversations, a floating two-column Settings modal, and a resizable **5-Tab Right-Hand Workspace Panel (`Changes`, `Files`, `Swarm`, `Web`, `Context`)**.
- **Hands-Free Voice Input & Output ("Jarvis Mode", `v1.6.0`–`v1.7.0`)**: Opt-in Iron Man / J.A.R.V.I.S.-style hands-free voice loop powered natively by **NCX Whisper Large v3 Turbo** (`POST /v1/audio/transcriptions`, `$0.001/min`) and **NCX Neural TTS** (`POST /v1/audio/speech`, `$2.00/1M chars`, default `fable` + `onyx`/`echo`/`alloy`/`nova`/`shimmer` + opt-in **Jarvis Persona**), gated by a **100% offline pure-Rust MFCC + Subsequence DTW wake-word engine** (3-sample *"Hi Jarvis"* enrollment in **Settings → Voice & Audio**, zero bytes sent over the network while Standby, never saves raw audio to disk). Supports bare *"Hi Jarvis"* (instant Wake Chime + cached greeting with zero LLM wait), one-shot *"Hi Jarvis, check my BMC temperatures"*, streaming sentence-by-sentence pipelined TTS, Push-to-Talk (`Mic`), `Live Voice` (`Ctrl+Shift+Space` / `/voice`), per-message `· Speak`, half-duplex echo guard (plus opt-in Headphone Barge-In), and strict security parity (voice can never bypass `HighRisk` approval gates).
- **Jarvis Startup & Voice Routines + Multi-Monitor Workspaces (`v1.7.0`)**: Author opt-in **Startup Routines** (with optional once-per-day guard) and instant zero-token **Voice Routines** (e.g., *"Hi Jarvis, open my email"* or *"Hi Jarvis, morning setup"*, plus `/routine <name>` and `Ctrl+K`) inside **Settings → Routines & Monitors**. Visually inspect connected displays, click **Capture Current Desktop Layout** to snapshot open windows across all monitors into a reusable routine, open validated `http`/`https` URLs (`--new-window` in Edge/Chrome/Brave/Firefox or OS default), launch apps shell-free, snap windows (including NCX-Agent itself) onto exact monitor zones (`Maximized`, halves, quadrants, centered, captured rects), run **SHA-256 hash-pinned local scripts** (`.ps1`, `.bat`, `.cmd`, `.sh`, `.py` — any external on-disk modification blocks auto-run and escalates to a `HighRisk` on-screen approval gate with spoken alert), and append optional spoken NCX / MCP morning briefings.
- **Multi-Agent Swarm Mode (`/swarm` & `/teamwork`), Turbo Mode (`/turbo`) & Full Slash-Command Parity (`v1.4.0`–`v1.6.0`)**: Coordinator Agent decomposes multi-file goals across parallel Worker Agents bounded by a user-configurable concurrency setting (`1`–`8` workers, default `4`), collaborating on a shared `@mention` Message Board with per-file write mutexes (or optional Git worktree isolation), specialist live NCX model routing, and a configurable soft spend guard (default `$1.00`/run). Opt-in **Turbo Mode** (`Turbo` pill in composer, `/turbo`, `Ctrl+K`, or Settings) auto-approves standard workspace edits, trusted MCP tools & resources (`read_mcp_resource`), and safe shell commands while unconditionally gating high-risk commands (`rm -rf`, `curl`, `sudo`, etc.) and sensitive files (`.git`, `.env`, keys). Full Antigravity slash-command parity: `/turbo`, `/btw` (concurrent side-queries that never interrupt active turns), `/goal`, `/plan` (with one-click **Approve & Execute Plan**), `/grill-me`, `/boost` (3-perspective parallel synthesis), `/swarm`, `/teamwork`, `/browser`, `/schedule` (pure-Rust 5-field UTC cron & one-shot timers), `/automation`, `/learn`, `/run-workflow` (declarative `.ncx-agent/workflows/*.json` pipelines), `/compact`, `/remember`, `/memory`, `/plugin`, `/skills`, `/mcp`, `/model`, `/image`, `/video`, and `/stats`.
- **Dark Mode (Default) & Light Mode**: Custom Antigravity-inspired design token palettes with one-click instant switching and persisted preference.
- **Live On-the-Fly Model Switching, Clipboard Image Paste & Multi-Modal Auto-Routing**: Models are dynamically pulled from `GET /v1/models` with plain-English descriptions, task category filters (`All`, `Vision`, `Coding`, `Reasoning`, `Frontier`, `Fast & Edge`, `Image & Video`), worker counts, context window sizes, and market-indexed `$ / 1M` token pricing. Swap models mid-conversation without losing chat history, paste screenshots/images directly into prompts (`Ctrl+V` / `Cmd+V`, `Ctrl+Shift+V`, drag-and-drop, or `+ → Paste Image / File`) with inline thumbnails, and generate images (`FLUX.2 Klein 4B` / `FLUX.1 Schnell` with 4-step speed optimization & automatic failover) or videos (`Wan 2.2 T2V A14B`) automatically via Auto-Routing with live spinners, inline chat rendering, one-click `Copy Image`, and instant swap-back to your active chat model.
- **NCX Cloud & On-Premises Support**:
  - **Cloud Profiles**: Connect to official HTTPS `*.ncx.one` gateways (`api.ncx.one`, `api-lon-01.ncx.one` for 600s deep reasoning, `api-us-01.ncx.one`, `api-sgp-01.ncx.one`, and regional edges) with verified TLS strictly enforced.
  - **On-Prem / LAN Profiles**: Point directly to your local or LAN NCX orchestrator (`http://` or `https://`), with optional authentication, verified custom Root CA / self-signed PEM certificate bundle loading, strict `allowed_hosts` allowlisting, and optional SHA-256 leaf pinning (TLS certificate verification is never disabled).
- **Full Agent Harness & Built-In Safe Web Reader (`v1.3.0` + `v1.4.0`)**: Workspace-confined file tools (`read_file`, `list_dir`, `search_files`, `write_file`, `edit_file` with unified diff previews), approval-gated shell execution (`run_command`), and built-in SSRF-hardened read-only web research tools (`fetch_url` & `web_search` plus the right-hand **`Web`** Reader panel with clickable links, `Summarize in Chat`, `Attach`, and session history — available across Agent, Plan, and Chat modes even without a workspace open).
- **Opt-In Auto-Populating Persistent Memory (`v1.1.0` + `v1.4.0`)**:
  - 3-tier pure-Rust hybrid memory engine (**Opt-In Off by default** — zero writes and zero overhead until enabled): **Tier 1 Core Pinned Memory** (deterministic KV-cache-friendly prefix), **Tier 2 Zero-Token Local BM25 Recall** (plus opt-in NCX `POST /v1/embeddings` `bge-large-en-v1.5` hybrid semantic fusion and `memory_search`/`memory_save`/`memory_forget` tools), and **Tier 3 NCX Warm Context (`X-NCX-Context-Pin`) + Stale Tool-Output Folding**.
  - **Automatic Population When Enabled**: Deterministically captures created/imported skills, connected MCP servers, newly created workspace tools/modules, verified build/test commands, and durable preferences (secret-redacted and deduplicated). Turns that ingest untrusted web/MCP data strictly route candidates to a non-blocking **`Suggested Memories`** confirmation bar to prevent memory poisoning.
- **16 Curated Starter Skills, Sanitized Importer & Native MCP Client + NCX-SDK Updater**:
  - Ships with **16 hand-audited, pure-Markdown Starter Skills** (zero executable scripts, disabled by default = 0 prompt tokens until enabled) plus a one-click **`Import Skill...`** importer that strips any helper scripts, alongside global and workspace `SKILL.md` modules.
  - Native JSON-RPC 2.0 **Model Context Protocol (MCP)** client supporting `stdio` (direct shell-free launch with `${keyring:...}` secret resolution) and Streamable HTTP/SSE transports, plus a one-click `ncx-compute` preset and built-in **`ncx-sdk` version & PyPI update checker** (auto-checks on Cloud profiles only; zero outbound traffic on On-Prem) with one-click upgrade + automatic reconnect.
- **Live NCX Usage, Billing Receipts & Telemetry**:
  - Account usage queries (`GET /v1/usage?days=N`, `?month=YYYY-MM`, `?from=&to=`).
  - Per-call billing reconciliation (`GET /v1/usage?request_id=...`) directly from any assistant turn.
  - Ecosystem telemetry graphs (`GET /v1/stats/metrics`) rendered natively with `egui_plot`, plus live infrastructure health (`GET /api/v1/status`).
- **Security, Post-Quantum Cryptography, Memory & Multi-Threading First**:
  - `#![forbid(unsafe_code)]` enforced across `ncx-core` and `ncx-gui`, with minimal OS confinement FFI isolated inside `crates/ncx-sandbox` (Windows Job Objects + user-SID NTFS ACLs, Linux Landlock LSM, macOS Seatbelt `sandbox-exec`).
  - **Post-Quantum Future-Proofed**: Hybrid NIST FIPS 203 **`X25519MLKEM768`** PQ-TLS 1.3 in transit (`rustls` + `aws-lc-rs`), opt-in CNSA 2.0 **`HKDF-SHA-512` + 256-bit `ChaCha20-Poly1305`** local at-rest conversation encryption keyed from the OS Credential Manager (`keyring-core` + `zeroize`), and Cloud-only hybrid **`Ed25519` + NIST FIPS 204 `ML-DSA-65`** release verification (zero outbound traffic on On-Prem).
  - **Power-User Harness & 1M Context Support**: Live streaming terminal output, per-turn file checkpoints & one-click Revert, queued follow-up messages, `@`-mentions & drag-and-drop multimodal attachments, 1M context budgeting (`16K`–`1M` presets), WCAG AAA High-Contrast themes + UI zoom scaling, and zero-CVE dependencies (`cargo audit --deny warnings`).

---

## Architecture at a Glance

```mermaid
flowchart LR
    UI["ncx-gui (Main UI Thread)<br/>eframe / egui 0.38<br/>Dark, Light & WCAG AAA"] <-->|Bounded mpsc + watch| Backend["ncx-core BackendActor<br/>Tokio Runtime (2-4 Workers)"]
    Backend --> NCX["Pooled NCX API v4.2.5 Client<br/>rustls X25519MLKEM768 PQ-TLS"]
    Backend --> Harness["Agent Harness Loop<br/>Checkpoints • 16ms SSE • 1M Budget"]
    Harness --> Tools["Confined Workspace Tools<br/>PathGuard • ncx-sandbox"]
    Harness --> Skills["Lazy SKILL.md Engine<br/>Workspace Trust Gate"]
    Harness --> MCP["Native MCP Client<br/>Tools, Resources & Prompts"]
    Backend --> Vault["OS Credential Vault & Crypto<br/>HKDF-SHA-512 + ChaCha20-Poly1305"]
```

---

## Quick Start

### Download Prebuilt Installers (Windows, Linux & macOS)

Prebuilt native installers (with embedded NCX-Agent app icons) and portable archives with SHA-256 checksums are published on [GitHub Releases](https://github.com/y3tiCrypto/ncx-agent/releases):

- **Windows (`x86_64`)**: `ncx-agent-windows-x86_64-setup.exe` (Inno Setup installer) or portable `.zip`
- **macOS (`aarch64`)**: `ncx-agent-macos-aarch64.dmg` (`NCX-Agent.app` drag-to-Applications) or `.tar.gz`
- **Linux (`x86_64`)**: `ncx-agent-linux-x86_64.deb` (desktop launcher + `hicolor` icons) or `.tar.gz`

### Build from Source

- **Rust `1.95+`** (built and verified on `rustc 1.100.0`, Edition 2024)
- Standard OS graphics libraries (OpenGL / WGL on Windows, Metal/OpenGL on macOS, X11 or Wayland on Linux)

```bash
git clone https://github.com/y3tiCrypto/ncx-agent.git
cd ncx-agent
cargo run --release --bin ncx-agent
```

### Configure NCX Cloud or On-Prem

1. Open **Settings** in the left sidebar.
2. **Cloud**: Select your preferred `*.ncx.one` gateway (default `https://api.ncx.one/v1`), paste your NCX API key (`sk-mf-...` or `sk-ncx-...`), and click **Save Key to Vault** (stored in your OS Credential Manager, never in `config.json`).
3. **On-Prem / LAN**: Switch to the **NCX On-Prem (LAN)** profile (or create a new one), enter your local orchestrator URL (e.g. `http://192.168.1.50:8080/v1`), optionally configure a custom PEM Root CA or API key, and click **Test Connection**.
4. Return to **Agent Chat**, open a workspace folder in the sidebar, pick any live model in the composer bar, and start building!

---

## Version Control & Releases

NCX-Agent follows **[Semantic Versioning 2.0.0](https://semver.org/)** (`vMAJOR.MINOR.PATCH`), sourced centrally from `[workspace.package].version` in [`Cargo.toml`](Cargo.toml):

- **Current Version**: **`v1.7.0`** — see full release history in **[`docs/CHANGE_LOG.md`](docs/CHANGE_LOG.md)**.
- **Branch & Commit Audit Trail**: `main` maintains conventional commits (`feat`, `fix`, `docs`, `chore`) with automated CI verification on every push and pull request.
- **Automated Cross-Platform Builds (GitHub Actions)**:
  - **[CI Workflow](.github/workflows/ci.yml)**: Runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo audit --deny warnings`, and compiles, tests & packages native installers on **Windows (`x86_64`)**, **Linux (`x86_64`)**, and **macOS (`aarch64`)**.
  - **[Release Workflow](.github/workflows/release.yml)**: Pushing any semantic version tag (e.g., `git tag -a v1.0.0 -m "v1.0.0" && git push origin v1.0.0`) automatically builds, checksums (`SHA256SUMS.txt` & `SHA512SUMS.txt`), generates a CycloneDX SBOM (`sbom-cyclonedx.json`), attests GitHub SLSA Build Provenance, and publishes Windows `.exe`, macOS `.dmg`, Linux `.deb`, and portable archives to GitHub Releases.

---

## Verification & Quality Gates

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit --deny warnings
```

---

## Documentation & Community

All technical documentation, changelog history, and security audits live inside [`docs/`](docs/):

| Document | Description |
|---|---|
| [`docs/CHANGE_LOG.md`](docs/CHANGE_LOG.md) | Version history and release notes (Keep a Changelog / SemVer) |
| [`docs/GETTING_STARTED.md`](docs/GETTING_STARTED.md) | Installation, Cloud & On-Prem setup, OS Credential Manager, and daily workflow |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Crate layout, multi-threading/actor model, memory optimizations, and storage layout |
| [`docs/NCX_API_INTEGRATION.md`](docs/NCX_API_INTEGRATION.md) | NCX API v4.2.5 endpoints, SSE streaming, reasoning controls, privacy shield, and usage stats |
| [`docs/SKILLS_AND_MCP.md`](docs/SKILLS_AND_MCP.md) | 16 Starter Skills, sanitized skill importer, workspace trust model, MCP servers, and `ncx-sdk` updater |
| [`docs/SWARM_AND_WORKFLOWS.md`](docs/SWARM_AND_WORKFLOWS.md) | Multi-Agent Swarm (`/swarm`, `/teamwork`), full slash commands, `/schedule` cron, declarative workflows, and 5-tab right panel |
| [`docs/THIRD_PARTY_SKILLS_LICENSES.md`](docs/THIRD_PARTY_SKILLS_LICENSES.md) | Attribution and open-source licenses for the 16 bundled pure-Markdown Starter Skills |
| [`docs/SECURITY_MODEL.md`](docs/SECURITY_MODEL.md) | Threat model, path/command/Swarm sandboxing, SSRF/TLS/redirect rules, and prompt-injection defenses |
| [`docs/SECURITY_AUDIT.md`](docs/SECURITY_AUDIT.md) | Codebase Security, CVE, and RCE Audit Report (including v1.4.0 addendum) |
| [`docs/SECURITY_AUDIT_v1.0.md`](docs/SECURITY_AUDIT_v1.0.md) | Comprehensive v1.0.0 GA Security, Post-Quantum & RCE Audit Report |

Community & governance policies (repository root):
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — Developer setup, architecture standards, and PR checklist
- [`SECURITY.md`](SECURITY.md) — Private vulnerability reporting & supported versions
- [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) — Contributor Covenant v2.1
- [`ACCESSIBILITY.md`](ACCESSIBILITY.md) — Accessibility statement, keyboard navigation, and roadmap

---

## License

MIT License — see [LICENSE](LICENSE).
