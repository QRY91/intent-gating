//! Ordered gate execution with short-circuit on failure.
//!
//! The pipeline runs gates in sequence. If any gate fails, execution stops
//! immediately — no point checking compilation if the path is out of scope.

use crate::gates::{Gate, GateContext, GateError, GateResult};
use std::fmt;
use tracing::{debug, info, warn};

/// Outcome of running the full gate pipeline.
#[derive(Debug)]
pub struct PipelineResult {
    pub results: Vec<GateResult>,
    pub outcome: PipelineOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineOutcome {
    /// All gates passed.
    Pass,
    /// A gate failed. The pipeline short-circuited.
    Fail,
}

impl PipelineResult {
    pub fn is_pass(&self) -> bool {
        self.outcome == PipelineOutcome::Pass
    }
}

impl fmt::Display for PipelineResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for result in &self.results {
            writeln!(f, "  {result}")?;
        }
        match self.outcome {
            PipelineOutcome::Pass => write!(f, "Pipeline: PASS"),
            PipelineOutcome::Fail => write!(f, "Pipeline: FAIL"),
        }
    }
}

/// A pipeline of gates to run in order.
pub struct Pipeline {
    gates: Vec<Box<dyn Gate>>,
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Pipeline {
    pub fn new() -> Self {
        Self { gates: Vec::new() }
    }

    pub fn add_gate(&mut self, gate: Box<dyn Gate>) {
        self.gates.push(gate);
    }

    /// Run all gates in order. Short-circuit on first failure.
    pub fn run(&self, context: &GateContext) -> Result<PipelineResult, GateError> {
        let mut results = Vec::with_capacity(self.gates.len());

        info!("running pipeline with {} gate(s)", self.gates.len());

        for gate in &self.gates {
            debug!("evaluating gate: {}", gate.name());
            let result = gate.evaluate(context)?;

            match &result {
                GateResult::Pass { gate, detail } => {
                    info!("[PASS] {gate}: {detail}");
                }
                GateResult::Fail { gate, reason } => {
                    warn!("[FAIL] {gate}: {reason}");
                    results.push(result);
                    return Ok(PipelineResult {
                        results,
                        outcome: PipelineOutcome::Fail,
                    });
                }
            }

            results.push(result);
        }

        info!("all gates passed");
        Ok(PipelineResult {
            results,
            outcome: PipelineOutcome::Pass,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;
    use crate::config::{Op, Policy};
    use crate::gates::scope::ScopeGate;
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

    fn permissive_policy() -> Policy {
        Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Create, Op::Modify],
            denied_paths: vec![],
        }
    }

    #[test]
    fn pipeline_pass_with_scope_gate() {
        let mut pipeline = Pipeline::new();
        pipeline.add_gate(Box::new(ScopeGate));

        let ctx = make_context("modify src/main.rs", permissive_policy());
        let result = pipeline.run(&ctx).unwrap();

        assert!(result.is_pass());
        assert_eq!(result.results.len(), 1);
        assert!(result.results[0].is_pass());
    }

    #[test]
    fn pipeline_fail_short_circuits() {
        let mut pipeline = Pipeline::new();
        pipeline.add_gate(Box::new(ScopeGate));
        // If scope fails, no subsequent gates run.
        // We verify by checking result count.

        let ctx = make_context("modify docs/readme.md", permissive_policy());
        let result = pipeline.run(&ctx).unwrap();

        assert!(!result.is_pass());
        assert_eq!(result.results.len(), 1);
    }

    #[test]
    fn empty_pipeline_passes() {
        let pipeline = Pipeline::new();
        let ctx = make_context("modify anything", permissive_policy());
        let result = pipeline.run(&ctx).unwrap();
        assert!(result.is_pass());
        assert!(result.results.is_empty());
    }

    /// A stub gate that always passes, used to verify ordering.
    struct AlwaysPassGate(&'static str);

    impl Gate for AlwaysPassGate {
        fn name(&self) -> &str {
            self.0
        }
        fn evaluate(&self, _context: &GateContext) -> Result<GateResult, GateError> {
            Ok(GateResult::Pass {
                gate: self.name().into(),
                detail: "always passes".into(),
            })
        }
    }

    #[test]
    fn multiple_gates_all_pass() {
        let mut pipeline = Pipeline::new();
        pipeline.add_gate(Box::new(ScopeGate));
        pipeline.add_gate(Box::new(AlwaysPassGate("stub-1")));
        pipeline.add_gate(Box::new(AlwaysPassGate("stub-2")));

        let ctx = make_context("modify src/lib.rs", permissive_policy());
        let result = pipeline.run(&ctx).unwrap();

        assert!(result.is_pass());
        assert_eq!(result.results.len(), 3);
    }

    /// A stub gate that always fails.
    struct AlwaysFailGate;

    impl Gate for AlwaysFailGate {
        fn name(&self) -> &str {
            "always-fail"
        }
        fn evaluate(&self, _context: &GateContext) -> Result<GateResult, GateError> {
            Ok(GateResult::Fail {
                gate: self.name().into(),
                reason: "unconditional failure".into(),
            })
        }
    }

    #[test]
    fn short_circuit_skips_later_gates() {
        let mut pipeline = Pipeline::new();
        pipeline.add_gate(Box::new(AlwaysFailGate));
        pipeline.add_gate(Box::new(AlwaysPassGate("should-not-run")));

        let ctx = make_context("modify src/lib.rs", permissive_policy());
        let result = pipeline.run(&ctx).unwrap();

        assert!(!result.is_pass());
        // Only the failing gate's result should be present
        assert_eq!(result.results.len(), 1);
        assert_eq!(result.results[0].gate_name(), "always-fail");
    }

    #[test]
    fn pipeline_result_display() {
        let result = PipelineResult {
            results: vec![
                GateResult::Pass {
                    gate: "scope".into(),
                    detail: "path allowed".into(),
                },
                GateResult::Fail {
                    gate: "compile".into(),
                    reason: "build failed".into(),
                },
            ],
            outcome: PipelineOutcome::Fail,
        };
        let output = result.to_string();
        assert!(output.contains("[PASS] scope"));
        assert!(output.contains("[FAIL] compile"));
        assert!(output.contains("Pipeline: FAIL"));
    }
}
