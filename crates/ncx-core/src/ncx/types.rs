use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::ModelSortOrder;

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

    /// Returns true if this NCX model supports image generation (`/v1/images/generations`).
    pub fn is_image_model(&self) -> bool {
        let lower = self.id.to_ascii_lowercase();
        let name_lower = self.display_name().to_ascii_lowercase();
        lower.contains("flux")
            || lower.contains("sdxl")
            || lower.contains("janus")
            || name_lower.contains("flux.")
    }

    /// Returns true if this NCX model supports text-to-video generation (`/v1/videos/generations`).
    pub fn is_video_model(&self) -> bool {
        let lower = self.id.to_ascii_lowercase();
        let name_lower = self.display_name().to_ascii_lowercase();
        lower.contains("wan2")
            || lower.contains("t2v")
            || name_lower.contains("video moe")
            || (lower.contains("diffusers") && !lower.contains("flux"))
    }

    /// Extracts the total model parameter count in billions (e.g. `360M` -> `0.36`, `0.5B` -> `0.5`,
    /// `30B-A3B` -> `30.0`, `321B` -> `321.0`, `8x7B` -> `56.0`, `1T` -> `1000.0`).
    /// Prefers explicit total parameters over active MoE tags (`A3B`, `A12B`) when both are present,
    /// and falls back to known NCX catalog sizes for models whose API name/ID omits parameter counts.
    pub fn estimated_param_billions(&self) -> Option<f64> {
        parse_param_billions(self.display_name())
            .or_else(|| parse_param_billions(&self.id))
            .or_else(|| known_model_param_billions(&self.id, self.display_name()))
    }

    /// Human-readable short parameter badge (e.g. `360M`, `0.5B`, `35B`, `321B`, `1T`).
    pub fn param_size_badge(&self) -> Option<String> {
        let b = self.estimated_param_billions()?;
        if b < 1.0 {
            let m = (b * 1000.0).round() as u64;
            if m.is_multiple_of(100) && b >= 0.5 {
                Some(format!("{b:.1}B"))
            } else {
                Some(format!("{m}M"))
            }
        } else if b >= 1000.0 {
            let t = b / 1000.0;
            if (t - t.round()).abs() < 0.05 {
                Some(format!("{}T", t.round() as u64))
            } else {
                Some(format!("{t:.1}T"))
            }
        } else if (b - b.round()).abs() < 0.05 {
            Some(format!("{}B", b.round() as u64))
        } else {
            Some(format!("{b:.1}B"))
        }
    }
}

/// Selects the best live NCX image generation model (preferring available `FLUX.2-klein-4B`,
/// then `FLUX.1-schnell`, then any other available image model).
pub fn select_best_image_model(models: &[ModelInfo], preferred: Option<&str>) -> Option<ModelInfo> {
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        let q = pref.to_ascii_lowercase();
        if let Some(m) = models.iter().find(|m| {
            m.is_image_model()
                && (m.id.to_ascii_lowercase().contains(&q)
                    || m.display_name().to_ascii_lowercase().contains(&q)
                    || m.served_model
                        .as_deref()
                        .is_some_and(|sm| sm.to_ascii_lowercase().contains(&q)))
        }) {
            return Some(m.clone());
        }
    }
    models
        .iter()
        .find(|m| m.available && m.id.to_ascii_lowercase().contains("flux.2"))
        .or_else(|| {
            models
                .iter()
                .find(|m| m.available && m.id.to_ascii_lowercase().contains("flux.1"))
        })
        .or_else(|| models.iter().find(|m| m.available && m.is_image_model()))
        .or_else(|| models.iter().find(|m| m.is_image_model()))
        .cloned()
}

/// Selects the best live NCX text-to-video generation model (preferring available `Wan2.2-T2V-A14B`).
pub fn select_best_video_model(models: &[ModelInfo], preferred: Option<&str>) -> Option<ModelInfo> {
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        let q = pref.to_ascii_lowercase();
        if let Some(m) = models.iter().find(|m| {
            m.is_video_model()
                && (m.id.to_ascii_lowercase().contains(&q)
                    || m.display_name().to_ascii_lowercase().contains(&q)
                    || m.served_model
                        .as_deref()
                        .is_some_and(|sm| sm.to_ascii_lowercase().contains(&q)))
        }) {
            return Some(m.clone());
        }
    }
    models
        .iter()
        .find(|m| m.available && m.id.to_ascii_lowercase().contains("wan2.2"))
        .or_else(|| models.iter().find(|m| m.available && m.is_video_model()))
        .or_else(|| models.iter().find(|m| m.is_video_model()))
        .cloned()
}

/// Sorts NCX models deterministically (chat/coding models first, available models prioritized)
/// according to the user's chosen `ModelSortOrder` (Smallest -> Largest parameters, Largest -> Smallest, or A-Z).
pub fn sort_models(models: &mut [ModelInfo], order: ModelSortOrder) {
    models.sort_by(|a, b| compare_models(a, b, order));
}

pub fn compare_models(a: &ModelInfo, b: &ModelInfo, order: ModelSortOrder) -> Ordering {
    let chat_ord = b.is_chat_model().cmp(&a.is_chat_model());
    if chat_ord != Ordering::Equal {
        return chat_ord;
    }
    let avail_ord = b.available.cmp(&a.available);
    if avail_ord != Ordering::Equal {
        return avail_ord;
    }

    let name_cmp = || {
        a.display_name()
            .to_ascii_lowercase()
            .cmp(&b.display_name().to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    };

    match order {
        ModelSortOrder::NameAsc => name_cmp(),
        ModelSortOrder::ParamsAsc => {
            match (a.estimated_param_billions(), b.estimated_param_billions()) {
                (Some(pa), Some(pb)) => pa.total_cmp(&pb).then_with(name_cmp),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => a
                    .vram_required_gb
                    .unwrap_or(f64::INFINITY)
                    .total_cmp(&b.vram_required_gb.unwrap_or(f64::INFINITY))
                    .then_with(name_cmp),
            }
        }
        ModelSortOrder::ParamsDesc => {
            match (a.estimated_param_billions(), b.estimated_param_billions()) {
                (Some(pa), Some(pb)) => pb.total_cmp(&pa).then_with(name_cmp),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => b
                    .vram_required_gb
                    .unwrap_or(0.0)
                    .total_cmp(&a.vram_required_gb.unwrap_or(0.0))
                    .then_with(name_cmp),
            }
        }
    }
}

fn parse_param_billions(text: &str) -> Option<f64> {
    let mut best_total: Option<f64> = None;
    let mut best_active: Option<f64> = None;

    for raw_tok in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '.') {
        if raw_tok.len() < 2 {
            continue;
        }
        let tok = raw_tok.to_ascii_uppercase();
        let (is_active_moe, body) = if let Some(rest) = tok.strip_prefix('A')
            && rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
        {
            (true, rest)
        } else {
            (false, tok.as_str())
        };

        let Some(unit) = body.bytes().last() else {
            continue;
        };
        let mult = match unit {
            b'M' => 0.001,
            b'B' => 1.0,
            b'T' => 1000.0,
            _ => continue,
        };
        let num_part = &body[..body.len() - 1];
        if num_part.is_empty() {
            continue;
        }

        // Handle MoE notation like `8x7B` -> `56.0`
        let parsed = if let Some((lhs, rhs)) = num_part.split_once('X') {
            match (lhs.parse::<f64>(), rhs.parse::<f64>()) {
                (Ok(a), Ok(b)) if a > 0.0 && b > 0.0 => Some(a * b * mult),
                _ => None,
            }
        } else {
            num_part
                .parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0)
                .map(|v| v * mult)
        };

        if let Some(val) = parsed {
            if is_active_moe {
                best_active = Some(best_active.map_or(val, |cur| cur.max(val)));
            } else {
                best_total = Some(best_total.map_or(val, |cur| cur.max(val)));
            }
        }
    }

    best_total.or(best_active)
}

/// Known total parameter counts (in billions) for catalog models whose API name/ID omits the size.
fn known_model_param_billions(id: &str, display_name: &str) -> Option<f64> {
    let id_l = id.to_ascii_lowercase();
    let name_l = display_name.to_ascii_lowercase();

    if id_l.contains("tinfield-1") || name_l.contains("tinfield 1") || name_l.contains("tinfield-1")
    {
        return Some(180.0);
    }
    if id_l.contains("flux.1") || id_l.contains("flux-1") || name_l.contains("flux.1") {
        return Some(12.0);
    }

    None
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageGenerationRequest {
    pub prompt: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImageGenerationItem {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub b64_json: Option<String>,
    #[serde(default)]
    pub revised_prompt: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImageGenerationResponse {
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub data: Vec<ImageGenerationItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoGenerationRequest {
    pub prompt: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_frames: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guidance_scale: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_inference_steps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VideoGenerationItem {
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub num_frames: Option<u32>,
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub b64_json: Option<String>,
    #[serde(default)]
    pub revised_prompt: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VideoGenerationResponse {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub data: Vec<VideoGenerationItem>,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_model(id: &str, name: &str, vram: Option<f64>) -> ModelInfo {
        ModelInfo {
            id: Arc::from(id),
            object: Some("model".to_owned()),
            created: None,
            owned_by: None,
            name: Some(Arc::from(name)),
            available: true,
            available_workers: Some(4),
            served_model: None,
            context_window: Some(262_144),
            max_context_length: None,
            vram_required_gb: vram,
            cost_per_1m_tokens: Some(0.05),
            supports_system_role: true,
        }
    }

    #[test]
    fn sorts_models_by_params_asc_desc_and_case_insensitive_az() {
        let sample = vec![
            mk_model(
                "zai-org/GLM-5.3-Flash",
                "GLM 5.3 Flash (321B MoE)",
                Some(200.0),
            ),
            mk_model(
                "badtheorylabs/Tinfield-1",
                "Tinfield 1 (Agentic SWE)",
                Some(48.0),
            ),
            mk_model(
                "black-forest-labs/FLUX.1-schnell",
                "FLUX.1 Schnell",
                Some(16.0),
            ),
            mk_model("Qwen/Qwen4-35B-A3B", "Qwen 4 35B (A3B MoE)", Some(36.0)),
            mk_model(
                "HuggingFaceTB/SmolLM2-360M-Instruct",
                "SmolLM2 (360M Micro CPU)",
                Some(0.2),
            ),
            mk_model("google/gemma-4-31B-it", "Gemma 4 31B Instruct", Some(62.0)),
            mk_model(
                "Qwen/Qwen2.5-0.5B-Instruct",
                "Qwen 2.5 0.5B CPU Planner",
                Some(0.4),
            ),
            mk_model(
                "nvidia/NVIDIA-Nemotron-3.5-Lightning-30B-A3B-BF16",
                "NVIDIA Nemotron 3.5 Lightning (30B-A3B)",
                Some(24.0),
            ),
            mk_model(
                "black-forest-labs/FLUX.2-klein-4B",
                "FLUX.2 Klein 4B",
                Some(13.0),
            ),
            mk_model(
                "Wan-AI/Wan2.2-T2V-A14B-Diffusers",
                "Wan 2.2 T2V A14B (Video MoE)",
                Some(64.0),
            ),
        ];

        // 1. Smallest -> Largest parameters (chat models first, media models after)
        let mut asc = sample.clone();
        sort_models(&mut asc, ModelSortOrder::ParamsAsc);
        let asc_names: Vec<&str> = asc.iter().map(ModelInfo::display_name).collect();
        assert_eq!(
            asc_names,
            vec![
                "SmolLM2 (360M Micro CPU)",
                "Qwen 2.5 0.5B CPU Planner",
                "NVIDIA Nemotron 3.5 Lightning (30B-A3B)",
                "Gemma 4 31B Instruct",
                "Qwen 4 35B (A3B MoE)",
                "Tinfield 1 (Agentic SWE)",
                "GLM 5.3 Flash (321B MoE)",
                "FLUX.2 Klein 4B",
                "FLUX.1 Schnell",
                "Wan 2.2 T2V A14B (Video MoE)",
            ]
        );
        assert_eq!(asc[0].param_size_badge().as_deref(), Some("360M"));
        assert_eq!(asc[1].param_size_badge().as_deref(), Some("0.5B"));
        assert_eq!(asc[2].param_size_badge().as_deref(), Some("30B"));
        assert_eq!(asc[5].param_size_badge().as_deref(), Some("180B"));
        assert_eq!(asc[6].param_size_badge().as_deref(), Some("321B"));
        assert_eq!(asc[7].param_size_badge().as_deref(), Some("4B"));
        assert_eq!(asc[8].param_size_badge().as_deref(), Some("12B"));
        assert_eq!(asc[9].param_size_badge().as_deref(), Some("14B"));

        // 2. Largest -> Smallest parameters
        let mut desc = sample.clone();
        sort_models(&mut desc, ModelSortOrder::ParamsDesc);
        assert_eq!(desc[0].display_name(), "GLM 5.3 Flash (321B MoE)");
        assert_eq!(desc[1].display_name(), "Tinfield 1 (Agentic SWE)");
        assert_eq!(desc[2].display_name(), "Qwen 4 35B (A3B MoE)");

        // 3. Case-insensitive A-Z (Gemma before GLM, chat models first, media A-Z after)
        let mut az = sample;
        sort_models(&mut az, ModelSortOrder::NameAsc);
        let az_names: Vec<&str> = az.iter().map(ModelInfo::display_name).collect();
        assert_eq!(
            az_names,
            vec![
                "Gemma 4 31B Instruct",
                "GLM 5.3 Flash (321B MoE)",
                "NVIDIA Nemotron 3.5 Lightning (30B-A3B)",
                "Qwen 2.5 0.5B CPU Planner",
                "Qwen 4 35B (A3B MoE)",
                "SmolLM2 (360M Micro CPU)",
                "Tinfield 1 (Agentic SWE)",
                "FLUX.1 Schnell",
                "FLUX.2 Klein 4B",
                "Wan 2.2 T2V A14B (Video MoE)",
            ]
        );
    }
}
