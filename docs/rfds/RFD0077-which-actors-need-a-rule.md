# RFD0077 — Which actors need a rule?

Local experiment, 27 December 2026. This trial uses the typed rules in
[chain](../../lib/chain/) and the searches in [study](../../lib/study/).
The [avatar](RFD0075-in-world-avatars.md) and
[creature](RFD0076-what-a-wolf-inherits.md) implementations keep their existing APIs.

Ivo approves the word *red*. Ada edits it to *blue* and pulls the press.
Should the press print? What if an editor changed the policy in between?
Who can ask, which text was approved and which policy now applies are
three different questions.

## Put the decision with the receiver

The avatar locates an action and checks the current invitation. The receiver
decides what the action means. **Give a receiver a rule when someone else
relies on its decision.** The chain owner recognizes retries before it calls the rule.
A receipt is useful when a caller may have to ask again. A search is useful when an edit could break an earlier promise.

| Receiver | Decision | What to keep |
| --- | --- | --- |
| Press | Can this author print this revision? | The edition, its approval and the policy in force |
| Keeper | Is Scout asking for another four ticks or retrying the last request? | A receipt for each accepted command and the time of the first model edit |
| Model publisher, if several people edit it | Does this edit apply to the parent edition the author saw? | The published declarations and their basis. This is a possible next use. |

Discovery, room membership and action keys stay in the [avatar library](../../lib/avatar/).
Rendering and MCP still project the same actions. A copied part gets fresh private state.
Copying a part confers no claim on the original owner's decisions or receipts.

A creature inherits named transitions and settings. The engine compiles each
part into a shared table. Its states, timers, path choices and per-creature
settings still run in the engine. One accepted edit can affect many creatures.
Recording every creature's timer would obscure who authorized the edit.

## What an approval promises

The [press](../../examples/press/) calls the actual workshop verbs on a private
draft. Its typed state includes the exact line. That lets a reader reconstruct the notice somebody saw, even after
the next edit.

Two edits expose the distinction between code and data.

* Keeping an approval across edits lets Ada print *blue* with Ivo's approval
  of *red*. From the empty press it takes four actions. Starting from the
  outstanding approval it takes two. The proposal exists only for the search.
* Limiting future lines to 24 Unicode scalars can preserve a longer approved
  edition. Before the handover, the old rule tries the author's pull on a
  copy under the new rule. It checks the resulting notice and discards it.
  The handover itself prints nothing. The author can still print once.

The [search](../../examples/press/search.ultra) remembers the last approved
revision independently of the press. A claim based only on a witness field
could agree with the very bug it was supposed to find. A separate search
requires a path to a successful print. Refusing all requests would fail it.

The first world has Ada and Ivo, two revisions, and two possible lines
per revision. A second world allows Pica to approve a current or superseded
edition and the editor to make the change once. A finished search covers
only the saved policy, state, world and moves it checked. The tests check
long lines separately. They compare the original verbs with fresh live
workshops, including refusals and the exact broadcast bytes. The 45 editor
moves belong to the experiment. The other 1,576 requests have counterparts
in the workshop.

## What the keeper must remember

With health fixed at 12, Ash starts fleeing and Birch stays calm. A retry of
`wait 4` must leave the clock at four. A fresh request for the same wait
advances it to eight. The keeper verifies the current offer before looking
up a receipt. Revoking and regranting access leaves the old offer invalid.

At tick nine, consider two histories with the same three-tick recovery time.

| Tick of the edit | Ash at tick nine |
| --- | --- |
| 4 | Calm for six ticks. The shorter timer was already due when the edit arrived. |
| 9 | Calm for one tick. Ash finished the old eight-tick timer before the edit. |

The [keeper](../../examples/lookout/) stores the current tick and the first
edit tick. It reconstructs the report using the actual wolf engine. This is
enough for waits and one idempotent shortening. Health changes, feeding and
new encounters would require the corresponding history or a fuller snapshot.

Shortening recovery changes the model's data. It keeps the same keeper rule.
Changing which promises the press makes to authors changes its policy.
That is where `chain_adopt` and `transfer` help.

## What to adopt first

Start with the press. If this becomes the workshop's implementation, let
the typed edition own the decision and let the avatar verb translate input
and render the result. This comparison adapter deliberately calls the
existing verb so the two paths can be tested against one another.

Use a keeper receipt when a client supplies a stable command number across
retries. Bind the caller to its authenticated seat outside the rule. The
action key identifies a live offer. A command number identifies an intention
to act on that offer. A second click on the same offer can be a new command.

The trial uses in-memory owners and fixed seats. It runs beside the live
workshop and lookout. It adds no wire fields or persistent storage. A host
that needs crash recovery must save the accepted frame before releasing
its notices and arrange deduplication at the receiving end. A record alone
cannot guarantee that an external effect happened exactly once.

Run `ultra run examples/press` and `ultra run examples/lookout` from the
checkout. Run `ultra test examples/press/tests/suite.ultra examples/lookout/tests/suite.ultra`
to repeat the comparisons and replay checks.
