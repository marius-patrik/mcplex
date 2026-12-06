# mcplex

Universal agent-native workspace OS. Pure Rust, standard protocols only.

- **MCP** (`rmcp`) for tools, resources, and the client's own self-MCP server.
- **ACP** between the Rune shell and the agent harness.
- **A2A** for fractal delegation, local and remote.

One client binary, three modes: `mcplex` (Rune GUI), `mcplex cli`, `mcplex mcp`.
Standalone servers: `mcp-gateway`, `mcp-ui`, `mcp-harness`.

## Status

Phase 0/1: headless core. The GUI lands in Phase 4; see `docs/PLAN.md`.

## Quickstart (headless)

```sh
cargo test --workspace --no-default-features
cargo run -p mcplex --no-default-features -- cli --help
```

Persistent state uses embedded Postgres by default (`--features embedded-db`) or
`MCPLEX_DATABASE_URL`. `--ephemeral` uses an in-memory store for tests.

```sh
cargo run -p mcplex -- cli server add --id calc --name Calculator \
  --transport stdio --cmd mcplex --args mcp
cargo run -p mcplex -- cli tool list calc
cargo run -p mcplex -- cli tool call calc echo --args '{"text":"hi"}'
```

Time travel over workspace KV:

```sh
cargo run -p mcplex -- cli kv set greeting '"hello"'
cargo run -p mcplex -- cli kv set greeting '"world"'
cargo run -p mcplex -- cli undo
cargo run -p mcplex -- cli redo
```

## Layout

```
crates/mcplex     unified client (GUI | CLI | stdio MCP)
servers/mcp-gateway  LiteLLM model router
servers/mcp-ui       generative UI surfaces
servers/mcp-harness  CTM + A2A agent harness
docs/PLAN.md         DAG, ownership, acceptance
docs/CONTRACTS.md    frozen interfaces
```

## Rules

- No custom wire protocol. Extensions live in MCP `_meta`.
- Server-authoritative state; the client holds no business logic.
- 1:1 human/agent parity: both drive the same servers and tabs.
- No secrets in the tree.
