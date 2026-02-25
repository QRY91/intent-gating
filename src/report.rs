//! Markdown report generation from session metrics.
//!
//! Produces a human-readable report suitable for reviewing agent performance,
//! cost efficiency, and tool usage patterns.

use std::fmt::Write;

use crate::metrics::{self, SessionMetrics};

/// Generate a markdown report from session metrics.
pub fn generate_markdown(m: &SessionMetrics) -> String {
    let mut out = String::new();

    write_header(&mut out, m);
    write_summary(&mut out, m);
    write_task_table(&mut out, m);
    write_tool_usage(&mut out, m);
    write_highlights(&mut out, m);

    out
}

fn write_header(out: &mut String, m: &SessionMetrics) {
    writeln!(out, "# Bridge Session Report").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "**Agents:** {}", m.agent_names.join(", ")).unwrap();
    if m.planned_tasks > 0 {
        writeln!(
            out,
            "**Planned tasks:** {} | **Completed:** {} | **Incomplete:** {}",
            m.planned_tasks, m.completed_tasks, m.incomplete_tasks
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "**Execution blocks:** {} | **Completed:** {} | **Incomplete:** {}",
            m.completed_tasks + m.incomplete_tasks,
            m.completed_tasks,
            m.incomplete_tasks
        )
        .unwrap();
    }
    writeln!(out).unwrap();
}

fn write_summary(out: &mut String, m: &SessionMetrics) {
    writeln!(out, "## Summary").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "| Metric | Value |").unwrap();
    writeln!(out, "|--------|-------|").unwrap();
    writeln!(out, "| Total cost | ${:.4} |", m.total_cost_usd).unwrap();
    writeln!(
        out,
        "| Total duration | {:.1}s ({:.1}m) |",
        m.total_duration_secs,
        m.total_duration_secs / 60.0
    )
    .unwrap();
    writeln!(out, "| Total turns | {} |", m.total_turns).unwrap();
    writeln!(out, "| Total tool calls | {} |", m.total_tool_calls).unwrap();
    writeln!(out, "| Avg cost/task | ${:.4} |", m.avg_cost_per_task).unwrap();
    writeln!(
        out,
        "| Avg duration/task | {:.1}s |",
        m.avg_duration_per_task
    )
    .unwrap();
    writeln!(out, "| Avg turns/task | {:.1} |", m.avg_turns_per_task).unwrap();

    if m.completed_tasks > 0 {
        let cost_efficiency = m.total_cost_usd / m.completed_tasks as f64;
        writeln!(
            out,
            "| Cost per completed task | ${:.4} |",
            cost_efficiency
        )
        .unwrap();
    }
    writeln!(out).unwrap();
}

fn write_task_table(out: &mut String, m: &SessionMetrics) {
    writeln!(out, "## Per-Task Breakdown").unwrap();
    writeln!(out).unwrap();
    writeln!(
        out,
        "| # | Task | Cost | Turns | Duration | Tools | Status |"
    )
    .unwrap();
    writeln!(
        out,
        "|---|------|------|-------|----------|-------|--------|"
    )
    .unwrap();

    for task in &m.tasks {
        let status = if task.is_complete {
            "done"
        } else {
            "incomplete"
        };
        writeln!(
            out,
            "| {} | {} | ${:.4} | {} | {:.1}s | {} | {} |",
            task.index,
            task.name,
            task.cost_usd,
            task.turns,
            task.duration_secs,
            task.tool_call_count,
            status
        )
        .unwrap();
    }
    writeln!(out).unwrap();
}

fn write_tool_usage(out: &mut String, m: &SessionMetrics) {
    writeln!(out, "## Tool Usage").unwrap();
    writeln!(out).unwrap();

    let top = metrics::top_tools(m, 15);
    if top.is_empty() {
        writeln!(out, "No tool calls recorded.").unwrap();
        return;
    }

    writeln!(out, "| Tool | Calls | % |").unwrap();
    writeln!(out, "|------|-------|---|").unwrap();

    let total = m.total_tool_calls.max(1) as f64;
    for (name, count) in &top {
        let pct = *count as f64 / total * 100.0;
        writeln!(out, "| {} | {} | {:.1}% |", name, count, pct).unwrap();
    }
    writeln!(out).unwrap();
}

fn write_highlights(out: &mut String, m: &SessionMetrics) {
    writeln!(out, "## Highlights").unwrap();
    writeln!(out).unwrap();

    if let Some(expensive) = metrics::most_expensive_task(m) {
        writeln!(
            out,
            "- **Most expensive task:** {} (${:.4}, {} turns)",
            expensive.name, expensive.cost_usd, expensive.turns
        )
        .unwrap();
    }

    if let Some(longest) = metrics::longest_task(m) {
        writeln!(
            out,
            "- **Longest task:** {} ({:.1}s, {} tool calls)",
            longest.name, longest.duration_secs, longest.tool_call_count
        )
        .unwrap();
    }

    if m.incomplete_tasks > 0 {
        writeln!(
            out,
            "- **Incomplete tasks:** {} (session may have been interrupted)",
            m.incomplete_tasks
        )
        .unwrap();
    }

    // In supervisor mode, planned_tasks is 0 (no chain header). Use total tasks instead.
    let total = if m.planned_tasks > 0 {
        m.planned_tasks
    } else {
        m.completed_tasks + m.incomplete_tasks
    };
    let completion_rate = if total > 0 {
        m.completed_tasks as f64 / total as f64 * 100.0
    } else {
        0.0
    };
    writeln!(
        out,
        "- **Completion rate:** {}/{} ({:.0}%)",
        m.completed_tasks, total, completion_rate
    )
    .unwrap();
    writeln!(out).unwrap();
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
  [20:27:41] done: $0.3309 | 12 turns | 98.4s
"#;

    #[test]
    fn report_contains_expected_sections() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let m = metrics::compute(&log);
        let report = generate_markdown(&m);

        assert!(report.contains("# Bridge Session Report"));
        assert!(report.contains("## Summary"));
        assert!(report.contains("## Per-Task Breakdown"));
        assert!(report.contains("## Tool Usage"));
        assert!(report.contains("## Highlights"));
    }

    #[test]
    fn report_contains_cost_data() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let m = metrics::compute(&log);
        let report = generate_markdown(&m);

        assert!(report.contains("$0.5490"));
        assert!(report.contains("doug-nauvis"));
    }

    #[test]
    fn report_contains_task_names() {
        let log = parse_log(MINIMAL_LOG).unwrap();
        let m = metrics::compute(&log);
        let report = generate_markdown(&m);

        assert!(report.contains("survey-resources"));
        assert!(report.contains("hand-mine"));
    }
}
