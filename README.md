<p align="center">
  <img src="assets/icons/ncx-agent-256.png" alt="NCX-Agent App Icon" width="96" height="96" />
</p>

<h1 align="center">NCX-Agent</h1>

<p align="center">
  <strong>A 100% pure-Rust, Antigravity-inspired AI Agent Harness desktop application built for <a href="https://ncx.one/api-docs">NuCompute Exchange (NCX)</a> Cloud and On-Premises orchestrators.</strong>
</p>

<p align="center">
  <a href="docs/CHANGE_LOG.md"><img src="https://img.shields.io/badge/Version-v1.3.0-4F7DF3.svg" alt="Version v1.3.0" /></a>
  <a href="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/ci.yml"><img src="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/release.yml"><img src="https://github.com/y3tiCrypto/ncx-agent/actions/workflows/release.yml/badge.svg" alt="Release" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024%20Edition-orange.svg" alt="Rust 2024" /></a>
  <a href="docs/SECURITY_MODEL.md"><img src="https://img.shields.io/badge/unsafe__code-forbid-brightgreen.svg" alt="unsafe_code forbid" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="MIT License" /></a>
</p>

---

## Highlights

- **Antigravity-Inspired Native UX (`eframe` / `egui` 0.38)**: Single self-contained pure-Rust desktop binary with zero WebView, zero Windows console popup, native OS typography (`Segoe UI` / `SF Pro` / `Inter`), crisp custom vector icons, pure neutral-carbon Dark (Default) & studio white Light palettes, a true bottom-pinned floating composer, collapsible sidebar with Pinned & Projects sections, a floating two-column Settings modal, and a toggleable context inspector.
- **Dark Mode (Default) & Light Mode**: Custom Antigravity-inspired design token palettes with one-click instant switching and persisted preference.
- **Live On-the-Fly Model Switching, Clipboard Image Paste & Multi-Modal Auto-Routing**: Models are dynamically pulled from `GET /v1/models` with live availability, worker counts, context window sizes, and market-indexed `$ / 1M` token pricing. Swap models mid-conversation without losing chat history, paste screenshots/images directly into prompts (`Ctrl+V` / `Cmd+V`, `Ctrl+Shift+V`, drag-and-drop, or `+ → Paste Image / File`) with inline thumbnails, and generate images (`FLUX.2 Klein 4B` / `FLUX.1 Schnell`) or videos (`Wan 2.2 T2V A14B`) automatically via Auto-Routing (or `/image` & `/video`) with inline chat rendering, one-click `Copy Image`, and instant swap-back to your active chat model.
- **NCX Cloud & On-Premises Support**:
  - **Cloud Profiles**: Connect to official HTTPS `*.ncx.one` gateways (`api.ncx.one`, `api-lon-01.ncx.one` for 600s deep reasoning, `api-us-01.ncx.one`, `api-sgp-01.ncx.one`, and regional edges) with verified TLS strictly enforced.
  - **On-Prem / LAN Profiles**: Point directly to your local or LAN NCX orchestrator (`http://` or `https://`), with optional authentication, verified custom Root CA / self-signed PEM certificate bundle loading, strict `allowed_hosts` allowlisting, and optional SHA-256 leaf pinning (TLS certificate verification is never disabled).
- **Full Agent Harness & Built-In Safe Web Research (`v1.3.0`)**: Workspace-confined file tools (`read_file`, `list_dir`, `search_files`, `write_file`, `edit_file` with unified diff previews), approval-gated shell execution (`run_command`), built-in SSRF-hardened read-only web tools (`fetch_url` & `web_search` available across Agent, Plan, and Chat modes — even without a workspace folder open), and slash commands (`/plan`, `/agent`, `/chat`, `/model`, `/image`, `/video`, `/remember`, `/memory`, `/compact`, `/clear`, `/skills`, `/mcp`, `/stats`).
- **Opt-In Token-Saving Persistent Memory (`v1.1.0`)**:
  - 3-tier pure-Rust hybrid memory engine (**Opt-In Off by default**, zero extra dependencies): **Tier 1 Core Pinned Memory** (deterministic KV-cache-friendly prefix), **Tier 2 Zero-Token Local BM25 Recall** (plus opt-in NCX `POST /v1/embeddings` `bge-large-en-v1.5` hybrid semantic fusion and `memory_search`/`memory_save`/`memory_forget` tools), and **Tier 3 NCX Warm Context (`X-NCX-Context-Pin`) + Stale Tool-Output Folding** (folds verbose tool outputs older than 3 turns into 1-line stubs).
  - Hardened against memory poisoning: automatic secret redaction before persistence/embedding, XML delimiter sanitization, explicit trust gate for `.ncx-agent/MEMORY.md`, mandatory user approval escalation after untrusted tool outputs, and transparent Post-Quantum at-rest encryption when enabled.
- **Skills (`SKILL.md`) & Native MCP Client**:
  - Discover and manage global and workspace `SKILL.md` modules (workspace skills are isolated as untrusted until explicitly approved).
  - Native JSON-RPC 2.0 **Model Context Protocol (MCP)** client supporting both `stdio` (direct shell-free executable launch with `${keyring:...}` secret resolution) and Streamable HTTP/SSE transports, plus a one-click preset for the official `ncx-mcp` server.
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

- **Current Version**: **`v1.0.4`** — see full release history in **[`docs/CHANGE_LOG.md`](docs/CHANGE_LOG.md)**.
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
| [`docs/SKILLS_AND_MCP.md`](docs/SKILLS_AND_MCP.md) | Writing `SKILL.md` skills, workspace trust model, and configuring `stdio` / HTTP MCP servers |
| [`docs/SECURITY_MODEL.md`](docs/SECURITY_MODEL.md) | Threat model, path/command sandboxing, TLS/redirect rules, and prompt-injection defenses |
| [`docs/SECURITY_AUDIT.md`](docs/SECURITY_AUDIT.md) | Baseline v0.1.0 codebase Security, CVE, and RCE Audit Report |
| [`docs/SECURITY_AUDIT_v1.0.md`](docs/SECURITY_AUDIT_v1.0.md) | Comprehensive v1.0.0 GA Security, Post-Quantum & RCE Audit Report |

Community & governance policies (repository root):
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — Developer setup, architecture standards, and PR checklist
- [`SECURITY.md`](SECURITY.md) — Private vulnerability reporting & supported versions
- [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) — Contributor Covenant v2.1
- [`ACCESSIBILITY.md`](ACCESSIBILITY.md) — Accessibility statement, keyboard navigation, and roadmap

---

## License

MIT License — see [LICENSE](LICENSE).
