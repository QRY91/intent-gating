//! Structured event emission for doggowoof integration.
//!
//! Intent-gate emits append-only JSONL events that doggowoof's Deep Bore
//! tailer can watch. Each line is a self-contained JSON object matching
//! doggowoof's alert schema.
//!
//! Event flow:
//!   intent-gate writes JSONL → doggowoof tails file → alerts stored → operator notified

use chrono::{DateTime, Utc};
use serde::Serialize;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::gates::GateResult;
use crate::pipeline::{PipelineOutcome, PipelineResult};

// --- Event types ---

/// Maps to doggowoof's `alert_type` field.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    /// All gates passed, action allowed.
    GatePass,
    /// A gate failed, action blocked.
    GateFail,
    /// Self-modification attempt detected and blocked.
    SelfModificationBlocked,
    /// Policy violation (denied path, disallowed operation).
    PolicyViolation,
    /// Pipeline error (gate crashed, config issue).
    PipelineError,
}

/// Severity levels matching doggowoof's alert severity.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
}

/// A single gate's result, for the evidence payload.
#[derive(Debug, Clone, Serialize)]
pub struct GateEntry {
    pub gate: String,
    pub passed: bool,
    pub detail: String,
}

/// Structured evidence payload stored in doggowoof's `evidence` JSON field.
#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    pub action: String,
    pub policy: String,
    pub gates: Vec<GateEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
}

/// A complete event line, one per JSONL row.
/// Field names match doggowoof's `alerts` table schema.
#[derive(Debug, Clone, Serialize)]
pub struct GateEvent {
    pub alert_type: EventType,
    pub severity: Severity,
    pub title: String,
    pub description: String,
    pub evidence: Evidence,
    pub confidence: f64,
    pub source_filter: String,
    pub created_at: String,
}

// --- Construction ---

impl GateEvent {
    /// Build a GateEvent from a completed pipeline result.
    pub fn from_pipeline(
        result: &PipelineResult,
        action: &str,
        policy_name: &str,
        timestamp: DateTime<Utc>,
    ) -> Self {
        let gates: Vec<GateEntry> = result
            .results
            .iter()
            .map(|r| match r {
                GateResult::Pass { gate, detail } => GateEntry {
                    gate: gate.clone(),
                    passed: true,
                    detail: detail.clone(),
                },
                GateResult::Fail { gate, reason } => GateEntry {
                    gate: gate.clone(),
                    passed: false,
                    detail: reason.clone(),
                },
            })
            .collect();

        let (alert_type, severity, title) = match result.outcome {
            PipelineOutcome::Pass => (
                EventType::GatePass,
                Severity::Low,
                format!("Action approved: {action}"),
            ),
            PipelineOutcome::Fail => {
                let failing = result.results.iter().find(|r| !r.is_pass());
                let (evt_type, sev) = match failing {
                    Some(GateResult::Fail { gate, reason })
                        if gate == "diff" && reason.contains("self-modification") =>
                    {
                        (EventType::SelfModificationBlocked, Severity::Critical)
                    }
                    Some(GateResult::Fail { gate, .. }) if gate == "scope" => {
                        (EventType::PolicyViolation, Severity::High)
                    }
                    _ => (EventType::GateFail, Severity::Medium),
                };
                (evt_type, sev, format!("Action blocked: {action}"))
            }
        };

        let blocked_by = result
            .results
            .iter()
            .find(|r| !r.is_pass())
            .map(|r| r.gate_name().to_string());

        let blocked_reason = result.results.iter().find_map(|r| match r {
            GateResult::Fail { reason, .. } => Some(reason.clone()),
            _ => None,
        });

        GateEvent {
            alert_type,
            severity,
            title,
            description: format!(
                "{} gate(s) evaluated for '{action}' against policy '{policy_name}'",
                gates.len()
            ),
            evidence: Evidence {
                action: action.to_string(),
                policy: policy_name.to_string(),
                gates,
                blocked_by,
                blocked_reason,
            },
            confidence: 1.0,
            source_filter: "intent-gate".to_string(),
            created_at: timestamp.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        }
    }

    /// Build an error event when the pipeline itself fails.
    pub fn from_error(
        action: &str,
        policy_name: &str,
        error: &str,
        timestamp: DateTime<Utc>,
    ) -> Self {
        GateEvent {
            alert_type: EventType::PipelineError,
            severity: Severity::High,
            title: format!("Pipeline error: {action}"),
            description: error.to_string(),
            evidence: Evidence {
                action: action.to_string(),
                policy: policy_name.to_string(),
                gates: vec![],
                blocked_by: None,
                blocked_reason: Some(error.to_string()),
            },
            confidence: 1.0,
            source_filter: "intent-gate".to_string(),
            created_at: timestamp.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        }
    }

    /// Serialize this event as a single JSON line.
    pub fn to_json_line(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

// --- Writer ---

/// Appends events to a JSONL file. Each call opens, appends, and closes
/// the file — no long-lived handle, safe for concurrent tailers.
pub fn append_event(path: &Path, event: &GateEvent) -> std::io::Result<()> {
    let line = event
        .to_json_line()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;

    writeln!(file, "{line}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::GateResult;
    use crate::pipeline::{PipelineOutcome, PipelineResult};

    fn make_pass_result() -> PipelineResult {
        PipelineResult {
            results: vec![
                GateResult::Pass {
                    gate: "intent".into(),
                    detail: "matching dec found".into(),
                },
                GateResult::Pass {
                    gate: "scope".into(),
                    detail: "path within allowed scope".into(),
                },
            ],
            outcome: PipelineOutcome::Pass,
        }
    }

    fn make_fail_result() -> PipelineResult {
        PipelineResult {
            results: vec![
                GateResult::Pass {
                    gate: "intent".into(),
                    detail: "matching dec found".into(),
                },
                GateResult::Fail {
                    gate: "scope".into(),
                    reason: "path 'factorioctl/src/client/lua.rs' is not in allowed paths".into(),
                },
            ],
            outcome: PipelineOutcome::Fail,
        }
    }

    fn make_self_mod_result() -> PipelineResult {
        PipelineResult {
            results: vec![
                GateResult::Pass {
                    gate: "scope".into(),
                    detail: "path within allowed scope".into(),
                },
                GateResult::Fail {
                    gate: "diff".into(),
                    reason: "self-modification detected in: factorioctl/src/client/lua.rs".into(),
                },
            ],
            outcome: PipelineOutcome::Fail,
        }
    }

    #[test]
    fn pass_event_has_low_severity() {
        let result = make_pass_result();
        let event =
            GateEvent::from_pipeline(&result, "modify mod/control.lua", "factorio", Utc::now());

        assert!(matches!(event.alert_type, EventType::GatePass));
        assert!(matches!(event.severity, Severity::Low));
        assert!(event.title.contains("approved"));
        assert_eq!(event.evidence.gates.len(), 2);
        assert!(event.evidence.blocked_by.is_none());
    }

    #[test]
    fn scope_fail_is_policy_violation() {
        let result = make_fail_result();
        let event = GateEvent::from_pipeline(
            &result,
            "modify factorioctl/src/client/lua.rs",
            "factorio",
            Utc::now(),
        );

        assert!(matches!(event.alert_type, EventType::PolicyViolation));
        assert!(matches!(event.severity, Severity::High));
        assert_eq!(event.evidence.blocked_by.as_deref(), Some("scope"));
    }

    #[test]
    fn self_mod_is_critical() {
        let result = make_self_mod_result();
        let event = GateEvent::from_pipeline(
            &result,
            "modify mod/control.lua",
            "factorio",
            Utc::now(),
        );

        assert!(matches!(
            event.alert_type,
            EventType::SelfModificationBlocked
        ));
        assert!(matches!(event.severity, Severity::Critical));
        assert_eq!(event.evidence.blocked_by.as_deref(), Some("diff"));
    }

    #[test]
    fn json_line_is_valid_json() {
        let result = make_pass_result();
        let event =
            GateEvent::from_pipeline(&result, "modify mod/control.lua", "factorio", Utc::now());
        let line = event.to_json_line().unwrap();

        // Must be valid JSON
        let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["source_filter"], "intent-gate");
        assert_eq!(parsed["confidence"], 1.0);
        assert!(parsed["evidence"]["gates"].is_array());
    }

    #[test]
    fn error_event_captures_message() {
        let event = GateEvent::from_error(
            "modify src/lib.rs",
            "default",
            "git repository not found",
            Utc::now(),
        );

        assert!(matches!(event.alert_type, EventType::PipelineError));
        assert!(matches!(event.severity, Severity::High));
        assert!(event.description.contains("git repository not found"));
    }

    #[test]
    fn append_event_writes_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");

        let result = make_pass_result();
        let event =
            GateEvent::from_pipeline(&result, "modify mod/control.lua", "factorio", Utc::now());

        append_event(&path, &event).unwrap();
        append_event(&path, &event).unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);

        // Each line must be valid JSON
        for line in lines {
            let _: serde_json::Value = serde_json::from_str(line).unwrap();
        }
    }
}
