//! intent-gate: Gate autonomous AI agent actions through policy checks.

pub mod bridge;
pub mod config;
pub mod events;
pub mod gates;
pub mod intent;
pub mod metrics;
pub mod pipeline;
pub mod report;
pub mod snapshot;

use config::{ConfigError, Op};
use std::fmt;

/// A proposed action to be evaluated against policy gates.
/// Parsed from CLI input in Phase 0, constructed from diffs/MCP in later phases.
#[derive(Debug, Clone)]
pub struct Action {
    pub operation: Op,
    pub target: String,
    pub description: String,
}

impl Action {
    /// Parse an action string like "modify src/client/lua.rs".
    /// Format: `<operation> <target>`
    pub fn parse(input: &str) -> Result<Self, ConfigError> {
        let (op_str, target) = input.split_once(' ').ok_or(ConfigError::ValidationError {
            message: format!("action must be '<operation> <target>', got '{input}'"),
        })?;

        let operation: Op = op_str.parse()?;

        Ok(Self {
            operation,
            target: target.to_string(),
            description: input.to_string(),
        })
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.operation, self.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_action() {
        let action = Action::parse("modify src/main.rs").unwrap();
        assert_eq!(action.operation, Op::Modify);
        assert_eq!(action.target, "src/main.rs");
    }

    #[test]
    fn parse_action_with_spaces_in_path() {
        let action = Action::parse("create some dir/file.rs").unwrap();
        assert_eq!(action.operation, Op::Create);
        assert_eq!(action.target, "some dir/file.rs");
    }

    #[test]
    fn parse_invalid_operation() {
        let err = Action::parse("destroy everything").unwrap_err();
        assert!(err.to_string().contains("unknown operation"));
    }

    #[test]
    fn parse_missing_target() {
        let err = Action::parse("modify").unwrap_err();
        assert!(err.to_string().contains("<operation> <target>"));
    }
}
