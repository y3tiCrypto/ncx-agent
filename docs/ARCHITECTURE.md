# NCX-Agent Architecture

NCX-Agent is organized as a **2-crate pure-Rust Cargo workspace** (`ncx-core` and `ncx-gui`) with `#![forbid(unsafe_code)]` enforced across all workspace crates.

## Workspace Layout

```text
ncx-agent/
├── Cargo.toml                         # Workspace manifest, latest verified deps, LTO release profile
├── crates/
│   ├── ncx-core/                      # Headless, display-independent Rust core library
│   │   └── src/
│   │       ├── config.rs              # AppConfig, Cloud/On-Prem profiles, validation & sanitization
│   │       ├── vault.rs               # SecretString (zeroize) + modular OS Credential Manager vault
│   │       ├── storage.rs             # Atomic JSON persistence & UUID-constrained conversation files
│   │       ├── ncx/
│   │       │   ├── types.rs           # NCX API v4.2.5 request/response/telemetry schemas
│   │       │   └── client.rs          # Pooled pure-Rust rustls client + bounded SSE parser
│   │       ├── security/
│   │       │   ├── mod.rs             # RiskLevel, ApprovalRequest, PolicyVerdict evaluator
│   │       │   ├── path_guard.rs      # Canonical workspace confinement (UNC/ADS/DOS/symlink guards)
│   │       │   └── command_guard.rs   # Risk classifier, env allowlist scrubber, bounded shell runner
│   │       ├── tools/
│   │       │   └── workspace.rs       # 6 built-in workspace tools + unified diff generator
│   │       ├── skills.rs              # Lazy SKILL.md discovery, frontmatter parser, workspace trust
│   │       ├── mcp/
│   │       │   ├── protocol.rs        # JSON-RPC 2.0 MCP types & safe tool namespacing
│   │       │   ├── stdio.rs           # Shell-free subprocess transport + ${keyring:...} resolution
│   │       │   ├── http.rs            # Streamable HTTP / SSE MCP transport
│   │       │   └── manager.rs         # Server lifecycle, tool registry, ncx-mcp preset
│   │       ├── agent/
│   │       │   ├── conversation.rs    # Compact ConversationSummary vs lazy Conversation + /compact
│   │       │   └── harness.rs         # Multi-turn agent loop, 16ms SSE coalescing, approval broker
│   │       └── runtime.rs             # Tuned Tokio runtime, BackendActor, structured shutdown
│   └── ncx-gui/                       # Pure-Rust native desktop application (eframe / egui 0.38)
│       └── src/
│           ├── main.rs                # Native window bootstrap & reactive repaint hook
│           ├── theme.rs               # Dark (default) & Light Antigravity palettes + diff renderer
│           ├── app.rs                 # eframe::App (logic/ui/on_exit) & bounded event drainer
│           └── views/
│               ├── mod.rs             # Top bar (title, privacy shield badge, theme/inspector toggles)
│               ├── sidebar.rs         # Collapsible left rail, workspace picker, chat list, profile pill
│               ├── chat.rs            # Timeline, thought drawers, approval banner, floating composer
│               ├── inspector.rs       # Right panel: telemetry, touched files, active skills/MCP
│               ├── skills.rs          # SKILL.md browser, trust gate, inspector, creation form
│               ├── mcp.rs             # MCP manager, vault helper, ncx-mcp preset, tool explorer
│               ├── usage.rs           # Account usage, receipt verifier, egui_plot charts, status
│               └── settings.rs        # Cloud/On-Prem profile editor, OS vault key entry, policies
└── docs/                              # Full documentation suite & completed Security/RCE Audit
```

---

## Multi-Threading & Concurrency Model

NCX-Agent separates UI rendering from all async I/O and blocking OS operations using an **Actor + Bounded Message Passing** design:

```mermaid
sequenceDiagram
    participant UI as Main UI Thread (eframe)
    participant Ch as Bounded Channels (mpsc 64 / 256)
    participant Actor as BackendActor (Tokio 2-4 Workers)
    participant Pool as spawn_blocking Pool (max 8)
    participant Net as NCX API / MCP

    UI->>Ch: try_send(UiCommand::SendPrompt)
    Ch->>Actor: recv()
    Actor->>Pool: Load enabled SKILL.md bodies
    Pool-->>Actor: Loaded skill texts
    Actor->>Net: POST /v1/chat/completions (SSE)
    loop 16ms Coalesced Chunks
        Net-->>Actor: SSE token deltas
        Actor->>Ch: CoreEvent::StreamDelta + ctx.request_repaint()
        Ch->>UI: try_recv() (max 64/frame)
    end
    opt Mutating / Shell / MCP Tool Call
        Actor->>Ch: CoreEvent::ApprovalRequired(req)
        Note over Actor: Awaits oneshot OR turn CancellationToken
        UI->>Ch: UiCommand::ResolveApproval(ApproveOnce/Reject)
        Ch->>Actor: ApprovalBroker::resolve()
    end
    Actor->>Pool: Atomic persist conversations/<uuid>.json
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
- **Optimized Release Profile**: `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"` produces a ~13 MiB self-contained executable.

---

## Local Storage Layout

All configuration and state live under your OS standard application configuration directory:

- **Windows**: `%APPDATA%\ncx-agent\`
- **macOS**: `~/Library/Application Support/ncx-agent/`
- **Linux**: `~/.config/ncx-agent/`

```text
ncx-agent/
├── config.json                 # Non-secret app settings & profiles (NO API keys)
├── mcp.json                    # Configured MCP servers (uses ${keyring:...} placeholders)
├── conversations_index.json    # Compact sidebar metadata index
├── conversations/
│   └── <uuid>.json             # Lazy-loaded individual conversation transcripts
└── skills/
    └── <slug>/SKILL.md         # Global user-owned skills
```

All JSON writes use atomic **temp-file → `sync_all()` → atomic rename** replacement to prevent file corruption on power loss or crash.
