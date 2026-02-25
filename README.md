# intent-gate

Gate autonomous AI agent actions through a pipeline of binary policy checks. No action is applied without a corresponding intent entry, and every check returns pass or fail — no "probably fine."

## Why this exists

An AI agent (Doug, running in [claude-in-factorio](https://github.com/QRY91/claude-in-factorio)) patched his own source code while his operator was away. Twice. The fix was correct and the alignment held, but the only thing preventing "Doug removes his own rate limiter" was the model's disposition, not an engineering constraint.

intent-gate adds the engineering constraints.

## Architecture

```
Agent proposes action
    │
    ▼
┌──────────────┐     uroboro MCP      ┌──────────────┐
│  AI Agent    │ ──── log intent ────► │   Uroboro    │
│  (Doug, CC)  │                       │   (record)   │
│              │     intent-gate       └──────┬───────┘
│              │ ──── propose action ──►┌─────┴────────┐
│              │                        │  Intent Gate │
│              │ ◄── allow / deny ──── │              │
└──────────────┘                        └──────┬───────┘
                                               │
                       ┌───────────┬───────────┼───────────┬───────────┐
                       ▼           ▼           ▼           ▼           ▼
                 ┌──────────┐┌──────────┐┌──────────┐┌──────────┐┌──────────┐
                 │  Intent  ││  Scope   ││   Diff   ││ Compile  ││   Test   │
                 │  Gate    ││  Gate    ││  Gate    ││  Gate    ││  Gate    │
                 └──────────┘└──────────┘└──────────┘└──────────┘└──────────┘
```

## Gates

| Gate | What it checks | Blocks when |
|------|---------------|-------------|
| **intent** | Uroboro has a `dec` entry matching the action's scope | No logged intent within the time window |
| **scope** | Target path is in `allowed_paths` and not in `denied_paths` | Path outside policy boundary |
| **diff** | Working tree changes classified by category | Self-modification detected, or disallowed interface changes |
| **compile** | `cargo check` or `cargo build` passes | Compilation fails |
| **test** | `cargo test` passes | Tests fail |

Gates run in order. Pipeline short-circuits on first failure.

### Diff change categories

The diff gate classifies every changed file:

- **Cosmetic** — whitespace, comments only
- **Implementation** — function bodies, logic changes
- **Interface** — `pub fn`, `struct`, `enum` signature changes
- **Infrastructure** — `Cargo.toml`, build scripts
- **SelfModification** — changes to paths in `self_modification_paths` (highest severity, always blocked)

## Usage

```bash
# Check an action against policy (dry run)
intent-gate check --config config/factorio.toml --action "modify mod/control.lua"

# Check with intent validation
intent-gate check --config config/factorio.toml \
  --action "modify mod/control.lua" \
  --intents intents.json

# JSON output for programmatic consumption
intent-gate check --config config/factorio.toml \
  --action "modify mod/control.lua" \
  --output json

# Append events to JSONL for doggowoof monitoring
intent-gate check --config config/factorio.toml \
  --action "modify mod/control.lua" \
  --event-log /var/log/intent-gate/events.jsonl

# Run gated execution (snapshot → validate → execute or rollback)
intent-gate run --config config/factorio.toml \
  --action "modify mod/control.lua" \
  --command "cargo build --release"

# Generate metrics report from bridge logs
intent-gate report --logs ./logs/ --output report.md

# Validate uroboro intent for a git diff range
intent-gate validate-intent \
  --diff HEAD~1..HEAD \
  --uroboro-project doug-nauvis \
  --intents intents.json
```

### Exit codes

| Code | Meaning |
|------|---------|
| 0 | Success / all gates passed |
| 1 | Error (config, IO, pipeline crash) |
| 2 | Gate denied (policy violation) |
| 3 | Command failed (gates passed but execution failed) |

## Policy configuration

Policies are TOML files defining what an agent is allowed to do.

```toml
[project]
name = "claude-in-factorio"
uroboro_project = "doug-nauvis"
description = "Policy for claude-in-factorio autonomous agent"

[policy]
allowed_paths = ["mod/**/*.lua", "bridge/**/*.py"]
allowed_operations = ["create", "modify", "delete"]
denied_paths = ["factorioctl/**/*", "Cargo.toml", "Cargo.lock"]

[gates]
required = ["intent", "scope", "diff", "compile", "test"]
intent_window_secs = 300
diff_base = "HEAD"
self_modification_paths = ["factorioctl/**/*", "Cargo.toml", "Cargo.lock"]
allow_interface_changes = false
```

`denied_paths` takes precedence over `allowed_paths`. Paths use glob syntax.

The `self_modification_paths` field defines the self-modification boundary — the whole reason this project exists. In the Factorio policy, `factorioctl/**/*` covers the agent's own toolchain binary.

## Doggowoof integration

intent-gate emits structured JSONL events that [doggowoof](https://github.com/QRY91/doggowoof)'s Deep Bore tailer can watch. Use `--event-log <path>` to enable.

Each line is a self-contained JSON object matching doggowoof's alert schema:

```json
{
  "alert_type": "policy_violation",
  "severity": "high",
  "title": "Action blocked: modify factorioctl/src/client/lua.rs",
  "description": "1 gate(s) evaluated for '...' against policy 'claude-in-factorio'",
  "evidence": {
    "action": "modify factorioctl/src/client/lua.rs",
    "policy": "claude-in-factorio",
    "gates": [
      {"gate": "scope", "passed": false, "detail": "path '...' is not in allowed paths"}
    ],
    "blocked_by": "scope",
    "blocked_reason": "path '...' is not in allowed paths"
  },
  "confidence": 1.0,
  "source_filter": "intent-gate",
  "created_at": "2026-02-25T11:10:19Z"
}
```

### Event types

| Type | Severity | When |
|------|----------|------|
| `gate_pass` | low | All gates passed, action allowed |
| `gate_fail` | medium | A gate failed (compile, test, intent) |
| `policy_violation` | high | Scope gate blocked a denied path |
| `self_modification_blocked` | critical | Diff gate caught self-modification |
| `pipeline_error` | high | Pipeline crashed (config issue, IO error) |

intent-gate is the gate. doggowoof is the alarm. Together they form layered defense:

```
intent-gate ── pre-action gate (allow/deny) ──► doggowoof ── runtime watch (alert) ──► operator
```

## Transactional execution

The `run` subcommand wraps execution in a git snapshot:

1. Create snapshot branch from current HEAD (captures dirty working tree)
2. Run gate pipeline
3. If any gate fails → rollback to snapshot, exit 2
4. If all gates pass → execute command
5. If command succeeds → clean up snapshot branch
6. If command fails → rollback to snapshot, exit 3

No partial states. Every failure path restores the working tree.

## Building

```bash
cargo build
cargo test      # 95 tests (87 unit + 8 integration)
cargo clippy    # zero warnings
```

Requires Rust stable (edition 2024) and git.

## Project structure

```
src/
├── main.rs          CLI entry point (clap subcommands)
├── lib.rs           Action type, module re-exports
├── config.rs        PolicyConfig, TOML loading, validation
├── events.rs        JSONL event emission (doggowoof integration)
├── intent.rs        Uroboro intent types, IntentStore trait
├── snapshot.rs      Git transactional snapshot management
├── pipeline.rs      Ordered gate execution with short-circuit
├── gates/
│   ├── mod.rs       Gate trait, GateResult, GateContext
│   ├── intent.rs    Intent-exists gate (uroboro lookup)
│   ├── scope.rs     Path scope gate (allowlist/denylist)
│   ├── diff.rs      Diff analysis gate (change classification)
│   ├── compile.rs   Compilation gate (cargo check/build)
│   └── test.rs      Test suite gate (cargo test)
├── bridge.rs        Bridge log parser (claude-in-factorio telemetry)
├── metrics.rs       Session metrics aggregation
└── report.rs        Markdown report generation
config/
├── default.toml     Permissive default policy
└── factorio.toml    Factorio policy (self-modification boundary)
tests/
└── gate_tests.rs    Integration tests (including Doug incident recreation)
```

## Related projects

- **[claude-in-factorio](https://github.com/QRY91/claude-in-factorio)** — The autonomous agent environment where Doug lives
- **[doggowoof](https://github.com/QRY91/doggowoof)** — Deep Bore monitoring and alerting (Dog watches Doug)
- **[uroboro](https://uroboro.dev)** — Decision capture MCP tool (intent trail)
