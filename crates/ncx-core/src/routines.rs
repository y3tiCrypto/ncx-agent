//! Jarvis Startup & Voice Routines and Multi-Monitor Workspace Automation.
//!
//! Security & public-release invariants:
//! - **Human-Only Authoring**: LLMs and MCP servers have zero tools to create, modify, enable,
//!   or delete routines in `routines.json`.
//! - **SHA-256 Script Pinning**: Every tied local script (`.ps1`, `.bat`, `.cmd`, `.sh`, `.py`)
//!   is hashed at enrollment. Before execution, its SHA-256 digest is re-verified; any on-disk
//!   modification blocks automatic execution and escalates to a `HighRisk` approval card.
//! - **Strict URL & Shell-Free Launching**: `OpenUrl` accepts only `http://` and `https://`
//!   (no credentials, no `file://`, `javascript:`, or custom protocol handlers). `LaunchApp`
//!   executes binaries directly without `cmd.exe /c` or `/bin/sh -c`, and inherits a sanitized
//!   environment that strips NCX / cloud API keys.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use ncx_sandbox::{CapturedWindow, MonitorInfo, WindowSnapZone};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::process::Command as TokioCommand;
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

use crate::error::{NcxError, Result};
use crate::security::command_guard::{
    CommandOutput, MAX_COMMAND_OUTPUT_BYTES, sanitized_child_env,
};

pub const CURRENT_ROUTINES_SCHEMA_VERSION: u32 = 1;
pub const MAX_ROUTINES: usize = 64;
pub const MAX_ACTIONS_PER_ROUTINE: usize = 32;
pub const MAX_SCRIPT_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ROUTINE_URL_LEN: usize = 2048;

fn default_routines_schema_version() -> u32 {
    CURRENT_ROUTINES_SCHEMA_VERSION
}

fn default_true() -> bool {
    true
}

fn default_script_timeout_secs() -> u64 {
    60
}

fn default_delay_ms() -> u64 {
    800
}

/// Serializable desktop placement zone on a selected monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WindowZone {
    #[default]
    KeepDefault,
    Maximized,
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
    ExactRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
}

impl WindowZone {
    pub const PRESETS: &'static [Self] = &[
        Self::KeepDefault,
        Self::Maximized,
        Self::LeftHalf,
        Self::RightHalf,
        Self::TopHalf,
        Self::BottomHalf,
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::Center,
    ];

    pub fn to_snap_zone(self) -> WindowSnapZone {
        match self {
            Self::KeepDefault => WindowSnapZone::KeepDefault,
            Self::Maximized => WindowSnapZone::Maximized,
            Self::LeftHalf => WindowSnapZone::LeftHalf,
            Self::RightHalf => WindowSnapZone::RightHalf,
            Self::TopHalf => WindowSnapZone::TopHalf,
            Self::BottomHalf => WindowSnapZone::BottomHalf,
            Self::TopLeft => WindowSnapZone::TopLeft,
            Self::TopRight => WindowSnapZone::TopRight,
            Self::BottomLeft => WindowSnapZone::BottomLeft,
            Self::BottomRight => WindowSnapZone::BottomRight,
            Self::Center => WindowSnapZone::Center,
            Self::ExactRect { x, y, w, h } => WindowSnapZone::ExactRect { x, y, w, h },
        }
    }

    pub fn from_snap_zone(zone: WindowSnapZone) -> Self {
        match zone {
            WindowSnapZone::KeepDefault => Self::KeepDefault,
            WindowSnapZone::Maximized => Self::Maximized,
            WindowSnapZone::LeftHalf => Self::LeftHalf,
            WindowSnapZone::RightHalf => Self::RightHalf,
            WindowSnapZone::TopHalf => Self::TopHalf,
            WindowSnapZone::BottomHalf => Self::BottomHalf,
            WindowSnapZone::TopLeft => Self::TopLeft,
            WindowSnapZone::TopRight => Self::TopRight,
            WindowSnapZone::BottomLeft => Self::BottomLeft,
            WindowSnapZone::BottomRight => Self::BottomRight,
            WindowSnapZone::Center => Self::Center,
            WindowSnapZone::ExactRect { x, y, w, h } => Self::ExactRect { x, y, w, h },
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::KeepDefault => "Keep OS Default".to_owned(),
            Self::Maximized => "Maximized".to_owned(),
            Self::LeftHalf => "Left Half".to_owned(),
            Self::RightHalf => "Right Half".to_owned(),
            Self::TopHalf => "Top Half".to_owned(),
            Self::BottomHalf => "Bottom Half".to_owned(),
            Self::TopLeft => "Top-Left Quarter".to_owned(),
            Self::TopRight => "Top-Right Quarter".to_owned(),
            Self::BottomLeft => "Bottom-Left Quarter".to_owned(),
            Self::BottomRight => "Bottom-Right Quarter".to_owned(),
            Self::Center => "Centered (72%)".to_owned(),
            Self::ExactRect { x, y, w, h } => format!("Captured ({w}x{h} @ {x},{y})"),
        }
    }
}

/// Target browser for `RoutineAction::OpenUrl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserTarget {
    #[default]
    SystemDefault,
    Edge,
    Chrome,
    Brave,
    Firefox,
}

impl BrowserTarget {
    pub const ALL: &'static [Self] = &[
        Self::SystemDefault,
        Self::Edge,
        Self::Chrome,
        Self::Brave,
        Self::Firefox,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SystemDefault => "System Default",
            Self::Edge => "Microsoft Edge",
            Self::Chrome => "Google Chrome",
            Self::Brave => "Brave Browser",
            Self::Firefox => "Mozilla Firefox",
        }
    }
}

/// How a routine can be activated (voice trigger phrases and/or NCX-Agent startup).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineTrigger {
    #[serde(default)]
    pub voice_phrases: Vec<String>,
    #[serde(default)]
    pub run_on_startup: bool,
    #[serde(default = "default_true")]
    pub startup_once_per_day: bool,
}

impl Default for RoutineTrigger {
    fn default() -> Self {
        Self {
            voice_phrases: Vec::new(),
            run_on_startup: false,
            startup_once_per_day: true,
        }
    }
}

/// A single ordered action inside a Jarvis routine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoutineAction {
    OpenUrl {
        url: String,
        #[serde(default)]
        browser: BrowserTarget,
        #[serde(default = "default_true")]
        new_window: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
        #[serde(default)]
        zone: WindowZone,
    },
    LaunchApp {
        executable: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        working_dir: Option<PathBuf>,
        #[serde(default)]
        monitor_index: Option<usize>,
        #[serde(default)]
        zone: WindowZone,
    },
    RunPinnedScript {
        path: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        pinned_sha256: String,
        #[serde(default)]
        working_dir: Option<PathBuf>,
        #[serde(default = "default_script_timeout_secs")]
        timeout_secs: u64,
    },
    PositionSelf {
        #[serde(default)]
        monitor_index: usize,
        #[serde(default)]
        zone: WindowZone,
    },
    RunAgentPrompt {
        prompt: String,
        #[serde(default = "default_true")]
        speak_response: bool,
    },
    DelayMs {
        #[serde(default = "default_delay_ms")]
        ms: u64,
    },
}

impl RoutineAction {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::OpenUrl { .. } => "Open URL",
            Self::LaunchApp { .. } => "Launch App",
            Self::RunPinnedScript { .. } => "Run Script (SHA-256)",
            Self::PositionSelf { .. } => "Position NCX-Agent",
            Self::RunAgentPrompt { .. } => "NCX Spoken Briefing",
            Self::DelayMs { .. } => "Wait Delay",
        }
    }
}

/// A user-authored startup or voice-triggered workstation routine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JarvisRoutine {
    pub id: Uuid,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub trigger: RoutineTrigger,
    #[serde(default)]
    pub spoken_ack: Option<String>,
    #[serde(default)]
    pub actions: Vec<RoutineAction>,
    #[serde(default)]
    pub last_run_date: Option<String>,
    #[serde(default)]
    pub last_run_utc: Option<String>,
}

/// Persistent `routines.json` container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutinesFile {
    #[serde(default = "default_routines_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub routines: Vec<JarvisRoutine>,
}

impl Default for RoutinesFile {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_ROUTINES_SCHEMA_VERSION,
            routines: Vec::new(),
        }
    }
}

/// Result of comparing a script file's on-disk SHA-256 digest against its pinned digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptPinCheck {
    Matches,
    Unpinned {
        actual_sha256: String,
        preview: String,
    },
    Mismatch {
        expected_sha256: String,
        actual_sha256: String,
        preview: String,
    },
    Missing,
    Unreadable(String),
}

/// Returns today's date (`YYYY-MM-DD`) in UTC for `startup_once_per_day` guards.
pub fn today_date_string() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%d").to_string()
}

/// Sanitizes a user-edited list of routines before saving to `routines.json`.
pub fn sanitize_routines(routines: &mut Vec<JarvisRoutine>) {
    routines.truncate(MAX_ROUTINES);
    for routine in routines.iter_mut() {
        routine.name = routine.name.trim().to_owned();
        if routine.name.is_empty() {
            routine.name = "Untitled Routine".to_owned();
        }
        routine.trigger.voice_phrases = routine
            .trigger
            .voice_phrases
            .iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .take(12)
            .collect();
        if let Some(ack) = routine.spoken_ack.as_mut() {
            let trimmed = ack.trim().to_owned();
            if trimmed.is_empty() {
                routine.spoken_ack = None;
            } else {
                *ack = trimmed;
            }
        }
        routine.actions.truncate(MAX_ACTIONS_PER_ROUTINE);
        for action in &mut routine.actions {
            match action {
                RoutineAction::RunPinnedScript { timeout_secs, .. } => {
                    *timeout_secs = (*timeout_secs).clamp(5, 300);
                }
                RoutineAction::DelayMs { ms } => {
                    *ms = (*ms).clamp(100, 15_000);
                }
                _ => {}
            }
        }
    }
}

/// Strictly validates a routine URL: only `http://` and `https://` with no embedded credentials.
pub fn validate_routine_url(raw: &str) -> Result<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NcxError::Security(
            "routine URL must not be empty".to_owned(),
        ));
    }
    if trimmed.len() > MAX_ROUTINE_URL_LEN {
        return Err(NcxError::Security(format!(
            "routine URL exceeds safety limit of {MAX_ROUTINE_URL_LEN} characters"
        )));
    }
    if trimmed.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err(NcxError::Security(
            "routine URL contains illegal control characters".to_owned(),
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| NcxError::Security(format!("invalid routine URL '{trimmed}': {e}")))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(NcxError::Security(format!(
                "blocked unsafe URL scheme '{other}://' in routine (only http:// and https:// are permitted)"
            )));
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(NcxError::Security(
            "routine URLs must not embed credentials".to_owned(),
        ));
    }
    if parsed.host_str().is_none() {
        return Err(NcxError::Security(
            "routine URL must include a host name".to_owned(),
        ));
    }
    Ok(parsed)
}

/// Computes the lowercase 64-character SHA-256 hex digest of a local script file (capped at 2 MiB).
pub fn hash_script_file(path: &Path) -> Result<String> {
    let meta = fs::metadata(path).map_err(|e| {
        NcxError::Storage(format!(
            "unable to inspect script '{}': {e}",
            path.display()
        ))
    })?;
    if !meta.is_file() {
        return Err(NcxError::Security(format!(
            "routine script '{}' is not a regular file",
            path.display()
        )));
    }
    if meta.len() > MAX_SCRIPT_FILE_BYTES {
        return Err(NcxError::Security(format!(
            "routine script '{}' exceeds safety ceiling of {} bytes",
            path.display(),
            MAX_SCRIPT_FILE_BYTES
        )));
    }
    let mut file = File::open(path).map_err(|e| {
        NcxError::Storage(format!("unable to open script '{}': {e}", path.display()))
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_SCRIPT_FILE_BYTES {
            return Err(NcxError::Security(format!(
                "routine script '{}' grew past {} byte safety ceiling while hashing",
                path.display(),
                MAX_SCRIPT_FILE_BYTES
            )));
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

/// Reads a compact UTF-8 preview (up to 24 lines / 1600 chars) of a local script for approval cards.
pub fn read_script_preview(path: &Path) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let mut buf = vec![0u8; 4096];
    let Ok(n) = file.read(&mut buf) else {
        return String::new();
    };
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf).replace('\0', "");
    let mut out = String::new();
    for (idx, line) in text.lines().enumerate() {
        if idx >= 24 || out.len() >= 1600 {
            out.push_str("\n… (truncated)");
            break;
        }
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

/// Verifies a tied script's on-disk SHA-256 digest against the user-pinned digest.
pub fn verify_script_pin(path: &Path, expected_sha256: &str) -> ScriptPinCheck {
    if !path.exists() {
        return ScriptPinCheck::Missing;
    }
    let actual = match hash_script_file(path) {
        Ok(h) => h,
        Err(err) => return ScriptPinCheck::Unreadable(err.to_string()),
    };
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return ScriptPinCheck::Unpinned {
            actual_sha256: actual,
            preview: read_script_preview(path),
        };
    }
    let equal = expected.len() == actual.len()
        && expected
            .bytes()
            .zip(actual.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0;
    if equal {
        ScriptPinCheck::Matches
    } else {
        ScriptPinCheck::Mismatch {
            expected_sha256: expected,
            actual_sha256: actual,
            preview: read_script_preview(path),
        }
    }
}

/// Normalizes a spoken transcript or trigger phrase for deterministic zero-token routine matching.
pub fn normalize_routine_phrase(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let mut s = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");

    const LEADING_FILLERS: &[&str] = &[
        "hey jarvis ",
        "hi jarvis ",
        "hello jarvis ",
        "ok jarvis ",
        "okay jarvis ",
        "jarvis ",
        "please ",
        "can you ",
        "could you ",
        "would you ",
        "will you ",
        "go ahead and ",
        "go ahead ",
        "just ",
        "now ",
    ];
    loop {
        let mut stripped = false;
        for prefix in LEADING_FILLERS {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim().to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }

    const TRAILING_FILLERS: &[&str] = &[" please", " for me", " right now", " now"];
    loop {
        let mut stripped = false;
        for suffix in TRAILING_FILLERS {
            if let Some(rest) = s.strip_suffix(suffix) {
                s = rest.trim().to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    s
}

/// Matches a voice transcript against enabled routines with exact normalized phrase matching
/// so normal conversation never accidentally triggers an action.
pub fn match_voice_routine<'a>(
    transcript: &str,
    routines: &'a [JarvisRoutine],
) -> Option<&'a JarvisRoutine> {
    let norm_transcript = normalize_routine_phrase(transcript);
    if norm_transcript.is_empty() {
        return None;
    }
    for routine in routines {
        if !routine.enabled {
            continue;
        }
        for phrase in &routine.trigger.voice_phrases {
            let norm_phrase = normalize_routine_phrase(phrase);
            if !norm_phrase.is_empty() && norm_phrase == norm_transcript {
                return Some(routine);
            }
        }
    }
    None
}

/// Looks up a routine by name or voice trigger phrase for `/routine <name>` execution.
pub fn find_routine_by_query<'a>(
    query: &str,
    routines: &'a [JarvisRoutine],
) -> Option<&'a JarvisRoutine> {
    let norm = normalize_routine_phrase(query);
    if norm.is_empty() {
        return None;
    }
    // 1. Exact routine name or voice phrase match
    for r in routines {
        if normalize_routine_phrase(&r.name) == norm {
            return Some(r);
        }
        if r.trigger
            .voice_phrases
            .iter()
            .any(|p| normalize_routine_phrase(p) == norm)
        {
            return Some(r);
        }
    }
    // 2. Substring fallback on routine name
    routines
        .iter()
        .find(|r| normalize_routine_phrase(&r.name).contains(&norm))
}

/// Builds a sanitized environment for GUI apps launched by user routines.
/// Inherits `sanitized_child_env()` (zero API keys) plus OS display-server session variables.
fn gui_safe_env() -> BTreeMap<String, String> {
    let mut env = sanitized_child_env();
    for key in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "SESSIONNAME",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
    ] {
        if let Ok(val) = std::env::var(key) {
            env.insert(key.to_owned(), val);
        }
    }
    env
}

/// Resolves an installed browser binary path in standard system/user locations.
pub fn resolve_browser_executable(target: BrowserTarget) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let pf = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        let pf86 = std::env::var_os("ProgramFiles(x86)")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
        let local = std::env::var_os("LocalAppData").map(PathBuf::from);

        let mut candidates: Vec<PathBuf> = match target {
            BrowserTarget::Edge => vec![
                pf86.join(r"Microsoft\Edge\Application\msedge.exe"),
                pf.join(r"Microsoft\Edge\Application\msedge.exe"),
            ],
            BrowserTarget::Chrome => vec![
                pf.join(r"Google\Chrome\Application\chrome.exe"),
                pf86.join(r"Google\Chrome\Application\chrome.exe"),
            ],
            BrowserTarget::Brave => vec![
                pf.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
                pf86.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
            ],
            BrowserTarget::Firefox => vec![
                pf.join(r"Mozilla Firefox\firefox.exe"),
                pf86.join(r"Mozilla Firefox\firefox.exe"),
            ],
            BrowserTarget::SystemDefault => Vec::new(),
        };
        if let Some(lad) = local {
            match target {
                BrowserTarget::Chrome => {
                    candidates.push(lad.join(r"Google\Chrome\Application\chrome.exe"));
                }
                BrowserTarget::Brave => {
                    candidates.push(lad.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"));
                }
                _ => {}
            }
        }
        candidates.into_iter().find(|p| p.is_file())
    }

    #[cfg(target_os = "macos")]
    {
        let candidates: &[&str] = match target {
            BrowserTarget::Edge => {
                &["/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"]
            }
            BrowserTarget::Chrome => {
                &["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]
            }
            BrowserTarget::Brave => {
                &["/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"]
            }
            BrowserTarget::Firefox => &["/Applications/Firefox.app/Contents/MacOS/firefox"],
            BrowserTarget::SystemDefault => &[],
        };
        candidates
            .iter()
            .copied()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }

    #[cfg(target_os = "linux")]
    {
        let candidates: &[&str] = match target {
            BrowserTarget::Edge => &["/usr/bin/microsoft-edge", "/usr/bin/microsoft-edge-stable"],
            BrowserTarget::Chrome => &[
                "/usr/bin/google-chrome",
                "/usr/bin/google-chrome-stable",
                "/usr/bin/chromium",
                "/usr/bin/chromium-browser",
            ],
            BrowserTarget::Brave => &["/usr/bin/brave-browser", "/usr/bin/brave"],
            BrowserTarget::Firefox => &["/usr/bin/firefox", "/snap/bin/firefox"],
            BrowserTarget::SystemDefault => &[],
        };
        candidates
            .iter()
            .copied()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = target;
        None
    }
}

fn find_monitor_or_primary(monitors: &[MonitorInfo], index: usize) -> Option<MonitorInfo> {
    monitors
        .iter()
        .find(|m| m.index == index)
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .or_else(|| monitors.first())
        .cloned()
}

/// Opens a validated `http`/`https` URL and optionally snaps the newly created browser window
/// onto the requested monitor and placement zone.
pub fn launch_url_action(
    raw_url: &str,
    browser: BrowserTarget,
    new_window: bool,
    monitor_index: Option<usize>,
    zone: WindowZone,
) -> Result<String> {
    let parsed = validate_routine_url(raw_url)?;
    let url_str = parsed.as_str();
    let wants_placement = monitor_index.is_some() && zone != WindowZone::KeepDefault;
    let before = if wants_placement {
        ncx_sandbox::snapshot_visible_windows()
    } else {
        ncx_sandbox::VisibleWindowSnapshot::default()
    };

    // When explicit browser or `--new-window` + monitor snap is requested, prefer a direct browser
    // executable so `--new-window` produces a fresh snap-able top-level window.
    let resolved_browser: Option<(BrowserTarget, PathBuf)> = match browser {
        BrowserTarget::SystemDefault => {
            if new_window || wants_placement {
                [
                    BrowserTarget::Edge,
                    BrowserTarget::Chrome,
                    BrowserTarget::Brave,
                    BrowserTarget::Firefox,
                ]
                .into_iter()
                .find_map(|b| resolve_browser_executable(b).map(|p| (b, p)))
            } else {
                None
            }
        }
        explicit => {
            let exe = resolve_browser_executable(explicit).ok_or_else(|| {
                NcxError::Tool(format!(
                    "{} was not found in standard install directories; select System Default or another browser",
                    explicit.label()
                ))
            })?;
            Some((explicit, exe))
        }
    };

    let spawned_pid: Option<u32> = if let Some((target_kind, exe)) = resolved_browser {
        let mut cmd = std::process::Command::new(&exe);
        if new_window {
            match target_kind {
                BrowserTarget::Firefox => {
                    cmd.arg("-new-window").arg(url_str);
                }
                _ => {
                    cmd.arg("--new-window").arg(url_str);
                }
            }
        } else {
            cmd.arg(url_str);
        }
        cmd.env_clear()
            .envs(gui_safe_env())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = cmd.spawn().map_err(|e| {
            NcxError::Tool(format!("failed to launch browser '{}': {e}", exe.display()))
        })?;
        Some(child.id())
    } else {
        #[cfg(target_os = "windows")]
        {
            let system_root = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            let explorer = system_root.join("explorer.exe");
            let mut cmd = std::process::Command::new(explorer);
            cmd.arg(url_str)
                .env_clear()
                .envs(gui_safe_env())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let child = cmd
                .spawn()
                .map_err(|e| NcxError::Tool(format!("failed to open URL via OS default: {e}")))?;
            Some(child.id())
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("/usr/bin/open");
            cmd.arg(url_str)
                .env_clear()
                .envs(gui_safe_env())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let child = cmd
                .spawn()
                .map_err(|e| NcxError::Tool(format!("failed to open URL via macOS open: {e}")))?;
            Some(child.id())
        }
        #[cfg(target_os = "linux")]
        {
            let mut cmd = std::process::Command::new("xdg-open");
            cmd.arg(url_str)
                .env_clear()
                .envs(gui_safe_env())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let child = cmd
                .spawn()
                .map_err(|e| NcxError::Tool(format!("failed to open URL via xdg-open: {e}")))?;
            Some(child.id())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            return Err(NcxError::Tool(
                "opening URLs is not supported on this OS".to_owned(),
            ));
        }
    };

    let mut placed_note = String::new();
    if let Some(mon_idx) = monitor_index
        && zone != WindowZone::KeepDefault
    {
        let monitors = ncx_sandbox::enumerate_monitors();
        if let Some(target_mon) = find_monitor_or_primary(&monitors, mon_idx) {
            let ok = ncx_sandbox::position_launched_window(
                spawned_pid,
                &before,
                target_mon.index,
                zone.to_snap_zone(),
                Duration::from_millis(4500),
            );
            if ok {
                placed_note = format!(" -> Monitor {} ({})", target_mon.index + 1, zone.label());
            } else {
                placed_note = format!(
                    " (opened; OS browser reused an existing window instead of creating a new one for Monitor {})",
                    target_mon.index + 1
                );
            }
        }
    }

    Ok(format!("Opened {url_str}{placed_note}"))
}

/// Launches a user-enrolled application directly (shell-free) and optionally positions its window.
pub fn launch_app_action(
    executable: &str,
    args: &[String],
    working_dir: Option<&Path>,
    monitor_index: Option<usize>,
    zone: WindowZone,
) -> Result<String> {
    let exe = executable.trim();
    if exe.is_empty() {
        return Err(NcxError::Tool(
            "Launch App step is missing an executable path".to_owned(),
        ));
    }
    if exe.bytes().any(|b| b == 0) || args.iter().any(|a| a.bytes().any(|b| b == 0)) {
        return Err(NcxError::Security(
            "Launch App executable or arguments contain illegal NUL byte".to_owned(),
        ));
    }

    let wants_placement = monitor_index.is_some() && zone != WindowZone::KeepDefault;
    let before = if wants_placement {
        ncx_sandbox::snapshot_visible_windows()
    } else {
        ncx_sandbox::VisibleWindowSnapshot::default()
    };

    let mut cmd = std::process::Command::new(exe);
    cmd.args(args)
        .env_clear()
        .envs(gui_safe_env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(cwd) = working_dir
        && cwd.is_dir()
    {
        cmd.current_dir(cwd);
    }

    let child = cmd
        .spawn()
        .map_err(|e| NcxError::Tool(format!("failed to launch '{exe}': {e}")))?;
    let pid = Some(child.id());

    let mut placed_note = String::new();
    if let Some(mon_idx) = monitor_index
        && zone != WindowZone::KeepDefault
    {
        let monitors = ncx_sandbox::enumerate_monitors();
        if let Some(target_mon) = find_monitor_or_primary(&monitors, mon_idx) {
            let ok = ncx_sandbox::position_launched_window(
                pid,
                &before,
                target_mon.index,
                zone.to_snap_zone(),
                Duration::from_millis(5000),
            );
            if ok {
                placed_note = format!(" -> Monitor {} ({})", target_mon.index + 1, zone.label());
            }
        }
    }

    let short_name = Path::new(exe)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(exe);
    Ok(format!("Launched {short_name}{placed_note}"))
}

/// Positions NCX-Agent's own desktop window onto the target monitor and zone.
pub fn position_self_action(monitor_index: usize, zone: WindowZone) -> Result<String> {
    if zone == WindowZone::KeepDefault {
        return Ok("Kept NCX-Agent window in its current position".to_owned());
    }
    let monitors = ncx_sandbox::enumerate_monitors();
    let target_mon = find_monitor_or_primary(&monitors, monitor_index)
        .ok_or_else(|| NcxError::Tool("no monitors detected".to_owned()))?;
    let moved = ncx_sandbox::position_current_process_window(target_mon.index, zone.to_snap_zone());
    if moved {
        Ok(format!(
            "Positioned NCX-Agent -> Monitor {} ({})",
            target_mon.index + 1,
            zone.label()
        ))
    } else {
        Ok(format!(
            "Requested Monitor {} ({}) for NCX-Agent (OS window positioning unavailable on this display server)",
            target_mon.index + 1,
            zone.label()
        ))
    }
}

/// Builds a confined script command for supported extensions (`.ps1`, `.bat`, `.cmd`, `.py`, `.sh`).
fn build_script_command(path: &Path, args: &[String]) -> Result<std::process::Command> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let mut cmd = match ext.as_str() {
            "ps1" => {
                let pwsh = std::env::var_os("ProgramFiles")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
                    .join("PowerShell")
                    .join("7")
                    .join("pwsh.exe");
                if pwsh.is_file() {
                    let mut c = std::process::Command::new(pwsh);
                    c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
                        .arg(path)
                        .args(args);
                    c
                } else {
                    let system_root = std::env::var_os("SystemRoot")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
                    let ps = system_root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
                    let mut c = std::process::Command::new(ps);
                    c.args([
                        "-NoLogo",
                        "-NoProfile",
                        "-NonInteractive",
                        "-InputFormat",
                        "None",
                        "-File",
                    ])
                    .arg(path)
                    .args(args);
                    c
                }
            }
            "bat" | "cmd" => {
                let system_root = std::env::var_os("SystemRoot")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
                let cmd_exe = system_root.join(r"System32\cmd.exe");
                let mut c = std::process::Command::new(cmd_exe);
                c.args(["/d", "/c"]).arg(path).args(args);
                c
            }
            "py" => {
                let mut c = std::process::Command::new("python");
                c.arg(path).args(args);
                c
            }
            other => {
                return Err(NcxError::Security(format!(
                    "unsupported script extension '.{other}' on Windows (supported: .ps1, .bat, .cmd, .py)"
                )));
            }
        };
        cmd.creation_flags(CREATE_NO_WINDOW);
        Ok(cmd)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let cmd = match ext.as_str() {
            "sh" => {
                let mut c = std::process::Command::new("/bin/bash");
                c.arg(path).args(args);
                c
            }
            "py" => {
                let mut c = std::process::Command::new("python3");
                c.arg(path).args(args);
                c
            }
            "ps1" => {
                let mut c = std::process::Command::new("pwsh");
                c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
                    .arg(path)
                    .args(args);
                c
            }
            other => {
                return Err(NcxError::Security(format!(
                    "unsupported script extension '.{other}' (supported: .sh, .py, .ps1)"
                )));
            }
        };
        Ok(cmd)
    }
}

/// Executes an already SHA-256-verified (or explicitly user-approved) local script with
/// `env_clear()` + safe OS allowlist, bounded output capture, timeout, and OS Job Object confinement.
pub async fn execute_verified_script(
    path: &Path,
    args: &[String],
    working_dir: Option<&Path>,
    timeout_secs: u64,
    cancel: &CancellationToken,
) -> Result<CommandOutput> {
    if !path.is_file() {
        return Err(NcxError::Tool(format!(
            "routine script '{}' does not exist",
            path.display()
        )));
    }
    if path.to_string_lossy().bytes().any(|b| b == 0)
        || args.iter().any(|a| a.bytes().any(|b| b == 0))
    {
        return Err(NcxError::Security(
            "routine script path or argument contains illegal NUL byte".to_owned(),
        ));
    }

    let cwd = working_dir
        .filter(|d| d.is_dir())
        .or_else(|| path.parent().filter(|d| d.is_dir()))
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);

    let std_cmd = build_script_command(path, args)?;
    let mut confinement = ncx_sandbox::ProcessConfinement::new(&cwd);
    let mut cmd = TokioCommand::from(std_cmd);
    cmd.current_dir(&cwd)
        .env_clear()
        .envs(sanitized_child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let timeout = Duration::from_secs(timeout_secs.clamp(5, 300));
    let start = Instant::now();

    let mut child = cmd.spawn().map_err(|e| {
        NcxError::Tool(format!(
            "failed to launch routine script '{}': {e}",
            path.display()
        ))
    })?;
    if let Some(pid) = child.id() {
        let _ = confinement.attach_child_pid(pid);
    }

    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| NcxError::Tool("failed to capture script stdout".to_owned()))?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| NcxError::Tool("failed to capture script stderr".to_owned()))?;

    let read_limited = |mut pipe: tokio::process::ChildStdout| async move {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let mut truncated = false;
        while let Ok(n) = pipe.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let remaining = MAX_COMMAND_OUTPUT_BYTES.saturating_sub(out.len());
            if remaining == 0 {
                truncated = true;
                continue;
            }
            let take = n.min(remaining);
            out.extend_from_slice(&buf[..take]);
            if take < n {
                truncated = true;
            }
        }
        (out, truncated)
    };

    let read_limited_err = |mut pipe: tokio::process::ChildStderr| async move {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let mut truncated = false;
        while let Ok(n) = pipe.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let remaining = MAX_COMMAND_OUTPUT_BYTES.saturating_sub(out.len());
            if remaining == 0 {
                truncated = true;
                continue;
            }
            let take = n.min(remaining);
            out.extend_from_slice(&buf[..take]);
            if take < n {
                truncated = true;
            }
        }
        (out, truncated)
    };

    let out_task = tokio::spawn(read_limited(stdout_pipe));
    let err_task = tokio::spawn(read_limited_err(stderr_pipe));

    let exit_status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            confinement.terminate_all();
            return Err(NcxError::Cancelled);
        }
        status = tokio::time::timeout(timeout, child.wait()) => {
            match status {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    confinement.terminate_all();
                    return Err(NcxError::Tool(format!("routine script wait error: {e}")));
                }
                Err(_) => {
                    let _ = child.kill().await;
                    confinement.terminate_all();
                    return Err(NcxError::Tool(format!(
                        "routine script '{}' timed out after {}s",
                        path.display(),
                        timeout.as_secs()
                    )));
                }
            }
        }
    };

    let (stdout_bytes, out_trunc) = out_task.await.unwrap_or_default();
    let (stderr_bytes, err_trunc) = err_task.await.unwrap_or_default();
    confinement.terminate_all();

    Ok(CommandOutput {
        exit_code: exit_status.code(),
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        truncated: out_trunc || err_trunc,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

/// Converts a snapshot of visible desktop windows into a reusable multi-monitor `JarvisRoutine`.
pub fn build_routine_from_captured_windows(
    name: String,
    voice_phrase: String,
    windows: &[CapturedWindow],
) -> JarvisRoutine {
    let mut actions = Vec::new();
    for win in windows {
        let lower_proc = win.process_name.to_ascii_lowercase();
        let zone = WindowZone::from_snap_zone(win.zone);
        if lower_proc == "ncx-agent.exe" || lower_proc == "ncx-agent" {
            actions.push(RoutineAction::PositionSelf {
                monitor_index: win.monitor_index,
                zone,
            });
        } else if let Some(exe) = win.exe_path.as_ref().filter(|s| !s.trim().is_empty()) {
            actions.push(RoutineAction::LaunchApp {
                executable: exe.clone(),
                args: Vec::new(),
                working_dir: None,
                monitor_index: Some(win.monitor_index),
                zone,
            });
        }
    }

    let clean_name = if name.trim().is_empty() {
        "My Desktop Layout".to_owned()
    } else {
        name.trim().to_owned()
    };
    let clean_phrase = voice_phrase.trim().to_owned();
    let voice_phrases = if clean_phrase.is_empty() {
        vec![clean_name.to_ascii_lowercase()]
    } else {
        clean_phrase
            .split(',')
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect()
    };

    JarvisRoutine {
        id: Uuid::new_v4(),
        name: clean_name.clone(),
        enabled: true,
        trigger: RoutineTrigger {
            voice_phrases,
            run_on_startup: false,
            startup_once_per_day: true,
        },
        spoken_ack: Some(format!("Setting up {clean_name} across your monitors.")),
        actions,
        last_run_date: None,
        last_run_utc: None,
    }
}

/// One-click starter preset: "Open My Email" voice routine.
pub fn preset_open_email_routine(monitors: &[MonitorInfo]) -> JarvisRoutine {
    let target_mon = if monitors.len() >= 2 { 1 } else { 0 };
    JarvisRoutine {
        id: Uuid::new_v4(),
        name: "Open My Email".to_owned(),
        enabled: true,
        trigger: RoutineTrigger {
            voice_phrases: vec!["open my email".to_owned(), "check my email".to_owned()],
            run_on_startup: false,
            startup_once_per_day: true,
        },
        spoken_ack: Some(format!("Opening your email on Monitor {}.", target_mon + 1)),
        actions: vec![RoutineAction::OpenUrl {
            url: "https://mail.google.com".to_owned(),
            browser: BrowserTarget::SystemDefault,
            new_window: true,
            monitor_index: Some(target_mon),
            zone: WindowZone::Maximized,
        }],
        last_run_date: None,
        last_run_utc: None,
    }
}

/// One-click starter preset: Multi-Monitor Morning Workstation + Spoken NCX Briefing.
pub fn preset_morning_workstation_routine(monitors: &[MonitorInfo]) -> JarvisRoutine {
    let second_mon = if monitors.len() >= 2 { 1 } else { 0 };
    JarvisRoutine {
        id: Uuid::new_v4(),
        name: "Morning Workstation".to_owned(),
        enabled: true,
        trigger: RoutineTrigger {
            voice_phrases: vec![
                "good morning".to_owned(),
                "morning setup".to_owned(),
                "start my day".to_owned(),
            ],
            run_on_startup: false,
            startup_once_per_day: true,
        },
        spoken_ack: Some("Good morning. Arranging your workstation across your displays.".to_owned()),
        actions: vec![
            RoutineAction::PositionSelf {
                monitor_index: 0,
                zone: WindowZone::LeftHalf,
            },
            RoutineAction::OpenUrl {
                url: "https://ncx.one".to_owned(),
                browser: BrowserTarget::SystemDefault,
                new_window: true,
                monitor_index: Some(0),
                zone: WindowZone::RightHalf,
            },
            RoutineAction::OpenUrl {
                url: "https://mail.google.com".to_owned(),
                browser: BrowserTarget::SystemDefault,
                new_window: true,
                monitor_index: Some(second_mon),
                zone: WindowZone::Maximized,
            },
            RoutineAction::RunAgentPrompt {
                prompt: "Give me a concise 3-sentence morning briefing on the current workspace and NCX readiness."
                    .to_owned(),
                speak_response: true,
            },
        ],
        last_run_date: None,
        last_run_utc: None,
    }
}

/// Blank custom routine scaffold.
pub fn blank_routine() -> JarvisRoutine {
    JarvisRoutine {
        id: Uuid::new_v4(),
        name: "New Jarvis Routine".to_owned(),
        enabled: true,
        trigger: RoutineTrigger {
            voice_phrases: vec!["run my routine".to_owned()],
            run_on_startup: false,
            startup_once_per_day: true,
        },
        spoken_ack: Some("On it.".to_owned()),
        actions: vec![RoutineAction::OpenUrl {
            url: "https://ncx.one".to_owned(),
            browser: BrowserTarget::SystemDefault,
            new_window: true,
            monitor_index: Some(0),
            zone: WindowZone::Maximized,
        }],
        last_run_date: None,
        last_run_utc: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_voice_routines_with_polite_prefixes_and_ignores_unrelated_chat() {
        let email = JarvisRoutine {
            id: Uuid::new_v4(),
            name: "Email".to_owned(),
            enabled: true,
            trigger: RoutineTrigger {
                voice_phrases: vec!["open my email".to_owned(), "launch inbox".to_owned()],
                run_on_startup: false,
                startup_once_per_day: true,
            },
            spoken_ack: Some("Opening email.".to_owned()),
            actions: Vec::new(),
            last_run_date: None,
            last_run_utc: None,
        };
        let disabled = JarvisRoutine {
            id: Uuid::new_v4(),
            name: "Disabled".to_owned(),
            enabled: false,
            trigger: RoutineTrigger {
                voice_phrases: vec!["open my calendar".to_owned()],
                run_on_startup: false,
                startup_once_per_day: true,
            },
            spoken_ack: None,
            actions: Vec::new(),
            last_run_date: None,
            last_run_utc: None,
        };
        let list = vec![email.clone(), disabled];

        assert_eq!(
            match_voice_routine("Open my email.", &list).map(|r| r.id),
            Some(email.id)
        );
        assert_eq!(
            match_voice_routine("Hey Jarvis, could you please open my email for me?", &list)
                .map(|r| r.id),
            Some(email.id)
        );
        // Unrelated conversation containing the word "email" must NEVER fire the routine.
        assert!(match_voice_routine("Why is my email server slow today?", &list).is_none());
        // Disabled routines must NEVER fire.
        assert!(match_voice_routine("open my calendar", &list).is_none());
    }

    #[test]
    fn validates_routine_urls_and_rejects_non_http_schemes() {
        assert!(validate_routine_url("https://mail.google.com/mail/u/0/#inbox").is_ok());
        assert!(validate_routine_url("http://192.168.1.50:8080/dashboard").is_ok());

        assert!(validate_routine_url("file:///C:/Windows/System32/calc.exe").is_err());
        assert!(validate_routine_url("javascript:alert(1)").is_err());
        assert!(validate_routine_url("cmd:/c calc").is_err());
        assert!(validate_routine_url("https://user:secret@example.com").is_err());
        assert!(validate_routine_url("   ").is_err());
    }

    #[test]
    fn pins_and_verifies_script_sha256_and_detects_tampering() {
        let dir = std::env::temp_dir().join(format!("ncx_routine_pin_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let script = dir.join("morning.ps1");
        fs::write(&script, "Write-Output 'Hello Jarvis'\n").expect("write script");

        let digest = hash_script_file(&script).expect("hash script");
        assert_eq!(digest.len(), 64);
        assert_eq!(verify_script_pin(&script, &digest), ScriptPinCheck::Matches);

        // Tamper 1 byte outside NCX-Agent -> must trigger ScriptPinCheck::Mismatch.
        fs::write(&script, "Write-Output 'Hello Jarvis!'\n").expect("modify script");
        match verify_script_pin(&script, &digest) {
            ScriptPinCheck::Mismatch {
                expected_sha256,
                actual_sha256,
                preview,
            } => {
                assert_eq!(expected_sha256, digest);
                assert_ne!(actual_sha256, digest);
                assert!(preview.contains("Hello Jarvis!"));
            }
            other => panic!("expected Mismatch after modification, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_multi_monitor_routine_from_captured_windows() {
        let captured = vec![
            CapturedWindow {
                title: "NCX-Agent v1.7.0".to_owned(),
                process_name: "ncx-agent.exe".to_owned(),
                exe_path: Some(r"G:\NCX-Agent\target\release\ncx-agent.exe".to_owned()),
                monitor_index: 0,
                zone: WindowSnapZone::LeftHalf,
                x: 0,
                y: 0,
                w: 1280,
                h: 1400,
                maximized: false,
            },
            CapturedWindow {
                title: "Inbox — Outlook".to_owned(),
                process_name: "olk.exe".to_owned(),
                exe_path: Some(r"C:\Program Files\Outlook\olk.exe".to_owned()),
                monitor_index: 1,
                zone: WindowSnapZone::Maximized,
                x: 2560,
                y: 0,
                w: 1920,
                h: 1040,
                maximized: true,
            },
        ];

        let routine = build_routine_from_captured_windows(
            "Morning Desk".to_owned(),
            "morning desk, start work".to_owned(),
            &captured,
        );
        assert_eq!(routine.name, "Morning Desk");
        assert_eq!(
            routine.trigger.voice_phrases,
            vec!["morning desk", "start work"]
        );
        assert_eq!(routine.actions.len(), 2);
        assert!(matches!(
            routine.actions[0],
            RoutineAction::PositionSelf {
                monitor_index: 0,
                zone: WindowZone::LeftHalf
            }
        ));
        assert!(matches!(
            routine.actions[1],
            RoutineAction::LaunchApp {
                monitor_index: Some(1),
                zone: WindowZone::Maximized,
                ..
            }
        ));
    }
}
