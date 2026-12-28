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

## Can each reader tell what the rule will decide?

A change to a rule can make it depend on information a reader lacks.
`study_sees rules start view budget` looks for two requests that look
the same to one reader but produce different answers.

The author writes two functions on the type of `view`. The first names
the readers and what each sees before hearing the answer. The second
selects what else they need to work out beyond the reply or refusal
reason. Here only the caller judges a request. The caller knows its body
and needs only the reply or reason.

```ultra
struct Screen (unused)
fn Screen.sees<S, W> (self, p:StudyPoint<S, W>, m:StudyMove<W>) -> Vec<StudyView> effects(alloc)
  readers = vec_new<StudyView>
  vec_push readers (study_view m.request.who m.request.body)
  return readers

fn Screen.result<S, W> (self, p:StudyPoint<S, W>, m:StudyMove<W>, d:ChainDecision<bytes>) -> bytes effects(alloc)
  return bytes_new 0
```

Add one `study_view reader shown` for each person who should be able to
judge this move. Name each person once with a nonempty byte string. Use a
stable name. Return an empty list for moves outside the question. Return
`0` if the projection failed. An empty byte string for `shown` is a valid
view that reveals nothing.

The function gets copies of the point before the move (`p.from` is zero)
and of the proposed move. Make the projection deterministic. Include only
visible fields, even for the rule and request. Encode multiple fields
unambiguously, for example with lengths. Use the application's own
projection and choose the required readers independently of successful
delivery. The search cannot detect a reader you never listed.

The search saves the reader names and views before it calls `result`.
That function receives fresh copies of the starting point and move,
plus the decision in the form used by the chain owner. For typed rules
the new state in `chain_change d` is already encoded as bytes.

The search always compares the outcome and its numeric reply or refusal
reason. It also compares the bytes from `result` for every reader of
this request. Return `bytes_new 0` if the reply or reason is enough.
Return `0` if the required result is unavailable. The [sealed sale](../../examples/chain/audience/sealed.ultra)
selects the recipient of a message because the reply alone cannot name
the winner. You can also select a field of the new state or the next
rule. Use separate checks if readers need to work out different facts.

A move with no readers skips `result`. A request for a missing fact leaves
a gap. The search counts refusals and accepted moves to known states.

`verdict` is `STUDY_BROKEN` for a witnessed disagreement, `STUDY_HOLDS`
for a complete search with judgments and no disagreement, and
`STUDY_UNSETTLED` otherwise. Invalid input or a failed projection invalidates
the search. Check `why == STUDY_EXHAUSTED` before treating counts as complete.
A budget or missing fact can leave a valid pair but incomplete totals.

- `cases.asked` counts judgments, one per attempt and reader. `cases.views`
  counts distinct pairs of reader and visible bytes.
- `cases.unclear` counts views with more than one answer. `cases.covered`
  counts all judgments in those groups.
- `cases.conflicts` contains one example per unclear view. For a group `g`,
  read `g.reader`, `g.shown`, `g.one.source` and `g.other.source`. Each source
  has the accepted `history`, the saved point `before`, the pending `move`,
  its outcome `code`, the reply or reason in `detail`, and the extra bytes in
  `result`.

For a short complete program, run `ultra run examples/chain/reservation`. The
[Lending example](../../examples/chain/lending/visibility.ultra) uses three
readers for every reservation. Run `ultra run examples/chain/lending/views`.
The check compares current views. The [memory example](../../examples/chain/lending/recall.ultra)
adds remembered observations with a separate search over pairs of histories.
A consistent answer can still violate a rule you meant to enforce. See [RFD0091](../../docs/rfds/RFD0091-decisions-constrained-by-partial-visibility.md).

For answers collected outside this search, use `use study/views` and
`cases = study_cases<T>`. Call `cases.add reader shown answer source` with
three byte strings and a source of type `T`. The table copies the bytes.
Keep the source stable. A rejected row returns 0 and sets `cases.invalid`.
The table records disagreements among the examples supplied. It gives
no verdict about coverage.

## Read the result of a state search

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
