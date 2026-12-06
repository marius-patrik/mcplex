# mcp-harness — CTM Subplan

This is the detailed plan for the agent harness. It refines `PLAN.md` P2.3–P2.6
and P4.2. The frozen I/O shapes live in `CONTRACTS.md`.

## 1. The seven stateless LLM functions

Every function is pure: input document in, typed JSON out. No function reads
another's state; the CTM loop is the only state machine.

| # | Function | Input | Output |
|---|---|---|---|
| 1 | `reason_tick` | goal, eval_criteria, tick, working_memory, stm_tail, ltm_hits, tool_catalog, mounted_servers, failed_approaches | `ActionIntent` |
| 2 | `compose_message` | purpose, key_facts, surface_uri?, locale | user prose (string) |
| 3 | `audit_and_eval` | goal, eval_criteria, stm, artifacts, last_action, tool_results | `EvalVerdict { pass, score, gaps[], next_hint? }` |
| 4 | `plan_subtasks` | goal, eval_criteria, tool_catalog, constraints | `Vec<PlannedSubtask>` |
| 5 | `summarize_stm` | stm entries, prior mtm | `StmSummary { mtm[], salient[] }` |
| 6 | `distill_memory` | mtm, task outcome, existing artifacts | `Vec<ArtifactDraft>` |
| 7 | `analyze_failure` | failed approach, stm, tool errors, eval gaps | `FailureAnalysis { why_failed, anti_pattern, new_approach, rewind_to_tick? }` |

`reason_tick` never emits user prose. Prose exists only through
`compose_message`, invoked by the `ui.converse` tool.

## 2. ActionIntent (extended)

The spec's `ExecutePtc { runtime, objective, required_servers }` cannot execute
without a program, so the contract adds one field:

```json
{
  "intent": "execute_ptc",
  "runtime": "typescript | python | rhai",
  "objective": "...",
  "required_servers": ["calc"],
  "script": "// generated program using typed tool stubs"
}
```

This is the only extension. It is documented in `CONTRACTS.md` §8 and versioned.

## 3. CTM tick algorithm

```
start(task):
  checkpoint = revisions.record(task.working_state)
  tick = 0
  while tick < max_ticks and not canceled:
    ctx = build_context(task)          # goal, eval, WM, STM, LTM hits, tools
    intent = llm.reason_tick(ctx)
    emit(task, "thought", {tick, intent})

    match intent:
      ExecutePtc { runtime, objective, required_servers, script }:
        outcome = ptc.run(runtime, script, catalog(mounted_servers))
        append_stm(tick, intent, outcome.summary)
        emit(task, "tool_call", outcome.tool_calls)

      Communicate { purpose, key_facts, surface_uri }:
        text = llm.compose_message(purpose, key_facts, surface_uri)
        mcp.call("ui.converse", {purpose, key_facts, surface_uri})
        append_stm(tick, intent, text)

      SpawnPlan { subtasks }:
        children = scheduler.spawn(subtasks)      # A2A, join all|any
        results = scheduler.join(children)
        append_stm(tick, intent, results)

      PivotStrategy { why_failed, new_approach }:
        failed_approaches.push(blake3(why_failed + state_hash))
        revisions.restore(checkpoint)
        emit(task, "diff", inverse_patch)
        append_stm(tick, intent, new_approach)

      CheckDone:
        verdict = llm.audit_and_eval(...)
        if verdict.pass: status = completed; break
        else: append_stm(tick, verdict.gaps)

    tick += 1
    maybe_summarize_stm()               # every K ticks -> MTM
    revisions.checkpoint(task)
  on cancel: status = canceled
  on max_ticks: status = failed(reason="tick budget")
```

## 4. Memory pipeline

| Layer | Scope | Store | Updated by |
|---|---|---|---|
| Working | current tick | `tasks.working_memory` JSONB | every tick |
| STM | last N ticks | `tasks.stm` JSONB | every tick |
| MTM | session summary | `tasks.mtm` JSONB | `summarize_stm` every K ticks |
| LTM | global | `artifacts` (pgvector + FTS) | `distill_memory`, `maintain_ltm` |

`maintain_ltm` (background): dedupe by embedding + name, supersede stale
artifacts, prune below threshold, level up XP. If pgvector is absent, retrieval
uses FTS only and the plan records the degraded mode.

## 5. Scheduler / A2A

- A `Plan` is a DAG of `PlannedSubtask` nodes with `depends_on` and
  `join_mode ∈ {all, any}`.
- Local targets (`local_ctm`) run in-process as tokio tasks sharing the harness
  state machine.
- Remote targets (`external_a2a`) use `tasks/sendSubscribe` over HTTP/SSE.
- Every transition appends to `task_events`; a Postgres trigger `pg_notify`s
  `task_events_chan`. The client subscribes and streams to ACP.
- `input-required` maps to ACP `session/request_permission`; the answer resumes
  the task.
- Each task has a cancellation token; cancel propagates to children.

## 6. PTC

- `ToolCatalog` is built from the mounted servers' `tools/list`.
- Typed stubs are generated per runtime:
  - TypeScript: `.d.ts` + a `callTool(name, args)` bridge.
  - Python: `.pyi` + a `call_tool(name, args)` bridge.
  - Rhai: registered native functions.
- Runners implement `PtcRunner { run(script, catalog) -> PtcOutcome }`.
- Rhai is always available. TypeScript (`deno_core`) and Python (`pyo3`) are
  feature-gated; the default path shells out to `node`/`python3` when the
  embedded engine is off, and fails with a clear message if the binary is absent.
- Sandbox limits: wall-clock timeout, memory cap, no ambient network; tool calls
  go through the MCP bridge only.

## 7. Event sourcing

- `tasks` is the current state; `task_events` is append-only history.
- Reconstruct a task at any tick by replaying events up to `seq_id`.
- `checkpoint_rev_id` points at the workspace revision for rewind.
- Undo/redo of harness actions uses the same revision log as the client.

## 8. Acceptance

- A mock `LlmClient` drives a full tick loop: thought -> PTC -> audit -> done.
- A failing eval triggers `analyze_failure` -> pivot -> rewind, and the
  anti-pattern is persisted.
- A DAG with `join_mode=all` waits for all children; `any` returns on first
  success and cancels the rest.
- A remote A2A child is discovered from its AgentCard and streamed over SSE.
- Rhai PTC calls a real MCP tool and returns its value.
