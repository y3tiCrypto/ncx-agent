# Skills (`SKILL.md`) and MCP Servers Guide

NCX-Agent supports two first-class extensibility mechanisms modeled after Antigravity: **Skills** for structured Markdown instructions and **Model Context Protocol (MCP)** servers for external tools and resources.

---

## 1. Skills (`SKILL.md`)

Skills are reusable instruction modules stored as `<slug>/SKILL.md` with lightweight YAML frontmatter:

```markdown
---
name: Rust Performance Reviewer
description: Reviews Rust code for unnecessary allocations, blocking async calls, and lock contention.
---

# Instructions

1. Check for `std::sync::Mutex` guards held across `.await` boundaries.
2. Flag unbounded buffers when reading network streams or files.
3. Suggest `Arc<str>` or borrowing where strings are cloned in hot loops.
```

### Discovery Locations & 16 Built-In Starter Skills

NCX-Agent automatically discovers skills from three tiers:
1. **Built-In Starter Skills Pack (16 Skills)** *(pre-trusted, **disabled by default** = 0 prompt tokens until toggled on)*:
   - Hand-audited pure-Markdown skills covering Core Workflow (`concise-planning`, `verification-before-completion`, `brainstorming`, `systematic-debugging`), Security (`skill-security-audit`, `threat-modeling-expert`, `api-security-best-practices`), Quality & Accessibility (`code-review-checklist`, `ui-a11y`), Writing & AI Craft (`documentation-templates`, `copy-editing`, `prompt-engineering`), and Engineering (`test-driven-development`, `rust-pro`, `python-pro`, `sql-pro`).
   - Zero executable scripts are bundled; full upstream attribution lives in [`docs/THIRD_PARTY_SKILLS_LICENSES.md`](THIRD_PARTY_SKILLS_LICENSES.md). Filter them anytime with the **All / Active / Custom / Starter** bar in the **Skills** tab.
2. **Global User Skills** *(trusted by default)*:
   - Windows: `%APPDATA%\ncx-agent\skills\<slug>\SKILL.md`
   - macOS: `~/Library/Application Support/ncx-agent/skills/<slug>/SKILL.md`
   - Linux: `~/.config/ncx-agent/skills/<slug>/SKILL.md`
3. **Workspace Skills** *(untrusted by default until explicitly approved)*:
   - `<workspace>/.ncx-agent/skills/<slug>/SKILL.md`
   - `<workspace>/.agent/skills/<slug>/SKILL.md`

### One-Click Sanitized Local Skill Importer

Click **`Import Skill...`** in the **Skills** tab to import any external `SKILL.md` file into your Global skills library:
- Copies **strictly the Markdown `SKILL.md` file only** — any sibling `.py`, `.sh`, `.js`, or binary scripts in a skill folder are ignored and never copied.
- Enforces valid UTF-8, zero NUL bytes, a `256 KiB` size cap, and strict lowercase slug validation (`^[a-z0-9][a-z0-9_-]{0,63}$`).
- Imported skills start disabled by default until you toggle them on.

### Workspace Skill Trust Model

To prevent **indirect prompt injection** from untrusted cloned repositories:
- Workspace skills appear in the **Skills** tab marked **`Untrusted Workspace Skill`** and **cannot be enabled** until you inspect their `SKILL.md` content and click **Trust Skill**.
- Only canonical paths strictly contained inside the skill root are loaded (symlinks escaping the directory and files over 256 KiB are rejected).
- Skill bodies are loaded **lazily** on demand only when enabled for a turn or inspected in the UI, keeping RAM usage minimal.

---

## 2. Model Context Protocol (MCP) Servers

NCX-Agent includes a native Rust JSON-RPC 2.0 MCP client (`protocolVersion: 2024-11-05`) supporting both **`stdio`** and **Streamable HTTP / SSE** transports.

### Adding the Official NCX MCP Server (`ncx-mcp`)

The official NCX Python SDK bundles `ncx-mcp` (exposing 15 live tools for GPU hardware discovery, bare-metal container rental, FLUX/Wan media generation, embeddings, and usage):

1. Install the NCX SDK:
   ```bash
   pip install ncx-sdk
   ```
2. Open the **MCP Servers** tab in NCX-Agent.
3. Under **MCP Credential Vault Helper**, save your API key under key name `mcp_ncx_api_key` (stored securely in your OS Credential Manager).
4. Click **+ Official NCX MCP Preset** — this creates a `ncx-compute` server entry referencing `"NCX_API_KEY": "${keyring:mcp_ncx_api_key}"` so **no plaintext key is ever saved into `mcp.json`**.
5. Review the command (`ncx-mcp`), click **Trust Server**, and click **Connect**.
6. Expand **Exposed Tools** to inspect discovered tools — each tool renders vertically with its monospace name and word-wrapped description directly beneath it so long tool docs stay readable and never stretch the card. Tools are automatically namespaced as `mcp__ncx-compute__<tool_name>` and exposed to the agent in **Agent** mode.

### Built-In `ncx-sdk` Update Checker & One-Click Upgrade (`v1.4.0`)

- **Local Detection (Offline, Zero Console Flash)**: Automatically inspects the installed `ncx-sdk` version via Python's `importlib.metadata` with `CREATE_NO_WINDOW`, `env_clear()`, and a 5-second timeout.
- **Cloud-Only PyPI Version Check**: When an NCX Cloud profile is active and `auto_check_updates` is enabled, NCX-Agent checks `https://pypi.org/pypi/ncx-sdk/json` over verified `rustls` HTTPS (`redirect::Policy::none()`, `512 KiB` cap) and displays an **`Update vX.Y.Z available`** badge in both **MCP Servers** and **Settings → About**.
- **On-Prem Zero-Network Guarantee**: On On-Prem profiles, PyPI checks are strictly skipped with zero outbound requests; only your local installed version is shown.
- **One-Click Upgrade + Reconnect**: Clicking **`Update ncx-sdk`** upgrades via shell-free `python -m pip install --user --upgrade ncx-sdk` (with virtualenv fallback), re-verifies the installed version, and automatically reconnects any connected `ncx-mcp` server so new tools load immediately.

### Custom `stdio` and Streamable HTTP/SSE Servers

Click **+ Add MCP Server** in the **MCP Servers** tab to add any standard MCP server:

- **`stdio` transport**:
  - Launches the executable **directly** (`Command::new(command).args(args)`) — **never** through `cmd /C` or `/bin/sh -c`, eliminating shell metacharacter injection.
  - Starts from a cleared environment (`env_clear()`) plus a minimal non-secret OS allowlist plus your explicit `env` overrides.
  - Any `env` value of the form `${keyring:<account>}` is resolved from the OS Credential Manager strictly within the `mcp:` key namespace (cannot read NCX `profile:*` API keys).
  - Connections automatically retry with capped exponential backoff (`1s → 2s → 4s`), and on disconnect or app shutdown NCX-Agent closes `stdin`, waits up to 2 seconds for clean exit, and terminates the child process (`kill_on_drop(true)`).
- **`Streamable HTTP / SSE` transport**:
  - Connects to `http://` or `https://` MCP endpoints with `redirect::Policy::none()` and a 4 MiB frame cap.
  - Supports both direct `application/json` responses and `text/event-stream` responses, plus `Mcp-Session-Id` session persistence.
  - Optional `Authorization: Bearer <secret>` header is pulled from the OS Credential Manager via `auth_vault_key` (`mcp:` namespace).

### Tools, Resources (`@mcp:`) & Prompts (`/mcp:`)

- **Tools**: Discovered tools appear under **Exposed Tools**, are namespaced as `mcp__<server>__<tool>`, and require interactive approval by default.
- **Resources (`resources/read`)**: Connected servers' exposed resources can be attached directly inside the chat composer via `@mcp:<server>/<uri>` autocomplete or clicked in the **Exposed Resources** section of the MCP tab.
- **Prompts (`prompts/get`)**: Connected servers' reusable prompt templates can be invoked directly via `/` slash autocomplete (`/mcp:<server>:<prompt>`) or from the **Exposed Prompts** section of the MCP tab.

### Tool Approval Policies for MCP

- By default, every MCP server is created with `require_approval: true` and `trusted: false`.
- Every MCP tool call pauses for interactive approval in the Chat view showing the target server, tool name, and exact JSON arguments.
- In **Plan (Read-Only)** and **Chat** modes, all MCP tool calls are automatically blocked.
- MCP tool results returned to the LLM are wrapped in `<tool_output ... untrusted_external_data="true">` delimiters to mitigate prompt injection from external API responses.
