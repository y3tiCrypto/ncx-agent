# Getting Started with NCX-Agent

This guide walks through building NCX-Agent from source, connecting to either **NCX Cloud** or an **On-Premises / LAN NCX Orchestrator**, and using the daily Antigravity-style workflow.

---

## 1. Prerequisites

- **Rust Toolchain**: `rustc 1.95+` (Edition `2024`, tested on `rustc 1.100.0`). Install via [rustup.rs](https://rustup.rs/).
- **Windows**: MSVC Build Tools (standard with `x86_64-pc-windows-msvc`), OpenGL driver support.
- **Linux**: Standard X11 or Wayland desktop libraries + Linux kernel keyutils (`keyctl`) for native secret storage.
- **macOS**: Xcode Command Line Tools + macOS Keychain.

---

## 2. Install Prebuilt Packages (Unsigned Open-Source) or Build from Source

Prebuilt native installers and portable archives are published on [GitHub Releases](https://github.com/y3tiCrypto/ncx-agent/releases) alongside **`SHA256SUMS.txt`**, **`SHA512SUMS.txt`**, a **CycloneDX SBOM (`sbom-cyclonedx.json`)**, and **GitHub SLSA Build Provenance** attestations.

> **Note on Unsigned Open-Source Installers**: NCX-Agent is distributed as a free, open-source project without paid Authenticode or Apple Developer ID certificates. Always verify the release SHA-256 checksum (or GitHub attestation via `gh attestation verify`) before running a downloaded binary.

### Verify Checksums Before Installing

```powershell
# Windows (PowerShell)
Get-FileHash .\ncx-agent-windows-x86_64-setup.exe -Algorithm SHA256
# Compare against SHA256SUMS.txt from the GitHub Release
```

```bash
# macOS / Linux
shasum -a 256 -c SHA256SUMS.txt --ignore-missing   # macOS
sha256sum -c SHA256SUMS.txt --ignore-missing       # Linux
```

### First-Run OS Prompts

- **Windows (`ncx-agent-windows-x86_64-setup.exe`)**: If Windows Defender SmartScreen shows *"Windows protected your PC"*, click **More info** → **Run anyway** after verifying the SHA-256 hash.
- **macOS (`ncx-agent-macos-aarch64.dmg`)**: Drag `NCX-Agent.app` into `/Applications`, then clear the download quarantine attribute:
  ```bash
  xattr -dr com.apple.quarantine /Applications/NCX-Agent.app
  ```
- **Linux (`ncx-agent-linux-x86_64.deb`)**: Install via `sudo apt install ./ncx-agent-linux-x86_64.deb` (installs the desktop launcher and `hicolor` app icons).

### Build from Source

```bash
git clone https://github.com/y3tiCrypto/ncx-agent.git
cd ncx-agent

# Build optimized release binary (pure Rust, zero WebView, Windows GUI subsystem)
cargo build --release --bin ncx-agent

# Launch NCX-Agent
cargo run --release --bin ncx-agent
```

The release binary is output to `target/release/ncx-agent` (or `target\release\ncx-agent.exe` on Windows).

### Cloud-Only Update Checks

- **NCX Cloud profiles**: NCX-Agent optionally checks GitHub Releases on startup (toggleable in **Settings → General → Cloud-Only Auto-Update Checks**) and verifies hybrid `Ed25519 + NIST FIPS 204 ML-DSA-65` signed release manifests.
- **On-Prem / LAN profiles**: Automatic update checks are **strictly short-circuited** (`UpdateCheckOutcome::DisabledOnPrem`) with **zero outbound network traffic** to GitHub or external hosts.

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
   - Click **Select PEM...** next to **Custom Root CA / Self-Signed Cert (PEM)** to trust your organization's internal CA bundle or self-signed server `.pem`/`.crt` certificate with full X.509 cryptographic validation.
   - Optionally set a **TLS Leaf SHA-256 Pin** and **Allowed Hosts Policy** for strict enterprise confinement. *(TLS certificate validation is never disabled on any profile.)*
4. **Authentication**:
   - If your LAN orchestrator requires an API key, save it via **Save Key to Vault**.
   - If your LAN orchestrator runs unauthenticated on a private subnet, leave **Allow unauthenticated LAN requests** checked.
5. Click **Test Connection**. You can switch seamlessly between Cloud and On-Prem profiles at any time using the bottom-left **Profile Switcher Pill** in the sidebar.

---

## 5. Daily Workflow & Controls

- **Dark / Light Mode**: Starts in **Dark Mode** by default. Click **Light Mode / Dark Mode** in the top-right bar (or in Settings) to toggle instantly.
- **Workspace Selection**: Click **Open** in the sidebar's `WORKSPACE` card to pick a project folder. All built-in file tools (`read_file`, `list_dir`, `search_files`, `write_file`, `edit_file`) and `run_command` are strictly confined to this folder.
- **On-the-Fly Model Switching & Task Filters**: Click the **Model: ... ▾** pill inside the floating chat composer to browse plain-English descriptions, filter by task (`All`, `Vision`, `Coding`, `Reasoning`, `Frontier`, `Fast & Edge`, `Image & Video`), and switch models mid-conversation without losing chat context (context window automatically clamps if switching to a smaller-CTX model).
- **Right-Hand 5-Tab Workspace Panel (`Changes`, `Files`, `Swarm`, `Web`, `Context`)**: Toggle from the top-right bar (or click **Review** on any turn) to inspect unified turn/workspace Git diffs, preview created/modified files with syntax highlighting, monitor live Swarm workers & `@mention` board messages, browse websites safely with the built-in SSRF-hardened Web Reader, and manage context budgets & scheduled automations.
- **Opt-In Auto-Populating Persistent Memory**: Toggle **Persistent Memory** On in the **Memory** tab (Off by default = zero writes). Once enabled, NCX-Agent automatically captures created/imported skills, connected MCP servers, newly built modules, verified build/test commands, and preferences (routing any turn that ingested untrusted web/MCP data to a non-blocking **Suggested Memories** confirmation bar).
- **Multi-Agent Swarm Mode & Slash Commands**: Type `/` in the composer to open the vertical Antigravity-style command menu (`/btw`, `/goal`, `/plan`, `/grill-me`, `/boost`, `/swarm`, `/teamwork`, `/browser`, `/schedule`, `/automation`, `/learn`, `/run-workflow`, `/compact`, `/remember`, `/memory`, `/plugin`, `/skills`, `/mcp`, `/model`, `/image`, `/video`, `/stats`, `/help`). See [`docs/SWARM_AND_WORKFLOWS.md`](SWARM_AND_WORKFLOWS.md) for full details.
- **One-Click `ncx-sdk` Updates**: Open **MCP Servers** (or **Settings → About**) to see your locally installed `ncx-sdk` version, check PyPI for updates (auto-checked on Cloud profiles only; offline version detection on On-Prem), and upgrade + reconnect `ncx-compute` in one click.
