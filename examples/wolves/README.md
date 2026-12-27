# Two wolves at the lookout

Ash and Birch are dire wolves. A keeper watches the pair. As Scout,
you can report danger, advance time and ask the keeper to change the
wolf model while the pack is running.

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

Call `avatar_look`. Find each verb on the keeper's `pack` part. Call the
tool named by its `action` field with the arguments below. Use `report`
after any request to see what happened. Numeric values run from 0 to 100.

| Verb | Arguments | What to look for |
| --- | --- | --- |
| `health` | `{"value":12}` | Ash flees below 20. Birch has a personal threshold of 5 and stays calm. |
| `wait` | `{"value":4}` | Both are hungry. Ash heads around a rock toward the den. Birch heads for food. |
| `shorten` | `{}` | Change recovery from eight ticks to three. Ash has already spent one tick back in calm. Repeating the edit is harmless. |
| `feed` | `{}` | Ash eats one of her two rations. Birch keeps both of hers. |
| `distance` | `{"value":2}` | The dire wolves guard and howl. |
| `wait` | `{"value":2}` | They calm down. |
| `distance` | `{"value":3}` | The wolf rule still applies at this distance. Both watch. |
| `report` | `{}` | Read the keeper's latest report. |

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
different player. [The server](main.ultra) runs that turn after each
complete MCP frame, including successive requests in the same read.

[The tests](tests/suite.ultra) also deliver a short-lived change through
one-slot mailboxes. The two wolves finish with identical rules and
different clocks. [RFD0076](../../docs/rfds/RFD0076-inheritance-for-actor-behavior.md)
explains why the order of accepted changes matters.
