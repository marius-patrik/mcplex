# Rune Shell — Headless Subplan

Rune is drivable headless by design. The shell is therefore not a display-bound
risk: it is built and verified by agents in CI, and the same harness drives the
end-to-end tests.

## 1. Dependency

Pinned in `CONTRACTS.md` §7: `anomalyco/rune` at rev
`3845da27466cc649437e1543cb51b8ec115df99c`, with the required
`[patch.crates-io]` block for `winit`, `sctk-adwaita`, `parley_engine`,
`wgpu-hal`, `naga`.

Build the shell behind the `gui` feature so the headless kernel and servers do
not pay Rune's compile cost:

```sh
cargo run -p mcplex --features gui -- --snap target/ui.png --tree target/ui.txt
```

## 2. Headless surface

| Flag | Output | Used for |
|---|---|---|
| `--snap <png>` | rendered frame | visual regression |
| `--tree <txt>` | element tree with keys/roles/labels | structural assertions |
| `--script <json>` | scripted input run | interaction tests |
| `--trace` | timing/event trace | motion and state checks |

The script schema:

```json
[
  {"type": "key",   "key": "cmd+k"},
  {"type": "text",  "text": "open settings"},
  {"type": "click", "key": "omnibar.result.0"},
  {"type": "wait",  "ms": 120}
]
```

## 3. Chrome module map

| Module | Responsibility | Headless proof |
|---|---|---|
| `ui/state.rs` | `AppState`: tabs, focused server, tools, resources, omnibar FSM | tree shows state |
| `ui/layout.rs` | recursive split/tab tree across main, secondary, bottom | keys `area.main`, `area.secondary`, `area.bottom` |
| `ui/dock_bar.rs` | activity dock: app menu, server toggles, capability routes | clicking a toggle flips a key |
| `ui/toolbar.rs` | one button per tool in the focused server's `tools/list` | tree has one `tool.<name>` per tool |
| `ui/omnibar.rs` | 5-state FSM + floating output + arg stepper + approval gate | scripted typing reaches each state |
| `ui/viewers.rs` | `mcplex://settings`, `mcplex://servers`, `ui://surface`, JSON/table/text/image | opening each URI yields a viewer key |

## 4. Omnibar FSM (frozen)

1. `TabBound` — focused tab's `_meta["ui/omnibarTool"]` value.
2. `AgentPrompt` — plain text + Enter -> ACP `session/prompt`.
3. `SlashCommand` — `/` -> harness/core commands.
4. `GlobalSearch` — `>` or `cmd/ctrl+k` -> fuzzy over tools + resources.
5. `ToolArgStepper` / `ApprovalGate` — steps `inputSchema` properties; locks for
   `elicitation/create` or A2A `input-required`.

## 5. Acceptance

- `--snap` writes a non-empty PNG of the expected dimensions.
- `--tree` contains `area.main`, `area.secondary`, `area.bottom`, one
  `tool.<name>` per advertised tool, and the omnibar node.
- A script types `/servers`, selects it, and the servers tab opens.
- A script selects a parametric tool, steps two args, and the call is dispatched
  to the mock server; the transcript records the args.
- A patch on `ui://surface/<id>` updates the surface node without a full rebuild.

## 6. Risks

- Rune's git rev moves: pin the rev and vendor a checkout if CI is offline.
- Headless GPU needs a software adapter on CI: use Rune's headless path, not a
  window; if the runner lacks a GPU, fall back to the CPU adapter Rune selects.
- Motion timing makes snapshots flaky: assert on the element tree first, PNG
  second, with a tolerance.
