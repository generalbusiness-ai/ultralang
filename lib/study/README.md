# Search a rule from any state

`study` tries a rule on many possible sequences of requests, and tells you whether a
condition holds for all of them or can be met by at least one. It uses [the same
functions](../chain/rules.ultra) as the owner of a chain, including the check that
runs when a rule is replaced. It works on copies, so a search leaves the real owner
unchanged and delivers no messages.

[RFD0038](../../docs/rfds/RFD0038-testing-across-time.md) explains when to use a
search and what the results mean. For a complete example, run `ultra run
examples/chain/lending/main.ultra`.

```ultra
point = study_point id state world
answer = study rules point (fn_ref(choices)) STUDY_CAN (fn_ref(day_is_free)) 4000
```

`rules` connects each rule's ID to a function. Create it with `chain_rules`, and add
each rule with `chain_define rules id run`. A rule takes `(state:bytes,
q:ChainInput, facts:bytes)` and returns a `ChainDecision`. If you plan to search
from old entries, keep the functions for the old rules as well.

## Describe what could happen

You supply a function, `choices(point:StudyPoint) -> vec`, that lists what could
happen next. Each item in the list is a `study_move request facts next_world`. The
search passes the request and the facts to the rule, and if the rule accepts, it
continues from the resulting state with `next_world`. Pass zero for `next_world` to
leave the world unchanged. Return an empty list if nothing further can happen.

`world` holds whatever affects the future but isn't part of the rule's state, such
as the current time, the list of members or a message on its way to another owner.
The search treats two points as the same only if the rule, the state and the world
are all equal. If something matters and you leave it out of `world`, the search may
skip a case that it should have tried. If nothing else matters, use `bytes_new 0`.

When a rule sends a message, the search doesn't deliver it. To find out what happens
when the message arrives, record it in `world` and have `choices` return a request
for its delivery.

Every request in a search is treated as a new one from an authenticated caller. To
test repeated requests or requests that name an older entry, use `chain_submit`.

A search can also follow a change of rule. Register each possible change with
`chain_transfer rules old next convert check reason`. The old rule has to accept the
request first. `convert(approved)` then returns the state in the form that the new
rule expects, and `check(approved, carried, successor)` tries the new rule on that
state and returns 1 if it behaves correctly. If the check fails, the request is
refused with the reason you gave. If a change hasn't been registered, the search
reports a gap, as described below.

## Say what to look for

A claim is a function that returns 1 if a condition is met and 0 if it isn't.

| Kind | What the function receives | What the search looks for |
| --- | --- | --- |
| `STUDY_ALWAYS` | `claim(point)` | A state in which the condition fails. The starting state counts. |
| `STUDY_STEP` | `claim(before, move, after, change)` | An accepted request for which the condition fails, including one that leaves the state as it was. `change` contains the reply and the messages. |
| `STUDY_CAN` | `claim(point)` | A state in which the condition is met. |

A point has the fields `rule_id`, `state` and `world`, and a move has `request`,
`facts` and `world`. The functions are passed as untyped values, so the compiler
can't check their arguments. Use `fn_ref` with exactly these arguments, and make sure
that the result depends only on them.

## Read the result

`verdict` is `STUDY_HOLDS`, `STUDY_BROKEN` or `STUDY_UNSETTLED`, and `why` gives the
reason. If the search found the state or the request that it was looking for, `path`
contains the requests that lead to it, in order.

A search is unsettled when something prevented it from being complete. The last
argument to `study` limits how many requests it tries, and it may have reached that
limit. There may also be a gap, which means that a rule needed a fact that you didn't
supply, or that a rule or a change wasn't registered. The search continues past a gap
and can still find a definite answer elsewhere.

`attempts` counts the requests that were tried, including the ones that were refused.
`accepted` counts those that were accepted, and `states` counts the different points
that were reached. If `accepted` is zero, a claim about every accepted request holds
without having been tested, so check your scenario.

[The tests](study_test.ultra) cover incomplete searches, loops and changes to the
world. [An adapter](../../examples/chain/lending/study.mjs) uses the same
[search](walk.ultra) for rules that have been compiled to WebAssembly.
