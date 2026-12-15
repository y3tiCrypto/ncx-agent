pub mod http;
pub mod manager;
pub mod protocol;
pub mod stdio;

pub use manager::{McpManager, McpServerSnapshot, McpServerState, ncx_official_mcp_preset};
pub use protocol::{
    MCP_PROTOCOL_VERSION, McpPromptDef, McpResourceDef, McpToolCallResult, McpToolDef,
    namespaced_tool_name, parse_namespaced_tool_name,
};
pub use stdio::{find_ncx_mcp_executable, install_ncx_mcp_sdk};
