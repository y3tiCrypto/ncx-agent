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
| `1.0.x` *(GA)* | :white_check_mark: Yes |
| `0.9.x` *(RC)* | :white_check_mark: Yes |
| `< 0.9.0` | :x: No |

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

- **Remote Code Execution (RCE)** or approval-gate bypasses in `run_command` or MCP `stdio` server spawning
- **Workspace Confinement Bypasses** in `WorkspacePathGuard` (path traversal, symlink/junction escapes, TOCTOU races, Windows UNC/device/ADS paths)
- **Credential Exposure** (API keys or MCP secrets leaking into logs, config files, error strings, redirects, or child process environments)
- **Indirect Prompt Injection Escalation** (bypassing untrusted workspace `SKILL.md` gates, tool-name collisions, or Plan-mode read-only enforcement)
- **TLS / SSRF / Redirect Weaknesses** (especially Cloud profile `*.ncx.one` HTTPS pinning or On-Prem TLS isolation)
- **Supply-Chain / Dependency CVEs** in `Cargo.lock`

---

## Out of Scope

- Security issues in third-party MCP servers explicitly installed and trusted by the user
- Intentionally disabling built-in protections (for example, setting `X-NCX-Privacy-Shield: off` or enabling `allow_insecure_tls` on an untrusted network)
- Vulnerabilities on the remote NCX Cloud API itself (please report those directly to NuCompute Exchange)
