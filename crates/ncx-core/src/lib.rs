#![forbid(unsafe_code)]

pub mod config;
pub mod error;
pub mod ncx;
pub mod storage;
pub mod vault;

pub use config::{
    AgentMode, AppConfig, ApprovalPolicy, ConnectionProfile, McpServerConfig, McpTransportConfig,
    PrivacyShieldMode, ProfileKind, ReasoningEffort, ThemeMode,
};
pub use error::{NcxError, Result};
pub use ncx::{
    ChatCompletionRequest, ChatMessage, ChatStreamEvent, ConnectionProbe, ModelInfo, NcxClient,
    PlatformStatusResponse, ReceiptLookup, ResponseMeta, StatsMetricsResponse, TokenUsage,
    ToolCall, ToolDefinition, UsageQuery, UsageReport,
};
pub use storage::AppStorage;
pub use vault::{InMemoryVault, OsKeyringVault, SecretString, SecretVault};
