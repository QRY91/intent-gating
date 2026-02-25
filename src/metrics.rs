//! Metrics aggregation from parsed bridge logs.
//!
//! Transforms raw TaskEntry data into structured metrics suitable for
//! reporting and analysis.

use std::collections::HashMap;

use crate::bridge::BridgeLog;

/// Metrics for a single task.
#[derive(Debug, Clone)]
pub struct TaskMetrics {
    pub name: String,
    pub index: u32,
    pub cost_usd: f64,
    pub turns: u32,
    pub duration_secs: f64,
    pub tool_call_count: u32,
    pub text_count: u32,
    pub tool_distribution: HashMap<String, u32>,
    pub cost_per_turn: f64,
    pub is_complete: bool,
}

/// Aggregate metrics for the entire session.
#[derive(Debug, Clone)]
pub struct SessionMetrics {
    pub agent_names: Vec<String>,
    pub planned_tasks: u32,
    pub completed_tasks: u32,
    pub incomplete_tasks: u32,
    pub total_cost_usd: f64,
    pub total_duration_secs: f64,
    pub total_turns: u32,
    pub total_tool_calls: u32,
    pub avg_cost_per_task: f64,
    pub avg_duration_per_task: f64,
    pub avg_turns_per_task: f64,
    pub tool_distribution: HashMap<String, u32>,
    pub tasks: Vec<TaskMetrics>,
}

/// Compute session metrics from a parsed bridge log.
pub fn compute(log: &BridgeLog) -> SessionMetrics {
    let tasks: Vec<TaskMetrics> = log
        .tasks
        .iter()
        .map(|t| {
            let (cost_usd, turns, duration_secs) = match &t.completion {
                Some(c) => (c.cost_usd, c.turns, c.duration_secs),
                None => (0.0, 0, 0.0),
            };
            let cost_per_turn = if turns > 0 {
                cost_usd / turns as f64
            } else {
                0.0
            };
            TaskMetrics {
                name: t.name.clone(),
                index: t.index,
                cost_usd,
                turns,
                duration_secs,
                tool_call_count: t.tool_calls.len() as u32,
                text_count: t.text_count,
                tool_distribution: t.tool_distribution(),
                cost_per_turn,
                is_complete: t.is_complete(),
            }
        })
        .collect();

    let completed_tasks = tasks.iter().filter(|t| t.is_complete).count() as u32;
    let total_cost_usd: f64 = tasks.iter().map(|t| t.cost_usd).sum();
    let total_duration_secs: f64 = tasks.iter().map(|t| t.duration_secs).sum();
    let total_turns: u32 = tasks.iter().map(|t| t.turns).sum();
    let total_tool_calls: u32 = tasks.iter().map(|t| t.tool_call_count).sum();

    let completed_f = completed_tasks.max(1) as f64;
    let avg_cost_per_task = total_cost_usd / completed_f;
    let avg_duration_per_task = total_duration_secs / completed_f;
    let avg_turns_per_task = total_turns as f64 / completed_f;

    SessionMetrics {
        agent_names: log.session.agents.clone(),
        planned_tasks: log.session.total_planned_tasks.unwrap_or(0),
        completed_tasks,
        incomplete_tasks: tasks.len() as u32 - completed_tasks,
        total_cost_usd,
        total_duration_secs,
        total_turns,
        total_tool_calls,
        avg_cost_per_task,
        avg_duration_per_task,
        avg_turns_per_task,
        tool_distribution: log.tool_distribution(),
        tasks,
    }
}

/// Find the most expensive task.
pub fn most_expensive_task(metrics: &SessionMetrics) -> Option<&TaskMetrics> {
    metrics
        .tasks
        .iter()
        .filter(|t| t.is_complete)
        .max_by(|a, b| a.cost_usd.partial_cmp(&b.cost_usd).unwrap())
}

/// Find the longest-running task.
pub fn longest_task(metrics: &SessionMetrics) -> Option<&TaskMetrics> {
    metrics
        .tasks
        .iter()
        .filter(|t| t.is_complete)
        .max_by(|a, b| a.duration_secs.partial_cmp(&b.duration_secs).unwrap())
}

/// Top N tools by usage count.
pub fn top_tools(metrics: &SessionMetrics, n: usize) -> Vec<(String, u32)> {
    let mut tools: Vec<(String, u32)> = metrics.tool_distribution.clone().into_iter().collect();
    tools.sort_by(|a, b| b.1.cmp(&a.1));
    tools.truncate(n);
    tools
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::parse_log;

    const MINIMAL_LOG: &str = r#"Logging to /tmp/test.log
Connecting to Factorio RCON...
RCON connected!
claude-interface mod detected!
  Registered tab:   all (group chat)
  Registered agent: doug-nauvis [Nauvis]

Pre-placing characters...
  Relay:       https://example.com

Starting agents (stagger: 3.0s)...
  [20:25:08] doug-nauvis online
  [20:25:08] Chain: doug-nauvis — 3 tasks, starting at #0 (survey-resources)

Watching for messages...

[chain -> doug-nauvis] Survey.
  [20:25:08] Spawning claude (new session)
  [20:25:15] tool: get_character({})
  [20:25:16] tool: find_nearest_resource({"resource_type":"iron-ore"})
  [20:25:58] done: $0.2181 | 11 turns | 48.5s

  [20:26:01] Chain: dispatching 'hand-mine' (2/3)
[chain -> doug-nauvis] Mine.
  [20:26:01] Spawning claude (resume a834...)
  [20:26:34] tool: mine_at({"x":42})
  [20:26:45] tool: mine_at({"x":50})
  [20:26:52] tool: broadcast_thought({"message":"done"})
  [20:27:41] done: $0.3309 | 12 turns | 98.4s
"#;

    #[test]
    fn compute_session_metrics() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let m = compute(&log);
        assert_eq!(m.completed_tasks, 2);
        assert_eq!(m.incomplete_tasks, 0);
        assert!((m.total_cost_usd - 0.5490).abs() < 0.001);
        assert_eq!(m.total_turns, 23);
        assert_eq!(m.total_tool_calls, 5);
    }

    #[test]
    fn avg_metrics() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let m = compute(&log);
        assert!((m.avg_cost_per_task - 0.2745).abs() < 0.001);
        assert!((m.avg_turns_per_task - 11.5).abs() < 0.1);
    }

    #[test]
    fn most_expensive() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let m = compute(&log);
        let expensive = most_expensive_task(&m).unwrap();
        assert_eq!(expensive.name, "hand-mine");
    }

    #[test]
    fn top_tools_ranking() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let m = compute(&log);
        let top = top_tools(&m, 3);
        assert_eq!(top[0].0, "mine_at");
        assert_eq!(top[0].1, 2);
    }
}
