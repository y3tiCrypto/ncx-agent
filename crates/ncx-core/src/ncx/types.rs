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
    /// Pricing unit supplied by `GET /v1/models` (e.g. `"per_1m_tokens"`, `"per_image"`, `"per_second"`).
    #[serde(default)]
    pub pricing_unit: Option<String>,
    #[serde(default = "default_true")]
    pub supports_system_role: bool,
    /// Optional human-readable model description supplied by `/v1/models` (if present).
    #[serde(default)]
    pub description: Option<String>,
    /// Optional capability/category tag supplied by `/v1/models` (if present).
    #[serde(default)]
    pub category: Option<String>,
}

/// High-level model category aligned with the NCX Models Catalog (`https://ncx.one/models`)
/// so users of every technical level can quickly find the right model for their task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelCategory {
    MultimodalVision,
    CodingSwe,
    DeepReasoning,
    FrontierMoe,
    FastEdge,
    ImageGen,
    TextToVideo,
    GeneralChat,
}

impl ModelCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::MultimodalVision => "Multimodal & Vision",
            Self::CodingSwe => "Coding & SWE",
            Self::DeepReasoning => "Deep Reasoning",
            Self::FrontierMoe => "Frontier MoE",
            Self::FastEdge => "Fast & Edge",
            Self::ImageGen => "Image Gen",
            Self::TextToVideo => "Text-to-Video",
            Self::GeneralChat => "General Chat",
        }
    }
}

struct KnownModelMeta {
    category: ModelCategory,
    badge: &'static str,
    supports_vision: bool,
    description: &'static str,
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

    /// Heuristic tag distinguishing chat/coding/reasoning LLMs from diffusion/image/video models.
    pub fn is_chat_model(&self) -> bool {
        let lower = self.id.to_ascii_lowercase();
        let name_lower = self.display_name().to_ascii_lowercase();
        let unit_lower = self
            .pricing_unit
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        !(lower.contains("flux")
            || lower.contains("wan2")
            || lower.contains("janus")
            || lower.contains("diffusers")
            || name_lower.contains("video moe")
            || name_lower.contains("flux.")
            || matches!(
                unit_lower.as_str(),
                "per_image" | "image" | "img" | "per_second" | "second" | "sec"
            ))
    }

    /// Returns true if this NCX model supports image generation (`/v1/images/generations`).
    pub fn is_image_model(&self) -> bool {
        let lower = self.id.to_ascii_lowercase();
        let name_lower = self.display_name().to_ascii_lowercase();
        let unit_lower = self
            .pricing_unit
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        lower.contains("flux")
            || lower.contains("sdxl")
            || lower.contains("janus")
            || name_lower.contains("flux.")
            || matches!(unit_lower.as_str(), "per_image" | "image" | "img")
    }

    /// Returns true if this NCX model supports text-to-video generation (`/v1/videos/generations`).
    pub fn is_video_model(&self) -> bool {
        let lower = self.id.to_ascii_lowercase();
        let name_lower = self.display_name().to_ascii_lowercase();
        let unit_lower = self
            .pricing_unit
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        lower.contains("wan2")
            || lower.contains("t2v")
            || name_lower.contains("video moe")
            || (lower.contains("diffusers") && !lower.contains("flux"))
            || matches!(unit_lower.as_str(), "per_second" | "second" | "sec")
    }

    /// Formats the model's live NCX price with accurate decimal precision and unit suffix matching
    /// `https://ncx.one/models` (e.g. `$0.004/img`, `$0.003/img`, `$0.01/img`, `$0.09/sec`, `$0.12/1M`).
    pub fn formatted_price(&self) -> Option<String> {
        let cost = self.cost_per_1m_tokens?;
        if !cost.is_finite() || cost < 0.0 {
            return None;
        }
        let suffix = match self
            .pricing_unit
            .as_deref()
            .map(|u| u.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("per_image" | "image" | "img") => "/img",
            Some("per_second" | "second" | "sec") => "/sec",
            Some("per_minute" | "minute" | "min") => "/min",
            Some("per_1m_chars" | "per_million_chars" | "chars") => "/1M chars",
            Some("per_1m_tokens" | "per_million_tokens" | "tokens") => "/1M",
            _ if self.is_video_model() => "/sec",
            _ if self.is_image_model() => "/img",
            _ => "/1M",
        };
        let amount = if cost > 0.0 && cost < 0.01 {
            // Preserve sub-cent precision ($0.003, $0.004, $0.0005) instead of rounding to $0.00.
            let raw = format!("{cost:.4}");
            let trimmed = raw.trim_end_matches('0');
            if trimmed.len() < 5 {
                format!("{cost:.3}")
            } else {
                trimmed.to_owned()
            }
        } else {
            format!("{cost:.2}")
        };
        Some(format!("${amount}{suffix}"))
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

    /// Classifies this model into a primary catalog category matching `https://ncx.one/models`.
    pub fn catalog_category(&self) -> ModelCategory {
        if let Some(meta) = known_model_catalog_meta(&self.id, self.display_name()) {
            return meta.category;
        }
        if self.is_video_model() {
            return ModelCategory::TextToVideo;
        }
        if self.is_image_model() {
            return ModelCategory::ImageGen;
        }
        let combined = format!(
            "{} {} {}",
            self.id.to_ascii_lowercase(),
            self.display_name().to_ascii_lowercase(),
            self.category
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
        );
        if combined.contains("coder")
            || combined.contains("codestral")
            || combined.contains("starcoder")
            || combined.contains("swe")
        {
            ModelCategory::CodingSwe
        } else if combined.contains("deepseek-r1")
            || combined.contains("reason")
            || combined.contains("qwq")
        {
            ModelCategory::DeepReasoning
        } else if combined.contains("vision")
            || combined.contains("multimodal")
            || combined.contains("omni")
            || combined.contains("-vl")
            || combined.contains(" vl")
        {
            ModelCategory::MultimodalVision
        } else if self.estimated_param_billions().is_some_and(|b| b >= 150.0)
            || combined.contains("frontier")
        {
            ModelCategory::FrontierMoe
        } else if self.estimated_param_billions().is_some_and(|b| b <= 4.0)
            || combined.contains("cpu")
            || combined.contains("micro")
            || combined.contains("lightning")
            || combined.contains("tiny")
            || combined.contains("mini")
        {
            ModelCategory::FastEdge
        } else {
            ModelCategory::GeneralChat
        }
    }

    /// Short human-friendly role badge shown beside the model name (e.g. `Coding & SWE`, `Multimodal VL`).
    pub fn category_badge(&self) -> String {
        if let Some(custom) = self.category.as_deref().map(sanitize_catalog_text)
            && !custom.is_empty()
        {
            return custom;
        }
        if let Some(meta) = known_model_catalog_meta(&self.id, self.display_name()) {
            return meta.badge.to_owned();
        }
        self.catalog_category().label().to_owned()
    }

    /// Returns true if this model natively understands image/screenshot inputs.
    pub fn supports_vision(&self) -> bool {
        if let Some(meta) = known_model_catalog_meta(&self.id, self.display_name()) {
            return meta.supports_vision;
        }
        if !self.is_chat_model() {
            return false;
        }
        let combined = format!(
            "{} {}",
            self.id.to_ascii_lowercase(),
            self.display_name().to_ascii_lowercase()
        );
        combined.contains("vision")
            || combined.contains("multimodal")
            || combined.contains("omni")
            || combined.contains("-vl")
            || combined.contains(" vl")
    }

    /// Concise, plain-English description explaining what this model is best suited for.
    /// Uses the server-supplied `description` from `/v1/models` when available, falling back to
    /// curated NCX catalog descriptions aligned with `https://ncx.one/models` and a clean fallback
    /// for custom On-Prem models.
    pub fn short_description(&self) -> String {
        if let Some(custom) = self.description.as_deref().map(sanitize_catalog_text)
            && !custom.is_empty()
        {
            return custom;
        }
        if let Some(meta) = known_model_catalog_meta(&self.id, self.display_name()) {
            return meta.description.to_owned();
        }
        match self.catalog_category() {
            ModelCategory::ImageGen => {
                "Text-to-image generator for creating illustrations, graphics, and visual concepts."
                    .to_owned()
            }
            ModelCategory::TextToVideo => {
                "Text-to-video generator for creating short cinematic and animated video clips."
                    .to_owned()
            }
            ModelCategory::CodingSwe => {
                "Code-focused model tuned for writing, debugging, and refactoring software projects."
                    .to_owned()
            }
            ModelCategory::DeepReasoning => {
                "Step-by-step reasoning model suited for math, logic, and complex analytical questions."
                    .to_owned()
            }
            ModelCategory::MultimodalVision => {
                "Multimodal model supporting both text conversations and pasted screenshots or images."
                    .to_owned()
            }
            ModelCategory::FrontierMoe => {
                "Large frontier model suited for demanding reasoning, writing, and multi-step projects."
                    .to_owned()
            }
            ModelCategory::FastEdge => {
                "Lightweight, low-latency model suited for instant replies and everyday quick tasks."
                    .to_owned()
            }
            ModelCategory::GeneralChat => {
                "General-purpose assistant suited for everyday chat, writing, and workspace tasks."
                    .to_owned()
            }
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

/// Selects an alternate live NCX image generation model if the primary model fails or times out
/// during auto-routing (e.g. failing over from `FLUX.2 Klein 4B` to `FLUX.1 Schnell`).
pub fn select_fallback_image_model(models: &[ModelInfo], failed_id: &str) -> Option<ModelInfo> {
    let failed_l = failed_id.to_ascii_lowercase();
    models
        .iter()
        .find(|m| {
            m.available
                && m.is_image_model()
                && !m.id.eq_ignore_ascii_case(failed_id)
                && !m.id.to_ascii_lowercase().contains(&failed_l)
                && (m.id.to_ascii_lowercase().contains("flux.1")
                    || m.id.to_ascii_lowercase().contains("flux.2"))
        })
        .or_else(|| {
            models.iter().find(|m| {
                m.available
                    && m.is_image_model()
                    && !m.id.eq_ignore_ascii_case(failed_id)
                    && !m.id.to_ascii_lowercase().contains("janus")
            })
        })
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

fn sanitize_catalog_text(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(240).collect();
    if collapsed.chars().count() > 240 {
        out.push_str("...");
    }
    out
}

/// Curated plain-English descriptions and capability categories aligned with `https://ncx.one/models`
/// so both beginners and experienced engineers can immediately tell what each NCX model is best for.
fn known_model_catalog_meta(id: &str, display_name: &str) -> Option<KnownModelMeta> {
    let id_l = id.to_ascii_lowercase();
    let name_l = display_name.to_ascii_lowercase();
    let has = |needle: &str| id_l.contains(needle) || name_l.contains(needle);

    if has("smollm2") {
        return Some(KnownModelMeta {
            category: ModelCategory::FastEdge,
            badge: "Edge CPU",
            supports_vision: false,
            description: "Ultra-lightweight CPU model for instant replies, simple Q&A, and quick intent routing at minimal cost.",
        });
    }
    if has("qwen2.5-0.5b") || has("qwen 2.5 0.5b") {
        return Some(KnownModelMeta {
            category: ModelCategory::FastEdge,
            badge: "Edge CPU",
            supports_vision: false,
            description: "Fast sub-gigabyte CPU model great for lightweight planning, JSON formatting, and quick utility tasks.",
        });
    }
    if has("nemotron-3.5-lightning") || has("nemotron 3.5 lightning") {
        return Some(KnownModelMeta {
            category: ModelCategory::FastEdge,
            badge: "Fast Agent",
            supports_vision: false,
            description: "High-speed hybrid agent model built for fast everyday chat, tool use, and autonomous workflows.",
        });
    }
    if has("deepseek-r1-distill") || has("deepseek r1 distill") {
        return Some(KnownModelMeta {
            category: ModelCategory::DeepReasoning,
            badge: "Deep Reasoning",
            supports_vision: false,
            description: "Step-by-step chain-of-thought reasoning model ideal for math, logic problems, and deep analysis.",
        });
    }
    if has("qwen3-coder") || has("qwen 3 coder") {
        return Some(KnownModelMeta {
            category: ModelCategory::CodingSwe,
            badge: "Coding & SWE",
            supports_vision: false,
            description: "Dedicated coding assistant tuned for writing, debugging, and refactoring code across large repositories.",
        });
    }
    if has("qwen4-35b") || has("qwen 4 35b") {
        return Some(KnownModelMeta {
            category: ModelCategory::MultimodalVision,
            badge: "Multimodal VL",
            supports_vision: true,
            description: "Fast all-round model for chat, coding, and pasted screenshots with a massive 1M context at low cost.",
        });
    }
    if has("tinfield-1") || has("tinfield 1") {
        return Some(KnownModelMeta {
            category: ModelCategory::CodingSwe,
            badge: "Agentic SWE",
            supports_vision: false,
            description: "180B software engineering specialist built for terminal work, multi-file edits, and long-horizon coding.",
        });
    }
    if has("qwen3.8-27b") || has("qwen 3.8 27b") {
        return Some(KnownModelMeta {
            category: ModelCategory::MultimodalVision,
            badge: "Multimodal VL",
            supports_vision: true,
            description: "Dense vision-language and reasoning model ideal for inspecting screenshots, diagrams, and detailed analysis.",
        });
    }
    if has("gemma-4-31b") || has("gemma 4 31b") {
        return Some(KnownModelMeta {
            category: ModelCategory::MultimodalVision,
            badge: "Multimodal VL",
            supports_vision: true,
            description: "Google DeepMind multimodal assistant for high-quality writing, general Q&A, and visual reasoning.",
        });
    }
    if has("janus-pro") || has("janus pro") {
        return Some(KnownModelMeta {
            category: ModelCategory::ImageGen,
            badge: "Any-to-Any Vision",
            supports_vision: true,
            description: "Unified 7B multimodal understanding and image generation model decoupling visual encoding for visual reasoning and synthesis.",
        });
    }
    if has("nemotron-3.5-super") || has("nemotron 3.5 super") {
        return Some(KnownModelMeta {
            category: ModelCategory::MultimodalVision,
            badge: "Multimodal VL",
            supports_vision: true,
            description: "Heavyweight 120B multimodal reasoning model with 1M context for deep image, document, and complex analysis.",
        });
    }
    if has("qwen3.8-flash-next") || has("qwen 3.8 flash next") {
        return Some(KnownModelMeta {
            category: ModelCategory::FrontierMoe,
            badge: "Frontier MoE",
            supports_vision: true,
            description: "Frontier 180B multimodal model built for hard reasoning, research synthesis, and demanding coding tasks.",
        });
    }
    if has("glm-5.3-flash") || has("glm 5.3 flash") {
        return Some(KnownModelMeta {
            category: ModelCategory::FrontierMoe,
            badge: "Frontier MoE",
            supports_vision: true,
            description: "Flagship 321B multimodal model with 1M context for advanced reasoning, writing, and multi-step projects.",
        });
    }
    if has("deepseek-v4.1") || has("deepseek v4.1") {
        return Some(KnownModelMeta {
            category: ModelCategory::FrontierMoe,
            badge: "Frontier MoE",
            supports_vision: true,
            description: "Cluster-scale 763B multimodal model with 1M context for frontier reasoning and complex synthesis.",
        });
    }
    if has("amazon-fmr/ergo") || has("amazon ergo") {
        return Some(KnownModelMeta {
            category: ModelCategory::CodingSwe,
            badge: "Agentic SWE",
            supports_vision: false,
            description: "1.1T software engineering powerhouse with 1M context built for complex architecture and long-running agents.",
        });
    }
    if has("kimi-k3.1") || has("kimi k3.1") {
        return Some(KnownModelMeta {
            category: ModelCategory::FrontierMoe,
            badge: "Frontier MoE",
            supports_vision: true,
            description: "2.78T flagship multimodal model with 1M context built for frontier cluster-scale reasoning.",
        });
    }
    if has("flux.2-klein") || has("flux.2 klein") {
        return Some(KnownModelMeta {
            category: ModelCategory::ImageGen,
            badge: "Image Gen",
            supports_vision: false,
            description: "Sub-second photorealistic image generation and editing — also auto-routed when you ask for an image.",
        });
    }
    if has("flux.1-schnell") || has("flux.1 schnell") {
        return Some(KnownModelMeta {
            category: ModelCategory::ImageGen,
            badge: "Image Gen",
            supports_vision: false,
            description: "Ultra-fast 1–4 step photorealistic text-to-image generator (12B) for crisp concepts and illustrations.",
        });
    }
    if has("wan2.2-t2v") || has("wan 2.2 t2v") {
        return Some(KnownModelMeta {
            category: ModelCategory::TextToVideo,
            badge: "Text-to-Video",
            supports_vision: false,
            description: "Cinematic text-to-video generator creating 480p and 720p clips at 16fps — also auto-routed in chat.",
        });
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
    pub steps: Option<u32>,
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

/// Request payload for `POST {base_url}/audio/speech` (NCX Neural TTS).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioSpeechRequest {
    pub model: String,
    pub input: String,
    pub voice: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
}

/// Synthesized speech audio returned by `POST {base_url}/audio/speech`.
#[derive(Debug, Clone)]
pub struct AudioSpeechResponse {
    pub audio_bytes: Vec<u8>,
    pub content_type: String,
    pub meta: ResponseMeta,
}

/// Transcription returned by `POST {base_url}/audio/transcriptions` (NCX Whisper Large v3 Turbo).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioTranscriptionResponse {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub duration: Option<f64>,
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
            pricing_unit: Some("per_1m_tokens".to_owned()),
            supports_system_role: true,
            description: None,
            category: None,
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

    #[test]
    fn provides_plain_english_descriptions_categories_and_api_overrides() {
        let qwen4 = mk_model("Qwen/Qwen4-35B-A3B", "Qwen 4 35B (A3B MoE)", Some(36.0));
        assert_eq!(qwen4.catalog_category(), ModelCategory::MultimodalVision);
        assert_eq!(qwen4.category_badge(), "Multimodal VL");
        assert!(qwen4.supports_vision());
        assert!(qwen4.short_description().contains("1M context"));

        let coder = mk_model(
            "Qwen/Qwen3-Coder-30B-A3B-Instruct",
            "Qwen 3 Coder 30B (A3B MoE)",
            Some(32.0),
        );
        assert_eq!(coder.catalog_category(), ModelCategory::CodingSwe);
        assert!(coder.short_description().contains("coding"));

        let r1 = mk_model(
            "deepseek-ai/DeepSeek-R1-Distill-Qwen-32B",
            "DeepSeek R1 Distill 32B",
            Some(24.0),
        );
        assert_eq!(r1.catalog_category(), ModelCategory::DeepReasoning);
        assert!(r1.short_description().contains("math"));

        let flux = mk_model(
            "black-forest-labs/FLUX.2-klein-4B",
            "FLUX.2 Klein 4B",
            Some(13.0),
        );
        assert_eq!(flux.catalog_category(), ModelCategory::ImageGen);
        assert!(flux.short_description().contains("image"));

        // Server-supplied description & category take precedence and strip control chars.
        let mut custom = mk_model("onprem/My-Local-Model-7B", "My Local 7B", Some(8.0));
        custom.description = Some("Internal\nfinance\tassistant".to_owned());
        custom.category = Some("Private FinOps".to_owned());
        assert_eq!(custom.short_description(), "Internal finance assistant");
        assert_eq!(custom.category_badge(), "Private FinOps");

        // Unknown On-Prem model still gets a clean fallback description.
        let unknown = mk_model("onprem/Llama-3.3-70B-Instruct", "Llama 3.3 70B", Some(40.0));
        assert!(!unknown.short_description().is_empty());
        assert_eq!(unknown.catalog_category(), ModelCategory::GeneralChat);
    }

    #[test]
    fn classifies_janus_under_image_models_and_formats_per_unit_pricing() {
        let mut janus = mk_model(
            "deepseek-ai/Janus-Pro-7B",
            "DeepSeek Janus Pro 7B",
            Some(16.0),
        );
        janus.cost_per_1m_tokens = Some(0.004);
        janus.pricing_unit = Some("per_image".to_owned());
        assert!(
            !janus.is_chat_model(),
            "Janus Pro 7B must appear under IMAGE & VIDEO MODELS"
        );
        assert!(janus.is_image_model());
        assert!(janus.supports_vision());
        assert_eq!(janus.catalog_category(), ModelCategory::ImageGen);
        assert_eq!(janus.category_badge(), "Any-to-Any Vision");
        assert_eq!(janus.formatted_price().as_deref(), Some("$0.004/img"));

        let mut flux1 = mk_model(
            "black-forest-labs/FLUX.1-schnell",
            "FLUX.1 Schnell",
            Some(16.0),
        );
        flux1.cost_per_1m_tokens = Some(0.003);
        flux1.pricing_unit = Some("per_image".to_owned());
        assert_eq!(flux1.formatted_price().as_deref(), Some("$0.003/img"));

        let mut flux2 = mk_model(
            "black-forest-labs/FLUX.2-klein-4B",
            "FLUX.2 Klein 4B",
            Some(13.0),
        );
        flux2.cost_per_1m_tokens = Some(0.01);
        flux2.pricing_unit = Some("per_image".to_owned());
        assert_eq!(flux2.formatted_price().as_deref(), Some("$0.01/img"));

        let mut wan = mk_model(
            "Wan-AI/Wan2.2-T2V-A14B-Diffusers",
            "Wan 2.2 T2V A14B (Video MoE)",
            Some(64.0),
        );
        wan.cost_per_1m_tokens = Some(0.09);
        wan.pricing_unit = Some("per_second".to_owned());
        assert_eq!(wan.formatted_price().as_deref(), Some("$0.09/sec"));

        let mut qwen = mk_model("Qwen/Qwen4-35B-A3B", "Qwen 4 35B (A3B MoE)", Some(36.0));
        qwen.cost_per_1m_tokens = Some(0.12);
        qwen.pricing_unit = Some("per_1m_tokens".to_owned());
        assert_eq!(qwen.formatted_price().as_deref(), Some("$0.12/1M"));

        // Verify sort_models places Janus Pro 7B after chat models alongside FLUX & Wan.
        let mut list = vec![janus.clone(), qwen.clone(), flux2.clone()];
        sort_models(&mut list, ModelSortOrder::ParamsAsc);
        assert_eq!(list[0].id.as_ref(), "Qwen/Qwen4-35B-A3B");
        assert_eq!(list[1].id.as_ref(), "black-forest-labs/FLUX.2-klein-4B");
        assert_eq!(list[2].id.as_ref(), "deepseek-ai/Janus-Pro-7B");
    }
}
