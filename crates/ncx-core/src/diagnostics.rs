use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

/// Maximum bytes per rotating diagnostic log file (2 MiB).
const MAX_LOG_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Number of rotated backup log files retained (`ncx-agent.log.1`, `.2`).
const MAX_ROTATED_LOGS: usize = 2;

static SECRET_PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();

fn secret_regexes() -> &'static [Regex] {
    SECRET_PATTERNS.get_or_init(|| {
        [
            r"(?i)mf_api_[A-Za-z0-9_\-]{8,}",
            r"(?i)sk-(?:mf|ncx|proj|ant|live|test)-[A-Za-z0-9_\-]{8,}",
            r"(?i)sk-[A-Za-z0-9_\-]{16,}",
            r"(?i)Bearer\s+[A-Za-z0-9_\-\.=+/]{8,}",
            r"(?i)(?:authorization|x-api-key)\s*[:=]\s*[^\s,\x22'\}]+",
        ]
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect()
    })
}

/// Scrubs API keys, Bearer tokens, and Authorization headers from any string before logging or sharing.
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_owned();
    for re in secret_regexes() {
        out = re.replace_all(&out, "[REDACTED]").into_owned();
    }
    out
}

/// Appends a redacted diagnostic line to `<logs_dir>/ncx-agent.log` with bounded rotation.
pub fn append_rotating_log(logs_dir: &Path, level: &str, message: &str) {
    let _ = fs::create_dir_all(logs_dir);
    let log_path = logs_dir.join("ncx-agent.log");

    if let Ok(meta) = fs::metadata(&log_path)
        && meta.len() >= MAX_LOG_FILE_BYTES
    {
        for i in (1..=MAX_ROTATED_LOGS).rev() {
            let dst = logs_dir.join(format!("ncx-agent.log.{i}"));
            let src = if i == 1 {
                log_path.clone()
            } else {
                logs_dir.join(format!("ncx-agent.log.{}", i - 1))
            };
            if src.exists() {
                let _ = fs::rename(&src, &dst);
            }
        }
    }

    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let ts = jiff::Timestamp::now();
        let clean = redact_secrets(message);
        let _ = writeln!(file, "{ts} [{level}] {clean}");
    }
}

/// Installs a panic hook that writes a strictly redacted crash summary into `<logs_dir>/`.
pub fn install_crash_hook(logs_dir: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = fs::create_dir_all(&logs_dir);
        let ts = jiff::Timestamp::now().as_second();
        let path = logs_dir.join(format!("crash-{ts}.txt"));
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_owned());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let body = redact_secrets(&format!(
            "NCX-Agent v{} Crash Report\nOS: {} ({})\nLocation: {loc}\nMessage: {payload}\n",
            crate::APP_VERSION,
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        let _ = fs::write(&path, body);
        prev(info);
    }));
}

/// Builds a secret-redacted diagnostic bundle suitable for pasting into GitHub issue reports.
pub fn build_redacted_diagnostics_bundle(
    profile_name: &str,
    is_cloud: bool,
    model_count: usize,
    logs_dir: Option<&Path>,
) -> String {
    let mut report = format!(
        "### NCX-Agent Diagnostics\n- **Version**: v{}\n- **OS / Arch**: {} / {}\n- **Profile**: {} ({})\n- **Live Models Loaded**: {}\n",
        crate::APP_VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH,
        profile_name,
        if is_cloud { "Cloud" } else { "On-Prem" },
        model_count,
    );

    if let Some(dir) = logs_dir {
        let log_path = dir.join("ncx-agent.log");
        if let Ok(raw) = fs::read_to_string(&log_path) {
            let tail: Vec<&str> = raw.lines().rev().take(40).collect();
            if !tail.is_empty() {
                report.push_str("\n#### Recent Logs (Redacted)\n```text\n");
                for line in tail.into_iter().rev() {
                    report.push_str(&redact_secrets(line));
                    report.push('\n');
                }
                report.push_str("```\n");
            }
        }
    }

    redact_secrets(&report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_all_api_key_and_bearer_formats() {
        let raw = "auth error using mf_api_000011112222333344445555 and sk-ncx-1234567890abcdef with Bearer eyJhbGciOiJIUzI1NiJ9.payload";
        let clean = redact_secrets(raw);
        assert!(!clean.contains("mf_api_"));
        assert!(!clean.contains("sk-ncx-"));
        assert!(!clean.contains("eyJhbGci"));
        assert!(clean.contains("[REDACTED]"));
    }

    #[test]
    fn appends_redacted_rotating_log() {
        let dir = std::env::temp_dir().join(format!("ncx-log-{}", uuid::Uuid::new_v4()));
        append_rotating_log(&dir, "WARN", "Failed with sk-mf-secretkey999999");
        let text = fs::read_to_string(dir.join("ncx-agent.log")).unwrap();
        assert!(!text.contains("secretkey999999"));
        assert!(text.contains("[REDACTED]"));
        let _ = fs::remove_dir_all(dir);
    }
}
