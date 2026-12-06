# Verification Matrix

Every row is a command with a pass condition. The verifier runs this in a fresh
context and cannot edit the tree.

## Static

| Command | Proves | Phase |
|---|---|---|
| `cargo fmt --check` | formatting | all |
| `cargo clippy --workspace --all-targets -- -D warnings` | lint clean | all |
| `cargo metadata --no-deps` | manifests resolve | P0 |

## Client kernel

| Command | Proves |
|---|---|
| `cargo test -p mcplex --no-default-features` | store, revisions, resources, pool unit tests, offline |
| `cargo test -p mcplex --features embedded-db -- --ignored` (opt-in) | migrations + CRUD on embedded Postgres |
| `cargo run -p mcplex --no-default-features -- cli --help` | CLI surface |
| `cargo run -p mcplex --no-default-features -- cli tool call calc echo --args '{"text":"hi"}'` | stdio MCP round-trip |
| revisions test: 5 edits -> undo 5 -> redo 5 | state and blake3 identical |
| resources test: subscribe -> patch | cache and event reflect delta |

## Servers

| Command | Proves |
|---|---|
| `cargo test -p mcp-gateway` | mock LiteLLM; models/complete/embed; upstream-down error |
| `cargo test -p mcp-ui` | AST compose/patch/converse; `ui://surface` round-trip |
| `cargo test -p mcp-harness` | scheduler DAG, CTM mock loop, memory, PTC (Rhai) |
| `cargo test -p mcp-harness --features py,ts` (opt-in) | embedded Python/TS runners |
| initialize + `tools/list` per server over stdio | protocol compliance |

## Shell (headless)

| Command | Proves |
|---|---|
| `cargo run -p mcplex --features gui -- --snap target/ui.png --tree target/ui.txt` | renders; tree non-empty |
| `--script tests/ui/open_tab.json` | scripted open-tab transcript |
| `--script tests/ui/arg_step.json` | omnibar arg stepper dispatches a tool call |
| `--script tests/ui/approval.json` | approval gate approves/rejects |
| tree assertions | `area.*`, `tool.<name>`, omnibar node present |

## Protocol + e2e

| Command | Proves |
|---|---|
| `cargo build -p mcp-harness` | produces the ACP/e2e harness binary (tests skip without it) |
| `cargo test -p mcplex --test acp` | session/new, prompt, update stream |
| `cargo test -p mcp-harness --test a2a` | AgentCard + tasks/sendSubscribe SSE |
| `cargo test -p mcplex --test e2e` | root task -> thought + plan + completed (`MCPLEX_LLM_SCRIPT`) |
| e2e headless script | UI tab updates from ACP events |

## Security / hygiene

| Check | Proves |
|---|---|
| `git grep -nE 'BEGIN (RSA|OPENSSH|EC) PRIVATE KEY|sk-[A-Za-z0-9]{20,}'` | no secrets |
| no `PATCH /repos` calls in scripts | lifecycle goes through Repo admin |
| no custom wire protocol outside `_meta` | standard protocols only |
| dependency audit | no unexpected network at test time |

## Pass condition

All P0/P1 rows green; P2/P3/P4 rows green or an explicit known limit in
`README.md`; verifier sign-off with no open P0/P1 findings.
