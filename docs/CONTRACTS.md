# mcplex — Frozen Contracts

Anything in this file is an interface. Change it here first, then change code.
Subagents implement against this document and do not invent alternate shapes.

## 1. Resource URIs

| URI | Owner | Meaning |
|---|---|---|
| `mcplex://settings` | client | settings document |
| `mcplex://servers` | client | server registry view |
| `mcplex://tab/<id>` | client | a tab's state |
| `mcplex://kv/<key>` | client | workspace KV entry |
| `ui://surface/<id>` | mcp-ui | a generative UI surface AST |
| `task://<uuid>` | mcp-harness | an AgentTask view |
| `artifact://<uuid>` | mcp-harness | a knowledge artifact |

Resource updates are RFC 6902 patches delivered as MCP `notifications/resources/updated`
with the patch in `_meta["mcplex/patch"]`.

## 2. MCP tool namespaces

Tool names are flat strings (`namespace.verb`). Every tool has a JSON Schema
`inputSchema` derived from its parameter struct.

### 2.1 `mcplex.*` (client self-MCP)

| Tool | Args | Returns |
|---|---|---|
| `mcplex.open_tab` | `{uri, area: "main"\|"secondary"\|"bottom", focus?: bool}` | `{tab_id}` |
| `mcplex.close_tab` | `{tab_id}` | `{ok}` |
| `mcplex.focus_tab` | `{tab_id}` | `{ok}` |
| `mcplex.toggle_area` | `{area: "secondary"\|"bottom"}` | `{visible}` |
| `mcplex.inspect_tab_tree` | `{tab_id?}` | `{tree}` |
| `mcplex.capture_tab_png` | `{tab_id?}` | `{png_base64}` |
| `mcplex.server_add` | `{id, name, protocol, transport, env_vault_refs?}` | `{ok}` |
| `mcplex.server_update` | `{id, ...partial}` | `{ok}` |
| `mcplex.server_remove` | `{id}` | `{ok}` |
| `mcplex.server_start` | `{id}` | `{ok}` |
| `mcplex.server_stop` | `{id}` | `{ok}` |
| `mcplex.setting_set` | `{key, value}` | `{ok}` |
| `mcplex.wire_create` | `{source_uri, target_tool, arg_template}` | `{wire_id}` |
| `mcplex.pipe_resource` | `{source_uri, target_tool, arg_mapping}` | `{pipe_id}` |
| `mcplex.undo` | `{steps?}` | `{applied}` |
| `mcplex.redo` | `{steps?}` | `{applied}` |
| `mcplex.set_capability_route` | `{capability: "clipboard"\|"audio", mode: "client"\|"server"\|"bridged"}` | `{ok}` |
| `mcplex.clipboard_read` | `{}` | `{text?, image_base64?}` |
| `mcplex.clipboard_write` | `{text?, image_base64?}` | `{ok}` |

### 2.2 `gateway.*` (mcp-gateway)

| Tool | Args | Returns |
|---|---|---|
| `gateway.models` | `{}` | `{models: [{id, provider, context}]}` |
| `gateway.complete` | `{model, messages: [{role, content}], tools?, temperature?, max_tokens?}` | `{content, tool_calls?, usage}` |
| `gateway.embed` | `{model, input: string[]}` | `{embeddings: number[][]}` |

`gateway.complete` proxies LiteLLM's OpenAI-compatible `/v1/chat/completions`.
Base URL from `LITELLM_BASE_URL` (default `http://127.0.0.1:4000`), key from
`LITELLM_API_KEY`.

### 2.3 `ui.*` (mcp-ui)

| Tool | Args | Returns |
|---|---|---|
| `ui.compose` | `{surface_id, ast}` | `{uri}` |
| `ui.patch` | `{surface_id, patch: RFC6902}` | `{uri, rev}` |
| `ui.converse` | `{purpose, key_facts: string[], surface_uri?}` | `{uri}` |

`ui.converse` is the only path by which harness cognition becomes user prose.

### 2.4 `harness.*` (mcp-harness, exposed to PTC)

| Tool | Args | Returns |
|---|---|---|
| `harness.spawn` | `{goal, eval_criteria, target?, required_servers?}` | `{task_id}` |
| `harness.status` | `{task_id}` | `{state, tick}` |
| `harness.cancel` | `{task_id}` | `{ok}` |
| `harness.rewind` | `{task_id, to_tick}` | `{ok}` |

## 3. ACP (client <-> harness)

JSON-RPC 2.0 over stdio. Methods:

- `initialize` -> `{protocolVersion, agentInfo}`
- `session/new` `{cwd, mcpServers}` -> `{sessionId}`
- `session/prompt` `{sessionId, prompt: [{type:"text", text}]}` -> `{stopReason}`
- `session/cancel` `{sessionId}`
- `session/update` (notification) `{sessionId, update: SessionUpdate}`
- `session/request_permission` (request) `{sessionId, toolCall, options}` -> `{optionId}`

`SessionUpdate` is one of:

```json
{"type":"thought","tick":1,"text":"..."}
{"type":"plan","nodes":[{"id":"t1","goal":"...","depends_on":[]}]}
{"type":"diff","uri":"mcplex://kv/x","patch":[...]}
{"type":"tool_call","id":"...","name":"...","args":{...},"status":"pending|ok|error"}
{"type":"input_required","request_id":"...","question":"...","schema":{...}}
{"type":"completed","summary":"..."}
{"type":"failed","error":"..."}
```

## 4. A2A (harness <-> harness / peers)

AgentCard at `GET /.well-known/agent-card.json`:

```json
{
  "name": "mcplex-harness",
  "description": "Fractal CTM + A2A agent harness",
  "url": "http://127.0.0.1:<port>",
  "version": "0.1.0",
  "capabilities": {"streaming": true},
  "skills": [{"id": "ctm", "name": "CTM task execution"}]
}
```

Task JSON (A2A `Task`):

```json
{
  "id": "<uuid>",
  "status": {"state": "submitted|working|input-required|completed|failed|canceled"},
  "artifacts": [],
  "metadata": {"goal": "...", "eval_criteria": "...", "parent": "<uuid|null>"}
}
```

Methods: `tasks/send`, `tasks/get`, `tasks/cancel`, `tasks/sendSubscribe`
(SSE; event names `task`, `status`, `artifact`, `delta`).

## 5. Database

One database, two migration sources. Core tables live in
`crates/mcplex/migrations/001_init.sql`. Harness tables are created idempotently
by `servers/mcp-harness` at startup (see `CONTRACTS` in that crate).

Core tables: `mcp_servers`, `workspace_kv`, `workspace_revisions`, `blob_snapshots`.

Harness tables: `artifacts`, `tasks`, `task_events` (append-only; `pg_notify`
on insert). `artifacts.embedding` uses pgvector when available; when it is not,
the column is omitted and `pgvector`-backed search degrades to FTS.

## 6. Rust boundaries

```rust
// crates/mcplex/src/store/mod.rs
#[async_trait]
pub trait Store: Send + Sync { /* servers, kv, revisions, blobs */ }

// servers/mcp-harness/src/ptc/mod.rs
#[async_trait]
pub trait PtcRunner: Send + Sync {
    async fn run(&self, script: &str, tools: &ToolCatalog) -> Result<PtcOutcome>;
}

// servers/mcp-harness/src/llm_fns.rs
#[async_trait]
pub trait LlmClient: Send + Sync {
    async fn complete(&self, req: LlmRequest) -> Result<LlmResponse>;
}
```

## 7. UI dependency (locked)

```toml
[dependencies]
rune = { git = "https://github.com/anomalyco/rune", rev = "3845da27466cc649437e1543cb51b8ec115df99c" }
rune-kit = { git = "https://github.com/anomalyco/rune", rev = "3845da27466cc649437e1543cb51b8ec115df99c" }

[patch.crates-io]
winit = { git = "https://github.com/anomalyco/rune", rev = "3845da27466cc649437e1543cb51b8ec115df99c" }
sctk-adwaita = { git = "https://github.com/anomalyco/rune", rev = "3845da27466cc649437e1543cb51b8ec115df99c" }
parley_engine = { git = "https://github.com/anomalyco/rune", rev = "3845da27466cc649437e1543cb51b8ec115df99c" }
wgpu-hal = { git = "https://github.com/anomalyco/rune", rev = "3845da27466cc649437e1543cb51b8ec115df99c" }
naga = { git = "https://github.com/anomalyco/rune", rev = "3845da27466cc649437e1543cb51b8ec115df99c" }
```

Rune is MIT. It provides wgpu/winit/parley/taffy/accesskit, spring motion,
`rune-kit` components, and headless `--snap`/`--tree` tooling.

## 8. Harness LLM functions (7)

Each is stateless: typed input document in, typed JSON out. The CTM loop owns all
state. Shapes are versioned by `CONTRACT_VERSION`.

| # | Function | Input (fields) | Output |
|---|---|---|---|
| 1 | `reason_tick` | `goal, eval_criteria, tick, working_memory, stm_tail, ltm_hits, tool_catalog, mounted_servers, failed_approaches` | `ActionIntent` |
| 2 | `compose_message` | `purpose, key_facts[], surface_uri?, locale` | `{text}` |
| 3 | `audit_and_eval` | `goal, eval_criteria, stm, artifacts, last_action, tool_results` | `{pass, score, gaps[], next_hint?}` |
| 4 | `plan_subtasks` | `goal, eval_criteria, tool_catalog, constraints` | `{subtasks: PlannedSubtask[]}` |
| 5 | `summarize_stm` | `stm[], prior_mtm` | `{mtm[], salient[]}` |
| 6 | `distill_memory` | `mtm, outcome, existing_artifacts` | `{drafts: ArtifactDraft[]}` |
| 7 | `analyze_failure` | `failed_approach, stm, tool_errors, eval_gaps` | `{why_failed, anti_pattern, new_approach, rewind_to_tick?}` |

`ActionIntent` is exactly the spec's enum, with one required extension on
`execute_ptc` so a program can actually run:

```json
{"intent":"execute_ptc","runtime":"typescript|python|rhai",
 "objective":"...","required_servers":["calc"],
 "script":"// generated program using typed tool stubs"}
```

`reason_tick` must never return user prose. Prose exists only through
`compose_message` via `ui.converse`.

## 9. CTM tick and memory

```
tick: context -> reason_tick -> dispatch(execute_ptc | communicate | spawn_plan |
      pivot_strategy | check_done) -> append event -> checkpoint
```

- `execute_ptc`: run the script with typed tool stubs; record tool calls.
- `communicate`: `compose_message` -> `ui.converse`.
- `spawn_plan`: A2A children; join `all` or `any`.
- `pivot_strategy`: BLAKE3 the failed approach, restore checkpoint, persist an
  `anti_pattern` artifact.
- `check_done`: `audit_and_eval`; pass -> completed, else continue.

Memory layers: Working (per tick) + STM (last N ticks) -> MTM (session summary,
`summarize_stm`) -> LTM (`artifacts`, pgvector + FTS, `distill_memory` +
`maintain_ltm`). Without pgvector, retrieval is FTS-only and the degraded mode is
recorded in the task metadata.

## 10. PTC contract

```rust
pub struct ToolCatalog { pub tools: Vec<ToolSpec> } // from tools/list
pub struct PtcOutcome { pub value: Value, pub tool_calls: Vec<ToolCallRecord>, pub error: Option<String> }

#[async_trait]
pub trait PtcRunner: Send + Sync {
    async fn run(&self, script: &str, catalog: &ToolCatalog) -> Result<PtcOutcome>;
}
```

- Typed stubs: TS `.d.ts` + `callTool`, Python `.pyi` + `call_tool`, Rhai native
  functions.
- Rhai always on. TS (`deno_core`) and Python (`pyo3`) behind `ts`/`py` features;
  default falls back to `node`/`python3` subprocess and errors clearly if absent.
- Sandbox: wall-clock timeout, memory cap, no ambient network; tools only through
  the MCP bridge.

## 11. Headless UI harness

```
mcplex --snap <png> --tree <txt> --script <json> [--trace]
```

`--script` input events:

```json
[{"type":"key","key":"cmd+k"},{"type":"text","text":"open settings"},
 {"type":"click","key":"omnibar.result.0"},{"type":"wait","ms":120}]
```

Tree assertions use stable keys: `area.main`, `area.secondary`, `area.bottom`,
`tool.<name>`, `omnibar`, `viewer.<kind>`, `surface.<id>`.

## 12. Version

`CONTRACT_VERSION = 1`. A change edits this file first, bumps the version, and
lands before dependent code.
