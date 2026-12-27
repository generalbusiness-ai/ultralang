# Give creatures a model

Use a model when many creatures follow the same rules but remember
different things. A writer publishes an `Edition`. Spawn as many creatures
as you like from it. A child receives its parent's edition once per edit.

```ultra
use UltraEngine/runtime/prototype

test two_dire_wolves
  wolf = Model.new 0
  wolf.set "bravery" 20
  fear = wolf.part "fear" "calm"
  assert fear.below "wound" "calm" 1 "bravery" "flee"
  assert fear.when "sight" "calm" 2 0 12 "watch"
  assert fear.after "flee" 8 "calm"

  dire = Model.new wolf
  local = dire.extend "fear"
  assert local.when "cornered" "calm" 2 0 2 "guard"
  pack = dire.publish (wolf.publish 0)
  assert_ne pack 0
  ash = pack.spawn
  birch = pack.spawn
  assert birch.set "bravery" 5
  assert_eq (ash.send 1 12) 1
  assert_eq (birch.send 1 12) 0
  assert_eq (ash.state "fear") "flee"
  assert_eq (birch.state "fear") "calm"

  assert ash.step 4
  assert fear.after "flee" 3 "calm"
  next = dire.publish (wolf.publish 0)
  assert ash.adopt next
  assert birch.adopt next
  assert_eq (ash.state "fear") "calm"
  assert_eq (ash.actor "fear").elapsed 1
  assert_eq (birch.get "bravery") 5
  assert_eq (birch.send 2 2) 1
  assert_eq (birch.state "fear") "guard"
end
```

Run [the lookout](../../../../examples/wolves/) to follow two hungry wolves, change a timer mid-run and choose a path around a rock.

## Write a model

| Operation | Effect |
| --- | --- |
| `m = Model.new parent` | Choose the one writer this model follows. Use 0 for a root. |
| `m.set key value` | Set an integer default. Use application keys for assets, starting contents or trusted code. |
| `r = m.part name initial` | Start a fresh part. It replaces the entire part of that name. |
| `r = m.extend name` | Add to a local part or inherit a part and its initial state. |
| `r.when name from channel lo hi to` | Accept the inclusive signed range on this channel. |
| `r.below name from channel key to` | Accept a payload strictly below this creature's current setting. |
| `r.after from ticks to` | Set the single positive timer for a state. |
| `plan = m.publish parentEdition` | Resolve defaults, rules and state names. Pass 0 at the root. |

Names must be nonempty. The initial state and the endpoints of the rules
declare the states. A rule name belongs to a part. Reusing it replaces
the whole declaration. With distinct names, the nearest matching model
wins. Local rules on the same state and channel must be disjoint. A
threshold reserves the whole channel in that state for that writer.

To reveal an inherited value, part, event or timer, remove the local
entry with `map_del m.settings key`, `map_del m.parts name`,
`map_del r.events name` or `map_del r.timers from`. Publish the result.
Each writer keeps its own declarations. Treat published fields as read-only.

Check the return value of each edit. Invalid operations return 0.
Publication also returns 0 for a missing inherited part, missing threshold
setting, wrong parent, older parent revision or exceeded [table limit](../behavior/).
A failed publication leaves the draft available to repair and consumes
no revision. The same parent edition can support several local edits.

## Run a creature

- `c = plan.spawn` creates one independent [actor](../behavior/) per part.
  `c.state name` returns the state name or `""` for an absent part.
  `c.actor name` gives access to its clock and last accepted payload.
- `c.send channel payload` gives all parts the event and returns the
  number that accepted it. `c.step ticks` advances all their clocks.
  Both run without allocation. A negative step or clock overflow fails
  before any clock moves. For a group, check `c.can_step ticks` on
  every creature before advancing the group.
- `c.get key` reads a setting. A missing key reads as 0. Use
  `map_has plan.slots key` to distinguish absence. `c.set key value`
  overrides an existing key. `c.clear key` reveals its current default.
- `c.adopt next` accepts only a newer edition from the same writer.
  Apply it between turns. Surviving parts keep state by name, last payload
  and elapsed time. Shortened timers can fire immediately. An unknown
  active state or missing local key rejects the whole change. Keep the
  old edition, clear the override, or explicitly spawn a fresh creature.

The writer can send the same edition to every follower. Deliver each change
in order when the history matters. Skipping a shorter timer can leave a
creature in a different state even after it receives the newest rules.

## Keep editions alive

An edition shares untouched parts with its parent. Keep the writer
identities, immutable declarations, names and all referenced tables alive
for every reader. Allocate creatures and their overrides in long-lived
storage. Switching to a new part or setting layout can allocate during
`adopt`. Retire an arena only after every reader has released its contents.
The [tests](tests.ultra) include a two-arena handoff.

[RFD0078](../../../../docs/rfds/RFD0078-inheritance-for-actor-behavior.md) explains
why an edition also carries rules hidden by more specific ones.
The [benchmark](../../../../bench/engine/prototype/) checks that the
compiled form agrees with direct lookup.
