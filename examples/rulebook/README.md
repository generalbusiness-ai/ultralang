# Edit a dire wolf together

Una wants Ash to play when a visitor comes close. Her first edit would leave
Ash playing forever. She adds a way back to calm in the same request.

```text
when play calm 4 0 5 playing
after playing 3 calm
```

Rook saw an earlier version. He reads Una's change and lowers the threshold
for fleeing from 20 to 5. Ash has already been playing for two ticks. She
returns to calm one tick later, then stays calm at health 10.

Run [the example](main.ultra) and [its tests](tests/suite.ultra) from the checkout root.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ultra run examples/rulebook
ultra test examples/rulebook/tests/suite.ultra
```

## Edit together over MCP

Start the [room](room.ultra) with `ultra run examples/rulebook -- --mcp`
to work as Una. The `--pair` option gives Una standard input and output,
and Rook descriptors 3 and 4 in the same process.

Use `avatar_look` to find the model's three actions. Call each by its
current key. Start with `read`, then try `try_event` with
`{"channel":1,"value":12}`. The fresh wolf flees. Call `edit` with

```json
{"request":1,"basis":0,"edits":"set bravery 5\nwhen play calm 4 0 5 playing\nafter playing 3 calm"}
```

The same health event now leaves the wolf calm. With
`{"channel":4,"value":2}` it plays. Each preview starts a fresh wolf
and leaves the model alone. If Rook was also looking at version 0, he
has to read version 1 before making his first change. A refused edit
leaves his request number free.

## What a member can change

The [rulebook](lib.ultra) stores local declarations for one dire wolf model.
It inherits the wolf's `wound` rule on channel 1 and an eight-tick recovery.
Naming a new rule `wound` replaces the injury rule, even if the new rule
uses another channel. Use `drop when wound` to restore it.

| Edit | Effect |
| --- | --- |
| `set bravery N` | Change the default threshold for fleeing. |
| `when NAME FROM CHANNEL LOW HIGH TO` | Add or replace an event rule. Both ends of the range count. |
| `after FROM TICKS TO` | Add or replace the timer for a state. |
| `drop set bravery`, `drop when NAME`, `drop after FROM` | Remove a local declaration and reveal any inherited one. |

Use single spaces and one edit per line. A final newline is optional. Names
start with a lowercase ASCII letter and take up to 32 lowercase letters,
digits or underscores in all. Numbers are decimal from 0 to 2147483647,
without leading zeros. New event rules use channels 2 and up. Timers need
at least one tick. A request holds up to 4096 bytes. The model holds up to
64 local declarations.

A setting, event and timer may share a name. Each can be edited once per
request. The rule compiles the entire result before recording it. Two local
ranges for the same state and channel must be disjoint. Every state must be
reachable from calm and have a path back. This checks the graph assuming
the required events can happen. It makes no promise about when a visitor
will send them.

## Connect it to a host

Open `chain_open start_rulebook` and use `chain_versions<Rulebook>`. The host maps
Una and Rook to `rulebook_member 1` and `rulebook_member 2` from their authenticated
sessions. Anyone can compute these IDs. Pass the member ID,
request number, edits and the head the member read to `chain_request_at`.
An exact retry returns the first receipt. A changed request with the same
accepted number conflicts. A refusal or stale version leaves the number free.

Use only entries the owner committed or verified by replay. The writer checks
that the state matches its saved digest and that each entry follows the last.
Keep one `WolfEditions.new` writer per model history. A copied or replaced
installation has a new `record` and needs its own writer. Start with
`writer.next book.tip` and pass accepted entries to `writer.next` in order.
Use `avatar_entry_at` to read any intervening versions. Share the resulting
[edition](../../pkg/UltraEngine/runtime/prototype/) among creatures. Each
creature can adopt it between turns. A creature whose current state was
removed keeps its earlier edition until it can adopt the change.

Use `rulebook_edition entry` for a standalone snapshot with a fresh writer.
The [chain](../../lib/chain/) records the edits. To recreate a particular
creature's life, the host also needs the events, ticks and adoption times.
