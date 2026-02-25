//! Test gate: runs cargo test and returns pass/fail.
//!
//! The test suite is a binary gate. If all tests pass, the gate passes.
//! If any test fails, the failure summary explains what went wrong.

use std::time::Duration;

use super::{Gate, GateContext, GateError, GateResult};
use tracing::debug;

pub struct TestGate {
    timeout: Duration,
    /// Optional filter pattern — only run tests matching this string.
    filter: Option<String>,
}

impl TestGate {
    pub fn new(timeout_secs: u64, filter: Option<String>) -> Self {
        Self {
            timeout: Duration::from_secs(timeout_secs),
            filter,
        }
    }
}

impl Gate for TestGate {
    fn name(&self) -> &str {
        "test"
    }

    fn evaluate(&self, context: &GateContext) -> Result<GateResult, GateError> {
        let mut cmd = std::process::Command::new("cargo");
        cmd.arg("test");

        if let Some(ref filter) = self.filter {
            cmd.arg(filter);
        }

        debug!("running cargo test in {}", context.working_dir.display());

        let child = cmd
            .current_dir(&context.working_dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| GateError::EvaluationError {
                gate: self.name().into(),
                message: format!("failed to spawn cargo test: {e}"),
            })?;

        let output =
            wait_with_timeout(child, self.timeout).map_err(|e| GateError::EvaluationError {
                gate: self.name().into(),
                message: e,
            })?;

        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let summary = extract_test_summary(&stdout);
            Ok(GateResult::Pass {
                gate: self.name().into(),
                detail: format!("cargo test passed: {summary}"),
            })
        } else {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let failures = extract_failures(&stdout);
            Ok(GateResult::Fail {
                gate: self.name().into(),
                reason: format!("cargo test failed: {failures}"),
            })
        }
    }
}

/// Wait for a child process with a timeout.
fn wait_with_timeout(
    mut child: std::process::Child,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    let start = std::time::Instant::now();

    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().map_err(|e| e.to_string()),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    return Err(format!("timed out after {}s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("error waiting for process: {e}")),
        }
    }
}

/// Extract the "test result:" summary line from cargo test output.
fn extract_test_summary(stdout: &str) -> String {
    stdout
        .lines()
        .find(|l| l.starts_with("test result:"))
        .unwrap_or("completed")
        .to_string()
}

/// Extract failure info from cargo test output.
fn extract_failures(stdout: &str) -> String {
    // Look for the "failures:" section or the summary line
    let lines: Vec<&str> = stdout.lines().collect();

    // Find "test result: FAILED" line for summary
    if let Some(summary) = lines.iter().find(|l| l.contains("FAILED")) {
        return summary.trim().to_string();
    }

    "test failures detected".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;
    use crate::config::{Op, Policy};
    use chrono::Utc;
    use std::fs;

    fn make_context(working_dir: &std::path::Path) -> GateContext {
        GateContext {
            action: Action::parse("modify src/main.rs").unwrap(),
            policy: Policy {
                allowed_paths: vec!["**/*".into()],
                allowed_operations: vec![Op::Modify],
                denied_paths: vec![],
            },
            working_dir: working_dir.to_path_buf(),
            timestamp: Utc::now(),
        }
    }

    fn create_rust_project(dir: &std::path::Path, code: &str) {
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            r#"[package]
name = "test-project"
version = "0.1.0"
edition = "2021"
"#,
        )
        .unwrap();
        fs::write(dir.join("src/main.rs"), code).unwrap();
    }

    #[test]
    fn passing_tests_pass() {
        let dir = tempfile::tempdir().unwrap();
        create_rust_project(
            dir.path(),
            r#"fn main() {}
#[cfg(test)]
mod tests {
    #[test]
    fn it_works() { assert_eq!(2 + 2, 4); }
}
"#,
        );

        let gate = TestGate::new(60, None);
        let ctx = make_context(dir.path());
        let result = gate.evaluate(&ctx).unwrap();
        assert!(result.is_pass(), "expected pass, got: {result}");
    }

    #[test]
    fn failing_tests_fail() {
        let dir = tempfile::tempdir().unwrap();
        create_rust_project(
            dir.path(),
            r#"fn main() {}
#[cfg(test)]
mod tests {
    #[test]
    fn it_fails() { assert_eq!(2 + 2, 5); }
}
"#,
        );

        let gate = TestGate::new(60, None);
        let ctx = make_context(dir.path());
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
        if let GateResult::Fail { reason, .. } = &result {
            assert!(reason.contains("cargo test failed"));
        }
    }

    #[test]
    fn test_summary_extraction() {
        let output = "running 3 tests\ntest a ... ok\ntest b ... ok\ntest c ... ok\n\ntest result: ok. 3 passed; 0 failed; 0 ignored\n";
        let summary = extract_test_summary(output);
        assert!(summary.contains("3 passed"));
    }
}
