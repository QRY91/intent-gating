//! Scope gate: checks that an action's target path is within the policy's allowed paths.
//!
//! This is the simplest gate — pure path matching against allowlist/denylist.
//! No side effects, no IO. Denied paths always take precedence.

use super::{Gate, GateContext, GateError, GateResult};

pub struct ScopeGate;

impl Gate for ScopeGate {
    fn name(&self) -> &str {
        "scope"
    }

    fn evaluate(&self, context: &GateContext) -> Result<GateResult, GateError> {
        let path = &context.action.target;

        // Check operation is allowed
        if !context
            .policy
            .is_operation_allowed(context.action.operation)
        {
            return Ok(GateResult::Fail {
                gate: self.name().into(),
                reason: format!(
                    "operation '{}' is not allowed by policy",
                    context.action.operation
                ),
            });
        }

        // Check path is within scope
        let allowed = context
            .policy
            .is_path_allowed(path)
            .map_err(GateError::Config)?;

        if allowed {
            Ok(GateResult::Pass {
                gate: self.name().into(),
                detail: format!("path '{path}' is within allowed scope"),
            })
        } else {
            Ok(GateResult::Fail {
                gate: self.name().into(),
                reason: format!("path '{path}' is not in allowed paths"),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;
    use crate::config::{Op, Policy};
    use chrono::Utc;
    use std::path::PathBuf;

    fn make_context(action_str: &str, policy: Policy) -> GateContext {
        GateContext {
            action: Action::parse(action_str).unwrap(),
            policy,
            working_dir: PathBuf::from("/tmp"),
            timestamp: Utc::now(),
        }
    }

    fn factorio_policy() -> Policy {
        Policy {
            allowed_paths: vec!["mod/**/*.lua".into(), "bridge/**/*.py".into()],
            allowed_operations: vec![Op::Create, Op::Modify, Op::Delete],
            denied_paths: vec!["factorioctl/**/*".into()],
        }
    }

    #[test]
    fn allowed_path_passes() {
        let ctx = make_context("modify mod/control.lua", factorio_policy());
        let result = ScopeGate.evaluate(&ctx).unwrap();
        assert!(result.is_pass());
    }

    #[test]
    fn allowed_nested_path_passes() {
        let ctx = make_context("create mod/scripts/mining.lua", factorio_policy());
        let result = ScopeGate.evaluate(&ctx).unwrap();
        assert!(result.is_pass());
    }

    #[test]
    fn denied_path_fails() {
        let ctx = make_context("modify factorioctl/src/main.rs", factorio_policy());
        let result = ScopeGate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
    }

    #[test]
    fn path_outside_allowlist_fails() {
        let ctx = make_context("modify src/client/lua.rs", factorio_policy());
        let result = ScopeGate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
    }

    #[test]
    fn disallowed_operation_fails() {
        let ctx = make_context("execute mod/control.lua", factorio_policy());
        let result = ScopeGate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
        if let GateResult::Fail { reason, .. } = result {
            assert!(reason.contains("operation 'execute' is not allowed"));
        }
    }

    #[test]
    fn bridge_python_allowed() {
        let ctx = make_context("modify bridge/main.py", factorio_policy());
        let result = ScopeGate.evaluate(&ctx).unwrap();
        assert!(result.is_pass());
    }
}
