use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::{NcxError, Result};

/// Maximum size of a single `SKILL.md` file (256 KiB).
const MAX_SKILL_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SkillSource {
    Global,
    Workspace,
}

impl SkillSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Workspace => "Workspace",
        }
    }
}

/// Lightweight skill index item kept in RAM. Full Markdown instructions are loaded lazily
/// from `path` only when enabled for a turn or inspected in the Skills UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSummary {
    pub slug: Arc<str>,
    pub name: Arc<str>,
    pub description: Arc<str>,
    pub source: SkillSource,
    pub path: PathBuf,
    /// Global skills are user-owned and trusted; workspace skills default to `false` until
    /// explicitly trusted by the user (mitigating untrusted-repo prompt injection).
    pub trusted: bool,
    pub enabled: bool,
}

/// Validates a skill directory slug (`^[a-z0-9][a-z0-9_-]{0,63}$`).
pub fn validate_skill_slug(slug: &str) -> Result<()> {
    let bytes = slug.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return Err(NcxError::Skill(
            "skill slug must be 1..=64 ASCII characters".to_owned(),
        ));
    }
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(NcxError::Skill(
            "skill slug must start with a lowercase letter or digit".to_owned(),
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    {
        return Err(NcxError::Skill(
            "skill slug may only contain lowercase letters, digits, '-' and '_'".to_owned(),
        ));
    }
    Ok(())
}

/// Discovers `SKILL.md` files across global and optional workspace skill directories
/// offloaded onto Tokio's blocking pool.
pub async fn discover_skills_async(
    global_skills_dir: PathBuf,
    workspace_dir: Option<PathBuf>,
    trusted_workspace_skills: Vec<PathBuf>,
    enabled_skills: Vec<String>,
) -> Result<Vec<SkillSummary>> {
    tokio::task::spawn_blocking(move || {
        discover_skills(
            &global_skills_dir,
            workspace_dir.as_deref(),
            &trusted_workspace_skills,
            &enabled_skills,
        )
    })
    .await
    .map_err(|e| NcxError::Skill(format!("skill discovery task failed: {e}")))?
}

/// Synchronous skill discovery enforcing strict canonical path confinement.
pub fn discover_skills(
    global_skills_dir: &Path,
    workspace_dir: Option<&Path>,
    trusted_workspace_skills: &[PathBuf],
    enabled_skills: &[String],
) -> Result<Vec<SkillSummary>> {
    let trusted_set: HashSet<PathBuf> = trusted_workspace_skills
        .iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .collect();
    let enabled_set: HashSet<&str> = enabled_skills.iter().map(String::as_str).collect();

    let mut skills = Vec::new();

    if global_skills_dir.is_dir() {
        scan_skills_root(
            global_skills_dir,
            SkillSource::Global,
            &trusted_set,
            &enabled_set,
            &mut skills,
        );
    }

    if let Some(ws) = workspace_dir {
        for rel in [".ncx-agent/skills", ".agent/skills"] {
            let candidate = ws.join(rel);
            if candidate.is_dir() {
                scan_skills_root(
                    &candidate,
                    SkillSource::Workspace,
                    &trusted_set,
                    &enabled_set,
                    &mut skills,
                );
            }
        }
    }

    skills.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
    Ok(skills)
}

fn scan_skills_root(
    root: &Path,
    source: SkillSource,
    trusted_set: &HashSet<PathBuf>,
    enabled_set: &HashSet<&str>,
    out: &mut Vec<SkillSummary>,
) {
    let Ok(canonical_root) = fs::canonicalize(root) else {
        return;
    };
    let Ok(entries) = fs::read_dir(&canonical_root) else {
        return;
    };

    for entry in entries.flatten() {
        let dir_path = entry.path();
        if !dir_path.is_dir() {
            continue;
        }
        let skill_file = dir_path.join("SKILL.md");
        if !skill_file.is_file() {
            continue;
        }
        let Ok(canonical_file) = fs::canonicalize(&skill_file) else {
            continue;
        };
        // Reject any symlink escaping the skills root directory.
        if !canonical_file.starts_with(&canonical_root) {
            continue;
        }
        let Ok(meta) = fs::metadata(&canonical_file) else {
            continue;
        };
        if meta.len() > MAX_SKILL_BYTES {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&canonical_file) else {
            continue;
        };

        let slug = dir_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_owned();
        let (parsed_name, parsed_desc, _body) = parse_frontmatter(&raw);
        let name = parsed_name.unwrap_or_else(|| slug.clone());
        let description =
            parsed_desc.unwrap_or_else(|| "Custom SKILL.md instruction set".to_owned());

        let trusted = match source {
            SkillSource::Global => true,
            SkillSource::Workspace => trusted_set.contains(&canonical_file),
        };
        // Untrusted workspace skills can NEVER be enabled until explicitly trusted by user.
        let enabled = trusted && enabled_set.contains(name.as_str());

        out.push(SkillSummary {
            slug: Arc::from(slug),
            name: Arc::from(name),
            description: Arc::from(description),
            source,
            path: canonical_file,
            trusted,
            enabled,
        });
    }
}

/// Lazily loads the Markdown body of a skill (excluding YAML frontmatter).
pub fn load_skill_body(skill: &SkillSummary) -> Result<String> {
    let meta = fs::metadata(&skill.path)?;
    if meta.len() > MAX_SKILL_BYTES {
        return Err(NcxError::Skill(format!(
            "skill '{}' exceeds {MAX_SKILL_BYTES} byte safety cap",
            skill.name
        )));
    }
    let raw = fs::read_to_string(&skill.path)?;
    let (_, _, body) = parse_frontmatter(&raw);
    Ok(body.trim().to_owned())
}

/// Lazily loads the raw `SKILL.md` text for inspection in the UI.
pub async fn load_skill_raw_async(path: PathBuf) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let meta = fs::metadata(&path)?;
        if meta.len() > MAX_SKILL_BYTES {
            return Err(NcxError::Skill(format!(
                "skill file exceeds {MAX_SKILL_BYTES} byte safety cap"
            )));
        }
        Ok(fs::read_to_string(&path)?)
    })
    .await
    .map_err(|e| NcxError::Skill(format!("failed to load skill file: {e}")))?
}

/// Creates a new `SKILL.md` under `target_skills_root/<slug>/SKILL.md`.
pub fn create_skill(
    target_skills_root: &Path,
    slug: &str,
    name: &str,
    description: &str,
    body: &str,
) -> Result<PathBuf> {
    validate_skill_slug(slug)?;
    let clean_name = name.trim().replace(['\r', '\n'], " ");
    let clean_desc = description.trim().replace(['\r', '\n'], " ");
    if clean_name.is_empty() {
        return Err(NcxError::Skill("skill name must not be empty".to_owned()));
    }

    fs::create_dir_all(target_skills_root)?;
    let skill_dir = target_skills_root.join(slug);
    fs::create_dir_all(&skill_dir)?;

    let skill_file = skill_dir.join("SKILL.md");
    let content = format!(
        "---\nname: {}\ndescription: {}\n---\n\n{}\n",
        clean_name,
        if clean_desc.is_empty() {
            "Custom NCX-Agent skill"
        } else {
            &clean_desc
        },
        body.trim()
    );
    if content.len() as u64 > MAX_SKILL_BYTES {
        return Err(NcxError::Skill(
            "skill content exceeds 256 KiB limit".to_owned(),
        ));
    }
    fs::write(&skill_file, content)?;
    Ok(fs::canonicalize(&skill_file).unwrap_or(skill_file))
}

/// Formats active, trusted skills into cleanly delimited system-prompt blocks.
pub fn format_skills_for_prompt(loaded_skills: &[(&SkillSummary, String)]) -> String {
    if loaded_skills.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n<active_skills>\n");
    for (meta, body) in loaded_skills {
        out.push_str(&format!(
            "<skill name=\"{}\" source=\"{}\">\n{}\n</skill>\n",
            meta.name,
            meta.source.label(),
            body
        ));
    }
    out.push_str("</active_skills>\n");
    out
}

/// Lightweight, panic-free YAML frontmatter parser (`--- ... ---`).
fn parse_frontmatter(raw: &str) -> (Option<String>, Option<String>, &str) {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let Some(rest) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    else {
        return (None, None, raw);
    };

    let Some(end_idx) = rest.find("\n---").or_else(|| rest.find("\r\n---")) else {
        return (None, None, raw);
    };

    let header = &rest[..end_idx];
    let after_marker = &rest[end_idx..];
    let body = after_marker
        .split_once("---")
        .map(|(_, tail)| tail.trim_start_matches(['\r', '\n']))
        .unwrap_or("");

    let mut name = None;
    let mut description = None;

    for line in header.lines() {
        let line = line.trim();
        if let Some(val) = line.strip_prefix("name:") {
            name = Some(unquote_yaml_scalar(val));
        } else if let Some(val) = line.strip_prefix("description:") {
            description = Some(unquote_yaml_scalar(val));
        }
    }

    (name, description, body)
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_owned()
    } else {
        t.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn discovers_global_trusted_and_workspace_untrusted_skills() {
        let base = std::env::temp_dir().join(format!("ncx-skills-test-{}", Uuid::new_v4()));
        let global = base.join("global_skills");
        let ws = base.join("workspace");
        let ws_skills = ws.join(".ncx-agent/skills");

        create_skill(
            &global,
            "rust-auditor",
            "Rust Auditor",
            "Checks Rust safety invariants",
            "# Instructions\nVerify zero unsafe.",
        )
        .unwrap();

        let ws_file = create_skill(
            &ws_skills,
            "repo-helper",
            "Repo Helper",
            "Untrusted repo skill",
            "# Instructions\nRead repo docs.",
        )
        .unwrap();

        // Untrusted workspace skill cannot be enabled until trusted.
        let found = discover_skills(
            &global,
            Some(&ws),
            &[],
            &["Rust Auditor".to_owned(), "Repo Helper".to_owned()],
        )
        .unwrap();
        assert_eq!(found.len(), 2);
        let global_s = found.iter().find(|s| &*s.name == "Rust Auditor").unwrap();
        let ws_s = found.iter().find(|s| &*s.name == "Repo Helper").unwrap();
        assert!(global_s.trusted && global_s.enabled);
        assert!(!ws_s.trusted && !ws_s.enabled);

        // Once trusted explicitly, workspace skill can be enabled.
        let found_trusted =
            discover_skills(&global, Some(&ws), &[ws_file], &["Repo Helper".to_owned()]).unwrap();
        let ws_s2 = found_trusted
            .iter()
            .find(|s| &*s.name == "Repo Helper")
            .unwrap();
        assert!(ws_s2.trusted && ws_s2.enabled);
        assert!(load_skill_body(ws_s2).unwrap().contains("Read repo docs."));

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn rejects_invalid_skill_slugs() {
        assert!(validate_skill_slug("../escape").is_err());
        assert!(validate_skill_slug("UpperCase").is_err());
        assert!(validate_skill_slug("has space").is_err());
        assert!(validate_skill_slug("valid_skill-01").is_ok());
    }
}
