# Contributing to NCX-Agent

Thank you for your interest in contributing to **NCX-Agent**! We welcome bug reports, security hardening improvements, documentation updates, and feature pull requests.

Please read our [Code of Conduct](CODE_OF_CONDUCT.md) and [Security Policy](SECURITY.md) before contributing.

---

## Development Setup

### Prerequisites
- **Rust `1.95+`** (Edition `2024`) with `rustfmt` and `clippy` components:
  ```bash
  rustup component add rustfmt clippy
  ```
- **`cargo-audit`** (for verifying zero CVEs across `Cargo.lock`):
  ```bash
  cargo install cargo-audit --locked
  ```
- **Linux only** (Ubuntu/Debian desktop headers for `eframe` + `linux-keyutils`):
  ```bash
  sudo apt-get install -y pkg-config libx11-dev libxcb-render0-dev libxcb-shape0-dev \
    libxcb-xfixes0-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev libegl1-mesa-dev libkeyutils-dev
  ```

### Build & Run Locally
```bash
git clone https://github.com/y3tiCrypto/ncx-agent.git
cd ncx-agent
cargo run --bin ncx-agent
```

---

## Architecture & Engineering Standards

Before making code changes, review [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) and [`docs/SECURITY_MODEL.md`](docs/SECURITY_MODEL.md). Every contribution must uphold these invariants:

1. **Zero `unsafe` Code**: `#![forbid(unsafe_code)]` is enforced at the workspace level (`Cargo.toml`). Do not introduce `unsafe` blocks.
2. **Latest Zero-CVE Dependencies**: New dependencies must be actively maintained, free of CVEs, and pass `cargo audit --deny warnings`. Prefer pure-Rust crates over C FFI libraries.
3. **Multi-Threading Discipline**:
   - Never perform network I/O, disk I/O, OS keyring calls, or blocking operations on the `eframe` UI thread.
   - Offload synchronous disk, regex, diff, and keyring operations to `tokio::task::spawn_blocking`.
   - Never hold a `std::sync::Mutex`/`RwLock` guard across `.await` (`await_holding_lock = "deny"`).
   - Use bounded channels (`mpsc`) and structured cancellation (`CancellationToken` / `TaskTracker`).
4. **Memory Hygiene**:
   - Bound all external buffers (network responses, SSE frames, file reads, command output, MCP frames).
   - Prefer borrowing and `Arc<str>` over per-frame cloning in `ncx-gui`.
   - Never load all conversation histories into RAM simultaneously.
5. **Security & Cross-Platform Boundaries**:
   - Never write API keys or credentials to JSON config files or logs; wrap secrets in `SecretString` (`ZeroizeOnDrop`).
   - All workspace file paths must flow through `WorkspacePathGuard`, and all Swarm workers / scheduled automations must uphold central `ApprovalBroker` and read-only default invariants.
   - Bundled Starter Skills (`crates/ncx-core/assets/bundled_skills/`) MUST remain strictly pure-Markdown (`SKILL.md` only, zero executable scripts) and disabled by default (`0` prompt tokens until enabled), with full license attribution in `docs/THIRD_PARTY_SKILLS_LICENSES.md`.
   - Never hardcode OS-specific paths (e.g., `r"g:\..."` or `/home/...`) in unit or GUI tests; always construct portable paths via `PathBuf::from(...).join(...)` so Windows, Linux, and macOS CI runners pass identically.
   - Never bypass user approval gates for `run_command` or untrusted workspace skills/MCP servers.

---

## Quality Gates (Run Before Opening a PR)

Every pull request must pass all four local checks cleanly (the same gates run in GitHub Actions CI):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit --deny warnings
```

To optionally run the live non-destructive NCX API smoke test (requires internet access to `https://api.ncx.one`):

```bash
cargo test -p ncx-core live_ncx_public_models_and_status_smoke_test -- --ignored --nocapture
```

---

## Commit Messages & Versioning

We follow [Conventional Commits](https://www.conventionalcommits.org/) to maintain a clear audit trail:

- `feat(core): ...` / `feat(gui): ...` — new user-facing features
- `fix(security): ...` / `fix(ci): ...` — bug or security fixes
- `docs: ...` — documentation updates inside `README.md` or `docs/`
- `chore: ...` — maintenance, dependency bumps, or release tooling
- `refactor: ...` / `test: ...` — refactoring or additional tests

When preparing a user-facing change, add an entry under `[Unreleased]` in [`docs/CHANGE_LOG.md`](docs/CHANGE_LOG.md).

---

## Pull Request Checklist

- [ ] Code compiles cleanly with zero warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [ ] Formatting verified (`cargo fmt --all -- --check`)
- [ ] Unit tests added or updated and all tests pass (`cargo test --workspace`)
- [ ] Dependency audit passes (`cargo audit --deny warnings`)
- [ ] Security-sensitive changes reviewed against [`docs/SECURITY_MODEL.md`](docs/SECURITY_MODEL.md)
- [ ] Documentation and [`docs/CHANGE_LOG.md`](docs/CHANGE_LOG.md) updated where applicable
