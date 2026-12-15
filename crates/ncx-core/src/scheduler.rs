//! Pure-Rust, zero-dependency 5-field cron & one-shot automation scheduler (`/schedule` & `/automation`).
//!
//! Security invariants:
//! - Strictly parses validated 5-field cron expressions (`min hour dom month dow`) or bounded
//!   one-shot durations (`10s`..=`30d`).
//! - Caps total persisted jobs (`MAX_SCHEDULED_JOBS = 32`) to prevent unbounded resource growth.
//! - Scheduled background runs execute strictly in read-only safety mode (Chat/Web lookup only)
//!   by default so unattended jobs can NEVER execute shell commands or mutate workspace files.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{NcxError, Result};

/// Hard ceiling on persisted scheduled automations.
pub const MAX_SCHEDULED_JOBS: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobSchedule {
    OneShot {
        fire_at_epoch_secs: i64,
        original_spec: String,
    },
    Cron {
        expr: String,
    },
}

impl JobSchedule {
    pub fn display_label(&self) -> String {
        match self {
            Self::OneShot { original_spec, .. } => format!("once in {original_spec}"),
            Self::Cron { expr } => format!("cron `{expr}`"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduledJob {
    pub id: Uuid,
    pub name: String,
    pub schedule: JobSchedule,
    pub prompt: String,
    #[serde(default)]
    pub paused: bool,
    pub created_utc: String,
    #[serde(default)]
    pub last_run_utc: Option<String>,
    #[serde(default)]
    pub last_fired_minute_bucket: Option<i64>,
    #[serde(default)]
    pub run_count: u64,
    #[serde(default)]
    pub last_result_preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SchedulesFile {
    #[serde(default = "crate::config::default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub jobs: Vec<ScheduledJob>,
}

impl ScheduledJob {
    /// Creates a new validated `ScheduledJob` from either a duration spec (`15m`, `2h`) or a
    /// standard 5-field UTC cron expression (`*/15 * * * *`).
    pub fn from_spec(spec: &str, prompt: &str, now: jiff::Timestamp) -> Result<Self> {
        let clean_prompt = prompt.trim();
        if clean_prompt.is_empty() {
            return Err(NcxError::Config(
                "Scheduled automation requires a non-empty instruction prompt.".to_owned(),
            ));
        }
        let clean_spec = spec.trim().trim_matches('"').trim_matches('\'');
        let schedule = parse_schedule_spec(clean_spec, now)?;
        let title: String = clean_prompt
            .lines()
            .next()
            .unwrap_or("Automation")
            .chars()
            .take(54)
            .collect();
        Ok(Self {
            id: Uuid::new_v4(),
            name: title,
            schedule,
            prompt: clean_prompt.chars().take(2000).collect(),
            paused: false,
            created_utc: now.to_string(),
            last_run_utc: None,
            last_fired_minute_bucket: None,
            run_count: 0,
            last_result_preview: None,
        })
    }

    /// Returns `true` when this job is due to fire at `now` (and hasn't already fired in this minute).
    pub fn is_due_at(&self, now: jiff::Timestamp) -> bool {
        if self.paused {
            return false;
        }
        let epoch_secs = now.as_second();
        let minute_bucket = epoch_secs / 60;
        if self.last_fired_minute_bucket == Some(minute_bucket) {
            return false;
        }
        match &self.schedule {
            JobSchedule::OneShot {
                fire_at_epoch_secs, ..
            } => self.run_count == 0 && epoch_secs >= *fire_at_epoch_secs,
            JobSchedule::Cron { expr } => cron_matches_timestamp(expr, now).unwrap_or(false),
        }
    }
}

/// Parses either a one-shot duration (`30s`, `15m`, `2h`, `1d`) or a 5-field cron expression.
pub fn parse_schedule_spec(spec: &str, now: jiff::Timestamp) -> Result<JobSchedule> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(NcxError::Config(
            "Schedule specification cannot be empty (e.g. `15m`, `2h`, or `\"*/30 * * * *\"`)."
                .to_owned(),
        ));
    }
    if let Ok(secs) = parse_duration_spec(trimmed) {
        return Ok(JobSchedule::OneShot {
            fire_at_epoch_secs: now.as_second().saturating_add(secs as i64),
            original_spec: trimmed.to_owned(),
        });
    }
    // Otherwise validate as a 5-field cron expression.
    let _ = parse_cron_expression(trimmed)?;
    Ok(JobSchedule::Cron {
        expr: trimmed.to_owned(),
    })
}

/// Parses compact human durations (`10s`, `15m`, `2h`, `1d`) within `[5s, 30d]`.
pub fn parse_duration_spec(raw: &str) -> Result<u64> {
    let s = raw.trim().to_ascii_lowercase();
    if s.len() < 2 {
        return Err(NcxError::Config(format!("invalid duration '{raw}'")));
    }
    let (num_part, unit) = s.split_at(s.len() - 1);
    let val: u64 = num_part
        .parse()
        .map_err(|_| NcxError::Config(format!("invalid duration number in '{raw}'")))?;
    let mult = match unit {
        "s" => 1u64,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => {
            return Err(NcxError::Config(format!(
                "unknown duration unit in '{raw}'"
            )));
        }
    };
    let total = val.saturating_mul(mult);
    if !(5..=30 * 86_400).contains(&total) {
        return Err(NcxError::Config(
            "One-shot timer duration must be between 5s and 30d.".to_owned(),
        ));
    }
    Ok(total)
}

#[derive(Debug, Clone)]
struct ParsedCron {
    minutes: Vec<u8>,
    hours: Vec<u8>,
    doms: Vec<u8>,
    months: Vec<u8>,
    dows: Vec<u8>,
}

fn parse_cron_expression(expr: &str) -> Result<ParsedCron> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(NcxError::Config(format!(
            "Cron expression '{expr}' must have exactly 5 fields: min hour day-of-month month day-of-week"
        )));
    }
    Ok(ParsedCron {
        minutes: parse_cron_field(fields[0], 0, 59)?,
        hours: parse_cron_field(fields[1], 0, 23)?,
        doms: parse_cron_field(fields[2], 1, 31)?,
        months: parse_cron_field(fields[3], 1, 12)?,
        dows: parse_cron_field(fields[4], 0, 7)?
            .into_iter()
            .map(|d| if d == 7 { 0 } else { d })
            .collect(),
    })
}

fn parse_cron_field(field: &str, min: u8, max: u8) -> Result<Vec<u8>> {
    let mut vals = Vec::new();
    for part in field.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(NcxError::Config(format!("empty cron token in '{field}'")));
        }
        let (base, step) = if let Some((lhs, rhs)) = part.split_once('/') {
            let st: u8 = rhs
                .parse()
                .ok()
                .filter(|&n| n >= 1)
                .ok_or_else(|| NcxError::Config(format!("invalid cron step '{rhs}'")))?;
            (lhs, st)
        } else {
            (part, 1u8)
        };

        let (start, end) = if base == "*" {
            (min, max)
        } else if let Some((a, b)) = base.split_once('-') {
            let sa: u8 = a
                .parse()
                .map_err(|_| NcxError::Config(format!("invalid cron range start '{a}'")))?;
            let eb: u8 = b
                .parse()
                .map_err(|_| NcxError::Config(format!("invalid cron range end '{b}'")))?;
            if sa < min || eb > max || sa > eb {
                return Err(NcxError::Config(format!(
                    "cron range '{base}' outside [{min}..={max}]"
                )));
            }
            (sa, eb)
        } else {
            let single: u8 = base
                .parse()
                .map_err(|_| NcxError::Config(format!("invalid cron value '{base}'")))?;
            if single < min || single > max {
                return Err(NcxError::Config(format!(
                    "cron value '{single}' outside [{min}..={max}]"
                )));
            }
            if part.contains('/') {
                (single, max)
            } else {
                (single, single)
            }
        };

        let mut v = start;
        while v <= end {
            if !vals.contains(&v) {
                vals.push(v);
            }
            match v.checked_add(step) {
                Some(next) if next > v => v = next,
                _ => break,
            }
        }
    }
    if vals.is_empty() {
        return Err(NcxError::Config(format!(
            "cron field '{field}' matched no values"
        )));
    }
    Ok(vals)
}

/// Converts Unix epoch seconds to UTC `(month 1..=12, day 1..=31, hour 0..=23, minute 0..=59, dow 0=Sun..=6=Sat)`
/// using Howard Hinnant's exact civil-from-days algorithm (zero timezone database dependency).
fn utc_parts_from_epoch_secs(epoch_secs: i64) -> (u8, u8, u8, u8, u8) {
    let days = epoch_secs.div_euclid(86_400);
    let secs_of_day = epoch_secs.rem_euclid(86_400);
    let hour = (secs_of_day / 3600) as u8;
    let minute = ((secs_of_day % 3600) / 60) as u8;
    // 1970-01-01 was a Thursday (dow = 4 where Sunday = 0).
    let dow = (days + 4).rem_euclid(7) as u8;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dom = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    (month, dom, hour, minute, dow)
}

/// Evaluates whether a standard 5-field UTC cron expression matches `ts`.
pub fn cron_matches_timestamp(expr: &str, ts: jiff::Timestamp) -> Result<bool> {
    let parsed = parse_cron_expression(expr)?;
    let (month, dom, hour, min, dow) = utc_parts_from_epoch_secs(ts.as_second());

    Ok(parsed.minutes.contains(&min)
        && parsed.hours.contains(&hour)
        && parsed.doms.contains(&dom)
        && parsed.months.contains(&month)
        && parsed.dows.contains(&dow))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_durations_and_rejects_out_of_bounds() {
        assert_eq!(parse_duration_spec("30s").unwrap(), 30);
        assert_eq!(parse_duration_spec("15m").unwrap(), 900);
        assert_eq!(parse_duration_spec("2h").unwrap(), 7200);
        assert_eq!(parse_duration_spec("1d").unwrap(), 86_400);
        assert!(parse_duration_spec("1s").is_err());
        assert!(parse_duration_spec("90d").is_err());
        assert!(parse_duration_spec("abc").is_err());
    }

    #[test]
    fn five_field_cron_matches_steps_ranges_lists_and_weekdays() {
        // 2026-12-15T09:30:00Z is a Tuesday (dow = 2).
        let ts: jiff::Timestamp = "2026-12-15T09:30:00Z".parse().unwrap();
        assert!(cron_matches_timestamp("*/15 * * * *", ts).unwrap());
        assert!(cron_matches_timestamp("30 9 15 12 2", ts).unwrap());
        assert!(cron_matches_timestamp("0,30 8-10 * * 1-5", ts).unwrap());
        assert!(!cron_matches_timestamp("15 9 * * *", ts).unwrap());
        assert!(!cron_matches_timestamp("30 9 * * 0", ts).unwrap());
        assert!(cron_matches_timestamp("invalid cron", ts).is_err());
    }

    #[test]
    fn scheduled_job_one_shot_fires_once_and_respects_pause() {
        let t0: jiff::Timestamp = "2026-12-15T10:00:00Z".parse().unwrap();
        let mut job = ScheduledJob::from_spec("5m", "Summarize NCX status", t0).unwrap();
        assert!(!job.is_due_at(t0));

        let t_later: jiff::Timestamp = "2026-12-15T10:05:00Z".parse().unwrap();
        assert!(job.is_due_at(t_later));

        job.paused = true;
        assert!(!job.is_due_at(t_later));

        job.paused = false;
        job.run_count = 1;
        assert!(!job.is_due_at(t_later));
    }
}
