use crate::agent::conversation::{Conversation, ConversationTurn, PromptAttachment};

/// Maximum configurable context window (`1M` tokens — supports 1M CTX models like Qwen 4 35B).
pub const MAX_SUPPORTED_CONTEXT_WINDOW: u32 = 1_048_576;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextBudget {
    pub estimated_tokens: u64,
    pub limit_tokens: u64,
    pub utilization_pct: f32,
    pub warn_high: bool,
    pub over_limit: bool,
}

/// Estimates total prompt + conversation + attachment + system/tool token usage against
/// the effective context ceiling (`min(model_ctx_window, configured_num_ctx)` when both are known).
pub fn estimate_conversation_budget(
    conv: &Conversation,
    draft_prompt: &str,
    pending_attachments: &[PromptAttachment],
    model_context_window: Option<u32>,
    configured_num_ctx: u32,
    active_skills_count: usize,
    mcp_tools_count: usize,
) -> ContextBudget {
    estimate_conversation_budget_with_memory(
        conv,
        draft_prompt,
        pending_attachments,
        model_context_window,
        configured_num_ctx,
        active_skills_count,
        mcp_tools_count,
        0,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn estimate_conversation_budget_with_memory(
    conv: &Conversation,
    draft_prompt: &str,
    pending_attachments: &[PromptAttachment],
    model_context_window: Option<u32>,
    configured_num_ctx: u32,
    active_skills_count: usize,
    mcp_tools_count: usize,
    memory_tokens: u64,
    fold_stale_tool_outputs: bool,
) -> ContextBudget {
    let mut chars: u64 = 1600; // Base system prompt & built-in tool schemas (~400 tok)
    chars += (active_skills_count as u64) * 1400;
    chars += (mcp_tools_count as u64) * 480;
    chars += memory_tokens.saturating_mul(4);

    let mut image_tokens: u64 = 0;
    let fold_cutoff_idx = conv.turns.len().saturating_sub(4);

    for (idx, turn) in conv.turns.iter().enumerate() {
        match turn {
            ConversationTurn::User {
                content,
                attachments,
                ..
            } => {
                chars += content.len() as u64 + 32;
                for att in attachments {
                    add_attachment_cost(att, &mut chars, &mut image_tokens);
                }
            }
            ConversationTurn::Assistant(a) => {
                chars += a.content.len() as u64 + 32;
                let folded = fold_stale_tool_outputs && idx < fold_cutoff_idx;
                for inv in &a.tool_invocations {
                    chars += inv.arguments_json.len() as u64;
                    let out_len = inv.output.len().min(12_000);
                    chars += if folded && out_len > 320 {
                        140
                    } else {
                        out_len as u64
                    };
                }
            }
            ConversationTurn::SystemNotice { .. } => {}
        }
    }

    chars += draft_prompt.len() as u64;
    for att in pending_attachments {
        add_attachment_cost(att, &mut chars, &mut image_tokens);
    }

    let estimated_tokens = (chars / 4).saturating_add(image_tokens);
    let configured = configured_num_ctx.max(crate::config::MIN_NUM_CTX);
    let effective_limit = match model_context_window {
        Some(model_ctx) if model_ctx > 0 => model_ctx.min(configured) as u64,
        _ => configured as u64,
    };
    let limit_tokens = effective_limit.max(1);
    let utilization_pct = ((estimated_tokens as f64 / limit_tokens as f64) * 100.0) as f32;

    ContextBudget {
        estimated_tokens,
        limit_tokens,
        utilization_pct,
        warn_high: utilization_pct >= 80.0,
        over_limit: estimated_tokens >= limit_tokens,
    }
}

fn add_attachment_cost(att: &PromptAttachment, chars: &mut u64, image_tokens: &mut u64) {
    match att {
        PromptAttachment::FileSlice { content, .. } => *chars += content.len() as u64 + 64,
        PromptAttachment::McpResource { content, .. } => *chars += content.len() as u64 + 64,
        PromptAttachment::Image { .. } => *image_tokens += 1200,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_1m_context_window_and_flags_80_pct_threshold() {
        let mut conv = Conversation::new();
        conv.push_user("Hello Qwen 4 35B".to_owned());
        let b_1m = estimate_conversation_budget(&conv, "", &[], Some(1_048_576), 1_048_576, 0, 0);
        assert_eq!(b_1m.limit_tokens, 1_048_576);
        assert!(!b_1m.warn_high);

        // Large prompt crossing 80% of a 4096 token window
        let big = "a".repeat(14_000);
        let b_small = estimate_conversation_budget(&conv, &big, &[], Some(4096), 4096, 0, 0);
        assert!(b_small.warn_high);
    }
}
