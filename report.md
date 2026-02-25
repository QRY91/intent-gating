<!-- source: bridge-2026-02-25_132351.log -->
# Bridge Session Report

**Agents:** doug-nauvis, doug-supervisor
**Execution blocks:** 7 | **Completed:** 7 | **Incomplete:** 0

## Summary

| Metric | Value |
|--------|-------|
| Total cost | $2.0567 |
| Total duration | 494.4s (8.2m) |
| Total turns | 76 |
| Total tool calls | 96 |
| Avg cost/task | $0.2938 |
| Avg duration/task | 70.6s |
| Avg turns/task | 10.9 |
| Cost per completed task | $0.2938 |

## Per-Task Breakdown

| # | Task | Cost | Turns | Duration | Tools | Status |
|---|------|------|-------|----------|-------|--------|
| 1 | Begin operations. Survey available workers via list_agents, observe current game... | $0.5322 | 22 | 160.4s | 18 | done |
| 2 | PHASE 1 BOOTSTRAP — report inventory first, then execute: 1. Check your invent... | $0.0813 | 16 | 63.0s | 23 | done |
| 3 | Check your inventory and report what you have. | $0.0358 | 2 | 3.9s | 1 | done |
| 4 | Heartbeat #1: check worker progress via get_agent_activity, verify game state, d... | $0.3972 | 8 | 62.8s | 7 | done |
| 5 | Heartbeat #2: check worker progress via get_agent_activity, verify game state, d... | $0.4368 | 6 | 71.9s | 5 | done |
| 6 | CORRECTIVE DISPATCH — Phase 1 resume. You have 4 stone-furnace, 30 coal, 50 ir... | $0.1085 | 16 | 47.5s | 37 | done |
| 7 | Heartbeat #3: check worker progress via get_agent_activity, verify game state, d... | $0.4649 | 6 | 84.9s | 5 | done |

## Tool Usage

| Tool | Calls | % |
|------|-------|---|
| extract_items | 20 | 20.8% |
| broadcast_thought | 10 | 10.4% |
| get_inventory | 9 | 9.4% |
| insert_items | 8 | 8.3% |
| get_agent_activity | 8 | 8.3% |
| render_map | 6 | 6.2% |
| walk_to | 5 | 5.2% |
| list_agents | 4 | 4.2% |
| mine_at | 4 | 4.2% |
| find_nearest_resource | 4 | 4.2% |
| get_entities | 4 | 4.2% |
| place_entity | 4 | 4.2% |
| send_agent_message | 3 | 3.1% |
| craft | 2 | 2.1% |
| get_alerts | 1 | 1.0% |

## Highlights

- **Most expensive task:** Begin operations. Survey available workers via list_agents, observe current game... ($0.5322, 22 turns)
- **Longest task:** Begin operations. Survey available workers via list_agents, observe current game... (160.4s, 18 tool calls)
- **Completion rate:** 7/7 (100%)

