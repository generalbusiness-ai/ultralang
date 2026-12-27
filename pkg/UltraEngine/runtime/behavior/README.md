# Actor behavior

Use a shared state machine to control a game object or a scripted performance. In this example an impact fires one turret for four ticks. The second turret keeps waiting. The impact strength remains available to drive light intensity during cooldown.

```ultra
use UltraEngine/runtime/behavior

const DORMANT = 0
const FIRING = 1
const COOLING = 2
const IMPACT = 7

fn main () effects(alloc,trap)
  b = behavior_create 3 DORMANT 3
  if b == 0; return 1; end
  if !(behavior_when b DORMANT IMPACT 20 100 FIRING); return 1; end
  if !(behavior_after b FIRING 4 COOLING); return 1; end
  if !(behavior_after b COOLING 12 DORMANT); return 1; end

  left = behavior_actor b
  right = behavior_actor b
  if !(behavior_send left IMPACT 87); return 1; end
  if !(behavior_step left 6); return 1; end
  if left.state != COOLING || left.elapsed != 2; return 1; end
  if left.payload != 87 || right.state != DORMANT; return 1; end
  return 0
```

## Define the transitions

`behavior_create states initial capacity` takes a state count from 1 to 4096, a zero-based initial state and room for 1 to 65536 transitions. States may have no outgoing transitions. The capacity counts both timers and event rules.

| Function | Effect |
| --- | --- |
| `behavior_on b from channel to` | Accept every payload on this channel. |
| `behavior_when b from channel lo hi to` | Accept signed 64-bit payloads from `lo` through `hi`, inclusive. |
| `behavior_after b from ticks to` | Leave the state after this many positive ticks. |
| `behavior_actor b` | Seal the definition and create an independent actor at the initial state. |

Channel IDs range from 0 to 2147483647. For `behavior_on` and `behavior_when`, ranges in one state on the same channel must be disjoint. At most one timer may run in each state. Registering a rule returns 1 on success. A rejected rule returns 0 and consumes no capacity. Constructors return 0 for invalid arguments. Build the first actor before sharing the definition. Additional actors read the same sealed rules. Treat the definition and actor fields as read-only outside this API.

## Generate alternatives from a model

[Creature models](../prototype/) resolve names and overrides before
building the table. Two operations let a generator append alternatives
in order. The first matching rule wins.

- `behavior_otherwise b from channel lo hi to` appends an inclusive range.
- `behavior_below b from channel slot to` compares the payload with a
  setting at a zero-based slot from 0 through 65535. Equality falls
  through to the next alternative.

Call `behavior_send_with a channel payload values` with a `Vec<i64>` of
settings. A table that reads any settings requires the vector to cover
all its slots, even for an event that could take an earlier branch.
Missing inputs reject the event without changing the actor. Ordinary
`behavior_send` supplies no settings.

`behavior_seal b` freezes a table before publication. The first actor
also seals it. To move a live actor to another table, map the state in
your application and call `behavior_resume a b state`. This keeps the
last payload and advances the new state by the actor's age. A deadline
that has already passed takes effect immediately. An invalid state
leaves the actor and the proposed table alone.

## Run the actor

- `behavior_send a channel payload` returns 1 when a rule matches. It stores the payload and resets elapsed time, including on a transition back into the same state. Unmatched events return 0 and leave the actor unchanged.
- `behavior_can_step a ticks` checks a step without writing. Use it to check a group before advancing any actor.
- `behavior_step a ticks` advances by a nonnegative integer. A timer fires exactly at its deadline. Surplus time enters the destination state, which may itself have a timer. Timers preserve the last accepted payload. A negative step or an unrepresentable elapsed time returns 0 and leaves the actor unchanged.
- `behavior_reset a` restores the initial state and clears elapsed time and payload. To scrub backwards, reset and replay the same inputs in the same order.

Call order decides what happens at a deadline. To route an event to the new state, advance to its tick before sending it. For a pulse at tick zero, send it immediately after creating or resetting the actor. Use the same unit for timer lengths and steps, whether that is a simulation tick or a film frame.

Sending, stepping and resetting allocate nothing. Event lookup scans only the current state's rules. Timers can loop. The closing edge remembers the cycle length so a large step can skip whole periods. Inspect `a.state`, `a.elapsed` and `a.payload` for the final result. If every intermediate transition matters, step one tick at a time.
