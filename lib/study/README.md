# Search a rule from any state

`study` tries a rule on many possible sequences of requests, and tells you whether a
condition holds for all of them or can be met by at least one. It uses [the same
rules](../chain/rules.ultra) as the owner of a chain, including the conversion and the
check that run when a rule is replaced. It works on copies, so a search leaves the real
owner unchanged and delivers no messages.

[RFD0082](../../docs/rfds/RFD0082-search-from-any-state.md) explains when to use a
search and what the results mean. For a complete example, run `ultra run
examples/chain/lease`, which uses [this scenario](../../examples/chain/lease/futures.ultra).

```ultra
start = study_start rule_id state world
always = study_always rules start claim 4000
possible = study_can rules start claim 4000
```

`rules` is the value that you give to an owner, which is either a `ChainVersions<S>` or a
`ChainRules`. `rule_id` and `state` are the saved ID and bytes. To start from an entry,
use `entry.rules` and `entry.state`. If you plan to search from old entries, keep the old
versions of the rule as well.

## Describe what could happen

`world` holds whatever affects the future but isn't part of the rule's state, such as the
current time, the list of members or a message on its way to another owner. Choose a type
`W` for it, and give the type these functions:

| Function | What it does |
| --- | --- |
| `W.moves (p:StudyPoint<S, W>) -> Vec<StudyMove<W>>` | Lists what could happen next. |
| `W.save (self) -> bytes` | Turns the world into bytes. |
| `W.load (b:bytes) -> W` | Turns those bytes back into a world. |

`S` is the type of the rule's state, or `bytes` if you use a `ChainRules`. The point `p`
has the fields `rule_id`, `state` and `world`.

Each item in the list is a `study_move request facts next_world`. The search passes the
request and the facts to the rule, and if the rule accepts, it continues from the
resulting state with `next_world`. Pass `p.world` to leave the world unchanged. Return an
empty list if nothing further can happen.

The search treats two points as the same only if the rule, the saved state and the saved
world are all equal. It loads every point from those bytes, so a field that `save` leaves
out has no effect on anything that follows.

When a rule sends a message, the search doesn't deliver it. To find out what happens
when the message arrives, record it in `world` and have `moves` return a request for its
delivery.

Every request in a search is treated as a new one from an authenticated caller. To
test repeated requests or requests that name an older entry, use `chain_submit`.

A search also follows a change of rule, using the same conversion and check as the owner.
If the program has no way to convert the state for the next rule, the search reports a
gap, as described below.

## Say what to look for

A claim is a type with a function `holds (self, p:StudyPoint<S, W>)`, which returns 1 if a
condition is met and 0 if it isn't. The type can have fields, such as the client that the
claim is about. Make sure that the result depends only on those fields and on `p`.

| Call | What the search looks for |
| --- | --- |
| `study_always` | A point at which the claim fails. The start counts. |
| `study_can` | A point at which the claim holds. The start counts. |

`p.from` describes how the search arrived at the point, and it is 0 at the start. Use it
for a claim that compares the state before and after a request:

| Field | What it contains |
| --- | --- |
| `p.from.before` | The previous point |
| `p.from.move` | The request, the facts and the world that follows |
| `p.from.change` | The accepted result, including the reply and the messages |

The search tests the claim after every accepted request, including one that leads back to
a point that it has already reached.

## Read the result

`verdict` is `STUDY_HOLDS`, `STUDY_BROKEN` or `STUDY_UNSETTLED`, and `why` gives the
reason. If the search found the point that it was looking for, `path` contains the
requests that lead to it, in order.

A search is unsettled when something prevented it from being complete. The last argument
limits how many requests it tries, and it may have reached that limit. There may also be a
gap, which means that a rule needed a fact that you didn't supply, or that a rule or a
conversion wasn't available. The search continues past a gap and can still find a definite
answer elsewhere.

`attempts` counts the requests that were tried, including the ones that were refused.
`accepted` counts those that were accepted, and `states` counts the different points
that were reached. If `accepted` is zero, the claim was tested only at the start, so check
your scenario.

## Use a finished search again

When `study_always` finishes and the claim holds, the result contains every point that the
search reached.

- `study_covers result start` returns 1 if a later state is one of them. The rules, the
  scenario and the claim have to be the ones that you searched with.
- `study_confirm rules result claim` tests every point again and confirms that no request
  leads outside them. It takes about as long as the search. Use it to check a result
  before you rely on it.

Both return 0 for a result of `study_can` that found what it was looking for, and for a
search that is broken or unsettled.

[The tests](study_test.ultra) cover incomplete searches, loops, changes to the world and
the two functions above. [An adapter](../../examples/chain/lending/study.mjs) uses the same
[search](walk.ultra) for rules that have been compiled to WebAssembly.
