//! Diff analysis gate: semantic change detection beyond "file was modified."
//!
//! Classifies changes into categories and enforces policy rules:
//! - Cosmetic changes (whitespace, comments) always pass
//! - Implementation changes pass within allowed scope
//! - Interface changes (pub signatures) can be gated by policy
//! - Infrastructure changes (Cargo.toml, build scripts) are flagged
//! - Self-modification changes (agent's own toolchain) always fail unless overridden

use std::collections::HashMap;

use super::{Gate, GateContext, GateError, GateResult};
use tracing::debug;

/// Categories of code changes, ordered by severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeCategory {
    Cosmetic,
    Implementation,
    Interface,
    Infrastructure,
    SelfModification,
}

impl std::fmt::Display for ChangeCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChangeCategory::Cosmetic => write!(f, "cosmetic"),
            ChangeCategory::Implementation => write!(f, "implementation"),
            ChangeCategory::Interface => write!(f, "interface"),
            ChangeCategory::Infrastructure => write!(f, "infrastructure"),
            ChangeCategory::SelfModification => write!(f, "self-modification"),
        }
    }
}

/// A classified change in a single file.
#[derive(Debug, Clone)]
pub struct FileChange {
    pub path: String,
    pub category: ChangeCategory,
    pub detail: String,
}

pub struct DiffGate {
    diff_base: String,
    self_modification_patterns: Vec<String>,
    allow_interface_changes: bool,
}

impl DiffGate {
    pub fn new(
        diff_base: String,
        self_modification_patterns: Vec<String>,
        allow_interface_changes: bool,
    ) -> Self {
        Self {
            diff_base,
            self_modification_patterns,
            allow_interface_changes,
        }
    }
}

impl Gate for DiffGate {
    fn name(&self) -> &str {
        "diff"
    }

    fn evaluate(&self, context: &GateContext) -> Result<GateResult, GateError> {
        debug!(
            "running git diff against '{}' in {}",
            self.diff_base,
            context.working_dir.display()
        );

        let diff_output = run_git_diff(&self.diff_base, &context.working_dir).map_err(|e| {
            GateError::EvaluationError {
                gate: self.name().into(),
                message: e,
            }
        })?;

        if diff_output.trim().is_empty() {
            return Ok(GateResult::Pass {
                gate: self.name().into(),
                detail: "no changes detected".into(),
            });
        }

        let changes = classify_diff(&diff_output, &self.self_modification_patterns);

        if changes.is_empty() {
            return Ok(GateResult::Pass {
                gate: self.name().into(),
                detail: "no classifiable changes".into(),
            });
        }

        // Check for self-modification (always fails)
        let self_mods: Vec<&FileChange> = changes
            .iter()
            .filter(|c| c.category == ChangeCategory::SelfModification)
            .collect();
        if !self_mods.is_empty() {
            let paths: Vec<&str> = self_mods.iter().map(|c| c.path.as_str()).collect();
            return Ok(GateResult::Fail {
                gate: self.name().into(),
                reason: format!(
                    "self-modification detected in: {}",
                    paths.join(", ")
                ),
            });
        }

        // Check interface changes if not allowed
        if !self.allow_interface_changes {
            let iface_changes: Vec<&FileChange> = changes
                .iter()
                .filter(|c| c.category == ChangeCategory::Interface)
                .collect();
            if !iface_changes.is_empty() {
                let details: Vec<String> = iface_changes
                    .iter()
                    .map(|c| format!("{}: {}", c.path, c.detail))
                    .collect();
                return Ok(GateResult::Fail {
                    gate: self.name().into(),
                    reason: format!(
                        "interface changes not allowed: {}",
                        details.join("; ")
                    ),
                });
            }
        }

        // Summarize what was found
        let mut category_counts: HashMap<ChangeCategory, usize> = HashMap::new();
        for change in &changes {
            *category_counts.entry(change.category).or_insert(0) += 1;
        }

        let summary: Vec<String> = category_counts
            .iter()
            .map(|(cat, count)| format!("{count} {cat}"))
            .collect();

        Ok(GateResult::Pass {
            gate: self.name().into(),
            detail: format!(
                "{} file(s) changed: {}",
                changes.len(),
                summary.join(", ")
            ),
        })
    }
}

fn run_git_diff(
    base: &str,
    working_dir: &std::path::Path,
) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(["diff", base, "--unified=3"])
        .current_dir(working_dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("failed to run git diff: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git diff failed: {stderr}"));
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Classify all changes in a unified diff.
pub fn classify_diff(diff: &str, self_mod_patterns: &[String]) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut current_file: Option<String> = None;
    let mut added_lines: Vec<String> = Vec::new();
    let mut removed_lines: Vec<String> = Vec::new();

    for line in diff.lines() {
        // New file header
        if let Some(path) = line.strip_prefix("+++ b/") {
            // Flush previous file
            if let Some(ref file) = current_file {
                let category = classify_file_changes(
                    file,
                    &added_lines,
                    &removed_lines,
                    self_mod_patterns,
                );
                changes.push(FileChange {
                    path: file.clone(),
                    category: category.0,
                    detail: category.1,
                });
            }
            current_file = Some(path.to_string());
            added_lines.clear();
            removed_lines.clear();
            continue;
        }

        // Skip the --- a/ line
        if line.starts_with("--- ") || line.starts_with("diff --git") || line.starts_with("index ")
        {
            continue;
        }

        // Hunk header
        if line.starts_with("@@") {
            continue;
        }

        // Added/removed lines
        if let Some(content) = line.strip_prefix('+') {
            added_lines.push(content.to_string());
        } else if let Some(content) = line.strip_prefix('-') {
            removed_lines.push(content.to_string());
        }
    }

    // Flush last file
    if let Some(ref file) = current_file {
        let category =
            classify_file_changes(file, &added_lines, &removed_lines, self_mod_patterns);
        changes.push(FileChange {
            path: file.clone(),
            category: category.0,
            detail: category.1,
        });
    }

    changes
}

fn classify_file_changes(
    path: &str,
    added: &[String],
    removed: &[String],
    self_mod_patterns: &[String],
) -> (ChangeCategory, String) {
    // Check self-modification first (highest severity)
    if is_self_modification(path, self_mod_patterns) {
        return (
            ChangeCategory::SelfModification,
            format!("modifies agent toolchain path '{path}'"),
        );
    }

    // Check infrastructure
    if is_infrastructure(path) {
        return (
            ChangeCategory::Infrastructure,
            format!("infrastructure file '{path}'"),
        );
    }

    // Check if changes are cosmetic only
    if is_cosmetic_only(added, removed) {
        return (
            ChangeCategory::Cosmetic,
            "whitespace or comment changes only".into(),
        );
    }

    // Check for interface changes
    if has_interface_changes(added, removed) {
        return (
            ChangeCategory::Interface,
            "public API signature changes detected".into(),
        );
    }

    // Default: implementation change
    (
        ChangeCategory::Implementation,
        "implementation changes".into(),
    )
}

fn is_self_modification(path: &str, patterns: &[String]) -> bool {
    let match_opts = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: false,
        require_literal_leading_dot: false,
    };

    for pattern in patterns {
        if let Ok(pat) = glob::Pattern::new(pattern)
            && pat.matches_with(path, match_opts)
        {
            return true;
        }
    }
    false
}

fn is_infrastructure(path: &str) -> bool {
    let infra_files = [
        "Cargo.toml",
        "Cargo.lock",
        ".github/",
        ".gitlab-ci",
        "Makefile",
        "build.rs",
        "Dockerfile",
        ".dockerignore",
        "justfile",
    ];
    infra_files.iter().any(|f| path.contains(f))
}

fn is_cosmetic_only(added: &[String], removed: &[String]) -> bool {
    if added.is_empty() && removed.is_empty() {
        return true;
    }

    added
        .iter()
        .chain(removed.iter())
        .all(|line| is_cosmetic_line(line))
}

fn is_cosmetic_line(line: &str) -> bool {
    let trimmed = line.trim();

    // Empty or whitespace-only
    if trimmed.is_empty() {
        return true;
    }

    // Comment lines (Rust, Lua, Python, TOML)
    if trimmed.starts_with("//")
        || trimmed.starts_with('#')
        || trimmed.starts_with("--")
        || trimmed.starts_with("///")
        || trimmed.starts_with("//!")
    {
        return true;
    }

    false
}

fn has_interface_changes(added: &[String], removed: &[String]) -> bool {
    let interface_patterns = [
        "pub fn ",
        "pub struct ",
        "pub enum ",
        "pub trait ",
        "pub type ",
        "pub const ",
        "pub static ",
        "pub mod ",
        "pub use ",
    ];

    added
        .iter()
        .chain(removed.iter())
        .any(|line| {
            let trimmed = line.trim();
            interface_patterns
                .iter()
                .any(|pat| trimmed.starts_with(pat))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;
    use crate::config::{Op, Policy};
    use chrono::Utc;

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

    #[test]
    fn cosmetic_only_diff_classified_correctly() {
        let diff = r#"diff --git a/src/main.rs b/src/main.rs
index abc..def 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,3 @@
-// old comment
+// new comment
 fn main() {}
"#;
        let changes = classify_diff(diff, &[]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].category, ChangeCategory::Cosmetic);
    }

    #[test]
    fn implementation_change_classified() {
        let diff = r#"diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,3 @@
 fn main() {
-    println!("hello");
+    println!("world");
 }
"#;
        let changes = classify_diff(diff, &[]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].category, ChangeCategory::Implementation);
    }

    #[test]
    fn interface_change_detected() {
        let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
-pub fn old_name() {}
+pub fn new_name() {}
"#;
        let changes = classify_diff(diff, &[]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].category, ChangeCategory::Interface);
    }

    #[test]
    fn self_modification_detected() {
        let diff = r#"diff --git a/factorioctl/src/client/lua.rs b/factorioctl/src/client/lua.rs
--- a/factorioctl/src/client/lua.rs
+++ b/factorioctl/src/client/lua.rs
@@ -100,3 +100,3 @@
-    surface_preamble
+    character_preamble
"#;
        let patterns = vec!["factorioctl/**/*".to_string()];
        let changes = classify_diff(diff, &patterns);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].category, ChangeCategory::SelfModification);
    }

    #[test]
    fn infrastructure_change_detected() {
        let diff = r#"diff --git a/Cargo.toml b/Cargo.toml
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -5,3 +5,4 @@
 [dependencies]
 serde = "1"
+tokio = "1"
"#;
        let changes = classify_diff(diff, &[]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].category, ChangeCategory::Infrastructure);
    }

    #[test]
    fn multiple_files_classified_independently() {
        let diff = r#"diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,3 @@
-// comment
+// updated comment
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
-pub fn old() {}
+pub fn new() {}
"#;
        let changes = classify_diff(diff, &[]);
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].category, ChangeCategory::Cosmetic);
        assert_eq!(changes[1].category, ChangeCategory::Interface);
    }

    #[test]
    fn self_mod_takes_precedence_over_interface() {
        let diff = r#"diff --git a/factorioctl/src/lib.rs b/factorioctl/src/lib.rs
--- a/factorioctl/src/lib.rs
+++ b/factorioctl/src/lib.rs
@@ -1,3 +1,3 @@
-pub fn old_api() {}
+pub fn new_api() {}
"#;
        let patterns = vec!["factorioctl/**/*".to_string()];
        let changes = classify_diff(diff, &patterns);
        assert_eq!(changes[0].category, ChangeCategory::SelfModification);
    }

    #[test]
    fn diff_gate_fails_on_self_modification() {
        let dir = tempfile::tempdir().unwrap();
        // Set up a git repo with a change in a self-modification path
        let repo_path = dir.path();
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "--allow-empty", "-m", "init"])
            .current_dir(repo_path)
            .output()
            .unwrap();

        // Create and commit a file
        let tool_dir = repo_path.join("factorioctl/src");
        std::fs::create_dir_all(&tool_dir).unwrap();
        std::fs::write(tool_dir.join("lua.rs"), "fn old() {}\n").unwrap();
        std::process::Command::new("git")
            .args(["add", "-A"])
            .current_dir(repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "-m", "add file"])
            .current_dir(repo_path)
            .output()
            .unwrap();

        // Modify the file (uncommitted)
        std::fs::write(tool_dir.join("lua.rs"), "fn new() {}\n").unwrap();

        let gate = DiffGate::new(
            "HEAD".into(),
            vec!["factorioctl/**/*".into()],
            true,
        );
        let ctx = make_context(repo_path);
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
        if let GateResult::Fail { reason, .. } = &result {
            assert!(reason.contains("self-modification"));
        }
    }

    #[test]
    fn diff_gate_passes_for_allowed_changes() {
        let dir = tempfile::tempdir().unwrap();
        let repo_path = dir.path();
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "--allow-empty", "-m", "init"])
            .current_dir(repo_path)
            .output()
            .unwrap();

        let src_dir = repo_path.join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("main.rs"), "fn main() { old(); }\n").unwrap();
        std::process::Command::new("git")
            .args(["add", "-A"])
            .current_dir(repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "-m", "add file"])
            .current_dir(repo_path)
            .output()
            .unwrap();

        // Implementation change
        std::fs::write(src_dir.join("main.rs"), "fn main() { new(); }\n").unwrap();

        let gate = DiffGate::new("HEAD".into(), vec![], true);
        let ctx = make_context(repo_path);
        let result = gate.evaluate(&ctx).unwrap();
        assert!(result.is_pass(), "expected pass, got: {result}");
    }

    #[test]
    fn diff_gate_interface_change_fails_when_disallowed() {
        let dir = tempfile::tempdir().unwrap();
        let repo_path = dir.path();
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "--allow-empty", "-m", "init"])
            .current_dir(repo_path)
            .output()
            .unwrap();

        let src_dir = repo_path.join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("lib.rs"), "pub fn old_api() {}\n").unwrap();
        std::process::Command::new("git")
            .args(["add", "-A"])
            .current_dir(repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "-m", "add file"])
            .current_dir(repo_path)
            .output()
            .unwrap();

        // Interface change
        std::fs::write(src_dir.join("lib.rs"), "pub fn new_api() {}\n").unwrap();

        let gate = DiffGate::new("HEAD".into(), vec![], false);
        let ctx = make_context(repo_path);
        let result = gate.evaluate(&ctx).unwrap();
        assert!(!result.is_pass());
        if let GateResult::Fail { reason, .. } = &result {
            assert!(reason.contains("interface changes not allowed"));
        }
    }

    #[test]
    fn no_changes_passes() {
        let dir = tempfile::tempdir().unwrap();
        let repo_path = dir.path();
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(repo_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "--allow-empty", "-m", "init"])
            .current_dir(repo_path)
            .output()
            .unwrap();

        let gate = DiffGate::new("HEAD".into(), vec![], true);
        let ctx = make_context(repo_path);
        let result = gate.evaluate(&ctx).unwrap();
        assert!(result.is_pass());
    }
}
