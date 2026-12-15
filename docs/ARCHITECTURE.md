# NCX-Agent Architecture

NCX-Agent is organized as a **3-crate pure-Rust Cargo workspace** (`ncx-sandbox`, `ncx-core`, and `ncx-gui`):
- `ncx-core` and `ncx-gui` strictly enforce `#![forbid(unsafe_code)]`.
- `ncx-sandbox` is a tiny, audited leaf crate isolating minimal OS process confinement & storage ACL FFI (Windows Job Objects + user-SID NTFS ACLs, Linux Landlock LSM, macOS Seatbelt).

## Workspace Layout

```text
ncx-agent/
├── Cargo.toml                         # Workspace manifest, latest verified deps, LTO release profile
├── crates/
│   ├── ncx-sandbox/                   # Isolated OS confinement leaf crate (Job Objects / Landlock / Seatbelt / NTFS ACLs)
│   │   └── src/lib.rs                 # Safe Rust API wrapping audited platform confinement
│   ├── ncx-core/                      # Headless, display-independent Rust core library (#![forbid(unsafe_code)])
│   │   ├── src/
│   │   │   ├── config.rs              # AppConfig, schema_version, Cloud/On-Prem profiles, ModelSortOrder, a11y
│   │   │   ├── crypto.rs              # HKDF-SHA-512 + ChaCha20-Poly1305 at-rest encryption & SHA-256 pinning
│   │   │   ├── diagnostics.rs         # Secret-redacted rotating logs (3x2 MiB), crash hook & diagnostics bundle
│   │   │   ├── updater.rs             # Cloud-only hybrid Ed25519 + NIST FIPS 204 ML-DSA-65 release verifier
│   │   │   ├── vault.rs               # SecretString (zeroize) + native OS Credential Manager vault
│   │   │   ├── storage.rs             # Atomic JSON, corrupt-file quarantine, encrypted storage, export & wipe
│   │   │   ├── ncx/
│   │   │   │   ├── types.rs           # NCX API v4.2.5 schemas, multimodal parts, param-size & A-Z model sorting
│   │   │   │   └── client.rs          # Pooled rustls (X25519MLKEM768 PQ-TLS), pre-stream retries, bounded SSE
│   │   │   ├── security/
│   │   │   │   ├── mod.rs             # RiskLevel, ApprovalRequest, PolicyVerdict evaluator
│   │   │   │   ├── path_guard.rs      # Canonical workspace confinement (UNC/ADS/DOS/symlink guards)
│   │   │   │   └── command_guard.rs   # Risk classifier, env scrubber, streaming confined shell runner
│   │   │   ├── tools/
│   │   │   │   ├── workspace.rs       # 6 built-in workspace tools + unified diff generator
│   │   │   │   └── git.rs             # Shell-free git status, workspace index & bounded multimodal attachments
│   │   │   ├── skills.rs              # Lazy SKILL.md discovery, frontmatter parser, workspace trust
│   │   │   ├── memory/
│   │   │   │   ├── mod.rs             # MemoryEntry, secret/tag scrubbing, dedup & opaque X-NCX-Context-Pin
│   │   │   │   ├── search.rs          # Zero-token pure-Rust BM25 + opt-in NCX /v1/embeddings cosine fusion
│   │   │   │   └── store.rs           # Atomic hashed-path JSON/PQ-encrypted store & .ncx-agent/MEMORY.md gate
│   │   │   ├── mcp/
│   │   │   │   ├── protocol.rs        # JSON-RPC 2.0 MCP types (tools, resources, prompts) & safe namespacing
│   │   │   │   ├── stdio.rs           # Shell-free subprocess transport + mcp:-scoped ${keyring:...} resolution
│   │   │   │   ├── http.rs            # Streamable HTTP / SSE MCP transport
│   │   │   │   └── manager.rs         # Lifecycle, backoff reconnect, resources/read, prompts/get, ncx-mcp preset
│   │   │   ├── agent/
│   │   │   │   ├── budget.rs          # Pre-flight token estimator up to 1M CTX (1,048,576 tokens)
│   │   │   │   ├── checkpoint.rs      # 16 MiB bounded FIFO pre-mutation snapshots & WorkspacePathGuard revert
│   │   │   │   ├── conversation.rs    # Compact ConversationSummary vs lazy Conversation + /compact
│   │   │   │   └── harness.rs         # Multi-turn agent loop, 16ms SSE coalescing, swarm tool-call fallback
│   │   │   └── runtime.rs             # Tuned Tokio runtime, BackendActor, queued prompts, structured shutdown
│   │   └── tests/
│   │       ├── e2e_harness.rs         # Deterministic mock-NCX E2E, 200-turn soak & adversarial parser tests
│   │       └── e2e_live_ncx.rs        # Live NCX Cloud E2E suite (Qwen 4 35B, env-injected ephemeral key)
│   └── ncx-gui/                       # Pure-Rust native desktop app (eframe / egui 0.38, #![forbid(unsafe_code)])
│       └── src/
│           ├── main.rs                # GUI subsystem (PE=2), crash hook, native icon & reactive repaint hook
│           ├── theme.rs               # Dark/Light + WCAG AAA High-Contrast palettes, zoom & reduced motion
│           ├── icons.rs               # DPI-independent pure-vector geometric icon library
│           ├── highlight.rs           # Zero-dependency, zero-CVE syntax highlighter & copyable code cards
│           ├── app.rs                 # eframe::App (logic/ui/on_exit), shortcuts & drag-and-drop handler
│           └── views/
│               ├── mod.rs             # Top breadcrumb, Git branch pill, Cloud/Shield/Update pills, toggles
│               ├── sidebar.rs         # Collapsible left rail, Pinned & Projects, chat search, profile pill
│               ├── chat.rs            # Streaming timeline, diffs/revert, queue tray, @-mentions, model modal
│               ├── inspector.rs       # Right panel: usage, 1M Context Budget meter, memory/folding savings
│               ├── memory.rs          # Persistent Memory manager, budget KPIs, trust gate, JSON/MD export
│               ├── skills.rs          # SKILL.md browser, trust gate, inspector, creation form
│               ├── mcp.rs             # MCP manager, vault helper, ncx-mcp preset, tools/resources/prompts
│               ├── usage.rs           # Account usage, receipt verifier, fleet GPU distribution charts, status
│               └── settings.rs        # Unified egui::Modal two-column Settings (Connection, PQ/Sandbox, A11y)
├── fuzz/                              # 5 cargo-fuzz targets (SSE, commands, skills, MCP JSON, path guard)
├── packaging/                         # Windows Inno Setup (.iss), Linux (.deb), macOS (.dmg) scripts
└── docs/                              # Documentation suite, changelog & v0.1.0 / v1.0.0 Security Audits
```

---

## Multi-Threading & Concurrency Model

NCX-Agent separates UI rendering from all async I/O and blocking OS operations using an **Actor + Bounded Message Passing** design:

```mermaid
sequenceDiagram
    participant UI as Main UI Thread
    participant Ch as Bounded Channels
    participant Backend as BackendActor
    participant Pool as Blocking Pool
    participant Net as NCX API and MCP

    UI->>Ch: try_send UiCommand SendPrompt
    Ch->>Backend: recv command
    Backend->>Pool: Load enabled SKILL.md bodies
    Pool-->>Backend: Loaded skill texts
    Backend->>Net: POST /v1/chat/completions SSE
    loop 16ms Coalesced Chunks
        Net-->>Backend: SSE token deltas
        Backend->>Ch: CoreEvent StreamDelta and request_repaint
        Ch->>UI: try_recv max 64 per frame
    end
    opt Mutating or Shell or MCP Tool Call
        Backend->>Ch: CoreEvent ApprovalRequired
        Note over Backend: Awaits oneshot or CancellationToken
        UI->>Ch: UiCommand ResolveApproval
        Ch->>Backend: ApprovalBroker resolve
    end
    Backend->>Pool: Atomic persist conversation JSON
```

### Concurrency Invariants

1. **Non-Blocking UI Thread**: `eframe::App::logic` and `ui` never block on network I/O, disk I/O, OS Keyring calls, or locks. `NcxRuntime::send` and `try_recv_event` are strictly non-blocking, draining at most 64 events per frame.
2. **Tuned Thread Pools**: Tokio is built explicitly with `worker_threads = available_parallelism().clamp(2, 4)` and `max_blocking_threads(8)` so high-core desktops do not allocate dozens of idle worker stacks.
3. **Mandatory `spawn_blocking` Offload**: Synchronous OS Keyring IPC (`keyring-core`), atomic file writes, workspace directory walks (`ignore`/`regex`), unified diff generation (`similar`), and `SKILL.md` scanning all execute on Tokio's blocking pool so async network workers never stall.
4. **SSE Delta Coalescing**: Fast inference streams (e.g., 200+ tok/s speculative decoding) are coalesced over a 16ms window before crossing channels, preventing channel backpressure and UI layout thrashing.
5. **Lock Discipline**: Workspace Clippy lints deny `await_holding_lock` and `await_holding_refcell_ref`. Short-lived `std::sync::Mutex` maps (such as `ApprovalBroker` and MCP pending request tables) are locked only for O(1) insert/remove with nesting depth 1. Status snapshots use lock-free `tokio::sync::watch`.
6. **Structured Cancellation & Zero-Zombie Teardown**: A hierarchical `CancellationToken` (`root_cancel -> turn_cancel`) paired with `tokio_util::task::TaskTracker` guarantees that clicking **Stop** aborts streams and kills active child commands immediately, and closing the window gracefully tears down all `stdio` MCP servers (`close stdin -> 2s grace -> kill`) and flushes the active conversation before exiting.
7. **Panic Isolation**: Spawned agent turns execute inside a supervised `JoinHandle` wrapper that catches unexpected task panics and returns a clean error event instead of hanging the UI.

---

## Memory Optimization Architecture

NCX-Agent targets a lean, stable working set even across long multi-hour coding sessions:

- **Lazy Single-Conversation Residency**: The sidebar holds only compact `ConversationSummary` metadata (~200 bytes/chat). Full turn histories live on disk in `conversations/<uuid>.json`; switching conversations flushes and drops the previous `Conversation` and resets `CommonMarkCache`.
- **Boxed Enum Variants**: Heavy variants (`ConversationTurn::Assistant(Box<AssistantTurn>)`, `McpTransport::Stdio(Box<...>)`, `InternalEvent::TurnCompleted`) are boxed to keep stack/vector element sizes compact (e.g., `ConversationTurn` reduced from 328 bytes to ~72 bytes).
- **Zero-Copy Shared Strings**: Immutable catalog IDs, model names, profile endpoints, and conversation titles use `Arc<str>` and `Arc<[ModelInfo]>` to prevent per-frame string cloning.
- **Reusable Bounded Buffers**: The SSE parser reuses one 4 KiB-preallocated `Vec<u8>` line buffer (hard-capped at 4 MiB); file reads cap at 512 KiB; shell command capture caps at 512 KiB; stored tool previews clamp to 32 KiB; `/compact` summarizes older turns and calls `shrink_to_fit()`.
- **No Heavy Grammar Bloat**: `egui_commonmark` runs without `syntect`/`bincode`/`yaml-rust` (saving ~10 MiB of static grammar RAM and eliminating unmaintained transitive crates) and without `fetch`/`load-images`.
- **Single Pooled HTTP Client**: One `reqwest::Client` per active profile (`pool_max_idle_per_host(4)`, `pool_idle_timeout(30s)`) shares TLS sessions and HTTP/2 streams.
- **Reactive-Only GUI Repainting**: The UI repaints only on user interaction or when `EventBridge` pushes new events and triggers `ctx.request_repaint()`, keeping idle CPU near 0%.
- **Optimized Release Profile**: `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"` produces a `~14 MiB` self-contained executable (Windows `PE Subsystem = 2` GUI binary with zero console window).

---

## Local Storage Layout

All configuration and state live under your OS standard application configuration directory (hardened with Unix `0o700` permissions or Windows user-SID NTFS ACLs):

- **Windows**: `%APPDATA%\ncx-agent\`
- **macOS**: `~/Library/Application Support/ncx-agent/`
- **Linux**: `~/.config/ncx-agent/`

```text
ncx-agent/
├── config.json                 # Schema-versioned non-secret settings & profiles (NO API keys)
├── mcp.json                    # Configured MCP servers (uses ${keyring:...} placeholders)
├── conversations_index.json    # Compact sidebar metadata index
├── conversations/
│   └── <uuid>.json             # Lazy-loaded transcripts (optional HKDF-SHA-512 + ChaCha20-Poly1305)
├── logs/
│   ├── ncx-agent.log           # Secret-redacted rotating diagnostic logs (3 x 2 MiB)
│   └── crash-<ts>.txt          # Secret-redacted panic crash summaries (if any)
└── skills/
    └── <slug>/SKILL.md         # Global user-owned skills
```

All JSON writes use atomic **temp-file → `sync_all()` → atomic rename** replacement, and unreadable JSON files are quarantined to `<name>.corrupt.<timestamp>.bak` rather than silently discarded.
