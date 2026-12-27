# Two wolves at the lookout

Ash and Birch are dire wolves. A keeper watches the pair. As Scout,
you can report danger, advance time and ask the keeper to change the
wolf model while the pack is running. You can also address either wolf.

Run the story from the repository root with the native Ultra CLI.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ultra run examples/wolves
```

## Try the same experiment over MCP

Build the executable at a new path. Give your client the absolute path
to the binary and the `--mcp` argument.

```sh
ultra build examples/wolves -o "$PWD/wolves"
```

```json
{
  "mcpServers": {
    "lookout": {
      "command": "/absolute/path/to/wolves",
      "args": ["--mcp"]
    }
  }
}
```

Call `avatar_look`. The keeper wears `pack`. Ash and Birch each wear `wolf`.
Call the tool named by the chosen action's `action` field. Use the keeper's
`report` after a request to see both wolves. Numeric values run from 0 to 100.

| Verb | Arguments | What to look for |
| --- | --- | --- |
| `health` | `{"value":12}` | Ash flees below 20. Birch has a personal threshold of 5 and stays calm. |
| `wait` | `{"value":4}` | Both are hungry. Ash heads around a rock toward the den. Birch heads for food. |
| `shorten` | `{}` | Change recovery from eight ticks to three. Ash has already spent one tick back in calm. Repeating the edit is harmless. |
| Ash's `feed` | `{}` | Ash eats one of her two rations. Birch keeps both of hers. |
| `distance` | `{"value":2}` | The dire wolves guard and howl. |
| `wait` | `{"value":2}` | They calm down. |
| `distance` | `{"value":3}` | The wolf rule still applies at this distance. Both watch. |
| `report` | `{}` | Read the keeper's latest report. |

Use `avatar_look` with `{"object":4}` to see just Ash. Her `inspect`
action returns her own report. Her `follow` action takes `{"enabled":true}`.
Read the first report and later changes with `avatar_events`, starting at
`{"after":0}`. Set `enabled` to `false` to stop. If Ash withdraws an
invitation, Scout must follow again after receiving a new one.

The server also has two other modes.

- `--live` advances the pack once a second, including while a client is silent.
- `--compact` keeps time under Scout's control and exposes seven fixed tools.
  Pass the chosen action key and an `arguments` object to `avatar_call`.

Each process starts a fresh, local world with one connected visitor.
The reports describe the next step from the lookout. The example does
not move the wolves or play audio.

## Where to change it

[The pack](pack.ultra) has two models and two creatures. The wolf defines
fear, hunger and some defaults. The dire wolf adds a close-range response.
A creature owns its remaining rations. The [navigation grid](../../pkg/UltraEngine/navigation/)
chooses an actual first step after the wolf has picked a goal.

[The keeper](keeper.ultra) wears a part with shared requests and a
private `record` action. It reads its own inbox and answers through its
own session. The visitor can neither replace the report nor select a
different player. The wolves have separate mailboxes and private report
writers. [The server](main.ultra) runs `keeper_turn` after each complete
MCP frame, including successive requests in the same read. An embedding
host should do this after each action so that ordering across the three
mailboxes is preserved.

[The tests](tests/suite.ultra) also deliver a short-lived change through
one-slot mailboxes. The two wolves finish with identical rules and
different clocks. [RFD0078](../../docs/rfds/RFD0078-inheritance-for-actor-behavior.md)
explains why the order of accepted changes matters.
