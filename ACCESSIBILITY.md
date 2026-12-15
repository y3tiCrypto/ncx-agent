# Accessibility Statement

**NCX-Agent** is committed to making AI agent workflows usable and accessible across Windows, Linux, and macOS for as many people as possible.

---

## Current Accessibility Support

- **WCAG AAA High-Contrast & Standard Themes**:
  - Ships with **Dark Mode (Default)**, **Light Mode**, **High-Contrast Dark (WCAG AAA)**, and **High-Contrast Light (WCAG AAA)** palettes ([`crates/ncx-gui/src/theme.rs`](crates/ncx-gui/src/theme.rs)) selectable in **Settings → Appearance** and persisted across launches.
  - Instant one-click dark/light toggle from the top navigation bar.
- **In-App UI Zoom Scaling & Reduced Motion**:
  - Configurable **UI Zoom Scale** (`85%`–`150%` with one-click `100%` reset) on top of native OS DPI / HiDPI scaling.
  - Configurable **Reduced Motion** mode setting `animation_time = 0.0` alongside reactive-only repainting.
- **Non-Color-Only Status Signaling**:
  - Tool approvals, risk levels (`Read-Only`, `Mutating`, `High Risk`), MCP connection states (`Connected`, `Disconnected`, `Error`), context budget warnings, and NCX Privacy Shield modes always pair status dots and colors with explicit text labels.
  - Unified diff lines use explicit `+`, `-`, and `@@` prefixes in addition to green/red tinting.
- **Keyboard-First Workflow & Global Shortcuts**:
  - Global shortcuts: `Ctrl+K` Command Palette, `Ctrl+N` New Conversation, `Ctrl+,` Settings, `Ctrl+B` Toggle Sidebar, `Ctrl+L` Focus Composer, and `Esc` Dismiss Modal/Overlay.
  - Configurable `Enter` vs `Ctrl+Enter` prompt submission (`Shift+Enter` for multiline), `@`-mention file/MCP picker, and `/` slash commands (`/agent`, `/plan`, `/chat`, `/model <name>`, `/compact`, `/clear`, `/skills`, `/mcp`, `/stats`, `/help`).
- **Responsive Layout**:
  - Resizable left sidebar and right inspector panels with a collapsible sidebar mode for smaller viewports (minimum `960×640`).

---

## Known Limitations & Roadmap

- **Native Screen Reader Bridges**:
  - `egui 0.38` includes `accesskit 0.25.2` (zero-CVE) core tree bindings; full end-to-end Windows Narrator, macOS VoiceOver, and Linux Orca semantic labeling for custom canvas-drawn widgets (such as fleet bar charts and vector icons) continues to be expanded in `1.x` minor releases.

---

## Reporting Accessibility Barriers

If you encounter an accessibility barrier in NCX-Agent, please open a GitHub Issue on [y3tiCrypto/ncx-agent/issues](https://github.com/y3tiCrypto/ncx-agent/issues) with the label `accessibility` and include:

1. Your operating system and NCX-Agent version (visible in the window title bar and **Settings**).
2. Any assistive technology or OS display scaling/contrast settings you use.
3. The screen or action where the barrier occurred and what behavior you expected.
