pub mod http;
pub mod manager;
pub mod protocol;
pub mod stdio;

pub use manager::{McpManager, McpServerSnapshot, McpServerState, ncx_official_mcp_preset};
pub use protocol::{
    MCP_PROTOCOL_VERSION, McpPromptDef, McpResourceDef, McpToolCallResult, McpToolDef,
    namespaced_tool_name, parse_namespaced_tool_name,
};
pub use stdio::{
    NcxSdkUpdateStatus, check_ncx_sdk_update, detect_installed_ncx_sdk_version,
    find_ncx_mcp_executable, install_ncx_mcp_sdk, is_ncx_sdk_update_available,
    parse_pypi_latest_version,
};
