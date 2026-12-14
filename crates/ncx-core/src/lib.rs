#![forbid(unsafe_code)]

pub mod config;
pub mod error;
pub mod ncx;
pub mod security;
pub mod storage;
pub mod tools;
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
pub use security::{
    ApprovalDecision, ApprovalRequest, CommandAssessment, CommandOutput, PolicyVerdict, RiskLevel,
    WorkspacePathGuard, evaluate_tool_policy,
};
pub use storage::AppStorage;
pub use tools::{
    ToolExecutionOutcome, builtin_tool_definitions, execute_builtin_tool, prepare_builtin_approval,
};
pub use vault::{InMemoryVault, OsKeyringVault, SecretString, SecretVault};
