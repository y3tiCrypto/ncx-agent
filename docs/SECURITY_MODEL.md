# NCX-Agent Security Model

NCX-Agent is engineered from line one for **public-release security**, focusing on preventing **Remote Code Execution (RCE)**, **credential exfiltration**, **workspace escape**, and **indirect prompt injection**.

For the concrete post-build audit results, vulnerability checks, and remediation proofs, see [`docs/SECURITY_AUDIT.md`](SECURITY_AUDIT.md).

---

## 1. Threat Model

An AI agent harness handles untrusted inputs from three distinct trust boundaries:
1. **Remote LLM / Inference Responses**: Can be manipulated by indirect prompt injection inside source files, web pages, or MCP tool results to issue malicious tool calls.
2. **Untrusted Workspace Repositories**: Cloned git repositories may contain malicious symlinks, `.ncx-agent/skills/` prompt injections, `.git/hooks`, or crafted filenames (Windows UNC paths, NTFS Alternate Data Streams, DOS device names).
3. **External MCP Servers & Network Endpoints**: May return oversized payloads (memory DoS), malicious HTTP 30x redirects attempting to steal `Authorization` headers, or prompt-injected tool outputs.

---

## 2. Core Defense-in-Depth Controls

### Memory & Type Safety
- **`#![forbid(unsafe_code)]`** is enforced across both `ncx-core` and `ncx-gui` at the workspace lint level.
- Zero WebView/DOM/JavaScript engine — eliminates entire classes of XSS, Electron/WebView IPC bypass, and Chromium zero-day surfaces.
- Pure-Rust TLS (`rustls`), pure-Rust atomic JSON storage, and linear-time `regex` (immune to catastrophic backtracking ReDoS).

### Credential Hygiene
- API keys (`sk-mf-...`, `sk-ncx-...`) and MCP secrets are **never written to `config.json` or `mcp.json`**.
- Secrets are stored exclusively in the native OS Credential Manager (`Windows Credential Manager`, `macOS Keychain`, or `Linux Kernel Keyutils`).
- In-memory secrets are wrapped in `SecretString` implementing `ZeroizeOnDrop` (scrubs heap memory when dropped) and redacted `Debug`/`Display` (`"[REDACTED]"`).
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

### Shell Execution & RCE Hardening (`command_guard` & Approval Broker)
- `run_command` **always requires explicit user approval** by default and displays the exact command plus static risk warnings (`rm -rf`, `| sh`, `| iex`, `-EncodedCommand`, `sudo`, `curl`, `certutil`, registry writes, etc.).
- Commands classified as `HighRisk` **cannot** be auto-approved via "Allow Tool for Session" — they always prompt individually.
- Execution enforces sanitized environment (`env_clear()`), `Stdin::null()`, configurable timeout (default 60s, max 300s), bounded combined stdout/stderr capture (512 KiB), and `kill_on_drop(true)`.
- MCP `stdio` servers are spawned **directly without a shell** (`Command::new(exe).args(args)`), requiring explicit user trust before first launch.

### Network, TLS & Redirect Isolation
- **Cloud Profiles**: Strictly require `https://` to `ncx.one` or `*.ncx.one`, strictly forbid embedded URL credentials, and structurally cannot disable TLS certificate validation.
- **On-Prem Profiles**: Custom Root CA PEM and explicit LAN self-signed TLS opt-in are isolated strictly to `OnPrem` profiles.
- **Redirect Blocking**: `redirect::Policy::none()` is enforced on all NCX API and MCP HTTP clients so a 30x redirect can never forward `Authorization: Bearer` tokens to an attacker-controlled host.
- **Zero-Network Markdown**: `egui_commonmark` is compiled without `fetch` or `load-images`, ensuring LLM outputs cannot trigger silent outbound HTTP requests or read local `file://` assets.
- **Bounded Ingestion**: All HTTP bodies (8 MiB), SSE lines (4 MiB), MCP JSON-RPC frames (4 MiB), and `SKILL.md` files (256 KiB) enforce strict byte ceilings.

### Indirect Prompt Injection Mitigations
- Workspace `SKILL.md` files default to **untrusted/disabled** until manually inspected and approved.
- Tool outputs and MCP responses injected back into LLM context are explicitly wrapped in `<tool_output ... untrusted_external_data="true">...</tool_output>` tags paired with system-level instructions to treat them as untrusted data.
- **Plan (Read-Only)** mode enforces read-only tool filtering in Rust code (not just via prompt text!), making it impossible for prompt injection to mutate files or run commands in Plan mode.

---

## 3. Responsible Disclosure

If you discover a security vulnerability in NCX-Agent, please report it privately via GitHub Security Advisories on the repository rather than opening a public issue with exploit details.
