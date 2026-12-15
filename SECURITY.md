# Security Policy

Security is a first-class design requirement of **NCX-Agent**. For architectural details and our completed codebase audit, see:
- [`docs/SECURITY_MODEL.md`](docs/SECURITY_MODEL.md)
- [`docs/SECURITY_AUDIT.md`](docs/SECURITY_AUDIT.md) *(v0.1.0 baseline audit)*
- [`docs/SECURITY_AUDIT_v1.0.md`](docs/SECURITY_AUDIT_v1.0.md) *(v1.0.0 GA security, Post-Quantum & RCE audit)*

---

## Supported Versions

Only the latest minor release receives active security patches and dependency updates.

| Version | Supported |
|---|---|
| `1.4.x` *(Current)* | :white_check_mark: Yes |
| `1.3.x` | :white_check_mark: Security patches |
| `< 1.3.0` | :x: No |

---

## Reporting a Vulnerability

**Please do NOT open a public GitHub issue for security vulnerabilities, RCE exploits, credential leaks, or sandbox bypasses.**

Instead, please report suspected vulnerabilities privately using **GitHub Security Advisories**:

1. Navigate to [https://github.com/y3tiCrypto/ncx-agent/security/advisories/new](https://github.com/y3tiCrypto/ncx-agent/security/advisories/new).
2. Provide a clear description of the vulnerability, affected file(s) or version, step-by-step reproduction or proof-of-concept, and potential impact.

### What to Expect

- **Acknowledgment**: Within **48 hours** of submission.
- **Triage & Assessment**: Within **5 business days**, including severity classification and remediation plan.
- **Fix & Coordinated Disclosure**: Critical/High RCE or credential-exposure issues are prioritized for immediate patching, accompanied by regression tests and a transparent entry in [`docs/SECURITY_AUDIT.md`](docs/SECURITY_AUDIT.md) and [`docs/CHANGE_LOG.md`](docs/CHANGE_LOG.md).

---

## Scope & High-Priority Security Areas

We are especially interested in reports involving:

- **Remote Code Execution (RCE)** or approval-gate bypasses in `run_command`, Multi-Agent Swarm workers (`/swarm`), scheduled automations (`/schedule`), declarative workflows (`/run-workflow`), or MCP `stdio` server spawning
- **Workspace Confinement Bypasses** in `WorkspacePathGuard` (path traversal, symlink/junction escapes, TOCTOU races, Windows UNC/device/ADS paths, or Swarm Git worktree handling)
- **Credential Exposure** (API keys or MCP secrets leaking into logs, config files, error strings, redirects, Persistent Memory auto-capture, or child process environments)
- **Indirect Prompt Injection & Memory Poisoning** (bypassing untrusted workspace `SKILL.md` / `MEMORY.md` gates, Auto-Memory untrusted-turn taint confirmation, tool-name collisions, or Plan-mode read-only enforcement)
- **TLS / SSRF / Redirect Weaknesses** (especially Cloud profile `*.ncx.one` HTTPS pinning, built-in `fetch_url` / `Web` panel anti-SSRF IP pinning, PyPI `ncx-sdk` Cloud-only checks, or On-Prem air-gap isolation)
- **Supply-Chain / Dependency CVEs** in `Cargo.lock`

---

## Out of Scope

- Security issues in third-party MCP servers explicitly installed and trusted by the user
- Intentionally disabling built-in protections (for example, setting `X-NCX-Privacy-Shield: off`)
- Vulnerabilities on the remote NCX Cloud API itself (please report those directly to NuCompute Exchange)
