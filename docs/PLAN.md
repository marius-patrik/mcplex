# mcplex — Build Plan & Workflow DAG

Status: **P0 + P1 + Wave 1 complete (toolchain 1.100.1). Wave 2 — Rune shell + ACP bridge — in progress.**
This file is the source of truth for sequencing, ownership and acceptance.

## 1. Principles

1. **Headless-first.** Rune is drivable headless by design: render to PNG, dump
   the element tree, drive scripted input (`--snap`, `--tree`, `--script`,
   `--trace`). The shell is therefore built and verified by agents in CI with no
   display, and the same harness is the end-to-end driver for the whole system.
2. **Contracts before code.** `docs/CONTRACTS.md` is frozen before a phase. Every
   writer implements against the document, never against another writer's guess.
3. **One owner per crate.** A subagent owns a whole crate or a named file set and
   touches nothing else. Shared artifacts (`Cargo.toml`, `mod.rs`, migrations,
   docs, `main.rs`, `config.rs`, `error.rs`, `resources.rs`) belong to the
   orchestrator.
4. **Serialize shared meaning.** The UI is one owner (shared aesthetics). The
   harness is one owner (shared task state machine). Independent server crates
   are written in parallel.
5. **Compiling milestones.** A phase is not done until its gate command passes on
   a clean checkout.
6. **Independent verification.** The verifier runs in a fresh context against the
   acceptance matrix and cannot edit the artifact.
7. **Agent-native proof.** Every layer has a headless proof: CLI transcript, MCP
   round-trip, ACP event stream, A2A SSE, Rune PNG + tree.

## 2. Decomposition

```
mcplex (client binary: GUI | cli | mcp)
├── store/        postgres + embedded, memory, revisions (blake3 + json-patch)
├── kernel/       pool (rmcp), resources, self_mcp, wires, policy, acp_bridge
├── capabilities/ clipboard / audio routing (client | server | bridged)
└── ui/           Rune shell (headless-first)

mcp-gateway   rmcp server -> LiteLLM OpenAI-compatible API
mcp-ui        rmcp server -> ui://surface/<id> AST + RFC 6902 patches
mcp-harness   ACP server + A2A server + MCP client (CTM, memory, PTC)
```

Dependency direction is one-way: servers depend on protocols and their own
state; the client depends on protocols and the store; the harness depends on the
gateway and UI *contracts*, not their crates.

## 3. Workflow DAG

```
P0 FOUNDATION (orchestrator)                                  [blocks all]
 ├─ T0.1 workspace, toolchain, gitignore
 ├─ T0.2 docs/CONTRACTS.md
 ├─ T0.3 migrations/001_init.sql (core tables)
 └─ T0.4 crate skeletons + Store trait + MemStore
    gate: cargo check --workspace --no-default-features

P1 CLIENT KERNEL (orchestrator + core-a + core-b)             [after P0]
 ├─ T1.1 postgres store + embedded boot          core-a
 ├─ T1.2 revisions (blake3 + json-patch)         core-a
 ├─ T1.3 rmcp pool (stdio, lazy, reap)           core-a
 ├─ T1.4 ResourceStore (subscribe + patch)       orchestrator
 ├─ T1.5 self_mcp core tools                     core-b   [after 1.3,1.4]
 ├─ T1.6 wires + policy                          core-b
 ├─ T1.7 capability router                       core-b
 └─ T1.8 CLI wiring                              orchestrator
    gate: offline tests + stdio round-trip

P2 SERVERS (parallel, one owner each)                         [after P0]
 ├─ T2.1 mcp-gateway (LiteLLM router)            gateway
 ├─ T2.2 mcp-ui (surface AST + patch)            ui-server
 ├─ T2.3 harness models/store/memory             harness
 ├─ T2.4 harness scheduler + A2A server          harness
 ├─ T2.5 harness ctm + llm_fns                   harness
 └─ T2.6 harness ptc runners                     harness
    gate: per-crate unit tests + initialize/tools-list

P3 RUNE SHELL (one owner, headless-first)                     [after P0; integrate after P1.4/1.5]
 ├─ T3.1 rune git dep + patch block + hello headless   shell
 ├─ T3.2 layout, dock, toolbar, omnibar, viewers        shell
 ├─ T3.3 bind ResourceStore + ACP + omnibar FSM         shell
 └─ T3.4 headless acceptance (snap/tree/script)         shell
    gate: PNG + tree + scripted-input transcript

P4 PROTOCOL + INTEGRATION (orchestrator + harness)            [after P1,P2,P3.1]
 ├─ T4.1 acp_bridge (client <-> harness)         orchestrator
 ├─ T4.2 harness ACP server mode                 harness
 └─ T4.3 e2e headless: task -> events -> tab     orchestrator
    gate: e2e transcript + event stream

P5 VERIFY + HARDEN (verifier, fresh context)                  [after P4]
 ├─ T5.1 acceptance matrix run                   verifier (read-only)
 ├─ T5.2 defect loop back to owners              owners
 └─ T5.3 README, run instructions, known limits  orchestrator
    gate: verifier sign-off
```

## 4. Subplans

### P0 Foundation (orchestrator)
Goal: a workspace that compiles with the core types fixed.

| Task | Files | Output | Acceptance |
|---|---|---|---|
| T0.1 workspace | `Cargo.toml`, `rust-toolchain.toml`, `.gitignore` | workspace manifest | `cargo metadata` parses |
| T0.2 contracts | `docs/CONTRACTS.md` | frozen interfaces | reviewed, versioned |
| T0.3 migration | `crates/mcplex/migrations/001_init.sql` | core tables | applies to PG |
| T0.4 skeleton | crate manifests, `lib.rs`, `error.rs`, `config.rs`, `store/mod.rs`, `store/memory.rs` | compiles | `cargo check --workspace --no-default-features` |

Risks: `sqlx` 0.9 feature names; `rmcp` 3.x API drift. Mitigation: compile the
skeleton before any writer starts; pin exact versions.

### P1 Client kernel
Goal: headless client with persistent store, time travel, MCP pool, reactive
resources, working CLI.

| Task | Owner | Files | Depends | Acceptance |
|---|---|---|---|---|
| T1.1 postgres | core-a | `store/postgres.rs` | T0.4 | migrations apply; CRUD round-trip |
| T1.2 revisions | core-a | `store/revisions.rs` | T0.4 | N edits -> undo N -> redo N -> identical blake3 |
| T1.3 pool | core-a | `kernel/pool.rs` | T0.4 | spawns `mcplex mcp`, list + call |
| T1.4 resources | orch | `kernel/resources.rs` | T0.4 | subscribe -> patch -> cache + event |
| T1.5 self_mcp | core-b | `kernel/self_mcp.rs` | T1.3,T1.4 | tools/list has `mcplex.*`; tab tools mutate state |
| T1.6 wires/policy | core-b | `kernel/wires.rs`, `kernel/policy.rs` | T1.4 | source patch triggers target tool; approval gate |
| T1.7 router | core-b | `capabilities/router.rs` | T1.5 | client/server/bridged route selected |
| T1.8 CLI | orch | `main.rs` | T1.1-T1.4 | `server add/list/remove`, `tool list/call`, `kv set/get`, `undo/redo` |

Gate: `cargo test -p mcplex` offline; embedded PG test opt-in via
`MCPLEX_TEST_EMBEDDED_PG=1`.

### P2 Servers
Goal: three standalone protocol servers, each independently testable.

| Task | Owner | Scope | Acceptance |
|---|---|---|---|
| T2.1 gateway | gateway | `servers/mcp-gateway/**` | mock LiteLLM; `gateway.models/complete/embed`; clear error when upstream down |
| T2.2 ui | ui-server | `servers/mcp-ui/**` | `ui.compose/patch/converse`; emits `ui://surface/<id>` + RFC 6902; AST round-trips |
| T2.3 harness core | harness | `models.rs` (orch) + `store.rs`, `memory.rs` | tasks/artifacts persist; hybrid search degrades without pgvector |
| T2.4 scheduler/A2A | harness | `scheduler.rs`, `a2a.rs` | DAG with all/any join; AgentCard; SSE events |
| T2.5 ctm/llm | harness | `ctm.rs`, `llm_fns.rs` | 7 functions; mock `LlmClient` drives a full tick loop |
| T2.6 ptc | harness | `ptc/**` | Rhai always; TS/Python feature-gated + subprocess fallback |

Gate: `cargo test -p mcp-gateway -p mcp-ui -p mcp-harness`; each server answers
`initialize` + `tools/list` over stdio.

### P3 Rune shell (headless-first)
Goal: the 4-part polymorphic chrome, verified without a display.

| Task | Owner | Scope | Acceptance |
|---|---|---|---|
| T3.1 dep + smoke | shell | rune git dep, patch block, hello view | `--snap` writes PNG, `--tree` non-empty |
| T3.2 chrome | shell | `ui/layout.rs`, `dock_bar.rs`, `toolbar.rs`, `omnibar.rs`, `viewers.rs` | 3 dock areas, toolbar from `tools/list`, omnibar 5-state FSM |
| T3.3 bindings | shell | `ui/state.rs` + resource/ACP subscriptions | patch updates tab live; omnibar sends prompt |
| T3.4 acceptance | shell | `tests/ui/*.json` scripts | scripted open-tab + arg-step + approval transcript |

Gate: `cargo run -p mcplex --features gui -- --snap target/ui.png --tree target/ui.txt --script tests/ui/open_tab.json`.

### P4 Protocol + integration
Goal: the shell and the harness talk over ACP; the harness delegates over A2A.

| Task | Owner | Scope | Acceptance |
|---|---|---|---|
| T4.1 acp_bridge | orch | `kernel/acp_bridge.rs` | session/new, session/prompt, session/update stream |
| T4.2 harness ACP | harness | `main.rs` ACP mode | harness serves ACP over stdio |
| T4.3 e2e | orch | `tests/e2e.rs` + headless script | task runs against `mcplex mcp`; thought + plan + completed events |

Gate: e2e transcript and event stream recorded.

### P5 Verify + harden
Goal: independent proof and honest limits.

| Task | Owner | Acceptance |
|---|---|---|
| T5.1 matrix | verifier | runs every command in `docs/VERIFICATION.md` |
| T5.2 defects | owners | each finding fixed and re-verified |
| T5.3 docs | orch | README + known-limits updated |

Gate: verifier returns `FINDINGS / COVERAGE / UNRESOLVED` with no open P0/P1
findings.

## 5. Wave schedule

| Wave | Concurrent agents | Work | Gate |
|---|---|---|---|
| 0 | orchestrator | P0 | workspace compiles |
| 1 | core-b, gateway, ui-server, harness, orchestrator | T1.5-1.7, T2.1-2.6 | per-crate tests |
| 2 | shell, orchestrator | P3, T4.1 | headless shell + ACP |
| 3 | harness, orchestrator | T4.2, T4.1, T4.3 | e2e |
| 4 | verifier | P5 | sign-off |

Cap: 8 concurrent writers. No two writers touch the same file. Manifests,
`mod.rs` roots and docs are orchestrator-only.

## 6. Contract freeze points

| Before | Frozen |
|---|---|
| P1 | Store trait, resource URIs, self-MCP tool names |
| P2 | gateway/ui/harness tool schemas, ACP/A2A shapes, DB schema, CTM I/O |
| P3 | UI AST, headless script schema, viewer keys |
| P4 | ACP `session/update`, A2A SSE event names |

A contract change edits `docs/CONTRACTS.md` first and bumps `CONTRACT_VERSION`.

## 7. Verification matrix

See `docs/VERIFICATION.md` for commands, artifacts and pass conditions.

## 8. Risk register

| Risk | Impact | Mitigation |
|---|---|---|
| Rune git dep + `[patch.crates-io]` is heavy or flaky | shell build slow/fails | pin rev; build once; feature-gate `gui`; verify headless in CI |
| pgvector absent in embedded PG | harness vector search fails | detect extension; degrade to FTS; document |
| `pyo3`/`deno_core` compile cost | harness build slow | feature-gate `py`/`ts`; subprocess fallback by default |
| LiteLLM not running | gateway calls fail | mock upstream in tests; explicit runtime error |
| Harness state-machine drift | silent wrong behaviour | one owner; `LlmClient` mock; tick cap; event-sourced audit |
| Parallel writers diverge | incoherent integration | frozen contracts; file ownership; orchestrator owns `mod.rs` |
| Context/budget exhaustion | half-built system | wave gates; todo ledger; stop when matrix green |

## 9. Definition of done

- Every command in `docs/VERIFICATION.md` passes on a clean checkout.
- Every spec invariant maps to a test or an explicit known limit.
- No secrets in the tree; no custom wire protocol.
- `mcplex cli`, `mcplex mcp`, `mcplex` (headless), and all three servers run.
- A root AgentTask completes end-to-end with a thought tick, a plan DAG and a
  completed state, driven by a headless script.
- Verifier signs off.

## 10. Todo ledger

| # | Item | Owner | Status |
|---|---|---|---|
| 0.1 | Workspace + toolchain | orchestrator | done |
| 0.2 | Contracts doc | orchestrator | done |
| 0.3 | Core migration | orchestrator | done |
| 0.4 | Skeleton + Store + MemStore | orchestrator | done |
| 1.1 | Postgres store + embedded | core-a | done |
| 1.2 | Revisions | core-a | done |
| 1.3 | rmcp pool | core-a | done |
| 1.4 | ResourceStore | orchestrator | done |
| 1.5 | self_mcp `mcplex.*` | core-b | done |
| 1.6 | wires + policy | core-b | done |
| 1.7 | capability router | core-b | done |
| 1.8 | CLI wiring | orchestrator | done |
| 2.1 | mcp-gateway | gateway | done |
| 2.2 | mcp-ui | ui-server | done |
| 2.3 | harness models/store/memory | harness | done |
| 2.4 | harness scheduler/A2A | harness | done |
| 2.5 | harness ctm/llm_fns | harness | done |
| 2.6 | harness PTC | harness | done |
| 3.1 | Rune dep + smoke | shell | in progress |
| 3.2 | chrome + viewers | shell | in progress |
| 3.3 | UI bindings | shell | in progress |
| 3.4 | headless acceptance | shell | in progress |
| 4.1 | ACP bridge | orchestrator | done |
| 4.2 | harness ACP server | harness | done |
| 4.3 | e2e headless | orchestrator | in progress |
| 5.1 | verifier run | verifier | pending |
| 5.2 | defect loop | owners | pending |
| 5.3 | docs + known limits | orchestrator | pending |

## 11. Change control

- A contract change is a docs edit plus a `CONTRACT_VERSION` bump, landed before
  dependent code.
- A phase gate is a command, not an opinion. If it fails, the phase is open.
- The verifier never edits. Findings go to the owning agent and are re-verified.

## 12. Build environment notes (verified 2026-12-03)

- **Toolchain:** stable **1.100.1**; workspace `rust-version = "1.94"` (sqlx 0.9
  MSRV). Do not downgrade; both `sqlx` 0.9 and `postgresql_embedded` 0.22 require
  1.94.
- **sqlx 0.9:** runtime-built SQL strings are rejected. Use static queries or
  `sqlx::query(sqlx::AssertSqlSafe(...))`. The client store uses static SQL.
- **Embedded Postgres:** `postgresql_embedded` 0.22's GitHub release lookup fails
  in this environment even with `GITHUB_TOKEN`. A pre-seeded install lives at
  `~/.mcplex/pg/16.16.0` (extracted from
  `postgresql-16.16.0-aarch64-apple-darwin.tar.gz`); `boot_embedded` sets
  `trust_installation_dir` when `bin/postgres` exists. Override with
  `MCPLEX_PG_INSTALL_DIR`. Data dir is `$MCPLEX_DATA_DIR/pgdata` (default
  `~/.mcplex/pgdata`). The crate's `Drop` stops the server, so no process leaks.
- **Client modes:** `mcplex cli` uses embedded PG by default; `mcplex mcp` uses an
  in-process `MemStore` for the self-MCP session unless `MCPLEX_DATABASE_URL` is
  set.
- **Server crates:** tests default to mocks/in-memory stores; Postgres is opt-in
  via `DATABASE_URL`. The harness creates its schema idempotently at startup;
  pgvector is optional and degrades to FTS.
- **Rune:** pinned `anomalyco/rune` rev `3845da27466cc649437e1543cb51b8ec115df99c`.
  The root `[patch.crates-io]` block resolves the five vendored crates by name.
  `rune`/`rune-kit` are optional deps behind `mcplex/gui`; debug builds expose
  `--snap/--tree/--script/--trace` through `rune::run`.
- **ACP / e2e:** `mcp-harness acp` defaults to `MockLlmClient`.
  `MCPLEX_LLM_SCRIPT` is a JSON array of `[function, response]` pairs consumed by
  the mock before its defaults, so e2e plans are deterministic. The bridge/e2e
  tests skip when the harness binary is absent; run `cargo build -p mcp-harness`
  first or set `MCPLEX_HARNESS_BIN`.
- **Security:** no secrets in the tree; no custom wire protocol outside `_meta`.
