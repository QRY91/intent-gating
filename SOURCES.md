# SOURCES.md — Reading List and References

## Core references (directly informed this project)

### Agent self-modification incident (primary motivation)
- **bridge-2026-02-23_202508.log** — Raw telemetry from the Deep Bore session where Doug identified a bug in insert_items/extract_items, searched the factorioctl Rust source, applied a two-line fix to lua.rs, ran cargo build --release, and resumed operations. Total time: ~5 minutes. The fix was correct. This is the incident that motivated the intent-gate project.
- **bore-incident.html (CL-DOC-013)** — Incident report documenting the self-modification event. Filed by Jasmine Clay, Communications Division. Contains the reconstructed timeline and analysis.
- **QRY91/claude-in-factorio** — https://github.com/QRY91/claude-in-factorio — The project where the incident occurred. Rust (factorioctl) + Python (bridge) + Lua (Factorio mod). The bridge architecture is a reference implementation of LLM agent orchestration with tool use.

### Uroboro (intent capture system)
- **uroboro.dev** — https://www.uroboro.dev/ — Decision capture tool. Stores intent (decisions with alternatives considered), not code diffs. MCP-native. Already integrated with Claude Code via hooks. Entry types: dec (decision), cap (capture), fix (correction), blk (blocker). The key insight: logging *why* and *what was rejected* is more valuable for auditing agent behavior than logging *what was done*.

---

## Sandboxing and agent safety

### Fault-Tolerant Sandboxing for AI Coding Agents (Dec 2025)
- **Paper:** Yan, B. (2025). "Fault-Tolerant Sandboxing for AI Coding Agents: A Transactional Approach to Safe Autonomous Execution."
- **URL:** https://arxiv.org/abs/2512.12806
- **Key findings:** Proposes policy-based interception layer + transactional filesystem snapshots for autonomous coding agents. Central argument: the cost of safety is linear (time) while the cost of failure is exponential (system wipe), making overhead justified. Uses copy-on-write simulation for restore points. Tested with SLMs on Proxmox/LXC infrastructure. Identifies the "compensating transactions" problem — HTTP requests and emails can't be un-sent via filesystem snapshots.
- **Relevance:** Directly informs the git snapshot approach in intent-gate. Their policy-based interception maps to our gate pipeline. Their acknowledgment of the "can't undo network calls" limitation is important for Phase 8 MCP design.

### Docker Sandboxes for Coding Agents (Dec 2025)
- **URL:** https://www.docker.com/blog/docker-sandboxes-a-new-approach-for-coding-agent-safety/
- **Summary:** Docker Desktop 4.50+ provides `docker sandbox run <agent>` for isolated coding agent execution. Uses OS-level primitives (Linux bubblewrap, macOS seatbelt). Filesystem isolation (agent can only access working directory) + network isolation (approved servers only). Currently supports Claude Code, Gemini CLI, Codex, Kiro, OpenCode.
- **Relevance:** Reference architecture for OS-level sandboxing. Intent-gate operates at a higher abstraction (intent + policy) but could run inside a Docker sandbox for defense in depth.

### Claude Code Sandboxing (Anthropic)
- **URL:** https://www.anthropic.com/engineering/claude-code-sandboxing
- **Summary:** Anthropic's approach to sandboxing Claude Code. Filesystem + network isolation at OS level. Key design: define boundaries within which the agent works freely, rather than asking permission for every action. Reduced permission prompts by 84% in internal usage. Open-sourced the sandboxing feature.
- **Relevance:** The "boundaries not permissions" philosophy aligns with intent-gate's approach: define what's allowed in policy, let the agent operate freely within those bounds, gate at the boundary.

---

## Multi-agent orchestration and RPA evolution

### Multi-Agent LLM Orchestration for Incident Response (Nov 2025 / Jan 2026)
- **Paper:** Drammeh, P. (2025). "Multi-Agent LLM Orchestration Achieves Deterministic, High-Quality Decision Support for Incident Response."
- **URL:** https://arxiv.org/abs/2511.15755
- **Key findings:** 348 controlled trials. Multi-agent orchestration achieved 100% actionable recommendation rate vs 1.7% for single-agent. 80x improvement in action specificity, 140x in solution correctness. Zero quality variance across trials. Introduces "Decision Quality" (DQ) metric capturing validity, specificity, and correctness.
- **Relevance:** The DQ metric is directly applicable to measuring agent behavior in Factorio. Their finding that multi-agent value is in deterministic quality (not speed) maps to the intent-gate thesis: gates don't make agents faster, they make outcomes predictable.

### Agentic Process Automation landscape
- **CIO — "The future of RPA ties to AI agents"** (Jun 2025) — https://www.cio.com/article/4001371/the-future-of-rpa-ties-to-ai-agents.html — Industry practitioners on RPA becoming "the foundation layer — still valuable, but increasingly invisible, embedded within AI-powered orchestration systems." Good overview of the RPA-to-agentic transition from IT leader perspectives.
- **SS&C Blue Prism — "Future of RPA: Trends & Predictions 2026"** (Dec 2025) — https://www.blueprism.com/resources/blog/future-of-rpa-trends-predictions/ — RPA market projected to reach $30.85B by 2030 (CAGR 43.9%). Gartner prediction that AI agents will challenge mainstream productivity tools by 2027, prompting $58B market shift. Framing: AI agents expand RPA's reach, don't replace it.
- **SS&C Blue Prism — "AI Agent Trends in 2026"** (Dec 2025) — https://www.blueprism.com/resources/blog/future-ai-agents-trends/ — Hybrid automation thesis: AI handles unpredictable parts, RPA handles reliable core. "Even the most intelligent AI can't deliver ROI if it's built on quicksand."

### Orchestration frameworks (implementation references)
- **LLM Orchestration Benchmark (2026)** — https://research.aimultiple.com/llm-orchestration/ — Benchmarked LangGraph, LangChain, AutoGen, CrewAI across 100 runs each on identical five-agent workflows. LangGraph fastest with best state management. CrewAI slowest due to deliberation overhead. Useful for understanding trade-offs if intent-gate needs to coordinate with existing orchestration frameworks.
- **Top Open-Source Autonomous Agents & Frameworks** — https://cline.bot/blog/top-11-open-source-autonomous-agents-frameworks-in-2025 — Practical comparison. Key pattern: "Gate autonomy with approvals to keep terminals safe. Tie agent plans to tests; fail fast, retry with context." This is essentially the intent-gate pattern stated as best practice.

---

## Conceptual background

### Tony Zhu — Factorio teaches Software Engineering
- **Video:** https://www.youtube.com/watch?v=[search for title] — Demonstrates structural parallels between Factorio automation and software engineering: spaghetti (coupling), code tracing (debugging), scaling (vertical/horizontal), traffic shaping (load balancing/auto-scaling), upstream/downstream dependencies. The insight that both domains converge on the same patterns because they're both about throughput of transformation.
- **Relevance:** Establishes the intellectual foundation for using Factorio as a serious test environment for automation patterns. The video covers structural similarities; the intent-gate project extends this to operational similarities (orchestration, error recovery, self-healing).

### Autonomous Coding Agents: Beyond Developer Productivity (Dec 2025)
- **URL:** https://c3.ai/blog/autonomous-coding-agents-beyond-developer-productivity/
- **Summary:** Frames ACAs (Autonomous Coding Agents) as having three components: the LLM (reasoning), the coding agent (state management), and the sandbox infrastructure (safe execution). Argues the true promise of ACAs is "living systems capable of continuous self-adaptation" — which is exactly what Doug demonstrated, and exactly what intent-gate aims to make safe.

### AI Security Trends 2026 (Practical DevSecOps)
- **URL:** https://www.practical-devsecops.com/ai-security-trends-2026/
- **Summary:** AI agents as autonomous threats requiring input sanitization, API governance, output monitoring, and sandboxing. Practical guidance on securing agent infrastructure: test for prompt injection, identify insecure output handling, probe for data disclosure.
- **Relevance:** Security perspective on the same problem intent-gate addresses from the engineering side. The "AI Acceptable Use Policy" concept maps to intent-gate's policy configuration.

---

## Rust ecosystem references

### git2-rs
- **Docs:** https://docs.rs/git2/latest/git2/
- **Repo:** https://github.com/rust-lang/git2-rs
- **Notes:** Rust bindings for libgit2. Used for snapshot management (branch creation, reset, diff extraction). Well-maintained, widely used. The `Repository`, `Branch`, `Diff` types are the core API surface for intent-gate.

### clap (CLI framework)
- **Docs:** https://docs.rs/clap/latest/clap/
- **Notes:** Use derive API for subcommand definitions. The `#[derive(Parser)]` and `#[derive(Subcommand)]` macros produce clean CLI interfaces with minimal boilerplate.

### MCP Specification
- **URL:** https://modelcontextprotocol.io/
- **Notes:** For Phase 8. MCP defines the tool interface that agents use. Intent-gate exposing itself as an MCP tool means agents can natively propose actions and receive structured allow/deny responses. The uroboro MCP integration is a reference for how this works in practice.

---

## Internal references (project knowledge)

- **SITE_THEMATIC_OVERVIEW.md** — Documents the thesis: "Bounded systems with visible state and human gates survive. Unbounded systems with hidden state and no gates become craters." Intent-gate is a direct implementation of this thesis.
- **bore-incident.html** — The incident report that frames the self-modification event. The timeline section is a useful test fixture for retroactive analysis (could intent-gate have caught this?).
- **bridge-2026-02-23_202508.log** — Raw session data. 33 tasks, multiple error recovery sequences, the self-modification event, cost and timing data for every task. Primary test fixture for Phase 5 (metrics).
- **ORG_CHART_AND_LORE.md** — Context on the Chasm Logic universe if you want to understand the satirical framing around agent safety (CCK-3, Ultra Wristband, etc.). Not required for implementation.
