use thiserror::Error;

/// Unified error type for `ncx-core`.
///
/// Care is taken across all error variants to ensure API keys, tokens,
/// and credential values are NEVER formatted into error messages.
#[derive(Debug, Error)]
pub enum NcxError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("credential vault error: {0}")]
    Vault(String),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("security policy violation: {0}")]
    Security(String),

    #[error("NCX API error (HTTP {status}): {message}")]
    ApiHttp { status: u16, message: String },

    #[error("network error: {0}")]
    Network(String),

    #[error("API endpoint unsupported on this server: {0}")]
    UnsupportedEndpoint(String),

    #[error("invalid response payload: {0}")]
    InvalidPayload(String),

    #[error("tool execution error: {0}")]
    Tool(String),

    #[error("MCP protocol error: {0}")]
    Mcp(String),

    #[error("skill error: {0}")]
    Skill(String),

    #[error("operation cancelled by user")]
    Cancelled,

    #[error("operation timed out after {0}s")]
    Timeout(u64),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, NcxError>;
