# Getting Started with NCX-Agent

This guide walks through building NCX-Agent from source, connecting to either **NCX Cloud** or an **On-Premises / LAN NCX Orchestrator**, and using the daily Antigravity-style workflow.

---

## 1. Prerequisites

- **Rust Toolchain**: `rustc 1.95+` (Edition `2024`, tested on `rustc 1.100.0`). Install via [rustup.rs](https://rustup.rs/).
- **Windows**: MSVC Build Tools (standard with `x86_64-pc-windows-msvc`), OpenGL driver support.
- **Linux**: Standard X11 or Wayland desktop libraries + Linux kernel keyutils (`keyctl`) for native secret storage.
- **macOS**: Xcode Command Line Tools + macOS Keychain.

---

## 2. Build & Launch

```bash
git clone https://github.com/y3tiCrypto/ncx-agent.git
cd ncx-agent

# Build optimized release binary (~13 MiB self-contained executable)
cargo build --release --bin ncx-agent

# Launch NCX-Agent
cargo run --release --bin ncx-agent
```

The release binary is output to `target/release/ncx-agent` (or `target\release\ncx-agent.exe` on Windows).

---

## 3. Connecting to NCX Cloud

1. Open **Settings** from the left navigation rail.
2. Select **NCX Cloud (Global)** (active by default) and choose your preferred regional gateway:
   - `https://api.ncx.one/v1` — Global Anycast (default)
   - `https://api-lon-01.ncx.one/v1` — UK London Direct (600s timeout, recommended for long DeepSeek-R1 / 64k–128k reasoning runs)
   - `https://api-us-01.ncx.one/v1` — US East Gateway
   - `https://api-sgp-01.ncx.one/v1` — APAC Singapore Gateway
   - Plus NCX Edge Ingress endpoints (`edge-slc-01`, `edge-nyc-01`, `edge-lon-01`, `edge-buh-01`).
3. Under **API Key (OS Credential Manager)**, paste your NCX key (`sk-mf-...` or `sk-ncx-...`) and click **Save Key to Vault**.
   - Your key is stored directly in **Windows Credential Manager / macOS Keychain / Linux Kernel Keyutils** — never written to `config.json`.
4. Click **Test Connection** to verify gateway latency and pull the live model catalog from `GET /v1/models`.

---

## 4. Connecting to an On-Premises / LAN NCX Orchestrator

NCX-Agent supports pointing at a private local or LAN NCX orchestrator (such as an internal DGX Spark cluster or air-gapped enterprise unit):

1. Open **Settings** → select **NCX On-Prem (LAN)** (or expand **+ Add New Cloud or On-Prem Profile** to create multiple named profiles).
2. Set **On-Prem Orchestrator URL** to your LAN endpoint, for example:
   - `http://192.168.1.50:8080/v1`
   - `https://ncx.internal.corp/v1`
3. **TLS Certificates (Recommended for HTTPS LAN)**:
   - Click **Select PEM...** next to **Custom Root CA (PEM)** to pin your organization's internal CA certificate.
   - Only enable **Allow self-signed TLS certificates** on a trusted, isolated LAN when no CA bundle is available. *(Note: self-signed TLS bypass is structurally impossible on Cloud profiles.)*
4. **Authentication**:
   - If your LAN orchestrator requires an API key, save it via **Save Key to Vault**.
   - If your LAN orchestrator runs unauthenticated on a private subnet, leave **Allow unauthenticated LAN requests** checked.
5. Click **Test Connection**. You can switch seamlessly between Cloud and On-Prem profiles at any time using the bottom-left **Profile Switcher Pill** in the sidebar.

---

## 5. Daily Workflow & Controls

- **Dark / Light Mode**: Starts in **Dark Mode** by default. Click **Light Mode / Dark Mode** in the top-right bar (or in Settings) to toggle instantly.
- **Workspace Selection**: Click **Open** in the sidebar's `WORKSPACE` card to pick a project folder. All built-in file tools (`read_file`, `list_dir`, `search_files`, `write_file`, `edit_file`) and `run_command` are strictly confined to this folder.
- **On-the-Fly Model Switching**: Click the **Model: ... ▾** pill inside the floating chat composer to search and switch between live NCX models mid-conversation without losing chat context.
- **Reasoning & Agent Modes**:
  - `Think:` pill controls NCX `reasoning_effort` (`Auto`, `Off`, `Low`, `Medium`, `High`).
  - Mode pill switches between **Agent** (full tools + MCP), **Plan (Read-Only)** (inspection only; writes/commands blocked), and **Chat** (pure conversation).
- **Slash Commands**:
  - `/agent`, `/plan`, `/chat` — switch agent mode
  - `/model <query>` — fuzzy-switch active NCX model
  - `/compact` — summarize older turns & reclaim RAM/context
  - `/clear` or `/new` — start a fresh conversation
  - `/skills`, `/mcp`, `/stats` — jump straight to manager tabs
  - `/help` — show inline command reference
