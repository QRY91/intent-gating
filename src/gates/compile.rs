//! Compile gate: runs cargo check or cargo build and returns pass/fail.
//!
//! The Rust compiler is a binary gate. If the code compiles, it passes.
//! If it doesn't, the first error message explains why it failed.

use std::time::Duration;

use super::{Gate, GateContext, GateError, GateResult};
use tracing::debug;

pub struct CompileGate {
    /// "check" or "build"
    mode: String,
    timeout: Duration,
}

impl CompileGate {
    pub fn new(mode: String, timeout_secs: u64) -> Self {
        Self {
            mode,
            timeout: Duration::from_secs(timeout_secs),
        }
    }
}

impl Gate for CompileGate {
    fn name(&self) -> &str {
        "compile"
    }

    fn evaluate(&self, context: &GateContext) -> Result<GateResult, GateError> {
        let cargo_cmd = match self.mode.as_str() {
            "build" => "build",
            _ => "check",
        };

        debug!(
            "running cargo {cargo_cmd} in {}",
            context.working_dir.display()
        );

        let result = std::process::Command::new("cargo")
            .arg(cargo_cmd)
            .arg("--message-format=short")
            .current_dir(&context.working_dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| GateError::EvaluationError {
                gate: self.name().into(),
                message: format!("failed to spawn cargo: {e}"),
            })?;

        let output =
            wait_with_timeout(result, self.timeout).map_err(|e| GateError::EvaluationError {
                gate: self.name().into(),
                message: e,
            })?;

        if output.status.success() {
            Ok(GateResult::Pass {
                gate: self.name().into(),
                detail: format!("cargo {cargo_cmd} succeeded"),
            })
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let first_error = extract_first_error(&stderr);
            Ok(GateResult::Fail {
                gate: self.name().into(),
                reason: format!("cargo {cargo_cmd} failed: {first_error}"),
            })
        }
    }
}

/// Wait for a child process with a timeout. Kill it if it exceeds the limit.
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

/// Extract the first meaningful error line from cargo stderr output.
fn extract_first_error(stderr: &str) -> String {
    for line in stderr.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("error") {
            return trimmed.to_string();
        }
    }
    // Fall back to first non-empty line
    stderr
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("unknown error")
        .trim()
        .to_string()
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
    fn good_code_passes() {
        let dir = tempfile::tempdir().unwrap();
        create_rust_project(dir.path(), "fn main() {}\n");

        let gate = CompileGate::new("check".into(), 60);
        let ctx = make_context(dir.path());
        let result = gate.evaluate(&ctx).unwrap();
        assert!(result.is_pass(), "expected pass, got: {result}");
    }

    #[test]
    fn bad_code_fails() {
        let dir = tempfile::tempdir().unwrap();
        create_rust_project(dir.path(), "fn main() { let x: i32 = \"not a number\"; }\n");

        let gate = CompileGate::new("check".into(), 60);
        let ctx = make_context(dir.path());
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
        if let GateResult::Fail { reason, .. } = &result {
            assert!(reason.contains("cargo check failed"));
        }
    }

    #[test]
    fn extract_first_error_finds_error_line() {
        let stderr =
            "   Compiling foo v0.1.0\nerror[E0308]: mismatched types\n  --> src/main.rs:1:27\n";
        let err = extract_first_error(stderr);
        assert!(err.starts_with("error"));
    }

    #[test]
    fn extract_first_error_fallback() {
        let stderr = "some warning\nanother line\n";
        let err = extract_first_error(stderr);
        assert_eq!(err, "some warning");
    }
}
