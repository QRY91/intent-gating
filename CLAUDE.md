# CLAUDE.md — Intent Gate

## What this is

A Rust-based intent-gating system for autonomous AI agents. It sits between an agent (like Doug in claude-in-factorio) and the systems that agent can modify. Before any action is applied, the agent must log intent to uroboro, and the gate validates that intent against policy before allowing execution.

The prototype uses Factorio (via claude-in-factorio) as the test environment. The architecture should scale to general RPA and autonomous coding agent use cases.

## Project context

This project exists because Doug patched his own source code — twice — while his operator was away. The fix was correct. The alignment held. But the only thing preventing "Doug removes his own rate limiter" was the model's disposition, not an engineering constraint. This project adds the engineering constraints.

Uroboro (uroboro.dev) is an existing MCP tool that captures decisions, not diffs. An entry looks like:
```
[doug-nauvis] dec  Modify player entity reference in surface preamble over filing bug and waiting — blocks all downstream tasks
[doug-nauvis] cap  ROOT CAUSE: insert_items uses surface_preamble instead of character_preamble
[doug-nauvis] fix  Aligned insert_items and extract_items to character_preamble pattern
```

Types: `dec` (decision with alternatives considered), `cap` (capture/observation), `fix` (correction), `blk` (blocker), `***` (milestone).

## Architecture

```
┌──────────────┐     uroboro MCP      ┌──────────────┐
│  AI Agent    │ ──── log intent ────► │   Uroboro    │
│  (Doug, CC)  │                       │   (record)   │
│              │     intent-gate       └──────┬───────┘
│              │ ──── propose action ──►┌─────┴────────┐
│              │                        │  Intent Gate │
│              │ ◄── allow / deny ──── │  (this proj) │
└──────────────┘                        └──────┬───────┘
                                               │
                              ┌────────────────┼────────────────┐
                              ▼                ▼                ▼
                        ┌──────────┐    ┌──────────┐    ┌──────────┐
                        │  Policy  │    │   Git    │    │ Compiler │
                        │  Engine  │    │ Snapshot │    │  Check   │
                        └──────────┘    └──────────┘    └──────────┘
```

## Key principles

1. **Intent before action.** No modification is applied without a corresponding uroboro entry explaining what and why.
2. **Binary gates.** Every check returns pass or fail. No "probably fine."
3. **Transactional execution.** Git snapshot before, rollback on failure. No partial states.
4. **Deterministic validation.** Policy checks are code, not vibes. Allowlists, not blocklists.
5. **Metrics from play.** Factorio provides measurable throughput, cost, and decision quality data. Use it.

## Technology choices

- **Rust** — Strict types, compilation as a gate, no runtime surprises. Use stable Rust, latest edition.
- **Git (libgit2 / git2-rs)** — Transactional snapshots via commits/branches. Rollback = reset.
- **Uroboro MCP** — Intent capture. The gate reads uroboro entries to validate intent exists before allowing action.
- **Factorio (claude-in-factorio)** — Test environment. The bridge logs provide cost, timing, and behavioral data.
- **TOML** — Configuration and policy files. Human-readable, Rust-native via serde.

## Crate preferences

- `clap` for CLI argument parsing
- `serde` + `serde_json` + `toml` for serialization
- `git2` for libgit2 bindings
- `tokio` for async (if needed for MCP communication)
- `reqwest` for HTTP (uroboro API calls)
- `chrono` for timestamps
- `thiserror` for error types
- `tracing` + `tracing-subscriber` for structured logging
- `tabled` or plain stdout for report output

## Code style

- Explicit error handling. No `.unwrap()` in library code. `?` propagation with context.
- Types for domain concepts. `struct IntentId(String)`, not bare strings.
- Tests for every gate. Each gate is a pure function: input → pass/fail. Test both sides.
- Comments explain *why*, not *what*. The types explain what.
- Keep modules focused. One gate per file in `src/gates/`.
- `cargo clippy` clean, `cargo fmt` applied.

## File structure

```
intent-gate/
├── CLAUDE.md              ← you are here
├── PLAN.md                ← implementation plan with phases
├── SOURCES.md             ← reading list and references
├── Cargo.toml
├── config/
│   ├── default.toml       ← default policy configuration
│   └── factorio.toml      ← factorio-specific policy (test env)
├── src/
│   ├── main.rs            ← CLI entry point
│   ├── lib.rs             ← library root, re-exports
│   ├── config.rs          ← policy config loading
│   ├── intent.rs          ← uroboro intent types and validation
│   ├── snapshot.rs        ← git transactional snapshot management
│   ├── gates/
│   │   ├── mod.rs         ← Gate trait, GateResult enum, gate pipeline
│   │   ├── intent.rs      ← intent-exists gate (uroboro lookup)
│   │   ├── scope.rs       ← file/path scope gate (allowlist check)
│   │   ├── compile.rs     ← compilation gate (cargo build proxy)
│   │   ├── diff.rs        ← diff analysis gate (semantic change detection)
│   │   └── test.rs        ← test suite gate (cargo test proxy)
│   ├── pipeline.rs        ← ordered gate execution with short-circuit
│   ├── metrics.rs         ← telemetry collection and aggregation
│   ├── report.rs          ← report generation from metrics
│   └── bridge.rs          ← bridge log parser for factorio telemetry
├── tests/
│   ├── gate_tests.rs      ← integration tests for gate pipeline
│   ├── snapshot_tests.rs  ← git snapshot create/rollback tests
│   └── fixtures/          ← test data (sample uroboro entries, diffs, policies)
└── docs/
    └── architecture.md    ← detailed architecture notes
```

## Commands

```bash
# Check an action against policy (dry run)
intent-gate check --config config/factorio.toml --action "modify src/client/lua.rs"

# Run gated execution (snapshot → validate → apply or rollback)
intent-gate run --config config/factorio.toml --command "cargo build --release"

# Generate metrics report from bridge logs
intent-gate report --logs ./logs/ --output report.md

# Validate that uroboro has a matching intent for a given diff
intent-gate validate-intent --diff HEAD~1..HEAD --uroboro-project doug-nauvis
```

## What "done" looks like for v0.1

1. Policy config loads from TOML, defines allowed paths, allowed operations, required gate sequence.
2. Git snapshot creates a branch before any gated action, rolls back on gate failure.
3. Intent gate queries uroboro (or reads from a local JSON fixture) and confirms a `dec` entry exists matching the proposed action's scope.
4. Scope gate checks modified files against the allowlist.
5. Compile gate runs `cargo build` (or `cargo check`) and returns pass/fail.
6. Pipeline runs gates in order, short-circuits on first failure, logs results.
7. Bridge log parser extracts cost, timing, and turn count from claude-in-factorio logs.
8. Report generator produces a markdown summary of gated actions, pass/fail rates, and bridge metrics.

## What "done" looks like for v0.2

1. MCP integration — intent-gate itself exposes an MCP interface so agents can propose actions through it.
2. Real-time uroboro queries (not just fixture files).
3. Diff analysis gate that flags semantic changes (not just "file was touched" but "function signature changed").
4. Factorio-specific metrics: items/minute throughput correlated with agent decision quality.
5. Dashboard or structured JSON output for integration with doggowoof monitoring.
