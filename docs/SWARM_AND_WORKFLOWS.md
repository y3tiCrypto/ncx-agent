# Multi-Agent Swarm Mode, Slash Commands, Automations & Right-Hand Workspace Panel

Introduced in **NCX-Agent v1.4.0**, this guide covers the Antigravity-parity multi-agent orchestration, slash-command workflow, pure-Rust scheduler/workflows, and 5-tab right-hand workspace drawer.

---

## 1. Multi-Agent Swarm Mode (`/swarm` & `/teamwork`)

Swarm Mode coordinates multiple specialist AI agents working in parallel across live NCX models to plan, implement, audit, and synthesize complex multi-file goals.

### Launching a Swarm

- **`/swarm <goal>`**: The **Coordinator Agent** inspects your workspace index, dynamically decomposes `<goal>` into `2..=N` independent specialist worker briefs (respecting your configured `Max Concurrent Workers`), announces assignments on the shared `@mention` Message Board, executes workers in parallel, and synthesizes one unified final report.
- **`/teamwork <project>`**: Launches a structured 3-role preset (**`@architect`** · Lead Architect, **`@builder`** · Pragmatic Implementer, and **`@reviewer`** · Security & Quality Reviewer) capped to your concurrency setting.
- You can also launch either preset directly from the **Swarm** tab in the right-hand Workspace Panel.

### Configurable Swarm Settings (**Settings → Models & Inference**)

| Setting | Default | Range / Options | Description |
| :--- | :--- | :--- | :--- |
| **Max Concurrent Workers** | `4` | `1` – `8` | Bounded Tokio `Semaphore` controlling how many worker agents run simultaneously. |
| **Swarm Soft Spend Cap (USD)** | `$1.00` | `$0.25` – `$25.00` | Pauses the Swarm in `Paused (Spend Cap)` before final synthesis if cumulative spend crosses the threshold, letting you click **Continue Over Cap** or **Stop Swarm**. |
| **Max Steps / Worker** | `12` | `2` – `30` | Hard per-worker tool-call ceiling preventing runaway loops. |
| **Specialist Model Routing** | `Auto` | `Auto` / `Active Only` | When `Auto`, routes coding workers to live `Coding & SWE` models, reviewers/architects to `Deep Reasoning` models, and writers to `Fast & Edge` models (falling back cleanly to your active model). |
| **Worker Workspace Isolation** | `Shared + Lock` | `Shared + Lock` / `Git Worktree` | `Shared + Lock` serializes concurrent writes to the same file path via deadlock-free sorted `WorkspaceFileLocks`. `Git Worktree` spawns detached temporary Git worktrees per worker and cleans them up automatically on exit. |

### Shared `@mention` Message Board & Steering

- The Coordinator and every Worker post progress updates (`@builder`, `@reviewer`, `@coordinator`, `@all`) to the bounded `SwarmBoard` (200-message ring buffer).
- While a Swarm is active, you can steer it live from the **Swarm** tab's bottom input box (e.g., `@coordinator focus on edge cases in parser.rs`) or halt it immediately with **Stop Swarm** (or the main **Stop** button).

### Swarm Security Invariants

- **Central Approval Gate**: Every mutating file edit, shell command, or MCP tool call issued by any Swarm worker routes through the exact same central **`ApprovalBroker`** and **`WorkspacePathGuard`** as single-agent mode, clearly tagged as **`Swarm Worker (<name>) · ...`**.
- **Read-Only Role Confinement**: `architect`, `reviewer`, `auditor`, `planner`, and `researcher` workers automatically run in **`Plan (Read-Only)`** mode so they cannot mutate files or execute shell commands.

---

## 2. Full Antigravity Slash-Command Reference

Typing `/` in the chat composer opens the vertical Antigravity-style command menu with icons and descriptions:

| Command | Behavior |
| :--- | :--- |
| `/btw <question>` | Runs a concurrent one-shot side query in a dismissible floating card above the composer **without interrupting or queuing** an active streaming turn. |
| `/goal <objective>` | Launches a high-persistence autonomous turn (elevated step ceiling up to `30` steps) with explicit verification requirements. |
| `/plan [task]` | Switches to **Plan (Read-Only)** mode. When `<task>` is given, generates a structured implementation plan with a one-click **`Approve & Execute Plan`** button below the turn. |
| `/grill-me <idea>` | Interviews you with 4–6 targeted clarifying questions to surface assumptions, edge cases, and security boundaries before planning. |
| `/boost <task>` | Runs 3 parallel specialist passes (**Architect**, **Security & Edge-Case Auditor**, **Pragmatic Implementer**) concurrently via `tokio::join!` and synthesizes one unified answer. |
| `/swarm <goal>` | Launches the Multi-Agent Swarm Coordinator + parallel Workers and opens the right-hand **Swarm** tab. |
| `/teamwork <project>` | Launches the 3-role Swarm preset (`@architect`, `@builder`, `@reviewer`). |
| `/browser [url or query]` | Opens the right-hand **Web** panel and loads the URL via our SSRF-hardened Web Reader (or runs `web_search` for keywords). |
| `/schedule <spec> <task>` | Creates a persisted one-shot timer (`15m`, `2h`, `1d`) or standard 5-field UTC cron job (`"*/30 * * * *"`). |
| `/automation [goal]` | Opens **Scheduled Automations** in the right-hand **Context** tab or helps design a recurring schedule. |
| `/learn [topic]` | Reflects on recent turns, fixes, and rules to capture reusable lessons into Persistent Memory or draft a Skill. |
| `/run-workflow [slug] [input]` | Lists or runs a declarative `.ncx-agent/workflows/<slug>.json` pipeline or parallel workflow. |
| `/compact` | Summarizes older turns to reclaim RAM and context window (auto-distilling takeaways when Persistent Memory is enabled). |
| `/remember [--global] <note>` | Saves a secret-scrubbed note directly to Workspace or Global Persistent Memory. |
| `/memory`, `/plugin`, `/skills`, `/mcp`, `/stats` | Navigates straight to Persistent Memory, Extensions/Skills, MCP Servers, or Usage & Telemetry. |
| `/model <query>` | Fuzzy-switches the active live NCX model on the fly and automatically clamps `num_ctx` if needed. |
| `/image <prompt>`, `/video <prompt>` | Auto-routes media generation to NCX FLUX.2 / FLUX.1 or Wan 2.2 and swaps back to your chat model. |
| `/agent`, `/chat`, `/clear`, `/help` | Mode switching, new chat, and inline help summary. |

---

## 3. Scheduled Automations (`/schedule`)

Scheduled jobs are persisted in `schedules.json` (up to `32` jobs) and evaluated every 15 seconds inside `BackendActor` using a pure-Rust, zero-dependency 5-field UTC cron matcher (`min hour day-of-month month day-of-week`) and duration parser (`5s`..=`30d`):

```text
/schedule 15m Check our latest release notes and list open follow-ups
/schedule "0 9 * * 1-5" Summarize key engineering priorities for today
```

- **Safety Default**: Unattended scheduled runs execute strictly in read-only safety mode (no unapproved workspace writes or shell execution).
- Manage jobs anytime in the right-hand **Context** tab (**Pause / Resume**, **Run Now**, **Delete**, or quick inline **+ Add**).

---

## 4. Declarative Workflows (`/run-workflow`)

Place declarative JSON workflows in `<workspace>/.ncx-agent/workflows/<slug>.json` (or your global `workflows/` folder) with zero arbitrary script execution:

```json
{
  "name": "Security & Quality Review",
  "description": "Runs threat modeling and edge-case checks in parallel",
  "mode": "parallel",
  "steps": [
    {
      "name": "Threat Check",
      "prompt": "Audit {{input}} for RCE, SSRF, and credential exposure."
    },
    {
      "name": "Edge Cases",
      "prompt": "Identify boundary conditions and missing tests in {{input}}."
    }
  ]
}
```

- **`"mode": "pipeline"`** runs steps sequentially, passing each step's result into `{{prev}}`.
- **`"mode": "parallel"`** fans out steps concurrently (bounded by `SwarmConfig.max_concurrent_workers`) and combines the outputs.
- Enforces strict slug validation, canonical path confinement, a `128 KiB` file cap, and a maximum of `12` steps per workflow.

---

## 5. Right-Hand 5-Tab Workspace Panel

Toggle the resizable right-hand panel (`300px`–`680px`) from the top-right bar (or automatically via **`Review`**, `/browser`, `/swarm`, `/schedule`):

1. **`Changes`**: Inspect per-turn diffs (`For Turn` + one-click **Revert Turn**) or live uncommitted workspace edits (`Workspace Git` via shell-free `git diff HEAD` + untracked file previews).
2. **`Files`**: Filter **`Created & Touched`** files vs. **`All Files`** (with live search) and click any file for an inline read-only syntax-highlighted preview (capped at `256 KiB`) with **`@ Attach`** and **`Copy`**.
3. **`Swarm`**: Live Coordinator header, spend meter, worker cards with spinners/models/tokens/output drawers, shared `@mention` Message Board, steering input, and quick `/swarm` / `/teamwork` launcher.
4. **`Web`**: 100% pure-Rust SSRF-hardened Web Reader with Back/Forward/URL bar, readable content view, collapsible clickable **`Page Links`**, **`Summarize in Chat`**, **`Attach`**, **`Open External ↗`**, and **`Session History`**.
5. **`Context`**: Full Session Usage, 1M Context Budget meter, Runtime metadata, Persistent Memory savings, and the live **Scheduled Automations** manager.
