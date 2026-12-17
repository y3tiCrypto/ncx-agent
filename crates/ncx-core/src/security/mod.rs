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
    tool_name: &str,
    risk: RiskLevel,
    is_mcp: bool,
    mcp_require_approval: bool,
    session_approved: bool,
) -> PolicyVerdict {
    match mode {
        AgentMode::Chat => {
            // Chat mode strictly disables all workspace, mutating, shell, and MCP tools,
            // while permitting built-in SSRF-hardened read-only web lookup tools.
            let allowed_chat_web =
                !is_mcp && risk == RiskLevel::ReadOnly && crate::tools::is_web_tool(tool_name);
            if !allowed_chat_web {
                return PolicyVerdict::Deny(
                    "local workspace, shell, and MCP tools are disabled in Chat mode",
                );
            }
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

    // High-risk actions (destructive/elevated shell commands like `rm -rf` / `curl` / `sudo`,
    // or writes to `.git`/`.env`/keys) ALWAYS require explicit individual user approval — even
    // in Turbo mode or after session approval (AUDIT-01 / AUDIT-03).
    if risk == RiskLevel::HighRisk {
        return PolicyVerdict::RequireApproval;
    }

    // Security invariant (AUDIT-01): Outside explicit opt-in Turbo mode, arbitrary shell execution
    // (`run_command`) MUST NEVER be auto-approved for the entire session, preventing indirect
    // prompt-injection RCE escalation after a benign command approval.
    if tool_name == "run_command" {
        return if policy == ApprovalPolicy::Turbo {
            PolicyVerdict::AllowImmediately
        } else {
            PolicyVerdict::RequireApproval
        };
    }

    // Explicit opt-in Turbo mode auto-approves standard workspace edits, read/web tools,
    // and connected trusted MCP tools (high-risk and mode boundaries already enforced above).
    if policy == ApprovalPolicy::Turbo {
        return PolicyVerdict::AllowImmediately;
    }

    if session_approved {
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
        ApprovalPolicy::Turbo => PolicyVerdict::AllowImmediately,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_never_auto_approves_even_if_session_approved() {
        let verdict = evaluate_tool_policy(
            AgentMode::Agent,
            ApprovalPolicy::AutoReadAskMutate,
            "run_command",
            RiskLevel::Standard,
            false,
            false,
            true,
        );
        assert_eq!(verdict, PolicyVerdict::RequireApproval);
    }

    #[test]
    fn plan_mode_blocks_mutating_shell_and_mcp_tools() {
        assert!(matches!(
            evaluate_tool_policy(
                AgentMode::Plan,
                ApprovalPolicy::AutoReadAskMutate,
                "write_file",
                RiskLevel::Standard,
                false,
                false,
                true,
            ),
            PolicyVerdict::Deny(_)
        ));
        assert!(matches!(
            evaluate_tool_policy(
                AgentMode::Plan,
                ApprovalPolicy::AutoReadAskMutate,
                "mcp__srv__tool",
                RiskLevel::ReadOnly,
                true,
                false,
                true,
            ),
            PolicyVerdict::Deny(_)
        ));
    }

    #[test]
    fn chat_mode_allows_readonly_web_tools_but_blocks_local_and_mcp_tools() {
        assert_eq!(
            evaluate_tool_policy(
                AgentMode::Chat,
                ApprovalPolicy::AutoReadAskMutate,
                "fetch_url",
                RiskLevel::ReadOnly,
                false,
                false,
                false,
            ),
            PolicyVerdict::AllowImmediately
        );
        assert_eq!(
            evaluate_tool_policy(
                AgentMode::Chat,
                ApprovalPolicy::AskAlways,
                "fetch_url",
                RiskLevel::ReadOnly,
                false,
                false,
                false,
            ),
            PolicyVerdict::RequireApproval
        );
        assert!(matches!(
            evaluate_tool_policy(
                AgentMode::Chat,
                ApprovalPolicy::AutoReadAskMutate,
                "read_file",
                RiskLevel::ReadOnly,
                false,
                false,
                true,
            ),
            PolicyVerdict::Deny(_)
        ));
        assert!(matches!(
            evaluate_tool_policy(
                AgentMode::Chat,
                ApprovalPolicy::AutoReadAskMutate,
                "run_command",
                RiskLevel::Standard,
                false,
                false,
                false,
            ),
            PolicyVerdict::Deny(_)
        ));
    }

    #[test]
    fn turbo_mode_auto_approves_safe_tools_and_mcp_but_blocks_high_risk_and_readonly_modes() {
        // Turbo auto-approves standard workspace edits, safe shell commands, and trusted MCP tools.
        assert_eq!(
            evaluate_tool_policy(
                AgentMode::Agent,
                ApprovalPolicy::Turbo,
                "write_file",
                RiskLevel::Standard,
                false,
                false,
                false,
            ),
            PolicyVerdict::AllowImmediately
        );
        assert_eq!(
            evaluate_tool_policy(
                AgentMode::Agent,
                ApprovalPolicy::Turbo,
                "run_command",
                RiskLevel::Standard,
                false,
                false,
                false,
            ),
            PolicyVerdict::AllowImmediately
        );
        assert_eq!(
            evaluate_tool_policy(
                AgentMode::Agent,
                ApprovalPolicy::Turbo,
                "ncx_list_hardware",
                RiskLevel::Standard,
                true,
                true,
                false,
            ),
            PolicyVerdict::AllowImmediately
        );

        // High-risk actions ALWAYS require explicit approval — even in Turbo mode!
        assert_eq!(
            evaluate_tool_policy(
                AgentMode::Agent,
                ApprovalPolicy::Turbo,
                "run_command",
                RiskLevel::HighRisk,
                false,
                false,
                true,
            ),
            PolicyVerdict::RequireApproval
        );
        assert_eq!(
            evaluate_tool_policy(
                AgentMode::Agent,
                ApprovalPolicy::Turbo,
                "write_file",
                RiskLevel::HighRisk,
                false,
                false,
                true,
            ),
            PolicyVerdict::RequireApproval
        );

        // Read-only Plan & Chat modes remain strictly enforced even in Turbo mode.
        assert!(matches!(
            evaluate_tool_policy(
                AgentMode::Plan,
                ApprovalPolicy::Turbo,
                "write_file",
                RiskLevel::Standard,
                false,
                false,
                false,
            ),
            PolicyVerdict::Deny(_)
        ));
        assert!(matches!(
            evaluate_tool_policy(
                AgentMode::Chat,
                ApprovalPolicy::Turbo,
                "ncx_list_hardware",
                RiskLevel::Standard,
                true,
                false,
                false,
            ),
            PolicyVerdict::Deny(_)
        ));
    }
}
