use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::error::{NcxError, Result};

/// Current configuration & storage schema version for forward-compatible upgrades.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;
/// Minimum supported context window (`512` tokens — accommodates compact / media models).
pub const MIN_NUM_CTX: u32 = 512;
/// Maximum supported context window (`1M` tokens — supports 1M CTX models like Qwen 4 35B).
pub const MAX_NUM_CTX: u32 = 1_048_576;
/// Default number of concurrent Swarm workers (configurable `1..=8`).
pub const DEFAULT_SWARM_MAX_WORKERS: usize = 4;
/// Minimum configurable concurrent Swarm workers.
pub const MIN_SWARM_WORKERS: usize = 1;
/// Maximum configurable concurrent Swarm workers.
pub const MAX_SWARM_WORKERS: usize = 8;
/// Default soft spend guard per Swarm run (USD).
pub const DEFAULT_SWARM_SPEND_CAP_USD: f64 = 1.0;
/// Default maximum agentic steps per individual Swarm worker.
pub const DEFAULT_SWARM_MAX_STEPS_PER_WORKER: usize = 12;

pub(crate) fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

fn default_ui_scale() -> f32 {
    1.0
}

/// Official NCX Cloud gateway presets from NCX API v4.2.5 documentation.
pub const CLOUD_GATEWAY_PRESETS: &[(&str, &str)] = &[
    ("Global Anycast (Default)", "https://api.ncx.one/v1"),
    (
        "UK London Direct (600s Deep Reasoning)",
        "https://api-lon-01.ncx.one/v1",
    ),
    ("US East Gateway", "https://api-us-01.ncx.one/v1"),
    ("APAC Singapore Gateway", "https://api-sgp-01.ncx.one/v1"),
    ("Edge US-SLC", "https://edge-slc-01.ncx.one/v1"),
    ("Edge US-NYC", "https://edge-nyc-01.ncx.one/v1"),
    ("Edge UK-LON", "https://edge-lon-01.ncx.one/v1"),
    ("Edge EU-BUH", "https://edge-buh-01.ncx.one/v1"),
];

/// Available NCX routing modes documented in NCX API v4.2.5.
pub const ROUTING_MODES: &[&str] = &[
    "auto",
    "vllm_speculative",
    "moa_consensus",
    "sharded_pipeline",
    "slora_swarm",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    HighContrastDark,
    HighContrastLight,
}

impl ThemeMode {
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::HighContrastDark)
    }

    pub fn toggle_dark_light(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
            Self::HighContrastDark => Self::HighContrastLight,
            Self::HighContrastLight => Self::HighContrastDark,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyShieldMode {
    #[default]
    Redact,
    Strict,
    Off,
}

impl PrivacyShieldMode {
    pub fn as_header_value(self) -> &'static str {
        match self {
            Self::Redact => "redact",
            Self::Strict => "strict",
            Self::Off => "off",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Redact => "Redact (Default)",
            Self::Strict => "Strict (Block PII/Injections)",
            Self::Off => "Off (Not Recommended)",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    #[default]
    Auto,
    None,
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::None => "Off",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    pub fn as_api_str(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::None => Some("none"),
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelSortOrder {
    /// Smallest to largest parameter count (default), chat models first.
    #[default]
    ParamsAsc,
    /// Largest to smallest parameter count, chat models first.
    ParamsDesc,
    /// Case-insensitive A–Z alphabetical by display name, chat models first.
    NameAsc,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    #[default]
    Agent,
    Plan,
    Chat,
}

impl AgentMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Plan => "Plan (Read-Only)",
            Self::Chat => "Chat",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    /// Prompt the user before every write, command, and MCP tool execution (safest default).
    #[default]
    AskAlways,
    /// Allow read-only workspace tools automatically; prompt for writes, commands, and MCP calls.
    AutoReadAskMutate,
    /// Antigravity-style Turbo mode: auto-approve standard workspace edits, trusted MCP tools,
    /// and standard shell commands without prompting. High-risk commands (`rm -rf`, `curl`, `sudo`,
    /// etc.), sensitive file writes (`.git`, `.env`, keys), and read-only mode locks ALWAYS enforce.
    Turbo,
}

impl ApprovalPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::AskAlways => "Ask Always",
            Self::AutoReadAskMutate => "Auto-Read (Default)",
            Self::Turbo => "Turbo (Auto-Approve Safe Actions)",
        }
    }

    pub fn is_turbo(self) -> bool {
        matches!(self, Self::Turbo)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProfileKind {
    Cloud {
        /// Official HTTPS `*.ncx.one` gateway base URL (e.g. `https://api.ncx.one/v1`).
        gateway_url: String,
    },
    OnPrem {
        /// Local or LAN NCX orchestrator URL (e.g. `http://192.168.1.50:8080/v1`).
        base_url: String,
        /// Optional path to a custom PEM Root CA or self-signed server certificate for verified internal HTTPS.
        custom_ca_pem_path: Option<PathBuf>,
        /// Whether unauthenticated calls are permitted if no API key is configured.
        auth_optional: bool,
        /// Optional SHA-256 hex digest pinning the leaf TLS certificate for enterprise On-Prem.
        #[serde(default)]
        tls_pin_sha256: Option<String>,
        /// Optional strict hostname/IP allowlist restricting which hosts this On-Prem profile may reach.
        #[serde(default)]
        allowed_hosts: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectionProfile {
    pub id: Uuid,
    pub name: String,
    pub kind: ProfileKind,
}

impl ConnectionProfile {
    pub fn default_cloud() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: "NCX Cloud (Global)".to_owned(),
            kind: ProfileKind::Cloud {
                gateway_url: "https://api.ncx.one/v1".to_owned(),
            },
        }
    }

    pub fn default_on_prem() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: "NCX On-Prem (LAN)".to_owned(),
            kind: ProfileKind::OnPrem {
                base_url: "http://127.0.0.1:8080/v1".to_owned(),
                custom_ca_pem_path: None,
                auth_optional: true,
                tls_pin_sha256: None,
                allowed_hosts: Vec::new(),
            },
        }
    }

    /// Key identifier inside the OS Credential Manager (never the secret itself).
    pub fn vault_account_key(&self) -> String {
        format!("profile:{}", self.id)
    }

    pub fn is_cloud(&self) -> bool {
        matches!(self.kind, ProfileKind::Cloud { .. })
    }

    pub fn raw_base_url(&self) -> &str {
        match &self.kind {
            ProfileKind::Cloud { gateway_url } => gateway_url,
            ProfileKind::OnPrem { base_url, .. } => base_url,
        }
    }

    /// Validates and normalizes the profile base URL according to strict Cloud vs On-Prem rules.
    pub fn validated_base_url(&self) -> Result<Url> {
        let raw = self.raw_base_url().trim().trim_end_matches('/');
        if raw.is_empty() {
            return Err(NcxError::Config("base URL must not be empty".to_owned()));
        }

        let parsed = Url::parse(raw)
            .map_err(|e| NcxError::Config(format!("invalid base URL '{raw}': {e}")))?;

        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(NcxError::Security(
                "credentials must not be embedded in base URLs; use the OS Credential Vault"
                    .to_owned(),
            ));
        }

        match &self.kind {
            ProfileKind::Cloud { .. } => {
                if parsed.scheme() != "https" {
                    return Err(NcxError::Security(
                        "Cloud NCX profiles strictly require HTTPS".to_owned(),
                    ));
                }
                let host = parsed.host_str().ok_or_else(|| {
                    NcxError::Config("Cloud gateway URL missing hostname".to_owned())
                })?;
                let host_lower = host.to_ascii_lowercase();
                if host_lower != "ncx.one" && !host_lower.ends_with(".ncx.one") {
                    return Err(NcxError::Security(format!(
                        "Cloud profile host '{host}' is not an official ncx.one gateway; use an On-Prem profile for custom hosts"
                    )));
                }
            }
            ProfileKind::OnPrem {
                tls_pin_sha256,
                allowed_hosts,
                ..
            } => {
                if parsed.scheme() != "http" && parsed.scheme() != "https" {
                    return Err(NcxError::Security(format!(
                        "On-Prem profile scheme '{}' is unsupported (only http/https allowed)",
                        parsed.scheme()
                    )));
                }
                let host = parsed.host_str().ok_or_else(|| {
                    NcxError::Config("On-Prem URL must specify a hostname or IP address".to_owned())
                })?;
                if !allowed_hosts.is_empty() {
                    let host_lower = host.to_ascii_lowercase();
                    let allowed = allowed_hosts
                        .iter()
                        .map(|h| h.trim().to_ascii_lowercase())
                        .filter(|h| !h.is_empty())
                        .any(|h| h == host_lower);
                    if !allowed {
                        return Err(NcxError::Security(format!(
                            "On-Prem host '{host}' is blocked by this profile's allowed_hosts policy"
                        )));
                    }
                }
                if let Some(pin) = tls_pin_sha256.as_deref().filter(|s| !s.trim().is_empty()) {
                    let _ = crate::crypto::normalize_sha256_pin(pin)?;
                }
            }
        }

        Ok(parsed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "transport", rename_all = "snake_case")]
pub enum McpTransportConfig {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        /// Explicit environment overrides. Supports `${keyring:<secret_name>}` placeholders
        /// resolved from the OS Credential Vault at spawn time so plaintext secrets never touch disk.
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Http {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        /// Optional OS vault key name whose value is sent as `Authorization: Bearer <secret>`.
        #[serde(default)]
        auth_vault_key: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpServerConfig {
    pub name: String,
    pub enabled: bool,
    /// Must be explicitly trusted by the user before spawning a local executable or connecting.
    pub trusted: bool,
    /// Require user approval before invoking tools exposed by this server.
    #[serde(default = "default_true")]
    pub require_approval: bool,
    pub transport: McpTransportConfig,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceDefaults {
    pub temperature: f32,
    pub top_p: f32,
    pub max_tokens: u32,
    /// Context window (`num_ctx`): defaults to 16_384, configurable 4_096..=131_072.
    pub num_ctx: u32,
    /// VRAM residency pinning (`-1`, `"1h"`, `"5m"`, `0`).
    pub keep_alive: String,
    pub routing_mode: String,
    pub reasoning_effort: ReasoningEffort,
    pub privacy_shield: PrivacyShieldMode,
    /// Maximum agentic tool-call steps per user prompt to prevent runaway loops.
    pub max_agent_steps: usize,
    /// Maximum execution time (seconds) for a single `run_command` invocation.
    pub command_timeout_secs: u64,
}

impl Default for InferenceDefaults {
    fn default() -> Self {
        Self {
            temperature: 0.3,
            top_p: 0.9,
            max_tokens: 4096,
            num_ctx: 16_384,
            keep_alive: "-1".to_owned(),
            routing_mode: "auto".to_owned(),
            reasoning_effort: ReasoningEffort::Auto,
            privacy_shield: PrivacyShieldMode::Redact,
            max_agent_steps: 15,
            command_timeout_secs: 60,
        }
    }
}

/// Controls token caps for Persistent Memory (Tier 1 Core Pinned + Tier 2 On-Demand Recall).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemoryBudgetPreset {
    Compact,
    #[default]
    Balanced,
    Rich,
}

impl MemoryBudgetPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact (600 tok)",
            Self::Balanced => "Balanced (1,200 tok)",
            Self::Rich => "Rich (2,400 tok)",
        }
    }

    pub fn pinned_limit_tokens(self) -> u64 {
        match self {
            Self::Compact => 300,
            Self::Balanced => 600,
            Self::Rich => 1_200,
        }
    }

    pub fn recall_limit_tokens(self) -> u64 {
        match self {
            Self::Compact => 300,
            Self::Balanced => 600,
            Self::Rich => 1_200,
        }
    }
}

/// Controls how agent-initiated `memory_save` / `memory_forget` tool calls are authorized.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemorySavePolicy {
    /// Always show an approval banner before the agent saves or deletes persistent memory (Default / Safest).
    #[default]
    AskBeforeSaving,
    /// Allow auto-saving clean workspace facts when no untrusted external tool output ran in the turn;
    /// still unconditionally escalates to explicit user approval after untrusted tool output.
    AutoSaveFacts,
    /// Disable agent write tools (`memory_save` / `memory_forget`); user manages memory manually or via `/remember`.
    ManualOnly,
}

impl MemorySavePolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::AskBeforeSaving => "Ask Before Saving",
            Self::AutoSaveFacts => "Auto-Save Facts",
            Self::ManualOnly => "Manual Only",
        }
    }
}

fn default_embedding_model() -> String {
    "bge-large-en-v1.5".to_owned()
}

/// Opt-in Persistent Memory & token-saving context controls (default: Opt-In Off).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryConfig {
    /// Master opt-in switch (defaults to `false` — Opt-In).
    #[serde(default)]
    pub enabled: bool,
    /// Hard token budget ceiling for pinned + recalled memory.
    #[serde(default)]
    pub budget_preset: MemoryBudgetPreset,
    /// Authorization policy for agent-triggered memory writes.
    #[serde(default)]
    pub save_policy: MemorySavePolicy,
    /// Opt-in hybrid semantic recall via NCX `POST /v1/embeddings` (default `false` — zero-token local BM25).
    #[serde(default)]
    pub hybrid_embeddings_enabled: bool,
    /// Embedding model ID used when `hybrid_embeddings_enabled` is enabled.
    #[serde(default = "default_embedding_model")]
    pub embedding_model: String,
    /// Sends opaque `X-NCX-Context-Pin` on NCX Cloud profiles when Persistent Memory is enabled
    /// to keep stable system + pinned memory prefixes warm across Swarm nodes.
    #[serde(default = "default_true")]
    pub warm_context_pin: bool,
    /// Folds verbose historical tool outputs older than 3 turns into 1-line stubs to cut prompt token burn.
    #[serde(default = "default_true")]
    pub fold_stale_tool_outputs: bool,
    /// Canonical paths of workspace `.ncx-agent/MEMORY.md` files explicitly trusted by the user.
    #[serde(default)]
    pub trusted_workspace_memories: Vec<PathBuf>,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            enabled: false, // Opt-In by default
            budget_preset: MemoryBudgetPreset::Balanced,
            save_policy: MemorySavePolicy::AskBeforeSaving,
            hybrid_embeddings_enabled: false, // Opt-In by default (zero-token local BM25)
            embedding_model: default_embedding_model(),
            warm_context_pin: true,
            fold_stale_tool_outputs: true,
            trusted_workspace_memories: Vec::new(),
        }
    }
}

fn default_swarm_max_workers() -> usize {
    DEFAULT_SWARM_MAX_WORKERS
}

fn default_swarm_spend_cap_usd() -> f64 {
    DEFAULT_SWARM_SPEND_CAP_USD
}

fn default_swarm_max_steps_per_worker() -> usize {
    DEFAULT_SWARM_MAX_STEPS_PER_WORKER
}

/// Configurable limits and routing policy for Multi-Agent Swarm Mode (`/swarm` & `/teamwork`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SwarmConfig {
    /// Maximum concurrent Swarm workers (`1..=8`, default `4`).
    #[serde(default = "default_swarm_max_workers")]
    pub max_concurrent_workers: usize,
    /// Soft USD spend cap per Swarm run (pauses for user confirmation if exceeded; default `$1.00`).
    #[serde(default = "default_swarm_spend_cap_usd")]
    pub spend_cap_usd: f64,
    /// Hard ceiling on tool-call steps per individual worker agent (default `12`).
    #[serde(default = "default_swarm_max_steps_per_worker")]
    pub max_steps_per_worker: usize,
    /// Allows the Coordinator to route specialist workers to distinct live NCX models.
    #[serde(default = "default_true")]
    pub allow_specialist_models: bool,
    /// Optional Git worktree isolation for coding workers when inside a Git repository.
    /// Defaults to `false` (shared workspace protected by a per-file write mutex).
    #[serde(default)]
    pub use_worktree_isolation: bool,
}

impl Default for SwarmConfig {
    fn default() -> Self {
        Self {
            max_concurrent_workers: DEFAULT_SWARM_MAX_WORKERS,
            spend_cap_usd: DEFAULT_SWARM_SPEND_CAP_USD,
            max_steps_per_worker: DEFAULT_SWARM_MAX_STEPS_PER_WORKER,
            allow_specialist_models: true,
            use_worktree_isolation: false,
        }
    }
}

/// Available NCX Neural TTS voice presets for Jarvis Mode.
pub const VOICE_TTS_PRESETS: &[(&str, &str)] = &[
    ("fable", "Fable — Warm British cadence (Jarvis Default)"),
    ("onyx", "Onyx — Deep composed baritone"),
    ("echo", "Echo — Crisp neutral male"),
    ("alloy", "Alloy — Balanced neutral"),
    ("nova", "Nova — Bright expressive female"),
    ("shimmer", "Shimmer — Soft clear female"),
];

fn default_wake_phrases() -> Vec<String> {
    vec![
        "hi jarvis".to_owned(),
        "hey jarvis".to_owned(),
        "jarvis".to_owned(),
    ]
}

fn default_wake_threshold() -> f32 {
    0.62
}

fn default_stt_model() -> String {
    "whisper-large-v3-turbo".to_owned()
}

fn default_tts_model() -> String {
    "tts-1".to_owned()
}

fn default_tts_voice() -> String {
    "fable".to_owned()
}

fn default_tts_speed() -> f32 {
    1.0
}

fn default_voice_language() -> String {
    "en".to_owned()
}

fn default_vad_sensitivity() -> f32 {
    0.55
}

fn default_silence_timeout_ms() -> u32 {
    950
}

fn default_followup_window_secs() -> u32 {
    25
}

/// Opt-in Hands-Free Voice Input & Output ("Jarvis Mode") configuration.
///
/// Security invariant: microphone capture and wake-word Standby are strictly OFF by default.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VoiceConfig {
    /// Enables 100% offline pure-Rust MFCC + DTW wake-word Standby listening (requires enrollment).
    #[serde(default)]
    pub wake_word_enabled: bool,
    /// When false (default), only voice-originated turns speak automatically; typed chats stay silent
    /// unless the user clicks Speak or enables this toggle.
    #[serde(default)]
    pub always_speak_replies: bool,
    /// Wake phrases recognized locally and stripped from one-shot transcripts.
    #[serde(default = "default_wake_phrases")]
    pub wake_phrases: Vec<String>,
    /// Local Subsequence DTW match threshold (`0.40..=0.85`, default `0.62`; higher = stricter).
    #[serde(default = "default_wake_threshold")]
    pub wake_threshold: f32,
    /// NCX speech-to-text model ID (`POST /v1/audio/transcriptions`).
    #[serde(default = "default_stt_model")]
    pub stt_model: String,
    /// NCX text-to-speech model ID (`POST /v1/audio/speech`).
    #[serde(default = "default_tts_model")]
    pub tts_model: String,
    /// NCX neural TTS voice ID (default `"fable"`).
    #[serde(default = "default_tts_voice")]
    pub tts_voice: String,
    /// TTS speech rate multiplier (`0.75..=1.50`, default `1.0`).
    #[serde(default = "default_tts_speed")]
    pub tts_speed: f32,
    /// ISO-639-1 language hint passed to Whisper STT (default `"en"`).
    #[serde(default = "default_voice_language")]
    pub language: String,
    /// Local VAD sensitivity (`0.10..=1.00`, default `0.55`).
    #[serde(default = "default_vad_sensitivity")]
    pub vad_sensitivity: f32,
    /// Milliseconds of trailing silence before finalizing a spoken utterance (`450..=2500`).
    #[serde(default = "default_silence_timeout_ms")]
    pub silence_timeout_ms: u32,
    /// Active listening follow-up window after Jarvis finishes speaking (`5..=120` seconds).
    #[serde(default = "default_followup_window_secs")]
    pub followup_window_secs: u32,
    /// Opt-in concise J.A.R.V.I.S.-inspired spoken cadence applied strictly to voice turns.
    #[serde(default)]
    pub jarvis_persona: bool,
    /// Opt-in Headphone Barge-In: allows interrupting TTS mid-sentence by speaking (disable on open speakers).
    #[serde(default)]
    pub headphone_barge_in: bool,
    /// Enables synthesized pure-Rust Wake/Sleep/Enrolled/Approval audio chimes.
    #[serde(default = "default_true")]
    pub chimes_enabled: bool,
    /// Optional preferred microphone device name (`None` = OS default).
    #[serde(default)]
    pub input_device_name: Option<String>,
    /// Optional preferred speaker/headphone device name (`None` = OS default).
    #[serde(default)]
    pub output_device_name: Option<String>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            wake_word_enabled: false,
            always_speak_replies: false,
            wake_phrases: default_wake_phrases(),
            wake_threshold: default_wake_threshold(),
            stt_model: default_stt_model(),
            tts_model: default_tts_model(),
            tts_voice: default_tts_voice(),
            tts_speed: default_tts_speed(),
            language: default_voice_language(),
            vad_sensitivity: default_vad_sensitivity(),
            silence_timeout_ms: default_silence_timeout_ms(),
            followup_window_secs: default_followup_window_secs(),
            jarvis_persona: false,
            headphone_barge_in: false,
            chimes_enabled: true,
            input_device_name: None,
            output_device_name: None,
        }
    }
}

impl VoiceConfig {
    /// Returns a clean title-cased display label for the primary wake phrase (e.g., `"Hi Jarvis"`).
    pub fn primary_wake_phrase_label(&self) -> String {
        let raw = self
            .wake_phrases
            .iter()
            .find(|p| !p.trim().is_empty())
            .map(String::as_str)
            .unwrap_or("Hi Jarvis");
        raw.split_whitespace()
            .map(|word| {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => {
                        let mut s = first.to_uppercase().to_string();
                        s.push_str(chars.as_str());
                        s
                    }
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn vad_config(&self) -> crate::voice::VadConfig {
        crate::voice::VadConfig {
            sensitivity: self.vad_sensitivity.clamp(0.1, 1.0),
            silence_timeout_ms: self.silence_timeout_ms.clamp(450, 2500),
            max_utterance_ms: 20_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub theme: ThemeMode,
    pub profiles: Vec<ConnectionProfile>,
    pub active_profile_id: Uuid,
    pub selected_model_id: Option<Arc<str>>,
    pub workspace_path: Option<PathBuf>,
    pub agent_mode: AgentMode,
    pub approval_policy: ApprovalPolicy,
    pub inference: InferenceDefaults,
    /// Canonical paths of workspace skills explicitly trusted by the user.
    #[serde(default)]
    pub trusted_workspace_skills: Vec<PathBuf>,
    /// Names of skills currently enabled for system-prompt injection.
    #[serde(default)]
    pub enabled_skills: Vec<String>,
    /// Whether the right-hand inspector panel is open (defaults closed for clean Antigravity startup).
    #[serde(default)]
    pub show_inspector: bool,
    /// When false (default), Enter sends and Shift+Enter inserts a newline. When true, Ctrl+Enter sends.
    #[serde(default)]
    pub send_with_ctrl_enter: bool,
    /// Conversation IDs pinned to the top of the sidebar.
    #[serde(default)]
    pub pinned_conversations: Vec<Uuid>,
    /// Recent workspace folders shown under Projects in the sidebar.
    #[serde(default)]
    pub recent_workspaces: Vec<PathBuf>,
    /// Encrypt saved local conversation JSON files using HKDF-SHA-512 + ChaCha20-Poly1305
    /// keyed from the OS Credential Manager (opt-in at-rest encryption).
    #[serde(default)]
    pub encrypt_local_conversations: bool,
    /// Accessibility UI zoom factor (`0.85..=1.50`, default `1.0`).
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Disables UI transitions & animations for users who prefer reduced motion.
    #[serde(default)]
    pub reduced_motion: bool,
    /// Check GitHub Releases for updates automatically when connected to NCX Cloud.
    /// Strictly ignored (zero outbound traffic) whenever an On-Prem profile is active.
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// Sort order used in the Select NCX Model picker (default: Smallest -> Largest parameters).
    #[serde(default)]
    pub model_sort_order: ModelSortOrder,
    /// Opt-in Persistent Memory & token-saving context controls.
    #[serde(default)]
    pub memory: MemoryConfig,
    /// Multi-Agent Swarm Mode concurrency, spend cap, and isolation settings.
    #[serde(default)]
    pub swarm: SwarmConfig,
    /// Opt-in Hands-Free Voice Input & Output ("Jarvis Mode") configuration.
    #[serde(default)]
    pub voice: VoiceConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        let cloud = ConnectionProfile::default_cloud();
        let on_prem = ConnectionProfile::default_on_prem();
        let active_profile_id = cloud.id;
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            theme: ThemeMode::Dark,
            profiles: vec![cloud, on_prem],
            active_profile_id,
            selected_model_id: None,
            workspace_path: None,
            agent_mode: AgentMode::Agent,
            approval_policy: ApprovalPolicy::AutoReadAskMutate,
            inference: InferenceDefaults::default(),
            trusted_workspace_skills: Vec::new(),
            enabled_skills: Vec::new(),
            show_inspector: false,
            send_with_ctrl_enter: false,
            pinned_conversations: Vec::new(),
            recent_workspaces: Vec::new(),
            encrypt_local_conversations: false,
            ui_scale: 1.0,
            reduced_motion: false,
            auto_check_updates: true,
            model_sort_order: ModelSortOrder::ParamsAsc,
            memory: MemoryConfig::default(),
            swarm: SwarmConfig::default(),
            voice: VoiceConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn active_profile(&self) -> Option<&ConnectionProfile> {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .or_else(|| self.profiles.first())
    }

    pub fn active_profile_mut(&mut self) -> Option<&mut ConnectionProfile> {
        let id = self.active_profile_id;
        if self.profiles.iter().any(|p| p.id == id) {
            self.profiles.iter_mut().find(|p| p.id == id)
        } else {
            self.profiles.first_mut()
        }
    }

    /// Clamps configurable limits to safe boundaries after deserialization.
    pub fn sanitize(&mut self) {
        if self.profiles.is_empty() {
            let cloud = ConnectionProfile::default_cloud();
            self.active_profile_id = cloud.id;
            self.profiles.push(cloud);
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile_id) {
            self.active_profile_id = self.profiles[0].id;
        }
        self.schema_version = CURRENT_SCHEMA_VERSION;
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(0.85, 1.50)
        } else {
            1.0
        };
        self.inference.temperature = self.inference.temperature.clamp(0.0, 2.0);
        self.inference.top_p = self.inference.top_p.clamp(0.01, 1.0);
        self.inference.num_ctx = self.inference.num_ctx.clamp(MIN_NUM_CTX, MAX_NUM_CTX);
        self.inference.max_tokens = self.inference.max_tokens.clamp(64, 65_536);
        self.inference.max_agent_steps = self.inference.max_agent_steps.clamp(1, 50);
        self.inference.command_timeout_secs = self.inference.command_timeout_secs.clamp(5, 300);
        if self.memory.embedding_model.trim().is_empty() {
            self.memory.embedding_model = default_embedding_model();
        }
        self.swarm.max_concurrent_workers = self
            .swarm
            .max_concurrent_workers
            .clamp(MIN_SWARM_WORKERS, MAX_SWARM_WORKERS);
        self.swarm.spend_cap_usd = if self.swarm.spend_cap_usd.is_finite() {
            self.swarm.spend_cap_usd.clamp(0.05, 100.0)
        } else {
            DEFAULT_SWARM_SPEND_CAP_USD
        };
        self.swarm.max_steps_per_worker = self.swarm.max_steps_per_worker.clamp(2, 30);
        self.voice.wake_threshold = if self.voice.wake_threshold.is_finite() {
            self.voice.wake_threshold.clamp(0.40, 0.85)
        } else {
            default_wake_threshold()
        };
        self.voice.tts_speed = if self.voice.tts_speed.is_finite() {
            self.voice.tts_speed.clamp(0.75, 1.50)
        } else {
            default_tts_speed()
        };
        self.voice.vad_sensitivity = if self.voice.vad_sensitivity.is_finite() {
            self.voice.vad_sensitivity.clamp(0.10, 1.00)
        } else {
            default_vad_sensitivity()
        };
        self.voice.silence_timeout_ms = self.voice.silence_timeout_ms.clamp(450, 2_500);
        self.voice.followup_window_secs = self.voice.followup_window_secs.clamp(5, 120);
        if self.voice.stt_model.trim().is_empty() {
            self.voice.stt_model = default_stt_model();
        }
        if self.voice.tts_model.trim().is_empty() {
            self.voice.tts_model = default_tts_model();
        }
        if self.voice.tts_voice.trim().is_empty() {
            self.voice.tts_voice = default_tts_voice();
        }
        if self.voice.language.trim().is_empty() {
            self.voice.language = default_voice_language();
        }
        self.voice.wake_phrases.retain(|p| !p.trim().is_empty());
        if self.voice.wake_phrases.is_empty() {
            self.voice.wake_phrases = default_wake_phrases();
        }
    }

    /// Clamps `inference.num_ctx` down to the active model's maximum context window when the
    /// currently configured window exceeds what the model supports.
    ///
    /// Returns `Some((previous_ctx, clamped_ctx))` when an adjustment occurred.
    pub fn clamp_num_ctx_to_model(&mut self, model_max_ctx: Option<u32>) -> Option<(u32, u32)> {
        let cap = model_max_ctx?.clamp(MIN_NUM_CTX, MAX_NUM_CTX);
        if self.inference.num_ctx > cap {
            let old = self.inference.num_ctx;
            self.inference.num_ctx = cap;
            Some((old, cap))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_profile_rejects_http_and_foreign_hosts() {
        let http_cloud = ConnectionProfile {
            id: Uuid::new_v4(),
            name: "Bad".to_owned(),
            kind: ProfileKind::Cloud {
                gateway_url: "http://api.ncx.one/v1".to_owned(),
            },
        };
        assert!(http_cloud.validated_base_url().is_err());

        let spoofed_cloud = ConnectionProfile {
            id: Uuid::new_v4(),
            name: "Spoof".to_owned(),
            kind: ProfileKind::Cloud {
                gateway_url: "https://api.ncx.one.evil.com/v1".to_owned(),
            },
        };
        assert!(spoofed_cloud.validated_base_url().is_err());

        let valid = ConnectionProfile::default_cloud();
        assert!(valid.validated_base_url().is_ok());
    }

    #[test]
    fn profile_rejects_embedded_url_credentials() {
        let embedded = ConnectionProfile {
            id: Uuid::new_v4(),
            name: "Leak".to_owned(),
            kind: ProfileKind::OnPrem {
                base_url: "http://user:pass@192.168.1.50:8080/v1".to_owned(),
                custom_ca_pem_path: None,
                auth_optional: true,
                tls_pin_sha256: None,
                allowed_hosts: Vec::new(),
            },
        };
        assert!(embedded.validated_base_url().is_err());
    }

    #[test]
    fn on_prem_allows_lan_http_and_https_but_blocks_file_scheme() {
        let lan = ConnectionProfile::default_on_prem();
        assert!(lan.validated_base_url().is_ok());

        let file_scheme = ConnectionProfile {
            id: Uuid::new_v4(),
            name: "BadScheme".to_owned(),
            kind: ProfileKind::OnPrem {
                base_url: "file:///etc/passwd".to_owned(),
                custom_ca_pem_path: None,
                auth_optional: true,
                tls_pin_sha256: None,
                allowed_hosts: Vec::new(),
            },
        };
        assert!(file_scheme.validated_base_url().is_err());
    }

    #[test]
    fn on_prem_allowed_hosts_and_tls_pin_policies_enforce_strictly() {
        let blocked = ConnectionProfile {
            id: Uuid::new_v4(),
            name: "Enterprise".to_owned(),
            kind: ProfileKind::OnPrem {
                base_url: "https://rogue.lan:8443/v1".to_owned(),
                custom_ca_pem_path: None,
                auth_optional: false,
                tls_pin_sha256: None,
                allowed_hosts: vec!["ncx-gpu.corp.local".to_owned()],
            },
        };
        assert!(blocked.validated_base_url().is_err());

        let bad_pin = ConnectionProfile {
            id: Uuid::new_v4(),
            name: "BadPin".to_owned(),
            kind: ProfileKind::OnPrem {
                base_url: "https://ncx-gpu.corp.local:8443/v1".to_owned(),
                custom_ca_pem_path: None,
                auth_optional: false,
                tls_pin_sha256: Some("not-hex".to_owned()),
                allowed_hosts: vec!["ncx-gpu.corp.local".to_owned()],
            },
        };
        assert!(bad_pin.validated_base_url().is_err());
    }

    #[test]
    fn legacy_allow_insecure_tls_config_field_is_safely_ignored() {
        let legacy_json = r#"{
            "id": "00000000-0000-0000-0000-000000000001",
            "name": "Legacy LAN",
            "kind": {
                "kind": "on_prem",
                "base_url": "https://192.168.1.50:8443/v1",
                "custom_ca_pem_path": null,
                "allow_insecure_tls": true,
                "auth_optional": true
            }
        }"#;
        let parsed: ConnectionProfile = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.raw_base_url(), "https://192.168.1.50:8443/v1");
    }

    #[test]
    fn clamp_num_ctx_to_model_reduces_only_when_exceeding_model_limit() {
        let mut cfg = AppConfig::default();
        cfg.inference.num_ctx = MAX_NUM_CTX;

        // Switching to a 262K model clamps 1M -> 262K.
        assert_eq!(
            cfg.clamp_num_ctx_to_model(Some(262_144)),
            Some((MAX_NUM_CTX, 262_144))
        );
        assert_eq!(cfg.inference.num_ctx, 262_144);

        // Switching back to a 1M model preserves the user's 262K without blowing it up.
        assert_eq!(cfg.clamp_num_ctx_to_model(Some(MAX_NUM_CTX)), None);
        assert_eq!(cfg.inference.num_ctx, 262_144);

        // Switching to a compact 1024-ctx model clamps down cleanly and sanitize() preserves it.
        assert_eq!(
            cfg.clamp_num_ctx_to_model(Some(1024)),
            Some((262_144, 1024))
        );
        cfg.sanitize();
        assert_eq!(cfg.inference.num_ctx, 1024);

        // Unknown model CTX does not alter user preference.
        assert_eq!(cfg.clamp_num_ctx_to_model(None), None);
        assert_eq!(cfg.inference.num_ctx, 1024);
    }

    #[test]
    fn swarm_config_defaults_and_sanitize_clamping() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.swarm.max_concurrent_workers, DEFAULT_SWARM_MAX_WORKERS);
        assert_eq!(cfg.swarm.max_concurrent_workers, 4);
        assert!(cfg.swarm.allow_specialist_models);
        assert!(!cfg.swarm.use_worktree_isolation);

        cfg.swarm.max_concurrent_workers = 99;
        cfg.swarm.spend_cap_usd = f64::NAN;
        cfg.swarm.max_steps_per_worker = 0;
        cfg.sanitize();
        assert_eq!(cfg.swarm.max_concurrent_workers, MAX_SWARM_WORKERS);
        assert_eq!(cfg.swarm.spend_cap_usd, DEFAULT_SWARM_SPEND_CAP_USD);
        assert_eq!(cfg.swarm.max_steps_per_worker, 2);

        cfg.swarm.max_concurrent_workers = 0;
        cfg.sanitize();
        assert_eq!(cfg.swarm.max_concurrent_workers, MIN_SWARM_WORKERS);
    }
}
