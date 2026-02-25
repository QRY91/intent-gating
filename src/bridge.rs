//! Bridge log parser for claude-in-factorio telemetry.
//!
//! Parses the structured text log format produced by the claude-in-factorio bridge.
//! Extracts per-task metrics (cost, turns, duration, tool calls) and session-level
//! metadata (agents, task count, timestamps).

use std::collections::HashMap;
use std::path::Path;

use regex::Regex;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum BridgeError {
    #[error("failed to read log file '{path}'")]
    ReadError {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse log: {message}")]
    ParseError { message: String },
}

/// Metadata about the bridge session extracted from the log header.
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub agents: Vec<String>,
    pub start_time: Option<String>,
    pub total_planned_tasks: Option<u32>,
    pub first_task: Option<String>,
}

/// A single tool invocation extracted from the log.
#[derive(Debug, Clone)]
pub struct ToolCall {
    pub timestamp: String,
    pub name: String,
}

/// Metrics for a single execution block (Spawning → done).
#[derive(Debug, Clone)]
pub struct TaskEntry {
    pub name: String,
    pub index: u32,
    pub total: u32,
    pub agent: String,
    pub spawn_type: SpawnType,
    pub tool_calls: Vec<ToolCall>,
    pub text_count: u32,
    pub completion: Option<TaskCompletion>,
    /// Spawn timestamp in HH:MM:SS format, used for duration matching.
    pub spawn_time: Option<String>,
}

/// How the claude session was started for this task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnType {
    NewSession,
    Resume(String),
}

/// The "done:" line parsed into structured fields.
#[derive(Debug, Clone)]
pub struct TaskCompletion {
    pub cost_usd: f64,
    pub turns: u32,
    pub duration_secs: f64,
    pub timestamp: String,
}

/// Full parsed bridge log.
#[derive(Debug, Clone)]
pub struct BridgeLog {
    pub session: SessionInfo,
    pub tasks: Vec<TaskEntry>,
}

/// Parse a bridge log file from disk.
pub fn parse_file(path: &Path) -> Result<BridgeLog, BridgeError> {
    let content = std::fs::read_to_string(path).map_err(|e| BridgeError::ReadError {
        path: path.display().to_string(),
        source: e,
    })?;
    parse_log(&content)
}

/// Parse bridge log content from a string.
pub fn parse_log(content: &str) -> Result<BridgeLog, BridgeError> {
    let session = parse_session_info(content)?;
    let tasks = parse_tasks(content)?;
    Ok(BridgeLog { session, tasks })
}

fn parse_session_info(content: &str) -> Result<SessionInfo, BridgeError> {
    let mut agents = Vec::new();
    let mut start_time = None;
    let mut total_planned_tasks = None;
    let mut first_task = None;

    let agent_re =
        Regex::new(r"Registered agent:\s+(\S+)").expect("valid regex");
    let chain_re =
        Regex::new(r"\[(\d+:\d+:\d+)\] Chain: \S+ — (\d+) tasks, starting at #\d+ \(([^)]+)\)")
            .expect("valid regex");
    let timestamp_re =
        Regex::new(r"\[(\d+:\d+:\d+)\]").expect("valid regex");

    for line in content.lines() {
        if let Some(caps) = agent_re.captures(line) {
            agents.push(caps[1].to_string());
        }
        if let Some(caps) = chain_re.captures(line) {
            if start_time.is_none() {
                start_time = Some(caps[1].to_string());
            }
            total_planned_tasks = Some(caps[2].parse::<u32>().unwrap_or(0));
            first_task = Some(caps[3].to_string());
        }
        // For supervisor mode: capture first timestamp as start_time if no chain header
        if start_time.is_none()
            && let Some(caps) = timestamp_re.captures(line)
        {
            start_time = Some(caps[1].to_string());
        }
    }

    Ok(SessionInfo {
        agents,
        start_time,
        total_planned_tasks,
        first_task,
    })
}

/// Convert HH:MM:SS timestamp to total seconds for duration matching.
fn timestamp_to_secs(ts: &str) -> Option<u64> {
    let parts: Vec<&str> = ts.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: u64 = parts[0].parse().ok()?;
    let m: u64 = parts[1].parse().ok()?;
    let s: u64 = parts[2].parse().ok()?;
    Some(h * 3600 + m * 60 + s)
}

/// Truncate a string to at most `max` characters, appending "..." if truncated.
/// Respects UTF-8 char boundaries (em-dashes, etc. are multi-byte).
fn truncate_name(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max).collect();
        format!("{truncated}...")
    }
}

fn parse_tasks(content: &str) -> Result<Vec<TaskEntry>, BridgeError> {
    // Regexes for chain-mode structural lines
    let chain_header_re = Regex::new(
        r"\[(\d+:\d+:\d+)\] Chain: \S+ — (\d+) tasks, starting at #\d+ \(([^)]+)\)",
    )
    .expect("valid regex");
    let dispatch_re = Regex::new(
        r"\[(\d+:\d+:\d+)\] Chain: dispatching '([^']+)' \((\d+)/(\d+)\)",
    )
    .expect("valid regex");

    // Routing line: [source -> target] message (covers chain, system, heartbeat, agent routing)
    let routing_re =
        Regex::new(r"^\[(\S+) -> (\S+)\] (.+)").expect("valid regex");

    // Execution block markers
    let spawn_new_re = Regex::new(r"\[(\d+:\d+:\d+)\] Spawning claude \(new session\)")
        .expect("valid regex");
    let spawn_resume_re =
        Regex::new(r"\[(\d+:\d+:\d+)\] Spawning claude \(resume (\S+)\.\.\.\)")
            .expect("valid regex");
    let done_re = Regex::new(
        r"\[(\d+:\d+:\d+)\] done: \$([0-9.]+) \| (\d+) turns \| ([0-9.]+)s",
    )
    .expect("valid regex");

    // Content lines
    let tool_re =
        Regex::new(r"\[(\d+:\d+:\d+)\] tool: (\w+)\(").expect("valid regex");
    let text_re =
        Regex::new(r"\[(\d+:\d+:\d+)\] text:").expect("valid regex");

    // Agent detection
    let agent_re =
        Regex::new(r"Registered agent:\s+(\S+)").expect("valid regex");

    let mut tasks: Vec<TaskEntry> = Vec::new();
    let mut open_blocks: Vec<TaskEntry> = Vec::new();

    // Pending context for the next Spawning line
    let mut pending_agent = String::new();
    let mut pending_name: Option<String> = None; // from routing message
    let mut chain_name: Option<String> = None; // from chain header / dispatch (takes priority)
    let mut chain_index: u32 = 0;
    let mut chain_total: u32 = 0;
    let mut task_counter: u32 = 0;
    let mut default_agent = String::new();

    for line in content.lines() {
        // Detect first agent for fallback attribution
        if let Some(caps) = agent_re.captures(line)
            && default_agent.is_empty()
        {
            default_agent = caps[1].to_string();
        }

        // Chain header — sets canonical first task name + total
        if let Some(caps) = chain_header_re.captures(line) {
            chain_total = caps[2].parse().unwrap_or(0);
            chain_name = Some(caps[3].to_string());
            chain_index = 1;
            pending_agent = default_agent.clone();
            continue;
        }

        // Chain dispatch — sets canonical task name + index/total
        if let Some(caps) = dispatch_re.captures(line) {
            chain_name = Some(caps[2].to_string());
            chain_index = caps[3].parse().unwrap_or(0);
            chain_total = caps[4].parse().unwrap_or(0);
            pending_agent = default_agent.clone();
            continue;
        }

        // Routing line — sets pending agent and fallback task name
        if let Some(caps) = routing_re.captures(line) {
            pending_agent = caps[2].to_string();
            pending_name = Some(truncate_name(caps[3].trim(), 80));
            continue;
        }

        // Spawning — opens a new execution block
        if let Some(caps) = spawn_new_re.captures(line) {
            task_counter += 1;
            let name = chain_name
                .take()
                .or_else(|| pending_name.take())
                .unwrap_or_else(|| format!("task-{task_counter}"));
            let agent = if pending_agent.is_empty() {
                default_agent.clone()
            } else {
                pending_agent.clone()
            };
            let (index, total) = if chain_total > 0 {
                (chain_index, chain_total)
            } else {
                (task_counter, 0)
            };
            open_blocks.push(TaskEntry {
                name,
                index,
                total,
                agent,
                spawn_type: SpawnType::NewSession,
                tool_calls: Vec::new(),
                text_count: 0,
                completion: None,
                spawn_time: Some(caps[1].to_string()),
            });
            continue;
        }
        if let Some(caps) = spawn_resume_re.captures(line) {
            task_counter += 1;
            let name = chain_name
                .take()
                .or_else(|| pending_name.take())
                .unwrap_or_else(|| format!("task-{task_counter}"));
            let agent = if pending_agent.is_empty() {
                default_agent.clone()
            } else {
                pending_agent.clone()
            };
            let (index, total) = if chain_total > 0 {
                (chain_index, chain_total)
            } else {
                (task_counter, 0)
            };
            open_blocks.push(TaskEntry {
                name,
                index,
                total,
                agent,
                spawn_type: SpawnType::Resume(caps[2].to_string()),
                tool_calls: Vec::new(),
                text_count: 0,
                completion: None,
                spawn_time: Some(caps[1].to_string()),
            });
            continue;
        }

        // done: — close the matching open block via duration back-calculation
        if let Some(caps) = done_re.captures(line) {
            let completion = TaskCompletion {
                timestamp: caps[1].to_string(),
                cost_usd: caps[2].parse().unwrap_or(0.0),
                turns: caps[3].parse().unwrap_or(0),
                duration_secs: caps[4].parse().unwrap_or(0.0),
            };

            if !open_blocks.is_empty() {
                let block_idx = find_matching_block(&open_blocks, &completion);
                open_blocks[block_idx].completion = Some(completion);
                let finished = open_blocks.remove(block_idx);
                tasks.push(finished);
            }
            continue;
        }

        // Tool call — attribute to most recently opened block
        if let Some(caps) = tool_re.captures(line) {
            if let Some(block) = open_blocks.last_mut() {
                block.tool_calls.push(ToolCall {
                    timestamp: caps[1].to_string(),
                    name: caps[2].to_string(),
                });
            }
            continue;
        }

        // Text line — attribute to most recently opened block
        if text_re.is_match(line)
            && let Some(block) = open_blocks.last_mut()
        {
            block.text_count += 1;
        }
    }

    // Push remaining open blocks as incomplete tasks
    for block in open_blocks {
        tasks.push(block);
    }

    // Sort by spawn time for chronological order
    tasks.sort_by(|a, b| a.spawn_time.cmp(&b.spawn_time));

    Ok(tasks)
}

/// Find the open block that best matches a done: line using duration back-calculation.
///
/// If there's only one open block, return it. Otherwise, compute the estimated start
/// time from done_timestamp - duration and find the block whose spawn time is closest.
fn find_matching_block(open_blocks: &[TaskEntry], completion: &TaskCompletion) -> usize {
    if open_blocks.len() == 1 {
        return 0;
    }

    let done_secs = timestamp_to_secs(&completion.timestamp);
    let duration = completion.duration_secs as u64;

    if let Some(done_ts) = done_secs {
        let estimated_start = done_ts.saturating_sub(duration);
        let mut best_idx = 0;
        let mut best_delta = u64::MAX;

        for (i, block) in open_blocks.iter().enumerate() {
            if let Some(ref spawn_ts) = block.spawn_time
                && let Some(spawn_secs) = timestamp_to_secs(spawn_ts)
            {
                let delta = estimated_start.abs_diff(spawn_secs);
                if delta < best_delta {
                    best_delta = delta;
                    best_idx = i;
                }
            }
        }
        best_idx
    } else {
        // Fallback: close most recent (LIFO)
        open_blocks.len() - 1
    }
}

impl TaskEntry {
    /// Build a map of tool_name -> call count for this task.
    pub fn tool_distribution(&self) -> HashMap<String, u32> {
        let mut dist = HashMap::new();
        for tc in &self.tool_calls {
            *dist.entry(tc.name.clone()).or_insert(0) += 1;
        }
        dist
    }

    /// Whether this task completed (has a "done:" line).
    pub fn is_complete(&self) -> bool {
        self.completion.is_some()
    }
}

impl BridgeLog {
    /// Total cost across all completed tasks.
    pub fn total_cost(&self) -> f64 {
        self.tasks
            .iter()
            .filter_map(|t| t.completion.as_ref())
            .map(|c| c.cost_usd)
            .sum()
    }

    /// Total duration across all completed tasks.
    pub fn total_duration_secs(&self) -> f64 {
        self.tasks
            .iter()
            .filter_map(|t| t.completion.as_ref())
            .map(|c| c.duration_secs)
            .sum()
    }

    /// Total tool calls across all tasks.
    pub fn total_tool_calls(&self) -> usize {
        self.tasks.iter().map(|t| t.tool_calls.len()).sum()
    }

    /// Aggregate tool distribution across all tasks.
    pub fn tool_distribution(&self) -> HashMap<String, u32> {
        let mut dist = HashMap::new();
        for task in &self.tasks {
            for tc in &task.tool_calls {
                *dist.entry(tc.name.clone()).or_insert(0) += 1;
            }
        }
        dist
    }

    /// Count of completed tasks.
    pub fn completed_count(&self) -> usize {
        self.tasks.iter().filter(|t| t.is_complete()).count()
    }

    /// Count of incomplete tasks (no done: line).
    pub fn incomplete_count(&self) -> usize {
        self.tasks.iter().filter(|t| !t.is_complete()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL_LOG: &str = r#"Logging to /tmp/test.log
Connecting to Factorio RCON...
RCON connected!
claude-interface mod detected!
  Registered tab:   all (group chat)
  Registered agent: doug-nauvis [Nauvis]

Pre-placing characters...
  doug-nauvis -> nauvis: created
  Relay:       https://example.com

Claude-in-Factorio — multi-agent
  Agents:      doug-nauvis
  RCON:        localhost:27015

Starting agents (stagger: 3.0s)...
  [20:25:08] doug-nauvis online
  [20:25:08] Chain: doug-nauvis — 3 tasks, starting at #0 (survey-resources)

Watching for messages... (Ctrl+C to stop)

[chain -> doug-nauvis] Do a survey.
  [20:25:08] Spawning claude (new session)
  [20:25:15] tool: get_character({})
  [20:25:16] tool: find_nearest_resource({"resource_type":"iron-ore"})
  [20:25:17] tool: find_nearest_resource({"resource_type":"copper-ore"})
  [20:25:19] tool: broadcast_thought({"message":"Survey complete."})
  [20:25:27] text: Water is not a mineral resource.
  [20:25:58] done: $0.2181 | 11 turns | 48.5s

  [20:25:58] Chain: waiting 3s before next task...
  [20:26:01] Chain: dispatching 'hand-mine-bootstrap' (2/3)
[chain -> doug-nauvis] Mine stuff.
  [20:26:01] Spawning claude (resume a834186d...)
  [20:26:34] tool: mine_at({"x":42,"y":-5,"count":20})
  [20:26:45] tool: mine_at({"x":50,"y":-15,"count":20})
  [20:27:41] done: $0.3309 | 12 turns | 98.4s

  [20:27:41] Chain: waiting 3s before next task...
  [20:27:44] Chain: dispatching 'craft-basic' (3/3)
[chain -> doug-nauvis] Craft stuff.
  [20:27:44] Spawning claude (resume a834186d...)
  [20:27:50] tool: craft({"recipe":"stone-furnace","count":3})
  [20:28:00] tool: place_entity({"entity_name":"stone-furnace","x":40,"y":-10})
"#;

    #[test]
    fn parse_session_info_extracts_agents() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        assert_eq!(log.session.agents, vec!["doug-nauvis"]);
        assert_eq!(log.session.start_time.as_deref(), Some("20:25:08"));
        assert_eq!(log.session.total_planned_tasks, Some(3));
        assert_eq!(log.session.first_task.as_deref(), Some("survey-resources"));
    }

    #[test]
    fn parse_extracts_three_tasks() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        assert_eq!(log.tasks.len(), 3);
        assert_eq!(log.tasks[0].name, "survey-resources");
        assert_eq!(log.tasks[1].name, "hand-mine-bootstrap");
        assert_eq!(log.tasks[2].name, "craft-basic");
    }

    #[test]
    fn first_task_has_correct_metrics() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let task = &log.tasks[0];
        assert_eq!(task.index, 1);
        assert_eq!(task.total, 3);
        assert_eq!(task.spawn_type, SpawnType::NewSession);
        assert_eq!(task.tool_calls.len(), 4);
        assert_eq!(task.text_count, 1);
        assert!(task.is_complete());

        let comp = task.completion.as_ref().unwrap();
        assert!((comp.cost_usd - 0.2181).abs() < 0.0001);
        assert_eq!(comp.turns, 11);
        assert!((comp.duration_secs - 48.5).abs() < 0.1);
    }

    #[test]
    fn second_task_is_resume() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let task = &log.tasks[1];
        assert_eq!(task.spawn_type, SpawnType::Resume("a834186d".into()));
        assert_eq!(task.tool_calls.len(), 2);
    }

    #[test]
    fn incomplete_task_has_no_completion() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let task = &log.tasks[2];
        assert!(!task.is_complete());
        assert!(task.completion.is_none());
        assert_eq!(task.tool_calls.len(), 2);
    }

    #[test]
    fn aggregate_metrics() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        assert_eq!(log.completed_count(), 2);
        assert_eq!(log.incomplete_count(), 1);
        assert!((log.total_cost() - 0.5490).abs() < 0.001);
        assert_eq!(log.total_tool_calls(), 8);
    }

    #[test]
    fn tool_distribution() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let dist = log.tool_distribution();
        assert_eq!(dist.get("find_nearest_resource"), Some(&2));
        assert_eq!(dist.get("mine_at"), Some(&2));
        assert_eq!(dist.get("get_character"), Some(&1));
    }

    #[test]
    fn task_tool_distribution() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let dist = log.tasks[0].tool_distribution();
        assert_eq!(dist.get("find_nearest_resource"), Some(&2));
        assert_eq!(dist.get("broadcast_thought"), Some(&1));
        assert_eq!(dist.get("get_character"), Some(&1));
    }

    #[test]
    fn chain_tasks_have_spawn_times() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        assert_eq!(log.tasks[0].spawn_time.as_deref(), Some("20:25:08"));
        assert_eq!(log.tasks[1].spawn_time.as_deref(), Some("20:26:01"));
        assert_eq!(log.tasks[2].spawn_time.as_deref(), Some("20:27:44"));
    }

    // --- Supervisor mode tests ---

    const SUPERVISOR_LOG: &str = r#"Logging to /tmp/test.log
Connecting to Factorio RCON...
RCON connected!
claude-interface mod detected!
  Registered tab:   all (group chat)
  Registered agent: doug-nauvis [Nauvis]
  Registered agent: doug-supervisor [Doug-supervisor]

Pre-placing characters...
  doug-nauvis -> nauvis: created
  doug-supervisor -> no character (supervisor)
  Relay:       https://example.com

Claude-in-Factorio — multi-agent
  Agents:      doug-nauvis, doug-supervisor
  RCON:        localhost:27015

Starting agents (stagger: 3.0s)...
  [13:23:52] doug-nauvis online
  [13:23:55] doug-supervisor online [supervisor]
  [13:23:55] Supervisor active — static task chains disabled
  [13:23:55] Supervisor heartbeat: every 90s (idle=5)

Watching for messages... (Ctrl+C to stop)

[system -> doug-supervisor] Begin operations. Survey workers and dispatch first task.
  [13:24:05] Spawning claude (new session)
  [13:24:09] tool: list_agents({})
  [13:24:10] tool: get_agent_activity({"lines":50})
  [13:24:15] tool: render_map({"x":5,"y":0,"radius":20})
  [13:24:25] tool: find_nearest_resource({"resource_type":"iron-ore"})
  [13:24:25] tool: find_nearest_resource({"resource_type":"coal"})
  [13:25:34] tool: broadcast_thought({"message":"Dispatching Phase 1."})
  [13:25:41] tool: send_agent_message({"target_agent":"doug-nauvis","message":"PHASE 1 BOOTSTRAP"})
[doug-supervisor -> doug-nauvis] PHASE 1 BOOTSTRAP — mine resources and build furnaces.
  [13:25:42] Spawning claude (new session)
  [13:25:45] tool: get_inventory({})
  [13:25:51] tool: walk_to({"x":31,"y":-10})
  [13:25:58] tool: mine_at({"x":31,"y":-10,"count":15})
  [13:26:01] tool: walk_to({"x":45,"y":-25})
  [13:26:05] tool: mine_at({"x":45,"y":-25,"count":50})
  [13:26:29] tool: mine_at({"x":70,"y":-22,"count":30})
  [13:26:33] tool: craft({"recipe":"stone-furnace","count":3})
  [13:26:42] tool: walk_to({"x":40,"y":-24})
  [13:26:45] done: $0.0813 | 16 turns | 63.0s
  [13:26:46] text: STATUS: Phase 1 dispatched.
  [13:26:46] done: $0.5322 | 22 turns | 160.4s
[doug-supervisor -> doug-nauvis] Check inventory.
  [13:26:46] Spawning claude (resume 9cc757b3...)
  [13:26:48] tool: get_inventory({})
  [13:26:50] text: Inventory report.
  [13:26:50] done: $0.0358 | 2 turns | 3.9s
[heartbeat -> doug-supervisor] Heartbeat #1: check progress.
  [13:28:16] Spawning claude (resume 2ce4b783...)
  [13:28:20] tool: get_agent_activity({"agent":"doug-nauvis","lines":80})
  [13:28:21] tool: get_entities({"x":5,"y":0,"radius":80})
  [13:28:33] tool: render_map({"x":40,"y":-22,"radius":25})
  [13:29:20] text: Heartbeat 1 status.
  [13:29:20] done: $0.3972 | 8 turns | 62.8s
[heartbeat -> doug-supervisor] Heartbeat #2: check progress.
  [13:30:50] Spawning claude (resume 2ce4b783...)
  [13:30:55] tool: get_agent_activity({"agent":"doug-nauvis","lines":100})
  [13:31:11] tool: render_map({"x":42,"y":-24,"radius":12})
  [13:31:37] tool: send_agent_message({"target_agent":"doug-nauvis","message":"CORRECTIVE DISPATCH"})
[doug-supervisor -> doug-nauvis] CORRECTIVE DISPATCH — place furnaces.
  [13:31:38] Spawning claude (resume 9cc757b3...)
  [13:31:43] tool: place_entity({"entity_name":"stone-furnace","x":38,"y":-24})
  [13:31:46] tool: place_entity({"entity_name":"stone-furnace","x":38,"y":-22})
  [13:31:53] tool: insert_items({"unit_number":15,"item":"coal","count":7})
  [13:31:54] tool: insert_items({"unit_number":16,"item":"coal","count":7})
  [13:32:03] text: Supervisor heartbeat 2 status.
  [13:32:03] done: $0.4368 | 6 turns | 71.9s
  [13:32:04] tool: extract_items({"unit_number":15,"item":"iron-plate","count":12})
  [13:32:09] tool: get_inventory({})
  [13:32:26] done: $0.1085 | 16 turns | 47.5s
[heartbeat -> doug-supervisor] Heartbeat #3: verify furnaces.
  [13:33:33] Spawning claude (resume 2ce4b783...)
  [13:33:39] tool: get_agent_activity({"agent":"doug-nauvis","lines":100})
  [13:33:40] tool: get_entities({"x":38,"y":-22,"radius":6})
  [13:34:59] done: $0.4649 | 6 turns | 84.9s
"#;

    #[test]
    fn supervisor_session_info() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        assert_eq!(log.session.agents, vec!["doug-nauvis", "doug-supervisor"]);
        assert_eq!(log.session.start_time.as_deref(), Some("13:23:52"));
        // No chain header in supervisor mode
        assert_eq!(log.session.total_planned_tasks, None);
        assert_eq!(log.session.first_task, None);
    }

    #[test]
    fn supervisor_extracts_all_blocks() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        // 7 execution blocks: supervisor survey, worker bootstrap, worker inventory,
        // heartbeat 1, heartbeat 2, worker corrective, heartbeat 3
        assert_eq!(log.tasks.len(), 7);
    }

    #[test]
    fn supervisor_first_block_is_survey() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        let task = &log.tasks[0];
        assert_eq!(task.agent, "doug-supervisor");
        assert_eq!(task.spawn_type, SpawnType::NewSession);
        assert!(task.name.starts_with("Begin operations"));
        assert!(task.is_complete());
        let comp = task.completion.as_ref().unwrap();
        assert!((comp.cost_usd - 0.5322).abs() < 0.001);
        assert_eq!(comp.turns, 22);
    }

    #[test]
    fn supervisor_worker_bootstrap_block() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        let task = &log.tasks[1];
        assert_eq!(task.agent, "doug-nauvis");
        assert_eq!(task.spawn_type, SpawnType::NewSession);
        assert!(task.name.starts_with("PHASE 1 BOOTSTRAP"));
        assert!(task.is_complete());
        let comp = task.completion.as_ref().unwrap();
        assert!((comp.cost_usd - 0.0813).abs() < 0.001);
        assert_eq!(comp.turns, 16);
    }

    #[test]
    fn supervisor_interleaved_done_matching() {
        // Heartbeat 2 (supervisor) and corrective dispatch (worker) interleave:
        // - Supervisor spawns at 13:30:50, done at 13:32:03 (71.9s)
        // - Worker spawns at 13:31:38, done at 13:32:26 (47.5s)
        // Duration back-calculation should match them correctly.
        let log = parse_log(SUPERVISOR_LOG).unwrap();

        // Find heartbeat 2 task (supervisor)
        let hb2 = log.tasks.iter().find(|t| t.name.starts_with("Heartbeat #2"))
            .expect("heartbeat 2 task");
        assert_eq!(hb2.agent, "doug-supervisor");
        let comp = hb2.completion.as_ref().unwrap();
        assert!((comp.cost_usd - 0.4368).abs() < 0.001);
        assert!((comp.duration_secs - 71.9).abs() < 0.1);

        // Find corrective dispatch task (worker)
        let corr = log.tasks.iter().find(|t| t.name.starts_with("CORRECTIVE"))
            .expect("corrective dispatch task");
        assert_eq!(corr.agent, "doug-nauvis");
        let comp = corr.completion.as_ref().unwrap();
        assert!((comp.cost_usd - 0.1085).abs() < 0.001);
        assert!((comp.duration_secs - 47.5).abs() < 0.1);
    }

    #[test]
    fn supervisor_heartbeat_is_resume() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        let hb1 = log.tasks.iter().find(|t| t.name.starts_with("Heartbeat #1"))
            .expect("heartbeat 1 task");
        assert_eq!(hb1.spawn_type, SpawnType::Resume("2ce4b783".into()));
        assert_eq!(hb1.agent, "doug-supervisor");
    }

    #[test]
    fn supervisor_aggregate_metrics() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        assert_eq!(log.completed_count(), 7);
        assert_eq!(log.incomplete_count(), 0);
        // Total cost: 0.5322 + 0.0813 + 0.0358 + 0.3972 + 0.4368 + 0.1085 + 0.4649
        let expected_cost = 0.5322 + 0.0813 + 0.0358 + 0.3972 + 0.4368 + 0.1085 + 0.4649;
        assert!((log.total_cost() - expected_cost).abs() < 0.01);
    }

    #[test]
    fn supervisor_tasks_sorted_chronologically() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        // Verify tasks are in chronological order by spawn time
        for i in 1..log.tasks.len() {
            assert!(
                log.tasks[i].spawn_time >= log.tasks[i - 1].spawn_time,
                "tasks not sorted: {:?} should be >= {:?}",
                log.tasks[i].spawn_time,
                log.tasks[i - 1].spawn_time
            );
        }
    }

    #[test]
    fn supervisor_tool_distribution() {
        let log = parse_log(SUPERVISOR_LOG).unwrap();
        let dist = log.tool_distribution();
        // Tools that should appear across all blocks
        assert!(dist.get("list_agents").is_some());
        assert!(dist.get("mine_at").is_some());
        assert!(dist.get("place_entity").is_some());
        assert!(dist.get("get_entities").is_some());
    }

    #[test]
    fn timestamp_to_secs_works() {
        assert_eq!(timestamp_to_secs("00:00:00"), Some(0));
        assert_eq!(timestamp_to_secs("01:00:00"), Some(3600));
        assert_eq!(timestamp_to_secs("13:24:05"), Some(48245));
        assert_eq!(timestamp_to_secs("20:25:08"), Some(73508));
        assert_eq!(timestamp_to_secs("invalid"), None);
    }

    #[test]
    fn truncate_name_works() {
        assert_eq!(truncate_name("short", 10), "short");
        assert_eq!(truncate_name("exactly ten", 11), "exactly ten");
        assert_eq!(truncate_name("this is a long name that exceeds", 10), "this is a ...");
    }
}
