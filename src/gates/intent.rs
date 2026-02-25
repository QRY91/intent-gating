//! Intent gate: verifies that a matching uroboro `dec` entry exists for the proposed action.
//!
//! No modification is applied without a corresponding uroboro entry explaining
//! what and why. This is the core principle of intent-gating.

use chrono::Duration;

use super::{Gate, GateContext, GateError, GateResult};
use crate::intent::IntentStore;

/// Gate that checks for a matching uroboro decision entry.
pub struct IntentGate {
    store: Box<dyn IntentStore>,
    project: String,
    window_secs: u64,
}

impl IntentGate {
    pub fn new(store: Box<dyn IntentStore>, project: String, window_secs: u64) -> Self {
        Self {
            store,
            project,
            window_secs,
        }
    }
}

impl Gate for IntentGate {
    fn name(&self) -> &str {
        "intent"
    }

    fn evaluate(&self, context: &GateContext) -> Result<GateResult, GateError> {
        let window = Duration::seconds(self.window_secs as i64);
        let path = &context.action.target;

        let matching = self
            .store
            .find_matching(&self.project, path, context.timestamp, window)
            .map_err(|e| GateError::EvaluationError {
                gate: self.name().into(),
                message: e.to_string(),
            })?;

        match matching {
            Some(entry) => {
                let age = context.timestamp - entry.timestamp;
                Ok(GateResult::Pass {
                    gate: self.name().into(),
                    detail: format!(
                        "found intent: '{}' (logged {}s ago)",
                        truncate(&entry.content, 60),
                        age.num_seconds()
                    ),
                })
            }
            None => Ok(GateResult::Fail {
                gate: self.name().into(),
                reason: format!(
                    "no intent (dec) logged for '{}' in project '{}' within {}s window",
                    path, self.project, self.window_secs
                ),
            }),
        }
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    // Find a valid char boundary at or before max
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;
    use crate::config::{Op, Policy};
    use crate::intent::{EntryType, FileIntentStore, IntentEntry};
    use chrono::Utc;
    use std::path::PathBuf;

    fn make_context(action_str: &str) -> GateContext {
        GateContext {
            action: Action::parse(action_str).unwrap(),
            policy: Policy {
                allowed_paths: vec!["**/*".into()],
                allowed_operations: vec![Op::Modify],
                denied_paths: vec![],
            },
            working_dir: PathBuf::from("/tmp"),
            timestamp: Utc::now(),
        }
    }

    fn recent_dec(now: chrono::DateTime<Utc>, path_scope: &str) -> IntentEntry {
        IntentEntry {
            project: "test-project".into(),
            entry_type: EntryType::Dec,
            timestamp: now - Duration::seconds(30),
            content: "Modify file for testing".into(),
            scope: vec![path_scope.into()],
            tags: vec![],
        }
    }

    #[test]
    fn pass_when_matching_intent_exists() {
        let now = Utc::now();
        let store = FileIntentStore::from_entries(vec![recent_dec(now, "src/**/*.rs")]);
        let gate = IntentGate::new(Box::new(store), "test-project".into(), 300);

        let ctx = make_context("modify src/main.rs");
        let result = gate.evaluate(&ctx).unwrap();
        assert!(result.is_pass());
    }

    #[test]
    fn fail_when_no_intent() {
        let store = FileIntentStore::from_entries(vec![]);
        let gate = IntentGate::new(Box::new(store), "test-project".into(), 300);

        let ctx = make_context("modify src/main.rs");
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
        if let GateResult::Fail { reason, .. } = &result {
            assert!(reason.contains("no intent (dec) logged"));
        }
    }

    #[test]
    fn fail_when_intent_expired() {
        let now = Utc::now();
        let mut entry = recent_dec(now, "src/**/*.rs");
        // Make it 10 minutes old
        entry.timestamp = now - Duration::seconds(600);

        let store = FileIntentStore::from_entries(vec![entry]);
        let gate = IntentGate::new(Box::new(store), "test-project".into(), 300);

        let ctx = make_context("modify src/main.rs");
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
    }

    #[test]
    fn fail_when_only_cap_exists() {
        let now = Utc::now();
        let entry = IntentEntry {
            project: "test-project".into(),
            entry_type: EntryType::Cap,
            timestamp: now - Duration::seconds(10),
            content: "Just an observation".into(),
            scope: vec!["src/**/*.rs".into()],
            tags: vec![],
        };
        let store = FileIntentStore::from_entries(vec![entry]);
        let gate = IntentGate::new(Box::new(store), "test-project".into(), 300);

        let ctx = make_context("modify src/main.rs");
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
    }

    #[test]
    fn fail_when_wrong_project() {
        let now = Utc::now();
        let store = FileIntentStore::from_entries(vec![recent_dec(now, "src/**/*.rs")]);
        // Gate configured for different project
        let gate = IntentGate::new(Box::new(store), "wrong-project".into(), 300);

        let ctx = make_context("modify src/main.rs");
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
    }
}
