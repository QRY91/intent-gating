//! Gate abstractions for the intent-gate pipeline.
//!
//! Each gate is a binary check: pass or fail. Gates receive a context
//! containing the proposed action, active policy, and working directory,
//! then return a structured result.

pub mod compile;
pub mod diff;
pub mod intent;
pub mod scope;
pub mod test;

use crate::Action;
use crate::config::{ConfigError, Policy};
use chrono::{DateTime, Utc};
use std::fmt;
use std::path::PathBuf;
use thiserror::Error;

// --- Errors ---

#[derive(Error, Debug)]
pub enum GateError {
    #[error("gate '{gate}' encountered an error: {message}")]
    EvaluationError { gate: String, message: String },

    #[error(transparent)]
    Config(#[from] ConfigError),
}

// --- Result type ---

#[derive(Debug, Clone)]
pub enum GateResult {
    Pass { gate: String, detail: String },
    Fail { gate: String, reason: String },
}

impl GateResult {
    pub fn is_pass(&self) -> bool {
        matches!(self, GateResult::Pass { .. })
    }

    pub fn gate_name(&self) -> &str {
        match self {
            GateResult::Pass { gate, .. } | GateResult::Fail { gate, .. } => gate,
        }
    }
}

impl fmt::Display for GateResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GateResult::Pass { gate, detail } => write!(f, "[PASS] {gate}: {detail}"),
            GateResult::Fail { gate, reason } => write!(f, "[FAIL] {gate}: {reason}"),
        }
    }
}

// --- Context ---

/// Everything a gate needs to evaluate an action.
pub struct GateContext {
    pub action: Action,
    pub policy: Policy,
    pub working_dir: PathBuf,
    pub timestamp: DateTime<Utc>,
}

// --- Trait ---

/// A binary check that evaluates a proposed action against policy.
pub trait Gate {
    fn name(&self) -> &str;
    fn evaluate(&self, context: &GateContext) -> Result<GateResult, GateError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_result_display() {
        let pass = GateResult::Pass {
            gate: "scope".into(),
            detail: "all paths within allowed scope".into(),
        };
        assert_eq!(
            pass.to_string(),
            "[PASS] scope: all paths within allowed scope"
        );
        assert!(pass.is_pass());

        let fail = GateResult::Fail {
            gate: "scope".into(),
            reason: "path 'secret.rs' not in allowed paths".into(),
        };
        assert_eq!(
            fail.to_string(),
            "[FAIL] scope: path 'secret.rs' not in allowed paths"
        );
        assert!(!fail.is_pass());
    }

    #[test]
    fn gate_result_name() {
        let result = GateResult::Pass {
            gate: "compile".into(),
            detail: "ok".into(),
        };
        assert_eq!(result.gate_name(), "compile");
    }
}
