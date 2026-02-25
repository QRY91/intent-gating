# PLAN.md — Intent Gate Implementation

## Overview

Build a Rust CLI tool that gates autonomous agent actions through a pipeline of binary checks: intent verification (uroboro), scope validation (allowlist), compilation (cargo), and test execution. Uses git for transactional snapshots. Uses Factorio bridge logs for metrics. Prototype that should inform production RPA gating patterns.

---

## Phase 0: Project Scaffold

**Goal:** Buildable Rust project with CLI skeleton and config loading.

### Tasks
1. `cargo init intent-gate`
2. Set up Cargo.toml with dependencies:
   - `clap` (derive feature) for CLI
   - `serde`, `serde_json`, `toml` for config
   - `thiserror` for errors
   - `tracing`, `tracing-subscriber` for logging
   - `chrono` for timestamps
3. Create `src/main.rs` with clap subcommands: `check`, `run`, `report`, `validate-intent`
4. Create `src/config.rs`:
   - `Policy` struct: allowed_paths (Vec<PathPattern>), allowed_operations (Vec<Op>), required_gates (Vec<GateName>), uroboro_project (String)
   - `PathPattern` — glob-style path matching
   - Load from TOML file
5. Create `config/default.toml` and `config/factorio.toml` with sensible defaults
6. Verify: `cargo build`, `cargo clippy`, `cargo test` all pass

### Acceptance
- `intent-gate --help` shows subcommands
- `intent-gate check --config config/default.toml` loads config and prints policy summary
- Zero warnings from clippy

---

## Phase 1: Gate Trait and Pipeline

**Goal:** Define the gate abstraction. Implement pipeline that runs gates in sequence.

### Tasks
1. Create `src/gates/mod.rs`:
   ```rust
   pub enum GateResult {
       Pass { gate: String, detail: String },
       Fail { gate: String, reason: String },
   }

   pub trait Gate {
       fn name(&self) -> &str;
       fn evaluate(&self, context: &GateContext) -> Result<GateResult, GateError>;
   }

   pub struct GateContext {
       pub action: Action,
       pub policy: Policy,
       pub working_dir: PathBuf,
       pub timestamp: DateTime<Utc>,
   }
   ```
2. Create `src/pipeline.rs`:
   - `Pipeline` struct holds `Vec<Box<dyn Gate>>`
   - `run()` method executes gates in order
   - Short-circuits on first `Fail`
   - Returns `PipelineResult` with all gate results and overall pass/fail
   - Structured logging for each gate entry/exit
3. Create `src/gates/scope.rs` — the simplest gate:
   - Takes a list of file paths from the action
   - Checks each against `policy.allowed_paths`
   - Glob matching (e.g., `src/**/*.rs` allows any Rust file in src)
   - Fail if any file is outside scope
4. Write tests for scope gate: allowed path passes, disallowed fails, glob patterns work

### Acceptance
- Pipeline runs with scope gate, returns structured results
- `intent-gate check --config config/factorio.toml --action "modify src/client/lua.rs"` returns Pass or Fail based on policy
- Tests cover both pass and fail cases

---

## Phase 2: Git Transactional Snapshots

**Goal:** Create restore points before gated actions. Rollback on failure.

### Tasks
1. Create `src/snapshot.rs`:
   - `Snapshot` struct wrapping a git2::Repository
   - `create(repo_path) -> SnapshotId` — creates a named branch at HEAD (e.g., `intent-gate/snapshot-{timestamp}`)
   - `rollback(snapshot_id)` — hard reset to snapshot branch
   - `commit(snapshot_id)` — delete snapshot branch (action was successful, snapshot no longer needed)
   - `list()` — show existing snapshots (for debugging/cleanup)
2. Handle edge cases:
   - Dirty working directory → snapshot includes uncommitted changes (stash-like)
   - No git repo → clear error, not panic
   - Nested git repos → find root
3. Wire into pipeline:
   - Before gate evaluation: create snapshot
   - All gates pass: commit snapshot (cleanup)
   - Any gate fails: rollback to snapshot
4. Write tests:
   - Create snapshot in temp repo, make changes, rollback, verify state restored
   - Create snapshot, make changes, commit, verify snapshot cleaned up
   - Dirty working directory handling

### Acceptance
- `intent-gate run` creates snapshot before action, rolls back on failure
- `git log` shows snapshot branches during execution, cleaned up after
- Rollback restores exact file state

---

## Phase 3: Intent Gate (Uroboro Integration)

**Goal:** Verify that a matching uroboro `dec` entry exists before allowing action.

### Tasks
1. Create `src/intent.rs`:
   - `IntentEntry` struct: project, type (dec/cap/fix/blk), timestamp, content, tags
   - `IntentStore` trait with `find_matching(action: &Action, window: Duration) -> Option<IntentEntry>`
   - `FileIntentStore` — reads from local JSON fixture (for testing and offline use)
   - `UroboroIntentStore` — queries uroboro API/MCP (for live use)
2. Create `src/gates/intent.rs`:
   - Implements `Gate` trait
   - Queries intent store for a `dec` entry matching the action scope
   - Configurable time window (e.g., intent must be within last 5 minutes)
   - Fail reason includes: "No intent logged for modification of {path}" or "Intent expired (logged {n} minutes ago)"
3. Create fixture files in `tests/fixtures/`:
   - `sample_intents.json` — mix of dec/cap/fix entries
   - Match against sample actions
4. Tests:
   - Matching intent within window → Pass
   - No matching intent → Fail
   - Expired intent → Fail
   - Intent type mismatch (cap instead of dec) → Fail (decisions require dec)

### Acceptance
- `intent-gate validate-intent --diff HEAD~1..HEAD --uroboro-project doug-nauvis` checks for matching intent
- Works with local fixture files
- Clear error messages explain why intent validation failed

---

## Phase 4: Compile and Test Gates

**Goal:** Use the Rust compiler and test suite as binary gates.

### Tasks
1. Create `src/gates/compile.rs`:
   - Runs `cargo check` (fast) or `cargo build` (full) as configured
   - Captures stdout/stderr
   - Pass if exit code 0, Fail otherwise
   - Include first compiler error in Fail reason
2. Create `src/gates/test.rs`:
   - Runs `cargo test` in the target project
   - Configurable: run all tests or only tests matching a pattern
   - Pass if exit code 0, Fail otherwise
   - Include test failure summary in Fail reason
3. Both gates respect `working_dir` from context (they run in the target project, not in intent-gate itself)
4. Timeout handling — don't let a hung build block forever
5. Tests:
   - Use a temp Rust project with known-good and known-bad code
   - Compile gate passes good code, fails bad code
   - Test gate passes passing tests, fails failing tests

### Acceptance
- Full pipeline: intent → scope → compile → test → pass/fail
- A bad code change is caught by compile gate even if intent and scope pass
- Timeouts work correctly

---

## Phase 5: Bridge Log Parser and Metrics

**Goal:** Extract quantitative data from claude-in-factorio bridge logs.

### Tasks
1. Create `src/bridge.rs`:
   - Parse bridge log format (the `[HH:MM:SS]` timestamped lines from bridge-2026-02-23_202508.log)
   - Extract per-task metrics:
     - Task name (from `Chain: dispatching` lines)
     - Cost (from `done: $X.XXXX` lines)
     - Turn count (from `done: ... | N turns` lines)
     - Wall clock time (from `done: ... | Xs` lines)
     - Tool calls (from `tool:` lines — count and names)
     - Errors (from lines containing error indicators)
   - Extract per-session metrics:
     - Total tasks, total cost, total time
     - Tasks completed vs failed
     - Tool call distribution
2. Create `src/metrics.rs`:
   - `TaskMetrics` struct
   - `SessionMetrics` struct
   - Aggregation functions: averages, distributions, outlier detection
3. Create `src/report.rs`:
   - Generate markdown report from metrics
   - Per-task breakdown
   - Session summary
   - Cost efficiency (cost per successful task)
   - Decision quality indicators (tasks that required retries, error recovery sequences)
4. Tests with fixture log data extracted from the actual bridge log

### Acceptance
- `intent-gate report --logs ./logs/` produces readable markdown report
- Metrics match manual inspection of bridge logs
- Report includes cost, timing, tool usage, and error rates

---

## Phase 6: Diff Analysis Gate

**Goal:** Semantic change detection beyond "file was modified."

### Tasks
1. Create `src/gates/diff.rs`:
   - Parse git diff output
   - Classify changes:
     - `Cosmetic` — whitespace, comments, formatting
     - `Implementation` — function bodies, logic
     - `Interface` — function signatures, public types, module structure
     - `Infrastructure` — Cargo.toml, build scripts, CI config
     - `SelfModification` — changes to the agent's own toolchain (HIGH ALERT)
   - Policy can set thresholds: e.g., `allow_interface_changes = false`
   - Self-modification changes always require explicit approval flag
2. Heuristics for classification:
   - Rust-aware: detect `pub fn`, `pub struct`, `pub enum`, `mod`, `use` changes
   - Config-aware: detect Cargo.toml dependency changes
   - Path-aware: changes in `src/gates/` vs `src/bridge.rs` have different risk profiles
3. Tests:
   - Cosmetic-only diff → Pass
   - Implementation change within allowed scope → Pass
   - Interface change when policy disallows → Fail
   - Self-modification → Fail (unless override flag)

### Acceptance
- Diff gate classifies changes and enforces policy
- Self-modification detection works for the factorioctl/lua.rs scenario
- Clear reporting of what was detected and why it passed/failed

---

## Phase 7: Integration and Factorio Test Run

**Goal:** Run the complete system against a real claude-in-factorio session.

### Tasks
1. Configure `config/factorio.toml` for the claude-in-factorio project:
   - Allowed paths: `mod/**/*.lua`, `bridge/**/*.py` (not `factorioctl/src/**/*.rs` — that's the self-modification boundary)
   - Required gates: intent, scope, compile, test
   - Uroboro project: `doug-nauvis`
2. Create a test scenario:
   - Start Factorio session with bridge
   - Doug proposes a change (e.g., modify a Lua file)
   - Intent-gate intercepts, validates, allows or denies
   - Collect metrics from the run
3. Generate report combining:
   - Gate pass/fail results
   - Bridge log metrics (cost, time, decisions)
   - Uroboro decision log entries
   - Overall "session quality" assessment
4. Document findings and iterate

### Acceptance
- End-to-end flow works: agent proposes → uroboro logs intent → intent-gate validates → action applies or rolls back
- Metrics report provides actionable data
- The system would have caught Doug's self-modification (factorioctl source is outside allowed scope)

---

## Phase 8: MCP Interface (v0.2)

**Goal:** Expose intent-gate as an MCP tool so agents can use it natively.

### Tasks
1. Implement MCP server in intent-gate (or separate binary)
2. Tools exposed:
   - `propose_action` — submit an action for gating
   - `check_status` — query result of a proposed action
   - `get_policy` — retrieve current policy (so agent knows boundaries)
   - `get_metrics` — retrieve session metrics
3. Agent workflow becomes:
   - Agent logs intent to uroboro (`dec` entry)
   - Agent calls `propose_action` on intent-gate
   - Intent-gate validates (including checking uroboro for the intent)
   - Agent receives allow/deny
   - On allow: agent proceeds. On deny: agent receives reason and can adapt.
4. This closes the loop — the agent can learn the boundaries through the tool interface

### Acceptance
- Agent can query policy and propose actions through MCP
- Deny responses include actionable reasons
- Full audit trail in uroboro + intent-gate logs

---

## Notes for implementation

### Build incrementally
Each phase should result in a working, testable binary. Don't stub Phase 5 while building Phase 1. Ship each phase.

### Test with real data
The bridge log in the project (bridge-2026-02-23_202508.log) is real telemetry from a real session. Use it as test fixture data. The self-modification event is in there — intent-gate should be able to identify it retroactively.

### Keep the CLI simple
This is a tool for the operator (the human). It should be clear, unsurprising, and produce output that makes sense without context. If a gate fails, the reason should be one sentence that explains what to do about it.

### The Factorio constraint is a feature
Factorio is a controlled environment where bad outcomes are recoverable (reload save), metrics are plentiful (items/minute, research progress, factory throughput), and the failure modes are visible (factory stops producing). This makes it ideal for testing gating policies before applying them to production code.

### Don't over-engineer the MCP integration early
Phases 0-7 use CLI and file-based workflows. MCP (Phase 8) is a natural extension but shouldn't block the core gating logic. Get the gates right first.
