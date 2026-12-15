# Accessibility Statement

**NCX-Agent** is committed to making AI agent workflows usable and accessible across Windows, Linux, and macOS for as many people as possible.

---

## Current Accessibility Support

- **High-Contrast Dark & Light Themes**:
  - Ships with carefully balanced **Dark Mode (Default)** and **Light Mode** palettes ([`crates/ncx-gui/src/theme.rs`](crates/ncx-gui/src/theme.rs)) designed for crisp legibility across text, code blocks, badges, and unified diffs.
  - Instant one-click switching from the top navigation bar or **Settings**, persisted across launches.
- **Non-Color-Only Status Signaling**:
  - Tool approvals, risk levels (`Read-Only`, `Mutating`, `High Risk`), MCP connection states (`Connected`, `Disconnected`, `Error`), and NCX Privacy Shield modes always pair status dots and colors with explicit text labels.
  - Unified diff lines use explicit `+`, `-`, and `@@` prefixes in addition to subtle green/red tinting.
- **Keyboard Workflow & Navigation**:
  - Chat composer supports `Enter` to send and `Shift+Enter` for multiline input.
  - Slash commands (`/agent`, `/plan`, `/chat`, `/model <name>`, `/compact`, `/clear`, `/skills`, `/mcp`, `/stats`, `/help`) provide fast keyboard-first navigation without requiring pointer interaction.
  - Standard OS clipboard shortcuts (`Ctrl+C`/`Cmd+C`, `Ctrl+V`/`Cmd+V`, `Ctrl+A`/`Cmd+A`) work natively in all text inputs.
- **Responsive Layout & Display Scaling**:
  - Resizable left sidebar and right inspector panels with a collapsible sidebar mode for smaller viewports (minimum `960×640`).
  - Inherits OS DPI / HiDPI scaling natively via `eframe`/`winit`.
- **Zero Flashing or Continuous Motion**:
  - Reactive-only repainting eliminates gratuitous animations or high-frequency visual flicker.

---

## Known Limitations & Roadmap

- **Native Screen Reader Bridges (AccessKit)**:
  - `eframe`'s `accesskit` feature is currently omitted on Linux/cross-platform release builds to keep our `Cargo.lock` free of unmaintained transitive Linux AT-SPI D-Bus crates (`zvariant` / `zbus_names` flagged by RustSec).
  - As soon as upstream `accesskit_unix` updates off those unmaintained transitive dependencies, we plan to enable `accesskit` by default for Windows Narrator, macOS VoiceOver, and Linux Orca support.
- **Configurable Font Zoom**:
  - Planned in a future minor release: an in-app UI scale / font-size slider (`90%`–`150%`) alongside OS DPI scaling.
- **Full Keyboard Focus Cycling**:
  - Expanding `Tab` / `Shift+Tab` traversal and global keyboard shortcuts for opening the Model Picker, approving/rejecting tool prompts, and toggling panels.

---

## Reporting Accessibility Barriers

If you encounter an accessibility barrier in NCX-Agent, please open a GitHub Issue on [y3tiCrypto/ncx-agent/issues](https://github.com/y3tiCrypto/ncx-agent/issues) with the label `accessibility` and include:

1. Your operating system and NCX-Agent version (visible in the window title bar and **Settings**).
2. Any assistive technology or OS display scaling/contrast settings you use.
3. The screen or action where the barrier occurred and what behavior you expected.
