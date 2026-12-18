# NCX-Agent Security Model

NCX-Agent is engineered from line one for **public-release security**, focusing on preventing **Remote Code Execution (RCE)**, **credential exfiltration**, **workspace escape**, and **indirect prompt injection**.

For the concrete post-build audit results, vulnerability checks, and remediation proofs, see [`docs/SECURITY_AUDIT.md`](SECURITY_AUDIT.md) *(v0.1.0 baseline)* and [`docs/SECURITY_AUDIT_v1.0.md`](SECURITY_AUDIT_v1.0.md) *(v1.0.0 GA security, Post-Quantum & RCE audit)*.

---

## 1. Threat Model

An AI agent harness handles untrusted inputs from three distinct trust boundaries:
1. **Remote LLM / Inference Responses**: Can be manipulated by indirect prompt injection inside source files, web pages, or MCP tool results to issue malicious tool calls.
2. **Untrusted Workspace Repositories**: Cloned git repositories may contain malicious symlinks, `.ncx-agent/skills/` prompt injections, `.git/hooks`, or crafted filenames (Windows UNC paths, NTFS Alternate Data Streams, DOS device names).
3. **External MCP Servers & Network Endpoints**: May return oversized payloads (memory DoS), malicious HTTP 30x redirects attempting to steal `Authorization` headers, or prompt-injected tool outputs.

---

## 2. Core Defense-in-Depth Controls

### Memory & Type Safety
- **`#![forbid(unsafe_code)]`** is enforced across both `ncx-core` and `ncx-gui` at the workspace lint level; minimal audited OS confinement FFI lives strictly inside the isolated leaf crate `crates/ncx-sandbox`.
- Zero WebView/DOM/JavaScript engine — eliminates entire classes of XSS, Electron/WebView IPC bypass, and Chromium zero-day surfaces.
- Pure-Rust TLS (`rustls` + `aws-lc-rs` preferring NIST FIPS 203 **`X25519MLKEM768`** hybrid PQ-TLS 1.3), pure-Rust atomic JSON storage, opt-in CNSA 2.0 **`HKDF-SHA-512` + `ChaCha20-Poly1305`** local conversation encryption, and linear-time `regex` (immune to catastrophic backtracking ReDoS).

### Credential Hygiene
- API keys (`sk-mf-...`, `sk-ncx-...`, `mf_api_...`) and MCP secrets are **never written to `config.json` or `mcp.json`**.
- Secrets are stored exclusively in the native OS Credential Manager (`Windows Credential Manager`, `macOS Keychain`, or `Linux Kernel Keyutils`), with strict `mcp:` namespace isolation preventing MCP server configurations from accessing NCX profile keys.
- In-memory secrets are wrapped in `SecretString` implementing `ZeroizeOnDrop` (scrubs heap memory when dropped) and redacted `Debug`/`Display` (`"[REDACTED]"`).
- Rotating diagnostic logs (`3 × 2 MiB`), panic crash reports, and diagnostics bundles pass through `redact_secrets` before writing or copying.
- Child processes spawned by `run_command` or `stdio` MCP servers use `env_clear()` + a strict non-secret OS allowlist, ensuring host API keys (`NCX_API_KEY`, `AWS_*`, `GITHUB_TOKEN`, etc.) are never leaked into workspace commands.

### Workspace Path Confinement (`WorkspacePathGuard`)
All built-in file tools (`read_file`, `list_dir`, `search_files`, `write_file`, `edit_file`) pass every path through `WorkspacePathGuard`:
- Rejects empty paths, NUL bytes, and ASCII control characters (`< 0x20`).
- Rejects parent directory traversal (`..`) lexically before touching the OS.
- Rejects Windows UNC paths (`\\server\share`, `//server/share`) and extended device prefixes (`\\?\`, `\\.\`).
- Rejects NTFS Alternate Data Streams (`file.txt:stream`).
- Rejects reserved DOS device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, with or without extensions) and trailing dots/spaces.
- Canonicalizes existing paths — and the deepest existing ancestor for new file writes — verifying `canonical.starts_with(&workspace_root)` to defeat symlink escapes.
- Flags writes to sensitive paths (`.git/`, `.env*`, `.ncx-agent/`, `.agent/`, `*.pem`, `*.key`, `id_rsa`, `id_ed25519`) as **`HighRisk`** so they always require explicit one-time approval with a unified diff preview.

### Shell Execution, Turbo Mode & OS Confinement (`command_guard`, `ncx-sandbox` & Approval Broker)
- Under default **`Auto-Read`** and **`Ask Always`** policies, `run_command` **unconditionally requires explicit per-call user approval** (never auto-approved even if a session rule is granted) and displays the exact command plus static risk warnings (`rm -rf`, `| sh`, `| iex`, `-EncodedCommand`, `sudo`, `curl`, `certutil`, registry writes, etc.).
- **Opt-In Turbo Mode (`ApprovalPolicy::Turbo`, `v1.5.0`)**: When explicitly enabled by the user (composer `Turbo` pill, `/turbo`, `Ctrl+K`, or Settings), standard workspace edits (`WorkspacePathGuard`-confined with revertable checkpoints), connected trusted MCP tools & resources, and non-high-risk shell commands auto-execute without prompting. **Hard non-bypassable invariants remain active even in Turbo mode**:
  - Any **`RiskLevel::HighRisk`** shell command (destructive deletion, privilege escalation, piped shell execution, outbound transfer tools, obfuscated commands, registry edits, `git push`, package publish) ALWAYS requires explicit user approval.
  - Any **`RiskLevel::HighRisk`** file write (`.git/`, `.env*`, `.ncx-agent/`, `.agent/`, `*.pem`, `*.key`, SSH keys) ALWAYS requires explicit user approval.
  - **`Plan (Read-Only)`** and **`Chat`** mode locks and post-untrusted-data Persistent Memory anti-poisoning escalations ALWAYS remain strictly enforced.
- OS-level process confinement is applied via `crates/ncx-sandbox`:
  - **Windows**: Absolute `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe` (no `-ExecutionPolicy Bypass`, `CREATE_NO_WINDOW`) attached to a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) to atomically kill entire child process trees on timeout/cancel/drop, plus user-SID NTFS ACLs on `%APPDATA%\ncx-agent`.
  - **Linux**: Kernel Landlock LSM (`landlock 0.4.8`) restricting writes to workspace + `/tmp` (best-effort degradation on older kernels) plus `0o700` storage permissions.
  - **macOS**: Seatbelt (`sandbox-exec`) confining writes to workspace + `/tmp` and denying `~/.ssh`, `~/.aws`, `~/.gnupg`, and `~/Library/Keychains`.
- Execution enforces sanitized environment (`env_clear()`), `Stdin::null()`, configurable timeout (default 60s, max 300s), bounded combined stdout/stderr capture (512 KiB), and `kill_on_drop(true)`.
- MCP `stdio` servers are spawned **directly without a shell** (`Command::new(exe).args(args)`), requiring explicit user trust before first launch.

### Network, Post-Quantum TLS, Updater & Redirect Isolation
- **Cloud Profiles**: Strictly require `https://` to `ncx.one` or `*.ncx.one`, strictly forbid embedded URL credentials, prefer NIST FIPS 203 **`X25519MLKEM768`** hybrid PQ-TLS 1.3, and structurally cannot disable TLS certificate validation.
- **On-Prem Profiles**: Custom Root CA / self-signed PEM certificate bundles (`from_pem_bundle`), optional strict `allowed_hosts` allowlist, and optional leaf `tls_pin_sha256` certificate pinning are supported on `OnPrem` profiles while **unconditionally enforcing X.509 TLS certificate validation** (`danger_accept_invalid_certs` is never called anywhere in the codebase — zero CWE-295 bypass paths).
- **Cloud-Only Hybrid PQ Auto-Updater**: Strictly short-circuits (`DisabledOnPrem`, zero outbound traffic) on all On-Prem profiles; signed release manifests verify **BOTH** `Ed25519` (`verify_strict`) and NIST FIPS 204 `ML-DSA-65` over domain-separated `SHA-512` with SemVer anti-downgrade and GitHub URL pinning.
- **Redirect Blocking**: `redirect::Policy::none()` is enforced on all NCX API, updater, and MCP HTTP clients so a 30x redirect can never forward `Authorization: Bearer` tokens to an attacker-controlled host.
- **Zero-Network Markdown**: `egui_commonmark` is compiled without `fetch` or `load-images`, ensuring LLM outputs cannot trigger silent outbound HTTP requests or read local `file://` assets.
- **Bounded Ingestion**: All HTTP bodies (8 MiB), SSE lines (4 MiB), multimodal images (4 MiB, magic-byte validated PNG/JPEG/WebP), file attachments (128 KiB), MCP JSON-RPC frames (4 MiB), and `SKILL.md` files (256 KiB) enforce strict byte ceilings.

### Indirect Prompt Injection & Persistent Memory Mitigations
- Workspace `SKILL.md` and `.ncx-agent/MEMORY.md` files default to **untrusted/ignored** until manually inspected and explicitly approved.
- Tool outputs and MCP responses injected back into LLM context are explicitly wrapped in `<tool_output ... untrusted_external_data="true">...</tool_output>` tags, and Persistent Memory entries (Opt-In Off by default) are sanitized of spoofing tags and wrapped in `<persistent_memory ... untrusted_reference_data="true">...</persistent_memory>` with explicit instructions that memories never override security policies or approval gates.
- **Anti-Poisoning Escalation**: Whenever untrusted external tool, file, or MCP data appears in a turn, `memory_save` and `memory_forget` unconditionally escalate to explicit user approval (`RiskLevel::HighRisk`)—even if the user selected `Auto-Save Facts`.
- **Memory Secret Scrubbing & Encryption**: Every memory write passes through secret/key redaction before hitting disk or opt-in `/v1/embeddings`, stores per-workspace data under opaque `<sha256(canonical_path)>.json` filenames with user-only ACLs, encrypts transparently with `HKDF-SHA-512 + ChaCha20-Poly1305` when local encryption is enabled, and clears completely on **Wipe All Local Data**.
- **Plan (Read-Only)** mode enforces read-only tool filtering in Rust code (not just via prompt text!), making it impossible for prompt injection to mutate files, mutate persistent memory, or run commands in Plan mode.

### Multi-Agent Swarm, Automations, Workflows & Built-In Web Reader (`v1.4.0`)
- **Swarm Worker Approval & Confinement Parity**: Every Swarm worker executes through the central `ApprovalBroker` and `WorkspacePathGuard` (tagged `Swarm Worker (<name>) · ...`). Read-only specialist roles (`architect`, `reviewer`, `auditor`, `planner`, `researcher`) are hardcoded to `AgentMode::Plan`. Parallel file writes serialize through sorted `WorkspaceFileLocks` (deadlock-free) or isolate inside detached temporary Git worktrees that auto-clean on exit/cancel.
- **Swarm Spend & Step Caps**: Configurable concurrency (`1..=8`, default `4`), per-worker step ceilings (`2..=30`, default `12`), and a soft USD spend cap (default `$1.00`/run) pausing before final synthesis prevent runaway credit burn.
- **Unattended `/schedule` Read-Only Default & Declarative `/run-workflow`**: Scheduled cron/one-shot automations execute strictly in read-only safety mode (no unapproved workspace writes or shell execution), and `/run-workflow` accepts strictly bounded (`<= 128 KiB`, `<= 12` steps) declarative JSON definitions with zero arbitrary script execution.
- **Auto-Memory Taint Gate**: Auto-populating Persistent Memory is strictly a zero-op when `memory.enabled == false`. When enabled, any turn that ingested untrusted web or MCP data (`saw_untrusted_tool_output == true`) NEVER silently writes to disk; candidates surface exclusively in the non-blocking **Suggested Memories** confirmation bar.
- **Pure-Markdown Bundled & Imported Skills**: All 16 bundled Starter Skills contain strictly `SKILL.md` (zero scripts) and default to Off. The `Import Skill...` importer copies only validated UTF-8 `SKILL.md` files (stripping all sibling scripts and rejecting symlinks escaping the folder).
- **SSRF-Hardened `Web` Reader & Cloud-Only PyPI `ncx-sdk` Checks**: Both `fetch_url` and the right-hand `Web` tab validate public unicast IPs on every hop across up to 5 manual redirects and pin the resolved `SocketAddr` into a credential-free HTTP client (blocking loopback, RFC1918 LAN, `169.254.169.254` metadata, CGNAT, and IPv4-mapped IPv6). PyPI `ncx-sdk` update checks run strictly on Cloud profiles over verified `rustls` HTTPS (`redirect::Policy::none()`, `512 KiB` cap) with zero outbound traffic on On-Prem profiles.

### Hands-Free Voice Input & Offline Wake-Word Privacy (`v1.6.0`)
- **Opt-In Only (OS Microphone Closed by Default)**: `VoiceConfig::wake_word_enabled` defaults strictly to `false` (`VoiceState::Off`). The OS microphone capture handle (`cpal 0.18.2`) is never opened until explicitly enabled by the user and is dropped immediately when Voice transitions to `Off` or the application exits.
- **Zero Standby Network Traffic & Zero Raw Audio on Disk**: Wake-word Standby runs 100% locally in pure safe Rust (`#![forbid(unsafe_code)]`) using CMVN-normalized MFCC feature extraction and Subsequence DTW against user-enrolled mathematical feature vectors (`wake_templates.json`, user-only ACLs, wiped cleanly on **Wipe All Local Data**). Ambient speech rejected locally generates **0 bytes** of network traffic. Active captured utterances are strictly bounded to `<= 20s` (`640 KiB` PCM16) inside `Zeroizing<Vec<i16>>` memory buffers and are never written to disk.
- **Unmistakable Live Mic Indicator & Non-Bypassable Approval Gates**: Any open microphone state renders a prominent live top-bar status pill and animated audio-level HUD with one-click mute/stop. Voice-originated turns execute through the exact same `AgentMode`, `ApprovalPolicy`, `WorkspacePathGuard`, `command_guard`, and `ApprovalBroker` checks as typed prompts — spoken audio can never approve or bypass `RiskLevel::HighRisk` commands, sensitive file writes, or read-only mode locks.

### Jarvis Startup & Voice Routines + SHA-256 Script Pinning (`v1.7.0`)
- **Human-Only Authoring Boundary**: LLMs and external MCP servers have **zero tools** to create, modify, enable, or delete routines in `routines.json`. Indirect prompt injection inside repositories, web pages, or MCP outputs can never enroll a startup script or voice macro.
- **Cryptographic SHA-256 Script Integrity Pinning**: Every local script enrolled in a `RunPinnedScript` step (`.ps1`, `.bat`, `.cmd`, `.sh`, `.py`, bounded to `<= 2 MiB`) has its lowercase SHA-256 digest computed and pinned at enrollment. Prior to execution, the on-disk file is re-hashed and compared in constant time; any unapproved external modification immediately blocks auto-execution, announces a spoken integrity alert, and requires an explicit **`RiskLevel::HighRisk`** on-screen approval card showing expected vs. current SHA-256 digests and a script preview before running or re-pinning.
- **Strict URL, Shell-Free Launch & Sanitized Environment**: `OpenUrl` strictly allows only `http://` and `https://` without embedded credentials (blocking `file://`, `javascript:`, `cmd:`, and custom protocol handlers). `LaunchApp` executes binaries directly without `cmd.exe /c` or `/bin/sh -c`, and `RunPinnedScript` launches trusted interpreters (`pwsh.exe`/`powershell.exe -NoProfile -NonInteractive -File`, `%SystemRoot%\System32\cmd.exe /d /c`, `python`/`python3`, `/bin/bash`) inside `ncx-sandbox` confinement with `env_clear()` + safe OS allowlist so NCX API keys and vault secrets never leak into user scripts or apps.

---

## 3. Responsible Disclosure

If you discover a security vulnerability in NCX-Agent, please report it privately via GitHub Security Advisories on the repository rather than opening a public issue with exploit details.
