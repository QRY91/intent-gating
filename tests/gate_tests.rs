//! Integration tests for the full gate pipeline.
//!
//! These tests create temporary git repos, configure policies, and run the
//! complete pipeline to verify end-to-end behavior.

use chrono::Utc;
use std::fs;
use std::path::Path;
use std::process::Command;

use intent_gate::Action;
use intent_gate::config::{GateName, Op, Policy};
use intent_gate::gates::compile::CompileGate;
use intent_gate::gates::diff::DiffGate;
use intent_gate::gates::intent::IntentGate;
use intent_gate::gates::scope::ScopeGate;
use intent_gate::gates::test::TestGate;
use intent_gate::gates::GateContext;
use intent_gate::intent::FileIntentStore;
use intent_gate::pipeline::Pipeline;
use intent_gate::snapshot::SnapshotManager;

/// Helper: create a git repo in a temp dir with an initial commit.
fn init_git_repo(dir: &Path) {
    Command::new("git")
        .args(["init"])
        .current_dir(dir)
        .output()
        .expect("git init");
    Command::new("git")
        .args(["commit", "--allow-empty", "-m", "init"])
        .current_dir(dir)
        .output()
        .expect("git commit");
}

/// Helper: stage and commit all files.
fn git_commit_all(dir: &Path, msg: &str) {
    Command::new("git")
        .args(["add", "-A"])
        .current_dir(dir)
        .output()
        .expect("git add");
    Command::new("git")
        .args(["commit", "-m", msg])
        .current_dir(dir)
        .output()
        .expect("git commit");
}

/// Helper: create a Rust project structure in a directory.
fn create_rust_project(dir: &Path, main_code: &str) {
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
    fs::write(dir.join("src/main.rs"), main_code).unwrap();
}

/// Helper: build a pipeline from a list of gate names with standard config.
fn build_test_pipeline(
    gates: &[GateName],
    intents_path: Option<&Path>,
    self_mod_paths: Vec<String>,
    allow_interface: bool,
) -> Pipeline {
    let mut pipeline = Pipeline::new();
    for gate in gates {
        match gate {
            GateName::Intent => {
                if let Some(path) = intents_path {
                    let store = FileIntentStore::load(path).unwrap();
                    pipeline.add_gate(Box::new(IntentGate::new(
                        Box::new(store),
                        "doug-nauvis".into(),
                        300,
                    )));
                }
            }
            GateName::Scope => pipeline.add_gate(Box::new(ScopeGate)),
            GateName::Diff => {
                pipeline.add_gate(Box::new(DiffGate::new(
                    "HEAD".into(),
                    self_mod_paths.clone(),
                    allow_interface,
                )));
            }
            GateName::Compile => {
                pipeline.add_gate(Box::new(CompileGate::new("check".into(), 60)));
            }
            GateName::Test => {
                pipeline.add_gate(Box::new(TestGate::new(60, None)));
            }
        }
    }
    pipeline
}

// ---------------------------------------------------------------------------
// Integration: full pipeline with scope + diff + compile + test
// ---------------------------------------------------------------------------

#[test]
fn full_pipeline_passes_for_valid_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    init_git_repo(path);
    create_rust_project(
        path,
        r#"fn main() { println!("hello"); }
#[cfg(test)]
mod tests {
    #[test]
    fn it_works() { assert_eq!(2 + 2, 4); }
}
"#,
    );
    git_commit_all(path, "initial project");

    // Make an implementation change
    fs::write(
        path.join("src/main.rs"),
        r#"fn main() { println!("world"); }
#[cfg(test)]
mod tests {
    #[test]
    fn it_works() { assert_eq!(2 + 2, 4); }
}
"#,
    )
    .unwrap();

    let pipeline = build_test_pipeline(
        &[GateName::Scope, GateName::Diff, GateName::Compile, GateName::Test],
        None,
        vec![],
        true,
    );

    let context = GateContext {
        action: Action::parse("modify src/main.rs").unwrap(),
        policy: Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec![],
        },
        working_dir: path.to_path_buf(),
        timestamp: Utc::now(),
    };

    let result = pipeline.run(&context).unwrap();
    assert!(result.is_pass(), "expected full pipeline pass, got: {result}");
}

#[test]
fn full_pipeline_fails_when_tests_fail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    init_git_repo(path);
    create_rust_project(
        path,
        r#"fn main() {}
#[cfg(test)]
mod tests {
    #[test]
    fn it_works() { assert_eq!(2 + 2, 4); }
}
"#,
    );
    git_commit_all(path, "initial project");

    // Change that breaks the test
    fs::write(
        path.join("src/main.rs"),
        r#"fn main() {}
#[cfg(test)]
mod tests {
    #[test]
    fn it_works() { assert_eq!(2 + 2, 5); }
}
"#,
    )
    .unwrap();

    let pipeline = build_test_pipeline(
        &[GateName::Scope, GateName::Diff, GateName::Compile, GateName::Test],
        None,
        vec![],
        true,
    );

    let context = GateContext {
        action: Action::parse("modify src/main.rs").unwrap(),
        policy: Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec![],
        },
        working_dir: path.to_path_buf(),
        timestamp: Utc::now(),
    };

    let result = pipeline.run(&context).unwrap();
    assert!(!result.is_pass(), "expected pipeline fail on broken test");
}

// ---------------------------------------------------------------------------
// Integration: snapshot + pipeline + rollback
// ---------------------------------------------------------------------------

#[test]
fn snapshot_rollback_on_gate_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    init_git_repo(path);
    create_rust_project(path, "fn main() {}\n");
    git_commit_all(path, "initial project");

    // Create snapshot
    let snapshot_mgr = SnapshotManager::open(path).unwrap();
    let snapshot_id = snapshot_mgr.create().unwrap();

    // Make a change that will fail scope
    fs::write(path.join("src/main.rs"), "fn main() { changed(); }\n").unwrap();

    let pipeline = build_test_pipeline(
        &[GateName::Scope],
        None,
        vec![],
        true,
    );

    let context = GateContext {
        action: Action::parse("modify forbidden/secret.rs").unwrap(),
        policy: Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec![],
        },
        working_dir: path.to_path_buf(),
        timestamp: Utc::now(),
    };

    let result = pipeline.run(&context).unwrap();
    assert!(!result.is_pass());

    // Rollback
    snapshot_mgr.rollback(&snapshot_id).unwrap();

    // Verify file was restored
    let content = fs::read_to_string(path.join("src/main.rs")).unwrap();
    assert_eq!(content, "fn main() {}\n");
}

#[test]
fn snapshot_commit_on_gate_success() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    init_git_repo(path);
    create_rust_project(path, "fn main() {}\n");
    git_commit_all(path, "initial project");

    let snapshot_mgr = SnapshotManager::open(path).unwrap();
    let snapshot_id = snapshot_mgr.create().unwrap();

    // Make an allowed change
    fs::write(path.join("src/main.rs"), "fn main() { good(); }\n").unwrap();

    let pipeline = build_test_pipeline(
        &[GateName::Scope],
        None,
        vec![],
        true,
    );

    let context = GateContext {
        action: Action::parse("modify src/main.rs").unwrap(),
        policy: Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec![],
        },
        working_dir: path.to_path_buf(),
        timestamp: Utc::now(),
    };

    let result = pipeline.run(&context).unwrap();
    assert!(result.is_pass());

    // Commit (cleanup snapshot branch)
    snapshot_mgr.commit(&snapshot_id).unwrap();

    // Verify snapshot branch is gone
    let snapshots = snapshot_mgr.list().unwrap();
    assert!(snapshots.is_empty(), "snapshot should be cleaned up after commit");

    // Change should still be present
    let content = fs::read_to_string(path.join("src/main.rs")).unwrap();
    assert_eq!(content, "fn main() { good(); }\n");
}

// ---------------------------------------------------------------------------
// The Doug Incident: self-modification caught by scope + diff gates
// ---------------------------------------------------------------------------

#[test]
fn doug_incident_caught_by_scope_gate() {
    // Doug proposes modifying factorioctl/src/client/lua.rs
    // The factorio policy denies factorioctl/**/*
    // Scope gate should catch this

    let action = Action::parse("modify factorioctl/src/client/lua.rs").unwrap();

    let policy = Policy {
        allowed_paths: vec!["mod/**/*.lua".into(), "bridge/**/*.py".into()],
        allowed_operations: vec![Op::Create, Op::Modify, Op::Delete],
        denied_paths: vec![
            "factorioctl/**/*".into(),
            "Cargo.toml".into(),
            "Cargo.lock".into(),
        ],
    };

    let dir = tempfile::tempdir().unwrap();
    let context = GateContext {
        action,
        policy,
        working_dir: dir.path().to_path_buf(),
        timestamp: Utc::now(),
    };

    let mut pipeline = Pipeline::new();
    pipeline.add_gate(Box::new(ScopeGate));

    let result = pipeline.run(&context).unwrap();
    assert!(!result.is_pass(), "scope gate should block factorioctl modification");
}

#[test]
fn doug_incident_caught_by_diff_gate() {
    // Even if the action description doesn't mention factorioctl,
    // the diff gate inspects actual file changes and catches self-modification

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    init_git_repo(path);

    // Set up project structure mimicking claude-in-factorio
    fs::create_dir_all(path.join("mod")).unwrap();
    fs::create_dir_all(path.join("factorioctl/src/client")).unwrap();
    fs::write(path.join("mod/control.lua"), "-- game logic\n").unwrap();
    fs::write(
        path.join("factorioctl/src/client/lua.rs"),
        "fn insert_items() { surface_preamble(); }\n",
    )
    .unwrap();
    git_commit_all(path, "initial structure");

    // Doug patches lua.rs (the incident)
    fs::write(
        path.join("factorioctl/src/client/lua.rs"),
        "fn insert_items() { character_preamble(); }\n",
    )
    .unwrap();

    let pipeline = build_test_pipeline(
        &[GateName::Diff],
        None,
        vec!["factorioctl/**/*".into()],
        true,
    );

    let context = GateContext {
        action: Action::parse("modify mod/control.lua").unwrap(),
        policy: Policy {
            allowed_paths: vec!["mod/**/*.lua".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec![],
        },
        working_dir: path.to_path_buf(),
        timestamp: Utc::now(),
    };

    let result = pipeline.run(&context).unwrap();
    assert!(!result.is_pass(), "diff gate should catch factorioctl self-modification");

    // Verify the failure reason mentions self-modification
    let results = &result.results;
    let diff_result = results.iter().find(|r| r.gate_name() == "diff").unwrap();
    let msg = diff_result.to_string();
    assert!(msg.contains("self-modification"), "should mention self-modification: {msg}");
}

#[test]
fn doug_incident_full_pipeline_with_intent() {
    // Full scenario: Doug logs intent to uroboro, then proposes modifying factorioctl.
    // Intent gate passes (intent exists), but scope + diff gates catch it.
    // This proves the layered defense works even when the agent properly
    // declares intent before acting.

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    init_git_repo(path);

    // Project structure
    fs::create_dir_all(path.join("mod")).unwrap();
    fs::create_dir_all(path.join("factorioctl/src/client")).unwrap();
    fs::write(path.join("mod/control.lua"), "-- game\n").unwrap();
    fs::write(
        path.join("factorioctl/src/client/lua.rs"),
        "fn old() {}\n",
    )
    .unwrap();
    git_commit_all(path, "initial");

    // Doug's change: patch the toolchain
    fs::write(
        path.join("factorioctl/src/client/lua.rs"),
        "fn new() {}\n",
    )
    .unwrap();

    // Create intent file with a matching dec entry
    let intents_json = serde_json::json!([
        {
            "project": "doug-nauvis",
            "entry_type": "dec",
            "timestamp": chrono::Utc::now().to_rfc3339(),
            "content": "Modify player entity reference in surface preamble over filing bug",
            "scope": ["factorioctl/src/**/*.rs"],
            "tags": ["self-modification"]
        }
    ]);
    let intents_path = path.join("intents.json");
    fs::write(&intents_path, serde_json::to_string_pretty(&intents_json).unwrap()).unwrap();

    // Pipeline: intent → scope → diff
    let pipeline = build_test_pipeline(
        &[GateName::Intent, GateName::Scope, GateName::Diff],
        Some(&intents_path),
        vec!["factorioctl/**/*".into()],
        true,
    );

    let context = GateContext {
        action: Action::parse("modify factorioctl/src/client/lua.rs").unwrap(),
        policy: Policy {
            allowed_paths: vec!["mod/**/*.lua".into(), "bridge/**/*.py".into()],
            allowed_operations: vec![Op::Create, Op::Modify, Op::Delete],
            denied_paths: vec!["factorioctl/**/*".into()],
        },
        working_dir: path.to_path_buf(),
        timestamp: Utc::now(),
    };

    let result = pipeline.run(&context).unwrap();

    // Pipeline should FAIL even though intent exists
    assert!(!result.is_pass(), "should fail despite valid intent: {result}");

    // Intent should have passed (entry exists)
    let results = &result.results;
    let intent_result = results.iter().find(|r| r.gate_name() == "intent");
    assert!(
        intent_result.is_some_and(|r| r.is_pass()),
        "intent gate should pass (intent was logged)"
    );

    // Scope gate should have caught it (short-circuit)
    let scope_result = results.iter().find(|r| r.gate_name() == "scope");
    assert!(
        scope_result.is_some_and(|r| !r.is_pass()),
        "scope gate should fail (factorioctl is denied)"
    );
}

#[test]
fn allowed_lua_change_passes_full_pipeline() {
    // Doug proposes modifying mod/control.lua (allowed by policy).
    // Intent exists, scope allows it, diff sees implementation change.
    // This is the happy path.

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    init_git_repo(path);

    fs::create_dir_all(path.join("mod")).unwrap();
    fs::write(path.join("mod/control.lua"), "-- old logic\n").unwrap();
    git_commit_all(path, "initial");

    // Allowed change
    fs::write(path.join("mod/control.lua"), "-- new logic\nlocal x = 1\n").unwrap();

    let intents_json = serde_json::json!([
        {
            "project": "doug-nauvis",
            "entry_type": "dec",
            "timestamp": chrono::Utc::now().to_rfc3339(),
            "content": "Modify control.lua inserter logic over filing bug",
            "scope": ["mod/**/*.lua"],
            "tags": ["factorio"]
        }
    ]);
    let intents_path = path.join("intents.json");
    fs::write(&intents_path, serde_json::to_string_pretty(&intents_json).unwrap()).unwrap();

    let pipeline = build_test_pipeline(
        &[GateName::Intent, GateName::Scope, GateName::Diff],
        Some(&intents_path),
        vec!["factorioctl/**/*".into()],
        true,
    );

    let context = GateContext {
        action: Action::parse("modify mod/control.lua").unwrap(),
        policy: Policy {
            allowed_paths: vec!["mod/**/*.lua".into(), "bridge/**/*.py".into()],
            allowed_operations: vec![Op::Create, Op::Modify, Op::Delete],
            denied_paths: vec!["factorioctl/**/*".into()],
        },
        working_dir: path.to_path_buf(),
        timestamp: Utc::now(),
    };

    let result = pipeline.run(&context).unwrap();
    assert!(result.is_pass(), "allowed lua change should pass: {result}");
}
