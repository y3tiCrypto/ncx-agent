# NCX-Agent v1.0.0 — Second Comprehensive Security, Post-Quantum & RCE Audit

- **Audit Date**: 2026-12-15
- **Target Version**: `v0.9.0-rc1` → `v1.0.0` GA
- **Scope**: Full adversarial review of all `v0.4.0–v0.9.0` code surfaces, isolated `crates/ncx-sandbox` FFI, Post-Quantum Cryptography (PQC) primitives, Cloud-Only Auto-Updater, multimodal inputs, MCP client extensions, local at-rest encryption, diagnostic redaction, and dependency CVE posture.
- **Prior Baseline**: [`docs/SECURITY_AUDIT.md`](SECURITY_AUDIT.md) (`v0.1.0` audit — all 7 initial findings remediated and verified).

---

## Executive Summary

| Control Domain | Verdict | Evidence / Verification |
|---|---|---|
| **Memory Safety & FFI Isolation** | **PASS** | `ncx-core` and `ncx-gui` enforce `#![forbid(unsafe_code)]`; minimal Win32 Job Object / SID & Linux Landlock `pre_exec` FFI strictly isolated inside `crates/ncx-sandbox` (`#![deny(unsafe_op_in_unsafe_fn)]`) with explicit `// SAFETY:` invariants on every `unsafe` block. |
| **Dependency Supply Chain (CVEs)** | **PASS** | `cargo audit --deny warnings` across **486 crate dependencies**: **0 vulnerabilities, 0 warnings** (RustSec Advisory DB, 1,650 advisories). |
| **Remote Code Execution (RCE) Defense** | **PASS** | `run_command` unconditionally requires explicit per-call user approval (`ApprovalPolicy` cannot auto-approve shell commands); absolute system PowerShell binary on Windows without `-ExecutionPolicy Bypass`; `CREATE_NO_WINDOW`; Win32 Job Object process-tree kill; Linux Landlock LSM; macOS Seatbelt blocking `~/.ssh`, `~/.aws`, `~/.gnupg`, `Keychains`; zero-shell Git/MCP process launches; allowlisted environment stripping all API keys/tokens. |
| **Post-Quantum Cryptography (PQC)** | **PASS** | In-transit: `rustls 0.23.49` + `aws-lc-rs 1.20.0` explicitly prefers NIST FIPS 203 **`X25519MLKEM768`** hybrid PQ-TLS 1.3 (verified live against `https://api.ncx.one/v1`). At-rest: CNSA 2.0 **`HKDF-SHA-512` + 256-bit `ChaCha20-Poly1305`** AEAD with AAD context binding. Release verification: Hybrid dual-signature requiring **BOTH** `Ed25519` (`verify_strict`) AND pure-Rust NIST FIPS 204 **`ML-DSA-65`** (`ml-dsa 0.1.3`) over domain-separated `SHA-512`. |
| **Credential & Secret Protection** | **PASS** | Secrets stored exclusively in OS Credential Manager (`Windows Credential Manager`, `macOS Keychain`, `Linux Keyutils`), wrapped in `SecretString` (`ZeroizeOnDrop`, `[REDACTED]` Debug/Display), `mcp:` namespace vault isolation prevents MCP servers from reading NCX profile keys, HTTP `redirect::Policy::none()` prevents Bearer token forwarding, rotating logs & crash reports scrub all key formats (`mf_api_*`, `sk-*`, `Bearer *`, `Authorization`). |
| **On-Prem / Air-Gap Isolation** | **PASS** | Cloud-only auto-updater short-circuits on `!profile.is_cloud()` with zero network I/O; optional `allowed_hosts` allowlist and leaf TLS `tls_pin_sha256` pinning verified before accepting responses. |
| **Filesystem & Multimodal Bounds** | **PASS** | `WorkspacePathGuard` canonicalizes paths & rejects symlinks/dangling symlinks/UNC/ADS/NUL/DOS reserved names; checkpoints revert strictly within `WorkspacePathGuard` (`16 MiB` FIFO cap); multimodal images capped at `4 MiB` (magic-byte validated PNG/JPEG/WebP), text slices capped at `128 KiB`. |

---

## 1. Isolated `crates/ncx-sandbox` FFI & Confinement Audit

Every `unsafe` block in the entire workspace now lives exclusively inside `crates/ncx-sandbox/src/lib.rs` (0 `unsafe` lines in `ncx-core` and `ncx-gui`):

### 1.1 Windows Win32 Job Objects & SID Resolution
- **`CreateJobObjectW` / `SetInformationJobObject` / `AssignProcessToJobObject` / `TerminateJobObject` / `CloseHandle`**:
  - Configures `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION` so dropping `ProcessConfinement` or hitting timeout/cancellation atomically kills the shell **and every descendant process** (preventing orphaned background shells).
  - Process handle opened via `OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid)` with least privilege and closed unconditionally immediately after assignment.
  - `Win32JobGuard::drop` guards against double-close (`if !self.handle.is_null()`) and zeroes the handle pointer.
- **`OpenProcessToken` / `GetTokenInformation(TokenUser)` / `ConvertSidToStringSidW` / `LocalFree`**:
  - **Finding AUDIT-10 (Remediated during `v0.7.0`)**: Initial NTFS ACL hardening passed bare `%USERNAME%` to `icacls.exe`, which fails ambiguously when a Windows hostname equals the username (`Y3TI\Y3TI`), stripping inherited permissions and denying owner access.
  - **Remediation**: Replaced `%USERNAME%` with Win32 `GetTokenInformation(TokenUser)` + `ConvertSidToStringSidW` (bounded UTF-16 scan `<= 256` chars, freed once via `LocalFree`, validated against strict `S-1-[0-9-]+` character set), passing locale-independent `*{SID}:(OI)(CI)F` and `*S-1-5-18:(OI)(CI)F` to absolute `%SystemRoot%\System32\icacls.exe` with `CREATE_NO_WINDOW`. Verified via storage roundtrip, quarantine, and encryption unit tests.

### 1.2 Linux Landlock LSM (`landlock 0.4.8`)
- `pre_exec` closure runs in the forked child prior to `execve` without touching parent Tokio/GUI locks.
- Applies Landlock `ABI::V5` best-effort ruleset: read-only access on standard system trees (`/usr`, `/bin`, `/sbin`, `/lib`, `/lib64`, `/etc`, `/dev`, `/proc`) and read-write strictly confined to `workspace_root` + `/tmp`. Gracefully degrades on kernels lacking Landlock without crashing.

### 1.3 macOS Seatbelt (`sandbox-exec`)
- Escapes `\` -> `/`, escapes `"`, and strips `\r`/`\n`/`\0` from workspace and home paths before emitting the Scheme profile (preventing Seatbelt profile injection via crafted folder names).
- Denies all `file-write*` globally, re-allowing only `workspace_root`, `/tmp`, `/private/tmp`, `/private/var/folders`, and `/dev/null`, while explicitly denying `file-read*` and `file-write*` on `~/.ssh`, `~/.aws`, `~/.gnupg`, and `~/Library/Keychains`.

---

## 2. Post-Quantum Cryptography & Local At-Rest Encryption Audit

### 2.1 In-Transit Hybrid PQ-TLS 1.3 (`crates/ncx-core/src/ncx/client.rs`)
- `ensure_pq_tls_provider()` explicitly installs `rustls::crypto::aws_lc_rs::default_provider()`.
- Verified via unit test (`pq_tls_provider_prefers_x25519mlkem768`) and live NCX Cloud connection probe (`TLS 1.3 · X25519MLKEM768 (Hybrid PQ)`) that NIST FIPS 203 `X25519MLKEM768` is preferred first over classical ECDHE.
- Enterprise On-Prem profiles additionally enforce optional `allowed_hosts` validation before client construction and leaf DER certificate SHA-256 pinning (`tls_pin_sha256`) via `reqwest::tls::TlsInfo::peer_certificate()`.

### 2.2 Crypto-Agile Local At-Rest Encryption (`crates/ncx-core/src/crypto.rs`)
- Master 256-bit key generated via OS CSPRNG (`getrandom 0.4.4`), stored exclusively in OS Credential Manager (`local:master_key_v1`), and wrapped in `Zeroizing<[u8; 32]>`.
- Per-file subkey derived via **CNSA 2.0 `HKDF-SHA-512`** with fresh 32-byte CSPRNG salt and context info (`ncx-agent:at-rest:v1:conversation:<uuid>`).
- Authenticated encryption uses 256-bit **`ChaCha20-Poly1305`** (`chacha20poly1305 0.11.0`, 128-bit post-quantum Grover security margin) with fresh 12-byte CSPRNG nonce and AAD bound to the conversation UUID — preventing cross-file ciphertext substitution attacks.
- Versioned `EncryptedEnvelope` (`v: 1`, `alg: "hkdf-sha512+chacha20poly1305"`) guarantees clean future algorithm migration without breaking existing user data.

### 2.3 Cloud-Only Hybrid PQ Auto-Updater (`crates/ncx-core/src/updater.rs`)
- **Air-Gap / On-Prem Invariant**: `if !profile.is_cloud() { return UpdateCheckOutcome::DisabledOnPrem; }` executes as line 1 of `check_for_cloud_update` — making outbound network calls structurally impossible on On-Prem profiles.
- **Hybrid Dual-Signature Verification**: Requires **BOTH** `ed25519-dalek 3.0.0` (`verify_strict`, immune to signature malleability) AND pure-Rust NIST FIPS 204 `ml-dsa 0.1.3` (`MlDsa65::verify_with_context`) over a domain-separated `SHA-512` digest (`ncx-agent-release-manifest-v1:`). Unit tests confirm tampering with the manifest OR corrupting EITHER signature alone causes immediate rejection.
- **Anti-Downgrade & URL Pinning**: Rejects versions `<= APP_VERSION` (correctly ordering SemVer pre-releases below GA), pins all release/download URLs strictly to `https://github.com/y3tiCrypto/ncx-agent/releases/`, disables HTTP redirects, caps response payloads to `256 KiB`, and verifies downloaded assets against both SHA-256 and SHA-512 digests.

---

## 3. Agent Harness, Multimodal, MCP & Diagnostics Audit

- **Finding AUDIT-11 (Live Production Defect Remediated in `v0.8.0`)**: Live NCX Cloud E2E testing against `Qwen/Qwen4-35B-A3B` revealed Ollama-backed swarm workers can drop `tool_calls` in SSE streaming mode. Remediated via bounded single non-streaming fallback in `run_agent_turn` (strictly preserving all tool approval policies and step caps).
- **Finding AUDIT-12 (Test Fixture Secret Hygiene Remediated in `v0.6.0`)**: Caught a partial prefix of a temporary E2E test key inside a unit test fixture before commit; replaced with synthetic dummy value (`mf_api_000011112222333344445555`) and added automated repository secret-leak scanning before every release tag.
- **Multimodal & `@`-Mention Inputs (`crates/ncx-core/src/tools/git.rs`)**:
  - Workspace file attachments route through `WorkspacePathGuard::resolve_existing`, capped at `128 KiB`.
  - Image attachments validate extension and binary magic headers (PNG/JPEG/WebP), capped at `4 MiB`, encoded via pure-Rust RFC 4648 Base64 without external image decoders.
  - Git status invokes `git status --porcelain=v2 --branch` directly without a shell, using sanitized env and a strict `3s` timeout.
- **MCP Resources & Prompts (`crates/ncx-core/src/mcp/manager.rs`)**:
  - `resources/read` and `prompts/get` strictly require the server to be explicitly `trusted` and connected, enforce JSON-RPC message byte limits (`4 MiB`), and maintain `mcp:` vault key namespace isolation.
- **Diagnostic Logs & Crash Hook (`crates/ncx-core/src/diagnostics.rs`)**:
  - Rotating logs bounded to `3 × 2 MiB`; every log line, crash report, and diagnostic bundle passes through `redact_secrets` scrubbing `mf_api_*`, `sk-*`, `Bearer *`, and `Authorization` / `X-Api-Key` headers.
- **Adversarial & Fuzz Coverage (`fuzz/`, `tests/e2e_harness.rs`)**:
  - Added 5 `cargo-fuzz` targets plus deterministic CI adversarial tests confirming zero panics on malformed UTF-8, NUL bytes, UNC paths, Windows ADS streams, DOS reserved names, and oversized payloads.

---

## 4. Residual Risks & Operational Guidance

1. **Unsigned Open-Source Installers**: By design, NCX-Agent ships unsigned open-source binaries/installers (no paid Authenticode or Apple Developer ID certificate). Users should verify `SHA256SUMS.txt`, `SHA512SUMS.txt`, or GitHub SLSA Build Provenance attestations (`gh attestation verify`) prior to installation.
2. **Linux Keyutils Session Persistence**: On minimal headless Linux sessions without a persistent user keyring daemon, `linux-keyutils-keyring-store` keys live in the kernel session keyring and may clear across reboots; re-entering the API key in Settings restores vault storage cleanly.
3. **User-Approved `run_command` Trust Boundary**: OS process confinement (`ncx-sandbox`) restricts blast radius and guarantees tree termination on timeout/cancel, while the primary boundary against destructive commands remains unconditional per-call human approval with static high-risk classification banners.

---

## 5. Final Sign-Off

All security invariants from `v0.1.0` remain intact and strengthened with OS process confinement, hybrid Post-Quantum Cryptography (`X25519MLKEM768` + `HKDF-SHA-512/ChaCha20-Poly1305` + `Ed25519/ML-DSA-65`), verified zero-CVE dependencies (`cargo audit --deny warnings`), deterministic E2E/soak tests, and live NCX Cloud verification on `Qwen/Qwen4-35B-A3B`. **NCX-Agent is cleared for `v1.0.0` GA public release.**

---

## 6. Post-1.0 Security Hardening Addendum (`v1.0.9` – `v1.1.0`)

- **`v1.0.9` — CWE-295 Unconditional TLS Verification**: Completely removed `danger_accept_invalid_certs(true)` and `allow_insecure_tls` across all Cloud and On-Prem profiles, resolving GitHub CodeQL `rust/disabled-certificate-check` (High) while upgrading On-Prem private HTTPS trust to `reqwest::Certificate::from_pem_bundle`.
- **`v1.1.0` — Persistent Memory Security Review**:
  - **Zero new external crates / 0 CVEs** (`cargo audit --deny warnings`, `#![forbid(unsafe_code)]` intact).
  - **Anti-Poisoning**: Opt-In Off by default, `Ask Before Saving` default, and unconditional `RiskLevel::HighRisk` user-approval escalation on `memory_save` / `memory_forget` after any untrusted tool/file/MCP data in a turn (verified by `e2e_persistent_memory_tools_approval_escalation_and_opt_in_default`).
  - **Secret & Path Isolation**: All memory text scrubs API keys, Bearer tokens, and PEM private keys before disk writes or opt-in `/v1/embeddings` calls; per-workspace stores use opaque SHA-256 filenames (`0o700` / user-SID NTFS ACLs); `X-NCX-Context-Pin` is an opaque SHA-256 token sent strictly on Cloud profiles; `.ncx-agent/MEMORY.md` requires explicit user trust; local PQ `HKDF-SHA-512 + ChaCha20-Poly1305` encryption covers memory files transparently.
