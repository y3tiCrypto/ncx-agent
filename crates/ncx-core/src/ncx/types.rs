use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Model catalog entry returned by `GET /v1/models` on NCX API v4.2.5.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: Arc<str>,
    #[serde(default)]
    pub object: Option<String>,
    #[serde(default)]
    pub created: Option<i64>,
    #[serde(default)]
    pub owned_by: Option<Arc<str>>,
    #[serde(default)]
    pub name: Option<Arc<str>>,
    #[serde(default = "default_true")]
    pub available: bool,
    #[serde(default)]
    pub available_workers: Option<u32>,
    #[serde(default)]
    pub served_model: Option<Arc<str>>,
    #[serde(default)]
    pub context_window: Option<u32>,
    #[serde(default)]
    pub max_context_length: Option<u32>,
    #[serde(default)]
    pub vram_required_gb: Option<f64>,
    #[serde(default)]
    pub cost_per_1m_tokens: Option<f64>,
    #[serde(default = "default_true")]
    pub supports_system_role: bool,
}

fn default_true() -> bool {
    true
}

impl ModelInfo {
    pub fn display_name(&self) -> &str {
        self.name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.id)
    }

    pub fn effective_context_window(&self) -> Option<u32> {
        self.context_window.or(self.max_context_length)
    }

    /// Heuristic tag distinguishing chat/coding/reasoning LLMs from diffusion/video models.
    pub fn is_chat_model(&self) -> bool {
        let lower = self.id.to_ascii_lowercase();
        let name_lower = self.display_name().to_ascii_lowercase();
        !(lower.contains("flux")
            || lower.contains("wan2")
            || lower.contains("diffusers")
            || name_lower.contains("video moe")
            || name_lower.contains("flux."))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelsListResponse {
    #[serde(default)]
    pub data: Vec<ModelInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDef {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    #[serde(rename = "type")]
    pub tool_type: String,
    pub function: FunctionDef,
}

impl ToolDefinition {
    pub fn function(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: Value,
    ) -> Self {
        Self {
            tool_type: "function".to_owned(),
            function: FunctionDef {
                name: name.into(),
                description: description.into(),
                parameters,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type", default = "default_function_type")]
    pub call_type: String,
    pub function: FunctionCall,
}

fn default_function_type() -> String {
    "function".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageUrlPart {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text { text: String },
    ImageUrl { image_url: ImageUrlPart },
}

/// Supports both standard string content and OpenAI/NCX multimodal content arrays.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChatMessageContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<ChatMessageContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_owned(),
            content: Some(ChatMessageContent::Text(content.into())),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_owned(),
            content: Some(ChatMessageContent::Text(content.into())),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn user_parts(parts: Vec<ContentPart>) -> Self {
        Self {
            role: "user".to_owned(),
            content: Some(ChatMessageContent::Parts(parts)),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant(content: Option<String>, tool_calls: Option<Vec<ToolCall>>) -> Self {
        Self {
            role: "assistant".to_owned(),
            content: content.map(ChatMessageContent::Text),
            tool_calls,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".to_owned(),
            content: Some(ChatMessageContent::Text(content.into())),
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
            name: Some(name.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolDefinition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<String>,
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_ctx: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routing_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_thinking: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub rate_per_1m_usd: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResponseMeta {
    pub request_id: String,
    pub completion_id: Option<String>,
    pub cost_usd: Option<f64>,
    pub rate_per_1m_usd: Option<f64>,
    pub receipt_hash: Option<String>,
    pub operator_tier: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ChatStreamEvent {
    Meta(ResponseMeta),
    ContentDelta(String),
    ReasoningDelta(String),
    ToolCalls(Vec<ToolCall>),
    Usage(TokenUsage),
    FinishReason(String),
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageQuery {
    Days(u32),
    Month(String),
    Range { from: String, to: String },
}

/// Flexible account usage snapshot returned by `GET /v1/usage`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageReport {
    pub balance_usd: Option<f64>,
    pub total_tokens: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub total_cost_usd: Option<f64>,
    pub monthly_spend_usd: Option<f64>,
    pub monthly_budget_usd: Option<f64>,
    pub requests_count: Option<u64>,
    pub rig_scope: Option<String>,
    pub rig_scope_locked: Option<bool>,
    pub period_label: String,
    pub daily_rows: Vec<DailyUsageRow>,
    pub raw: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyUsageRow {
    pub date: String,
    pub tokens: u64,
    pub cost_usd: f64,
    pub requests: u64,
}

impl UsageReport {
    pub fn from_raw(period_label: String, raw: Value) -> Self {
        let pick_f64 = |keys: &[&str]| -> Option<f64> {
            for k in keys {
                if let Some(v) = find_nested_value(&raw, k).and_then(Value::as_f64) {
                    return Some(v);
                }
            }
            None
        };
        let pick_u64 = |keys: &[&str]| -> Option<u64> {
            for k in keys {
                if let Some(v) = find_nested_value(&raw, k).and_then(Value::as_u64) {
                    return Some(v);
                }
            }
            None
        };
        let pick_str = |keys: &[&str]| -> Option<String> {
            for k in keys {
                if let Some(v) = find_nested_value(&raw, k).and_then(Value::as_str) {
                    return Some(v.to_owned());
                }
            }
            None
        };
        let pick_bool = |keys: &[&str]| -> Option<bool> {
            for k in keys {
                if let Some(v) = find_nested_value(&raw, k).and_then(Value::as_bool) {
                    return Some(v);
                }
            }
            None
        };

        let mut daily_rows = Vec::new();
        for key in &["daily", "days", "breakdown", "daily_usage", "history"] {
            if let Some(arr) = find_nested_value(&raw, key).and_then(Value::as_array) {
                for item in arr.iter().take(90) {
                    let date = item
                        .get("date")
                        .or_else(|| item.get("day"))
                        .or_else(|| item.get("period"))
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                        .to_owned();
                    let tokens = item
                        .get("total_tokens")
                        .or_else(|| item.get("tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cost_usd = item
                        .get("cost_usd")
                        .or_else(|| item.get("spend_usd"))
                        .or_else(|| item.get("cost"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let requests = item
                        .get("requests")
                        .or_else(|| item.get("request_count"))
                        .or_else(|| item.get("calls"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    daily_rows.push(DailyUsageRow {
                        date,
                        tokens,
                        cost_usd,
                        requests,
                    });
                }
                if !daily_rows.is_empty() {
                    break;
                }
            }
        }

        Self {
            balance_usd: pick_f64(&["balance_usd", "wallet_balance_usd", "balance"]),
            total_tokens: pick_u64(&["total_tokens", "tokens_total", "tokens"]),
            prompt_tokens: pick_u64(&["prompt_tokens"]),
            completion_tokens: pick_u64(&["completion_tokens"]),
            total_cost_usd: pick_f64(&["total_cost_usd", "spend_usd", "cost_usd", "total_spend"]),
            monthly_spend_usd: pick_f64(&["monthly_spend_usd", "month_spend_usd"]),
            monthly_budget_usd: pick_f64(&["monthly_budget_usd", "budget_usd", "monthly_cap_usd"]),
            requests_count: pick_u64(&["total_requests", "request_count", "requests", "calls"]),
            rig_scope: pick_str(&["rig_scope"]),
            rig_scope_locked: pick_bool(&["rig_scope_locked"]),
            period_label,
            daily_rows,
            raw,
        }
    }
}

/// Billing receipt verification returned by `GET /v1/usage?request_id=...`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiptLookup {
    pub query_id: String,
    pub billed: bool,
    pub model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub receipt_hash: Option<String>,
    pub raw: Value,
}

impl ReceiptLookup {
    pub fn from_raw(query_id: String, billed: bool, raw: Value) -> Self {
        Self {
            query_id,
            billed: find_nested_value(&raw, "billed")
                .and_then(Value::as_bool)
                .unwrap_or(billed),
            model: find_nested_value(&raw, "model")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            prompt_tokens: find_nested_value(&raw, "prompt_tokens").and_then(Value::as_u64),
            completion_tokens: find_nested_value(&raw, "completion_tokens").and_then(Value::as_u64),
            total_tokens: find_nested_value(&raw, "total_tokens").and_then(Value::as_u64),
            cost_usd: find_nested_value(&raw, "cost_usd").and_then(Value::as_f64),
            receipt_hash: find_nested_value(&raw, "receipt_hash")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            raw,
        }
    }
}

fn find_nested_value<'a>(val: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(obj) = val.as_object() {
        if let Some(direct) = obj.get(key) {
            return Some(direct);
        }
        for sub in ["summary", "usage", "account", "data", "key", "receipt"] {
            if let Some(nested) = obj.get(sub)
                && let Some(found) = find_nested_value(nested, key)
            {
                return Some(found);
            }
        }
    }
    None
}

/// Ecosystem telemetry returned by `GET /v1/stats/metrics`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StatsMetricsResponse {
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub timestamp: Option<i64>,
    #[serde(default)]
    pub timespan: Option<String>,
    #[serde(default)]
    pub summary: StatsSummary,
    #[serde(default)]
    pub charts: BTreeMap<String, StatsChart>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StatsSummary {
    #[serde(default)]
    pub total_compute_nodes: u64,
    #[serde(default)]
    pub online_nodes: u64,
    #[serde(default)]
    pub total_active_units: u64,
    #[serde(default)]
    pub total_tflops_capacity: f64,
    #[serde(default)]
    pub avg_gpu_temperature_c: f64,
    #[serde(default)]
    pub avg_power_draw_w: f64,
    #[serde(default)]
    pub total_inferences_24h: u64,
    #[serde(default)]
    pub revenue_usd_timespan: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StatsChart {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub datasets: Vec<StatsDataset>,
    #[serde(default)]
    pub series: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StatsDataset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub data: Vec<f64>,
}

/// Public gateway & fleet status returned by `GET /api/v1/status`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlatformStatusResponse {
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub overall: OverallStatus,
    #[serde(default)]
    pub maintenance_notice: Option<String>,
    #[serde(default)]
    pub infrastructure: InfrastructureStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OverallStatus {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InfrastructureStatus {
    #[serde(default)]
    pub summary: InfraSummary,
    #[serde(default)]
    pub groups: Vec<InfraGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InfraSummary {
    #[serde(default)]
    pub total_nodes: u64,
    #[serde(default)]
    pub online_nodes: u64,
    #[serde(default)]
    pub uptime_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InfraGroup {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub nodes: Vec<InfraNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InfraNode {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub region_code: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub uptime: String,
    #[serde(default)]
    pub last_heartbeat_sec_ago: Option<u64>,
}
