use std::path::{Path, PathBuf};
use std::process;

use clap::{Parser, Subcommand};
use tracing::{error, info};

use intent_gate::Action;
use intent_gate::config::{GateName, PolicyConfig};
use intent_gate::events::{self, GateEvent};
use intent_gate::gates::GateContext;
use intent_gate::gates::compile::CompileGate;
use intent_gate::gates::diff::DiffGate;
use intent_gate::gates::intent::IntentGate;
use intent_gate::gates::scope::ScopeGate;
use intent_gate::gates::test::TestGate;
use intent_gate::intent::{FileIntentStore, IntentStore as _};
use intent_gate::pipeline::Pipeline;
use intent_gate::snapshot::SnapshotManager;

#[derive(Parser)]
#[command(
    name = "intent-gate",
    version,
    about = "Gate autonomous AI agent actions through policy checks"
)]
struct Cli {
    /// Enable verbose logging output
    #[arg(long, short, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Check an action against policy (dry run)
    Check {
        /// Path to policy config file
        #[arg(long)]
        config: PathBuf,

        /// Action to check (e.g. "modify src/client/lua.rs")
        #[arg(long)]
        action: Option<String>,

        /// Path to intent entries JSON file (for intent gate)
        #[arg(long)]
        intents: Option<PathBuf>,

        /// Output format: "human" (default) or "json"
        #[arg(long, default_value = "human")]
        output: String,

        /// Path to append JSONL events for doggowoof integration
        #[arg(long)]
        event_log: Option<PathBuf>,
    },

    /// Run gated execution (snapshot, validate, apply or rollback)
    Run {
        /// Path to policy config file
        #[arg(long)]
        config: PathBuf,

        /// Action being performed (e.g. "modify src/client/lua.rs")
        #[arg(long)]
        action: String,

        /// Command to execute under gate
        #[arg(long)]
        command: String,

        /// Path to intent entries JSON file (for intent gate)
        #[arg(long)]
        intents: Option<PathBuf>,

        /// Output format: "human" (default) or "json"
        #[arg(long, default_value = "human")]
        output: String,

        /// Path to append JSONL events for doggowoof integration
        #[arg(long)]
        event_log: Option<PathBuf>,
    },

    /// Generate metrics report from bridge logs
    Report {
        /// Directory containing bridge log files
        #[arg(long)]
        logs: PathBuf,

        /// Output file path for the report
        #[arg(long, default_value = "report.md")]
        output: PathBuf,
    },

    /// Validate that uroboro has a matching intent for a given diff
    ValidateIntent {
        /// Git diff range (e.g. HEAD~1..HEAD)
        #[arg(long)]
        diff: String,

        /// Uroboro project name to query
        #[arg(long)]
        uroboro_project: String,

        /// Path to intent entries JSON file
        #[arg(long)]
        intents: PathBuf,

        /// Intent time window in seconds
        #[arg(long, default_value = "300")]
        window: u64,
    },
}

fn init_tracing(verbose: bool) {
    use tracing_subscriber::EnvFilter;

    let filter = if verbose {
        EnvFilter::new("intent_gate=debug")
    } else {
        EnvFilter::new("intent_gate=info")
    };

    tracing_subscriber::fmt().with_env_filter(filter).init();
}

fn main() {
    let cli = Cli::parse();
    init_tracing(cli.verbose);

    let result = match cli.command {
        Commands::Check {
            config,
            action,
            intents,
            output,
            event_log,
        } => cmd_check(
            &config,
            action.as_deref(),
            intents.as_deref(),
            &output,
            event_log.as_deref(),
        ),
        Commands::Run {
            config,
            action,
            command,
            intents,
            output,
            event_log,
        } => cmd_run(
            &config,
            &action,
            &command,
            intents.as_deref(),
            &output,
            event_log.as_deref(),
        ),
        Commands::Report { logs, output } => cmd_report(&logs, &output),
        Commands::ValidateIntent {
            diff,
            uroboro_project,
            intents,
            window,
        } => cmd_validate_intent(&diff, &uroboro_project, &intents, window),
    };

    if let Err(e) = result {
        error!("{e}");
        let mut source = e.source();
        while let Some(cause) = source {
            error!("  caused by: {cause}");
            source = std::error::Error::source(cause);
        }
        process::exit(1);
    }
}

fn cmd_check(
    config_path: &Path,
    action: Option<&str>,
    intents_path: Option<&Path>,
    output_format: &str,
    event_log_path: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let policy_config = PolicyConfig::load(config_path)?;
    info!("loaded policy: {}", policy_config.project.name);

    let json_mode = output_format == "json";

    if !json_mode {
        println!("{policy_config}");
    }

    if let Some(action_str) = action {
        let action = Action::parse(action_str)?;
        let now = chrono::Utc::now();

        if !json_mode {
            println!("\nAction: {action}");
        }

        let pipeline = build_pipeline(&policy_config, intents_path)?;
        let context = GateContext {
            action,
            policy: policy_config.policy,
            working_dir: std::env::current_dir()?,
            timestamp: now,
        };

        let result = pipeline.run(&context)?;

        let event = GateEvent::from_pipeline(
            &result,
            action_str,
            &policy_config.project.name,
            now,
        );

        if json_mode {
            println!("{}", event.to_json_line()?);
        } else {
            println!("\n{result}");
        }

        if let Some(log_path) = event_log_path {
            events::append_event(log_path, &event)?;
            info!("event appended to {}", log_path.display());
        }

        if !result.is_pass() {
            process::exit(2);
        }
    }

    Ok(())
}

fn build_pipeline(
    config: &PolicyConfig,
    intents_path: Option<&Path>,
) -> Result<Pipeline, Box<dyn std::error::Error>> {
    let mut pipeline = Pipeline::new();
    for gate_name in &config.gates.required {
        match gate_name {
            GateName::Intent => {
                if let Some(path) = intents_path {
                    let store = FileIntentStore::load(path)?;
                    pipeline.add_gate(Box::new(IntentGate::new(
                        Box::new(store),
                        config.project.uroboro_project.clone(),
                        config.gates.intent_window_secs,
                    )));
                } else {
                    info!("intent gate required but no --intents file provided, skipping");
                }
            }
            GateName::Scope => pipeline.add_gate(Box::new(ScopeGate)),
            GateName::Diff => {
                pipeline.add_gate(Box::new(DiffGate::new(
                    config.gates.diff_base.clone(),
                    config.gates.self_modification_paths.clone(),
                    config.gates.allow_interface_changes,
                )));
            }
            GateName::Compile => {
                pipeline.add_gate(Box::new(CompileGate::new(
                    config.gates.compile_mode.clone(),
                    config.gates.timeout_secs,
                )));
            }
            GateName::Test => {
                pipeline.add_gate(Box::new(TestGate::new(
                    config.gates.timeout_secs,
                    config.gates.test_filter.clone(),
                )));
            }
        }
    }
    Ok(pipeline)
}

fn cmd_run(
    config_path: &Path,
    action_str: &str,
    command: &str,
    intents_path: Option<&Path>,
    output_format: &str,
    event_log_path: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let policy_config = PolicyConfig::load(config_path)?;
    info!("loaded policy: {}", policy_config.project.name);

    let json_mode = output_format == "json";
    let action = Action::parse(action_str)?;
    let working_dir = std::env::current_dir()?;
    let now = chrono::Utc::now();

    // Create snapshot before doing anything
    let snapshot_mgr = SnapshotManager::open(&working_dir)?;
    let snapshot_id = snapshot_mgr.create()?;
    if !json_mode {
        println!("Snapshot created: {snapshot_id}");
    }

    // Run gate pipeline
    let pipeline = build_pipeline(&policy_config, intents_path)?;
    let context = GateContext {
        action,
        policy: policy_config.policy,
        working_dir: working_dir.clone(),
        timestamp: now,
    };

    let result = pipeline.run(&context)?;

    let event = GateEvent::from_pipeline(
        &result,
        action_str,
        &policy_config.project.name,
        now,
    );

    if json_mode {
        println!("{}", event.to_json_line()?);
    } else {
        println!("\n{result}");
    }

    if let Some(log_path) = event_log_path {
        events::append_event(log_path, &event)?;
        info!("event appended to {}", log_path.display());
    }

    if !result.is_pass() {
        if !json_mode {
            println!("\nGate failed. Rolling back...");
        }
        snapshot_mgr.rollback(&snapshot_id)?;
        if !json_mode {
            println!("Rolled back to snapshot.");
        }
        process::exit(2);
    }

    // Gates passed — execute the command
    info!("all gates passed, executing: {command}");
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(&working_dir)
        .status()?;

    if status.success() {
        if !json_mode {
            println!("\nCommand succeeded. Cleaning up snapshot.");
        }
        snapshot_mgr.commit(&snapshot_id)?;
    } else {
        if !json_mode {
            println!("\nCommand failed (exit {}). Rolling back...", status);
        }
        snapshot_mgr.rollback(&snapshot_id)?;
        if !json_mode {
            println!("Rolled back to snapshot.");
        }
        process::exit(3);
    }

    Ok(())
}

fn cmd_report(logs_dir: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use intent_gate::bridge;
    use intent_gate::metrics;
    use intent_gate::report;

    // Find all .log files in the directory
    let mut log_files: Vec<std::path::PathBuf> = std::fs::read_dir(logs_dir)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "log") {
                Some(path)
            } else {
                None
            }
        })
        .collect();
    log_files.sort();

    if log_files.is_empty() {
        return Err(format!("no .log files found in {}", logs_dir.display()).into());
    }

    info!("found {} log file(s) in {}", log_files.len(), logs_dir.display());

    let mut full_report = String::new();

    for log_path in &log_files {
        let filename = log_path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        info!("parsing {filename}");

        match bridge::parse_file(log_path) {
            Ok(log) => {
                let session_metrics = metrics::compute(&log);
                let markdown = report::generate_markdown(&session_metrics);
                if !full_report.is_empty() {
                    full_report.push_str("\n---\n\n");
                }
                full_report.push_str(&format!("<!-- source: {filename} -->\n"));
                full_report.push_str(&markdown);
            }
            Err(e) => {
                error!("failed to parse {filename}: {e}");
            }
        }
    }

    std::fs::write(output, &full_report)?;
    println!("Report written to {}", output.display());
    Ok(())
}

fn cmd_validate_intent(
    diff_range: &str,
    uroboro_project: &str,
    intents_path: &Path,
    window_secs: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let store = FileIntentStore::load(intents_path)?;
    info!("loaded {} intent entries", "fixture");

    // Get changed files from the diff range
    let working_dir = std::env::current_dir()?;
    let output = std::process::Command::new("git")
        .args(["diff", "--name-only", diff_range])
        .current_dir(&working_dir)
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git diff failed: {stderr}").into());
    }

    let files: Vec<&str> = std::str::from_utf8(&output.stdout)?
        .lines()
        .filter(|l| !l.is_empty())
        .collect();

    if files.is_empty() {
        println!("No files changed in {diff_range}");
        return Ok(());
    }

    println!(
        "Validating intent for {} file(s) in {diff_range}:",
        files.len()
    );

    let now = chrono::Utc::now();
    let window = chrono::Duration::seconds(window_secs as i64);
    let mut all_valid = true;

    for file in &files {
        let matching = store.find_matching(uroboro_project, file, now, window)?;
        match matching {
            Some(entry) => {
                println!("  [OK] {file} — '{}'", entry.content);
            }
            None => {
                println!("  [MISSING] {file} — no matching intent (dec) found");
                all_valid = false;
            }
        }
    }

    if all_valid {
        println!("\nAll files have matching intent.");
    } else {
        println!("\nSome files lack intent. Log decisions before proceeding.");
        process::exit(2);
    }

    Ok(())
}
