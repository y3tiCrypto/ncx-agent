pub mod command_guard;
pub mod path_guard;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::{AgentMode, ApprovalPolicy};

pub use command_guard::{
    CommandAssessment, CommandOutput, classify_command, run_sandboxed_command, sanitized_child_env,
};
pub use path_guard::WorkspacePathGuard;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    ReadOnly,
    Standard,
    HighRisk,
}

impl RiskLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-Only",
            Self::Standard => "Mutating",
            Self::HighRisk => "High Risk",
        }
    }
}

/// Interactive approval prompt emitted by the agent harness before executing a gated tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: Uuid,
    pub tool_name: String,
    pub source_label: String,
    pub summary: String,
    pub risk: RiskLevel,
    pub warnings: Vec<String>,
    pub preview: String,
    pub is_diff: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    ApproveOnce,
    ApproveSession,
    Reject(String),
}

/// Evaluates whether a tool invocation is allowed under the current `AgentMode` and whether
/// interactive user approval is required.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyVerdict {
    AllowImmediately,
    RequireApproval,
    Deny(&'static str),
}

pub fn evaluate_tool_policy(
    mode: AgentMode,
    policy: ApprovalPolicy,
    risk: RiskLevel,
    is_mcp: bool,
    mcp_require_approval: bool,
    session_approved: bool,
) -> PolicyVerdict {
    match mode {
        AgentMode::Chat => {
            return PolicyVerdict::Deny("tools are disabled in Chat mode");
        }
        AgentMode::Plan => {
            if risk != RiskLevel::ReadOnly || is_mcp {
                return PolicyVerdict::Deny(
                    "mutating, shell, and MCP tools are blocked in Plan (Read-Only) mode",
                );
            }
        }
        AgentMode::Agent => {}
    }

    if session_approved {
        // High-risk commands always prompt unless explicitly approved once.
        if risk == RiskLevel::HighRisk {
            return PolicyVerdict::RequireApproval;
        }
        return PolicyVerdict::AllowImmediately;
    }

    if is_mcp {
        return if mcp_require_approval || policy == ApprovalPolicy::AskAlways {
            PolicyVerdict::RequireApproval
        } else {
            PolicyVerdict::AllowImmediately
        };
    }

    match policy {
        ApprovalPolicy::AskAlways => PolicyVerdict::RequireApproval,
        ApprovalPolicy::AutoReadAskMutate => {
            if risk == RiskLevel::ReadOnly {
                PolicyVerdict::AllowImmediately
            } else {
                PolicyVerdict::RequireApproval
            }
        }
    }
}
