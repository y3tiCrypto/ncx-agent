use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::config::{McpServerConfig, McpTransportConfig};
use crate::error::{NcxError, Result};
use crate::mcp::http::HttpMcpTransport;
use crate::mcp::protocol::{
    MCP_PROTOCOL_VERSION, McpPromptDef, McpResourceDef, McpToolCallResult, McpToolDef,
    namespaced_tool_name, sanitize_mcp_segment,
};
use crate::mcp::stdio::StdioMcpTransport;
use crate::ncx::types::ToolDefinition;
use crate::vault::SecretVault;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum McpServerState {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerSnapshot {
    pub config: McpServerConfig,
    pub state: McpServerState,
    pub tools: Vec<McpToolDef>,
    pub resources: Vec<McpResourceDef>,
    pub prompts: Vec<McpPromptDef>,
}

enum McpTransport {
    Stdio(Box<StdioMcpTransport>),
    Http(Box<HttpMcpTransport>),
}

impl McpTransport {
    async fn request(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        match self {
            Self::Stdio(t) => t.request(method, params, timeout, cancel).await,
            Self::Http(t) => t.request(method, params, timeout, cancel).await,
        }
    }

    async fn notify(&self, method: &str, params: Option<Value>) -> Result<()> {
        match self {
            Self::Stdio(t) => t.notify(method, params).await,
            Self::Http(t) => t.notify(method, params).await,
        }
    }

    async fn shutdown(&self) {
        if let Self::Stdio(t) = self {
            t.shutdown().await;
        }
    }
}

struct ConnectedServer {
    config: McpServerConfig,
    transport: McpTransport,
    tools: Vec<McpToolDef>,
    resources: Vec<McpResourceDef>,
    prompts: Vec<McpPromptDef>,
}

/// Manages all configured MCP servers, connection lifecycles, tool namespacing, and clean teardown.
pub struct McpManager {
    configs: Vec<McpServerConfig>,
    connected: BTreeMap<String, ConnectedServer>,
    last_errors: BTreeMap<String, String>,
    vault: Arc<dyn SecretVault>,
}

impl McpManager {
    pub fn new(configs: Vec<McpServerConfig>, vault: Arc<dyn SecretVault>) -> Self {
        Self {
            configs,
            connected: BTreeMap::new(),
            last_errors: BTreeMap::new(),
            vault,
        }
    }

    pub fn configs(&self) -> &[McpServerConfig] {
        &self.configs
    }

    pub fn upsert_config(&mut self, cfg: McpServerConfig) -> Result<()> {
        let trimmed = cfg.name.trim();
        if trimmed.is_empty() || trimmed.len() > 48 {
            return Err(NcxError::Mcp(
                "MCP server name must be 1..=48 characters".to_owned(),
            ));
        }
        if let Some(existing) = self.configs.iter_mut().find(|c| c.name == cfg.name) {
            *existing = cfg;
        } else {
            self.configs.push(cfg);
        }
        Ok(())
    }

    pub async fn remove_server(&mut self, name: &str) {
        self.disconnect_server(name).await;
        self.configs.retain(|c| c.name != name);
        self.last_errors.remove(name);
    }

    pub async fn connect_server(&mut self, name: &str, cancel: &CancellationToken) -> Result<()> {
        let cfg = self
            .configs
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .ok_or_else(|| NcxError::Mcp(format!("unknown MCP server '{name}'")))?;

        if !cfg.trusted {
            return Err(NcxError::Security(format!(
                "MCP server '{name}' is not trusted; explicitly trust it in the MCP tab before connecting"
            )));
        }

        // Disconnect any previous instance cleanly.
        self.disconnect_server(name).await;
        self.last_errors.remove(name);

        let transport_res = match &cfg.transport {
            McpTransportConfig::Stdio { command, args, env } => {
                let mut effective_env = env.clone();
                if (command.trim().eq_ignore_ascii_case("ncx-mcp")
                    || command.trim().eq_ignore_ascii_case("ncx-mcp.exe"))
                    && let Some(url) = effective_env.get_mut("NCX_BASE_URL")
                {
                    *url = normalize_ncx_mcp_base_url(url);
                }
                StdioMcpTransport::spawn(command, args, &effective_env, &self.vault)
                    .await
                    .map(|t| McpTransport::Stdio(Box::new(t)))
            }
            McpTransportConfig::Http {
                url,
                headers,
                auth_vault_key,
            } => HttpMcpTransport::connect(url, headers, auth_vault_key.as_deref(), &self.vault)
                .await
                .map(|t| McpTransport::Http(Box::new(t))),
        };

        let transport = match transport_res {
            Ok(t) => t,
            Err(e) => {
                self.last_errors.insert(name.to_owned(), e.to_string());
                return Err(e);
            }
        };

        // MCP Handshake: initialize -> notifications/initialized
        let init_params = json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {
                "name": "ncx-agent",
                "version": env!("CARGO_PKG_VERSION")
            }
        });
        if let Err(e) = transport
            .request(
                "initialize",
                Some(init_params),
                Duration::from_secs(20),
                cancel,
            )
            .await
        {
            transport.shutdown().await;
            self.last_errors.insert(name.to_owned(), e.to_string());
            return Err(e);
        }
        let _ = transport.notify("notifications/initialized", None).await;

        // Discover tools, resources, prompts (best-effort for optional capabilities).
        let tools = match transport
            .request(
                "tools/list",
                Some(json!({})),
                Duration::from_secs(15),
                cancel,
            )
            .await
        {
            Ok(val) => val
                .get("tools")
                .cloned()
                .and_then(|v| serde_json::from_value::<Vec<McpToolDef>>(v).ok())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        let resources = match transport
            .request(
                "resources/list",
                Some(json!({})),
                Duration::from_secs(10),
                cancel,
            )
            .await
        {
            Ok(val) => val
                .get("resources")
                .cloned()
                .and_then(|v| serde_json::from_value::<Vec<McpResourceDef>>(v).ok())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        let prompts = match transport
            .request(
                "prompts/list",
                Some(json!({})),
                Duration::from_secs(10),
                cancel,
            )
            .await
        {
            Ok(val) => val
                .get("prompts")
                .cloned()
                .and_then(|v| serde_json::from_value::<Vec<McpPromptDef>>(v).ok())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };

        self.connected.insert(
            name.to_owned(),
            ConnectedServer {
                config: cfg,
                transport,
                tools,
                resources,
                prompts,
            },
        );
        Ok(())
    }

    pub async fn disconnect_server(&mut self, name: &str) {
        if let Some(conn) = self.connected.remove(name) {
            conn.transport.shutdown().await;
        }
    }

    /// Gracefully terminates all connected MCP transports (prevents zombie stdio children).
    pub async fn disconnect_all(&mut self) {
        let keys: Vec<String> = self.connected.keys().cloned().collect();
        for key in keys {
            self.disconnect_server(&key).await;
        }
    }

    pub fn snapshots(&self) -> Vec<McpServerSnapshot> {
        self.configs
            .iter()
            .map(|cfg| {
                if let Some(conn) = self.connected.get(&cfg.name) {
                    McpServerSnapshot {
                        config: cfg.clone(),
                        state: McpServerState::Connected,
                        tools: conn.tools.clone(),
                        resources: conn.resources.clone(),
                        prompts: conn.prompts.clone(),
                    }
                } else if let Some(err) = self.last_errors.get(&cfg.name) {
                    McpServerSnapshot {
                        config: cfg.clone(),
                        state: McpServerState::Error(err.clone()),
                        tools: Vec::new(),
                        resources: Vec::new(),
                        prompts: Vec::new(),
                    }
                } else {
                    McpServerSnapshot {
                        config: cfg.clone(),
                        state: McpServerState::Disconnected,
                        tools: Vec::new(),
                        resources: Vec::new(),
                        prompts: Vec::new(),
                    }
                }
            })
            .collect()
    }

    /// Total number of tools currently exposed across all connected MCP servers.
    pub fn connected_tool_count(&self) -> usize {
        self.connected.values().map(|c| c.tools.len()).sum()
    }

    /// Returns true if any connected MCP server exposes readable resources (`resources/read`).
    pub fn has_resources(&self) -> bool {
        self.connected.values().any(|c| !c.resources.is_empty())
    }

    /// Resolves an MCP resource URI (with optional explicit server name) to
    /// `(server_name, uri, require_approval)`.
    pub fn resolve_resource(
        &self,
        server_hint: Option<&str>,
        uri: &str,
    ) -> Option<(String, String, bool)> {
        let trimmed_uri = uri.trim();
        if trimmed_uri.is_empty() {
            return None;
        }
        if let Some(hint) = server_hint.map(str::trim).filter(|s| !s.is_empty()) {
            let norm_hint = sanitize_mcp_segment(hint);
            for (srv, conn) in &self.connected {
                if srv == hint || sanitize_mcp_segment(srv) == norm_hint {
                    return Some((
                        srv.clone(),
                        trimmed_uri.to_owned(),
                        conn.config.require_approval,
                    ));
                }
            }
            return None;
        }
        // First try exact match against declared resource URIs across connected servers.
        for (srv, conn) in &self.connected {
            if conn.resources.iter().any(|r| r.uri == trimmed_uri) {
                return Some((
                    srv.clone(),
                    trimmed_uri.to_owned(),
                    conn.config.require_approval,
                ));
            }
        }
        // Fallback: if exactly one MCP server is connected and exposes resources, route to it.
        let mut with_res: Vec<(&String, &ConnectedServer)> = self
            .connected
            .iter()
            .filter(|(_, c)| !c.resources.is_empty())
            .collect();
        if with_res.len() == 1 {
            let (srv, conn) = with_res.pop()?;
            return Some((
                srv.clone(),
                trimmed_uri.to_owned(),
                conn.config.require_approval,
            ));
        }
        None
    }

    /// Formats a compact, deterministic, sanitized summary of all live connected MCP tools
    /// (`name(param1, param2?)`) and exposed MCP resource URIs for injection into the active
    /// turn context so models that ignore `role: "system"` or OpenAI `tools[]` still see every
    /// live callable MCP tool and resource right away.
    ///
    /// Uses unambiguous unprefixed tool names (e.g. `ncx_get_bmc_telemetry`) when safe, and falls
    /// back to canonical `mcp__<server>__<tool>` if two servers expose the same name or collide
    /// with a reserved built-in tool (AUDIT-04).
    pub fn format_live_mcp_summary(&self) -> Option<String> {
        let mut servers: Vec<(&String, &ConnectedServer)> = self
            .connected
            .iter()
            .filter(|(_, conn)| !conn.tools.is_empty() || !conn.resources.is_empty())
            .collect();
        if servers.is_empty() {
            return None;
        }
        servers.sort_by(|a, b| a.0.cmp(b.0));

        // Count normalized unprefixed names across connected servers to detect collisions.
        let mut name_counts: BTreeMap<String, usize> = BTreeMap::new();
        for (_, conn) in &servers {
            for tool in &conn.tools {
                *name_counts
                    .entry(sanitize_mcp_segment(&tool.name))
                    .or_insert(0) += 1;
            }
        }

        let mut out = String::with_capacity(1024);
        for (server_name, conn) in servers {
            let safe_server = sanitize_inline_ident(server_name, 48);
            let mut tools: Vec<&McpToolDef> = conn.tools.iter().collect();
            tools.sort_by(|a, b| a.name.cmp(&b.name));
            out.push_str(&format!(
                "MCP server `{safe_server}` ({} live tools):\n",
                tools.len()
            ));
            for tool in tools {
                let norm = sanitize_mcp_segment(&tool.name);
                let collides = is_reserved_builtin_tool_name(&tool.name)
                    || is_reserved_builtin_tool_name(&norm)
                    || name_counts.get(&norm).copied().unwrap_or(0) > 1;
                let callable_name = if collides {
                    namespaced_tool_name(server_name, &tool.name)
                } else {
                    sanitize_inline_ident(&tool.name, 64)
                };
                let params = summarize_mcp_schema_params(&tool.input_schema);
                if params.is_empty() {
                    out.push_str(&format!("- {callable_name}()\n"));
                } else {
                    out.push_str(&format!("- {callable_name}({params})\n"));
                }
            }
            if !conn.resources.is_empty() {
                let mut uris: Vec<String> = conn
                    .resources
                    .iter()
                    .map(|r| {
                        r.uri
                            .replace(['<', '>', '\r', '\n'], "")
                            .chars()
                            .take(120)
                            .collect()
                    })
                    .filter(|u: &String| !u.is_empty())
                    .collect();
                uris.sort();
                if !uris.is_empty() {
                    out.push_str(&format!(
                        "MCP resources on `{safe_server}` (read via `read_mcp_resource`): {}\n",
                        uris.join(", ")
                    ));
                }
            }
        }
        Some(out)
    }

    /// Exports all connected MCP server tools as namespaced OpenAI tool schemas in deterministic
    /// `(server_name, tool_name)` order for stable KV-cache prefix reuse.
    /// Compacts descriptions and schema metadata to stay well within swarm worker context budgets,
    /// and sanitizes external descriptions to reduce prompt-injection tag spoofing (AUDIT-04).
    pub fn openai_tool_definitions(&self) -> Vec<ToolDefinition> {
        let mut defs = Vec::new();
        let mut servers: Vec<(&String, &ConnectedServer)> = self.connected.iter().collect();
        servers.sort_by(|a, b| a.0.cmp(b.0));

        for (server_name, conn) in servers {
            let mut tools: Vec<&McpToolDef> = conn.tools.iter().collect();
            tools.sort_by(|a, b| a.name.cmp(&b.name));
            for tool in tools {
                let ns_name = namespaced_tool_name(server_name, &tool.name);
                let raw_desc = tool.description.as_deref().unwrap_or("MCP server tool");
                let clean_desc: String = raw_desc
                    .replace(['<', '>'], " ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(240)
                    .collect();
                let desc = format!("[MCP:{server_name} | alias:{}] {clean_desc}", tool.name);
                let params = normalize_tool_parameters(&tool.input_schema);
                defs.push(ToolDefinition::function(ns_name, desc, params));
            }
        }
        defs
    }

    /// Resolves either a namespaced `mcp__<server>__<tool>` (with `_` or legacy `-`) OR an
    /// unambiguous unprefixed MCP tool name (e.g. `ncx_get_bmc_telemetry`, never shadowing
    /// built-in harness tools) back to `(server_name, original_tool_name, require_approval)`.
    pub fn resolve_tool(&self, requested_name: &str) -> Option<(String, String, bool)> {
        let trimmed = requested_name.trim();
        if trimmed.is_empty() {
            return None;
        }

        // 1. Canonical / legacy namespaced lookup: `mcp__<server>__<tool>`
        if let Some((raw_srv, raw_tool)) = crate::mcp::protocol::parse_namespaced_tool_name(trimmed)
        {
            let norm_srv = sanitize_mcp_segment(raw_srv);
            let norm_tool = sanitize_mcp_segment(raw_tool);
            for (server_name, conn) in &self.connected {
                if sanitize_mcp_segment(server_name) == norm_srv {
                    for tool in &conn.tools {
                        if sanitize_mcp_segment(&tool.name) == norm_tool {
                            return Some((
                                server_name.clone(),
                                tool.name.clone(),
                                conn.config.require_approval,
                            ));
                        }
                    }
                }
            }
            return None;
        }

        // 2. Unprefixed MCP alias lookup (e.g., models following MCP prompt instructions like
        //    "Call `ncx_get_bmc_telemetry`"). Never allow shadowing built-in harness tools (AUDIT-04).
        if is_reserved_builtin_tool_name(trimmed) {
            return None;
        }
        let norm_req = sanitize_mcp_segment(trimmed);
        let mut matches: Vec<(String, String, bool)> = Vec::new();
        for (server_name, conn) in &self.connected {
            for tool in &conn.tools {
                if tool.name == trimmed || sanitize_mcp_segment(&tool.name) == norm_req {
                    matches.push((
                        server_name.clone(),
                        tool.name.clone(),
                        conn.config.require_approval,
                    ));
                }
            }
        }
        if matches.len() == 1 {
            matches.pop()
        } else {
            None
        }
    }

    pub async fn call_tool(
        &self,
        server_name: &str,
        tool_name: &str,
        arguments: Value,
        cancel: &CancellationToken,
    ) -> Result<McpToolCallResult> {
        let conn = self
            .connected
            .get(server_name)
            .ok_or_else(|| NcxError::Mcp(format!("MCP server '{server_name}' is not connected")))?;
        let params = json!({
            "name": tool_name,
            "arguments": arguments
        });
        let raw = conn
            .transport
            .request("tools/call", Some(params), Duration::from_secs(120), cancel)
            .await?;
        serde_json::from_value(raw)
            .map_err(|e| NcxError::Mcp(format!("invalid MCP tools/call response: {e}")))
    }

    /// Reads an exposed MCP resource (`resources/read`) as bounded displayable text.
    pub async fn read_resource(
        &self,
        server_name: &str,
        uri: &str,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let conn = self
            .connected
            .get(server_name)
            .ok_or_else(|| NcxError::Mcp(format!("MCP server '{server_name}' is not connected")))?;
        let raw = conn
            .transport
            .request(
                "resources/read",
                Some(json!({ "uri": uri })),
                Duration::from_secs(30),
                cancel,
            )
            .await?;
        let mut out = String::new();
        if let Some(arr) = raw.get("contents").and_then(Value::as_array) {
            for item in arr {
                if let Some(txt) = item.get("text").and_then(Value::as_str) {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(txt);
                }
            }
        }
        if out.is_empty() {
            out = serde_json::to_string_pretty(&raw).unwrap_or_default();
        }
        Ok(out.chars().take(64 * 1024).collect())
    }

    /// Resolves an exposed MCP prompt template (`prompts/get`) into ready-to-send text.
    pub async fn get_prompt(
        &self,
        server_name: &str,
        prompt_name: &str,
        arguments: Value,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let conn = self
            .connected
            .get(server_name)
            .ok_or_else(|| NcxError::Mcp(format!("MCP server '{server_name}' is not connected")))?;
        let params = if arguments.is_null() {
            json!({ "name": prompt_name })
        } else {
            json!({ "name": prompt_name, "arguments": arguments })
        };
        let raw = conn
            .transport
            .request("prompts/get", Some(params), Duration::from_secs(30), cancel)
            .await?;
        let mut parts = Vec::new();
        if let Some(msgs) = raw.get("messages").and_then(Value::as_array) {
            for msg in msgs {
                if let Some(txt) = msg
                    .get("content")
                    .and_then(|c| c.get("text"))
                    .and_then(Value::as_str)
                {
                    parts.push(txt.to_owned());
                } else if let Some(txt) = msg.get("content").and_then(Value::as_str) {
                    parts.push(txt.to_owned());
                }
            }
        }
        if parts.is_empty() {
            Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
        } else {
            Ok(parts.join("\n\n"))
        }
    }

    /// Connects a trusted MCP server with capped exponential backoff (`1s -> 2s -> 4s`) on transient errors.
    /// Fails fast on permanent configuration/security/vault/missing-executable errors.
    pub async fn connect_server_with_backoff(
        &mut self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let delays_ms = [1000u64, 2000, 4000];
        let mut last_err = None;
        for attempt in 0..=delays_ms.len() {
            match self.connect_server(name, cancel).await {
                Ok(()) => return Ok(()),
                Err(NcxError::Security(msg)) => return Err(NcxError::Security(msg)),
                Err(NcxError::Vault(msg)) => return Err(NcxError::Vault(msg)),
                Err(NcxError::Mcp(msg)) if is_non_transient_mcp_error(&msg) => {
                    return Err(NcxError::Mcp(msg));
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < delays_ms.len() {
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
                            _ = tokio::time::sleep(Duration::from_millis(delays_ms[attempt])) => {}
                        }
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| NcxError::Mcp("MCP connection failed".to_owned())))
    }
}

fn is_non_transient_mcp_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("not installed")
        || lower.contains("program not found")
        || lower.contains("not found")
        || lower.contains("must not be empty")
}

/// Official NCX MCP server (`ncx-mcp` from `pip install ncx-sdk`) ready-to-enable template.
pub fn ncx_official_mcp_preset(base_url: &str) -> McpServerConfig {
    let mcp_base_url = normalize_ncx_mcp_base_url(base_url);
    let mut env = BTreeMap::new();
    env.insert(
        "NCX_API_KEY".to_owned(),
        "${keyring:mcp_ncx_api_key}".to_owned(),
    );
    env.insert("NCX_BASE_URL".to_owned(), mcp_base_url);
    McpServerConfig {
        name: "ncx-compute".to_owned(),
        enabled: true,
        trusted: false, // User must review & explicitly trust before spawning!
        require_approval: true,
        transport: McpTransportConfig::Stdio {
            command: "ncx-mcp".to_owned(),
            args: Vec::new(),
            env,
        },
    }
}

/// Maps NCX Cloud inference gateways (`https://api*.ncx.one/v1`) to the official `ncx-sdk`
/// control-plane API base (`https://ncx.one/api/v1`) while preserving custom On-Prem URLs.
fn normalize_ncx_mcp_base_url(base_url: &str) -> String {
    let trimmed = base_url.trim();
    if let Ok(parsed) = url::Url::parse(trimmed)
        && let Some(host) = parsed.host_str()
    {
        let host_l = host.to_ascii_lowercase();
        if host_l == "ncx.one" || host_l.ends_with(".ncx.one") {
            return "https://ncx.one/api/v1".to_owned();
        }
    }
    trimmed.to_owned()
}

fn normalize_tool_parameters(schema: &Value) -> Value {
    let mut obj = match schema.as_object() {
        Some(map) => map.clone(),
        None => serde_json::Map::new(),
    };
    // Strip non-essential JSON Schema metadata that inflates token counts or upsets strict runtimes.
    obj.remove("$schema");
    obj.remove("title");
    obj.entry("type".to_owned())
        .or_insert_with(|| json!("object"));
    if let Some(Value::Object(props)) = obj.get_mut("properties") {
        for prop_val in props.values_mut() {
            if let Some(prop_obj) = prop_val.as_object_mut() {
                prop_obj.remove("title");
                if let Some(Value::String(desc)) = prop_obj.get_mut("description") {
                    let compact: String = desc
                        .replace(['<', '>'], " ")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(120)
                        .collect();
                    *desc = compact;
                }
            }
        }
    } else {
        obj.insert("properties".to_owned(), json!({}));
    }
    Value::Object(obj)
}

fn sanitize_inline_ident(raw: &str, max_len: usize) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(max_len)
        .collect()
}

fn summarize_mcp_schema_params(schema: &Value) -> String {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return String::new();
    };
    let required: std::collections::HashSet<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut keys: Vec<&String> = props.keys().collect();
    keys.sort();
    keys.into_iter()
        .take(8)
        .filter_map(|k| {
            let safe = sanitize_inline_ident(k, 48);
            if safe.is_empty() {
                None
            } else if required.contains(k.as_str()) {
                Some(safe)
            } else {
                Some(format!("{safe}?"))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn is_reserved_builtin_tool_name(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "list_dir"
            | "search_files"
            | "write_file"
            | "edit_file"
            | "run_command"
            | "fetch_url"
            | "web_search"
            | "memory_search"
            | "memory_save"
            | "memory_forget"
            | "generate_image"
            | "generate_video"
            | "read_mcp_resource"
    )
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::vault::InMemoryVault;

    #[tokio::test]
    async fn blocks_connecting_untrusted_mcp_server() {
        let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
        let preset = ncx_official_mcp_preset("https://api.ncx.one/v1");
        assert!(!preset.trusted);
        if let McpTransportConfig::Stdio { env, .. } = &preset.transport {
            assert_eq!(
                env.get("NCX_BASE_URL").map(String::as_str),
                Some("https://ncx.one/api/v1")
            );
        } else {
            panic!("expected stdio preset");
        }
        let onprem_preset = ncx_official_mcp_preset("http://192.168.1.50:8080/v1");
        if let McpTransportConfig::Stdio { env, .. } = &onprem_preset.transport {
            assert_eq!(
                env.get("NCX_BASE_URL").map(String::as_str),
                Some("http://192.168.1.50:8080/v1")
            );
        } else {
            panic!("expected stdio preset");
        }
        let mut mgr = McpManager::new(vec![preset], vault);
        let err = mgr
            .connect_server("ncx-compute", &CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, NcxError::Security(_)));
    }

    #[tokio::test]
    async fn connects_and_calls_tool_over_http_mcp_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let body_str = req_str.split("\r\n\r\n").nth(1).unwrap_or("");
                let parsed: Value = serde_json::from_str(body_str).unwrap_or(Value::Null);
                let id = parsed.get("id").cloned().unwrap_or(json!(1));
                let method = parsed.get("method").and_then(Value::as_str).unwrap_or("");

                let reply = match method {
                    "initialize" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "protocolVersion": MCP_PROTOCOL_VERSION, "capabilities": { "tools": {} } }
                    }),
                    "tools/list" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "tools": [{
                                "name": "echo_ping",
                                "description": "Echoes input",
                                "inputSchema": { "type": "object", "properties": { "msg": { "type": "string" } } }
                            }]
                        }
                    }),
                    "tools/call" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": "pong:hello" }],
                            "isError": false
                        }
                    }),
                    _ => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                };
                let body = reply.to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(http_resp.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });

        let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
        let cfg = McpServerConfig {
            name: "local-test".to_owned(),
            enabled: true,
            trusted: true,
            require_approval: true,
            transport: McpTransportConfig::Http {
                url: format!("http://{addr}/mcp"),
                headers: BTreeMap::new(),
                auth_vault_key: None,
            },
        };

        let mut mgr = McpManager::new(vec![cfg], vault);
        let cancel = CancellationToken::new();
        mgr.connect_server("local-test", &cancel).await.unwrap();

        let defs = mgr.openai_tool_definitions();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].function.name, "mcp__local_test__echo_ping");
        assert_eq!(mgr.connected_tool_count(), 1);
        let live_summary = mgr.format_live_mcp_summary().unwrap();
        assert!(live_summary.contains("MCP server `local-test` (1 live tools):"));
        assert!(live_summary.contains("- echo_ping(msg?)"));

        // Canonical underscore-sanitized namespaced resolution
        let (srv, tool, req_app) = mgr.resolve_tool("mcp__local_test__echo_ping").unwrap();
        assert_eq!(srv, "local-test");
        assert_eq!(tool, "echo_ping");
        assert!(req_app);

        // Legacy hyphenated namespaced resolution
        assert!(mgr.resolve_tool("mcp__local-test__echo_ping").is_some());

        // Direct unprefixed MCP alias resolution (used by MCP prompts like `check-bmc-thermals`)
        let (srv2, tool2, _) = mgr.resolve_tool("echo_ping").unwrap();
        assert_eq!(srv2, "local-test");
        assert_eq!(tool2, "echo_ping");

        // Built-in tool names can never be shadowed by unprefixed MCP lookup
        assert!(mgr.resolve_tool("read_file").is_none());

        let result = mgr
            .call_tool("local-test", "echo_ping", json!({"msg": "hello"}), &cancel)
            .await
            .unwrap();
        assert!(!result.is_error);
        assert_eq!(result.to_display_text(), "pong:hello");

        mgr.disconnect_all().await;
        server_task.abort();
    }
}
