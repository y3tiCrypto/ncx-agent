//! Pure-Rust declarative multi-step workflow loader & validator (`/run-workflow`).
//!
//! Security invariants:
//! - Declarative JSON only (`.ncx-agent/workflows/<slug>.json`) — ZERO arbitrary Python/shell code
//!   execution!
//! - Strict canonical confinement inside the workflows directory, strict slug validation, and a
//!   hard 128 KiB file cap + max 12 steps per workflow.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{NcxError, Result};
use crate::skills::validate_skill_slug;

/// Hard size cap for a declarative workflow JSON definition (128 KiB).
const MAX_WORKFLOW_BYTES: u64 = 128 * 1024;
/// Maximum number of steps allowed in a single declarative workflow.
pub const MAX_WORKFLOW_STEPS: usize = 12;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowMode {
    /// Runs steps sequentially, injecting `{{prev}}` from each step into the next.
    #[default]
    Pipeline,
    /// Fans out all steps concurrently (bounded by `SwarmConfig.max_concurrent_workers`)
    /// and synthesizes the outputs together.
    Parallel,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowStep {
    pub name: String,
    pub prompt: String,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub mode: WorkflowMode,
    pub steps: Vec<WorkflowStep>,
}

#[derive(Debug, Clone)]
pub struct DiscoveredWorkflow {
    pub slug: String,
    pub spec: WorkflowSpec,
    pub path: PathBuf,
    pub is_workspace: bool,
}

/// Discovers declarative JSON workflows across global and optional workspace `.ncx-agent/workflows/`.
pub fn discover_workflows(
    global_workflows_dir: &Path,
    workspace_dir: Option<&Path>,
) -> Vec<DiscoveredWorkflow> {
    let mut found = Vec::new();
    if let Some(ws) = workspace_dir {
        let ws_dir = ws.join(".ncx-agent").join("workflows");
        if ws_dir.is_dir() {
            scan_workflows_dir(&ws_dir, true, &mut found);
        }
    }
    if global_workflows_dir.is_dir() {
        scan_workflows_dir(global_workflows_dir, false, &mut found);
    }
    found.sort_by(|a, b| a.slug.cmp(&b.slug));
    found
}

fn scan_workflows_dir(root: &Path, is_workspace: bool, out: &mut Vec<DiscoveredWorkflow>) {
    let Ok(canonical_root) = fs::canonicalize(root) else {
        return;
    };
    let Ok(entries) = fs::read_dir(&canonical_root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path
            .extension()
            .and_then(|s| s.to_str())
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let Ok(canonical_file) = fs::canonicalize(&path) else {
            continue;
        };
        if !canonical_file.starts_with(&canonical_root) {
            continue;
        }
        let Ok(meta) = fs::metadata(&canonical_file) else {
            continue;
        };
        if meta.len() == 0 || meta.len() > MAX_WORKFLOW_BYTES {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if validate_skill_slug(stem).is_err() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&canonical_file) else {
            continue;
        };
        let Ok(spec) = serde_json::from_str::<WorkflowSpec>(&raw) else {
            continue;
        };
        if validate_workflow_spec(&spec).is_err() {
            continue;
        }
        if out.iter().any(|w| w.slug == stem) {
            continue;
        }
        out.push(DiscoveredWorkflow {
            slug: stem.to_owned(),
            spec,
            path: canonical_file,
            is_workspace,
        });
    }
}

pub fn validate_workflow_spec(spec: &WorkflowSpec) -> Result<()> {
    if spec.name.trim().is_empty() {
        return Err(NcxError::Config(
            "Workflow name must not be empty".to_owned(),
        ));
    }
    if spec.steps.is_empty() {
        return Err(NcxError::Config(
            "Workflow must contain at least one step".to_owned(),
        ));
    }
    if spec.steps.len() > MAX_WORKFLOW_STEPS {
        return Err(NcxError::Config(format!(
            "Workflow exceeds maximum of {MAX_WORKFLOW_STEPS} steps"
        )));
    }
    for step in &spec.steps {
        if step.name.trim().is_empty() || step.prompt.trim().is_empty() {
            return Err(NcxError::Config(
                "Every workflow step must have a non-empty name and prompt".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Saves a validated declarative workflow JSON file to `target_dir/<slug>.json`.
pub fn save_workflow(target_dir: &Path, slug: &str, spec: &WorkflowSpec) -> Result<PathBuf> {
    validate_skill_slug(slug)?;
    validate_workflow_spec(spec)?;
    fs::create_dir_all(target_dir)?;
    let path = target_dir.join(format!("{slug}.json"));
    let json = serde_json::to_string_pretty(spec)
        .map_err(|e| NcxError::Config(format!("failed serializing workflow: {e}")))?;
    if json.len() as u64 > MAX_WORKFLOW_BYTES {
        return Err(NcxError::Config(
            "Workflow JSON exceeds 128 KiB limit".to_owned(),
        ));
    }
    fs::write(&path, json)?;
    Ok(fs::canonicalize(&path).unwrap_or(path))
}

/// Renders a workflow step prompt template by replacing `{{input}}` and `{{prev}}`.
pub fn render_step_prompt(template: &str, user_input: &str, prev_output: &str) -> String {
    let rendered = template
        .replace("{{input}}", user_input)
        .replace("{{prev}}", prev_output);
    if !template.contains("{{input}}") && !user_input.trim().is_empty() && prev_output.is_empty() {
        format!("{rendered}\n\nTask Input:\n{user_input}")
    } else {
        rendered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn saves_discovers_and_renders_declarative_workflow() {
        let base = std::env::temp_dir().join(format!("ncx-wf-test-{}", Uuid::new_v4()));
        let global_wf = base.join("global_wf");
        let ws = base.join("workspace");
        let ws_wf = ws.join(".ncx-agent").join("workflows");

        let spec = WorkflowSpec {
            name: "Security Review".to_owned(),
            description: "Two-stage parallel code & security checklist".to_owned(),
            mode: WorkflowMode::Parallel,
            steps: vec![
                WorkflowStep {
                    name: "Threat Check".to_owned(),
                    prompt: "Audit {{input}} for RCE and SSRF.".to_owned(),
                    model: None,
                },
                WorkflowStep {
                    name: "Edge Cases".to_owned(),
                    prompt: "Find edge cases in {{input}}.".to_owned(),
                    model: None,
                },
            ],
        };

        let saved = save_workflow(&ws_wf, "security-review", &spec).unwrap();
        assert!(saved.is_file());

        let found = discover_workflows(&global_wf, Some(&ws));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].slug, "security-review");
        assert_eq!(found[0].spec.mode, WorkflowMode::Parallel);
        assert_eq!(
            render_step_prompt(&found[0].spec.steps[0].prompt, "auth.rs", ""),
            "Audit auth.rs for RCE and SSRF."
        );

        let _ = fs::remove_dir_all(base);
    }
}
