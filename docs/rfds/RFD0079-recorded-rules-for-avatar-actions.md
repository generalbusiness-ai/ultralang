# RFD0079 - Recorded rules for actions that others rely on

- Feature Name — `avatar_record` and `avatar_command`
- Status — Experiment in [the press](../../examples/press/),
  [the lookout](../../examples/lookout/) and [the rulebook](../../examples/rulebook/)
- Start Date — 2026-12-27
- Builds on — [RFD0081](RFD0081-recorded-decisions-and-rule-changes.md) (recorded decisions),
  [RFD0082](RFD0082-search-from-any-state.md) (search),
  [RFD0083](RFD0083-avatars-as-the-interface.md) (avatars),
  [RFD0078](RFD0078-inheritance-for-actor-behavior.md) (inheritance)

## Summary

In an avatar world (RFD0083), an object checks who is asking and then decides what to
do. That is enough for most actions. Some decisions matter for longer. A client that has
lost the reply needs to know whether its request was carried out, and a person who was
promised something needs that promise to survive a change to the object's rules.

This RFD proposes that an object makes such decisions with a rule from the `chain`
library (RFD0081), which records each accepted request and gives the caller a receipt.
The avatar library continues to decide which actions are visible, and most objects need
no rule. A press can change its policy while an approval is outstanding. A visitor can
safely repeat a request to the keeper of wolves. Two members can edit one wolf model
without losing each other's work.

## The problem

RFD0083 leaves three questions open:

- **Did my request take effect?** Scout asks the keeper to let four ticks pass, and the
  connection drops before the reply arrives. If Scout asks again and the first request
  had succeeded, eight ticks pass. A notice or an action key can't settle this, because
  neither identifies the request that Scout made.
- **Does a new rule respect what was already agreed?** Ivo has approved the line "red".
  An editor then changes the rules of the press. Ada should still be able to print
  "red", and she shouldn't be able to print "blue" with the approval that Ivo gave for
  "red".
- **What exactly was approved, and under which rules?** The press stores only its
  current line. Once Ada has composed another one, the press can no longer show which
  text Ivo saw.

## The solution

An action passes through two decisions, each made in one place:

1. **The avatar library decides whether the action is available.** It checks the
   location of both objects, the invitation and the action key, as before.
2. **The object's rule decides what the request does.** The rule is an ordinary function
   of the object's state and the request. If it accepts, the library saves the request,
   the result and the identity of the rule as an entry in a chain, and returns a
   receipt.

Each member numbers their requests to an installation, starting at one. A retry of
the same command returns the original receipt. Using its number for a different
command is refused. When an editor replaces the rule, the old rule first tries
the new one on the current state, and refuses it if it would break a promise. The
entries show who approved which text, and which rule was in force.

### Which objects need a rule

We suggest using a rule if someone else relies on the decision after it has been made:

| Object | The decision | Does it need a rule? |
| --- | --- | --- |
| Press | May this author print this edition? | Yes. An approval has to remain valid, and a print must happen once. |
| Keeper | Is this a new request to wait, or a repeated one? | Yes, if clients can lose replies. |
| Model with several authors | Was this edit made to the version that the author saw? | Yes. A stale edit could undo somebody else's work. |
| Creature | How does it react to an event? | No. The behavior tables of RFD0078 are faster, and nobody needs a receipt for each reaction. |
| Room, menu, reading of notices | What can be seen, and how is it shown? | No. This can be worked out again at any time. |

Copying a part gives the new owner a fresh state. The receipts and promises of the
original stay with the original.

### A rule belongs to one installation

`avatar_record` gives a part a starting state and a function that calls the typed
rule. Installing the part opens a new chain. Each `avatar_command` translates its
validated arguments into the request the rule expects. A regular verb such as
`status` can read a copy of the committed state without recording a request.

For example, Scout sees `record`, `version` and `lastRequest` on the keeper's
`wait` action in `avatar_look`. The first time, Scout sends
`{"request":1,"value":4}`. The library supplies the member from the controller
and records the verb with the request. The JSON-RPC ID only pairs a message with
its reply. A new connection can use a different ID for the same request.

Only an acceptance spends a number. The [dispatcher](../../lib/avatar/lib.ultra)
checks the offer again, and the [owner](../../lib/avatar/record.ultra) looks up
the request before running the rule. It checks the destination and text of any
notice before committing. A repeat returns the same receipt without sending
the notice again.

If the invitation has since been withdrawn, the old action key fails even on a
retry. Scout can still call `avatar_receipt` with the original `record` and
`request`. This reads a copy kept by Scout's avatar. It reveals only the two
numbers, the accepted version and the reply. It neither runs a verb nor reads the
keeper's current state. Another member has a separate set of receipts.

## Example 1: changing the rules of a press

The [press](../../examples/press/lib.ultra) from the workshop accepts three requests:
compose a line, approve an edition and print it. Only the author can print, and only
after somebody else has approved. The state of the rule contains the number of the
edition, the line itself, the author, the person who approved it and whether it has been
printed.

The rule calls the same functions as the workshop does, on a copy of the state. We can
therefore compare the two directly.

### Finding a mistake before it is adopted

Suppose that somebody finds it tedious to ask for a new approval after every correction,
and proposes that an approval should survive an edit by the same author. The search from
RFD0082 looks for a sequence of requests that prints something nobody approved. Starting
from an empty press, it finds four steps:

```text
Ada compose {"base":0,"line":"red"}
Ivo approve {"revision":1}
Ada compose {"base":1,"line":"blue"}
Ada pull {"revision":2}
```

If the search starts from a press where Ivo has already approved "red", the last two
steps are enough. The real press is unaffected, because a search works on copies.

The condition that the search tests has to be independent of the press. The press stores
a name in its `witness` field, and the faulty rule keeps that name when the text
changes, so a condition that looked only at this field would be satisfied. The
[search](../../examples/press/search.ultra) keeps its own note of which edition was last
approved. It also checks that a line *can* be printed, because a press that refuses
everything would pass the first test.

### Adopting a change that keeps a promise

A second proposal limits new lines to 24 characters. A longer line may already be
approved when the rule changes, and its author should still be able to print it.

Before handing over, the old rule asks the new one to print the approved edition on a
copy of the state. It checks the result and discards the copy and the notice.

The editor tries two versions of the limit. The first also applies to lines already
on the press. It would prevent Ada from printing the line Ivo approved, so the press
refuses the change. The second applies only to new submissions. Ada can print the
approved line, and the press refuses the same text when she submits it again.

In a [separate test](../../examples/press/tests/suite.ultra), the editor tries the
first version again after Ada has printed. The press now accepts the same change.

### What was checked

| Participants | Situations reached | Requests tried | Accepted |
| --- | ---: | ---: | ---: |
| Ada and Ivo | 29 | 464 | 72 |
| Ada, Ivo, Pica and an editor who can introduce the limit | 90 | 1,621 | 293 |

Both searches finished without finding a print that lacked approval. They cover two
editions with two possible lines each, and both lines are short. Lines above the limit
and the stricter limit on existing editions are covered by separate tests.

For each request, the tests also build a real workshop, make the same request there, and
compare the answer, the state and the text of the notice. This was done for all 464
requests of the first search and for 1,576 of the second. The other 45 are requests by
the editor, which the workshop doesn't have.

## Example 2: repeating a request to the keeper

In the [lookout](../../examples/lookout/lib.ultra), Ash and Birch have both been hurt.
Ash is fleeing and will calm down after eight ticks. Scout can ask the keeper to let
time pass, or to shorten the recovery time to three ticks.

Scout asks for four ticks as request number 1, and then sends the same request again.
The keeper returns the first receipt, and the clock stays at four. Scout shortens the
recovery time with request number 2. When Scout asks for four more ticks as request
number 3, the clock moves to eight. A client that repeats a
request after a lost reply uses the old number, and a person who presses the button
twice on purpose produces two numbers.

### What the keeper has to remember

RFD0078 explains that the time of a change matters. This is Ash at tick nine, after the
same change made at two different times:

| Recovery shortened at | Ash at tick nine |
| --- | --- |
| Tick 4 | Calm for six ticks, because the shorter time had already passed when the change was made |
| Tick 9 | Calm for one tick, because Ash recovered after the original eight ticks |

The keeper therefore stores two numbers: the current tick, and the tick at which the
recovery was shortened. When a report is needed, it creates the wolves again and runs
the real engine up to that point. The tests compare the result with the live example for
every combination of the two numbers up to tick 12.

Two numbers are sufficient because this keeper accepts only two kinds of request. If
visitors could also feed the wolves or hurt them, the keeper would have to store the
complete list of requests or a full copy of the state of the wolves.

Shortening the recovery changes the wolves' model. The keeper's own rule stays the same,
so no change of rule is recorded. In the press, by contrast, the limit on new lines
changes what the press promises to its authors, and is recorded as a change of rule.

## Example 3: editing a wolf together

Una and Rook can see the same [rulebook](../../examples/rulebook/room.ultra).
Una reads version 0 and sends a single request.

```json
{"request":1,"basis":0,"edits":"when play calm 4 0 5 playing\nafter playing 3 calm"}
```

The editor compiles the whole batch before accepting it. Either line on its own
would fail. Together they let Ash play for three ticks and return to calm.
If Rook's first request also names version 0, the owner refuses it as stale.
After reading version 1 he can submit his edit with `basis` set to 1, still using
his own request number 1. Either person can use `try_event` to see how a fresh
wolf reacts.

The chain stores the local declarations. Each host compiles the editions it
needs and delivers them to running creatures. `avatar_entry_at` lets it catch
up one accepted version at a time. Reconstructing a particular creature's life
also takes the events it received and the ticks at which it adopted each edition.

## Limits

- **The host supplies the code.** An editor can change declarations in the model.
  Adding a new kind of rule or a new conversion still takes a change to the program.
- **An installed rule can send one public notice per command.** The host names its
  destination and the installation must be shared with the room. A decision with
  unsupported deliveries is refused before any entry is made.
- **Everything is kept in memory.** For recovery after a crash, the host has to save
  each entry before it sends the reply and the notices. The receiver of a notice also
  has to recognize one that arrives twice.
- **The result of a search covers only the participants, lines and requests that were
  listed.**

## Alternatives

- **Record every action in the world.** This would treat all objects alike. It would
  also store large numbers of entries that nobody needs, and the decision that
  authorized a change would be hard to find among them.
- **Use the action key as the request number.** The key identifies an offer, and it
  stays the same for as long as the offer does. A second click on the same button would
  then be treated as a repetition of the first.
- **Record the state of every creature.** One change to a model can affect many
  creatures. Recording the change and its tick is enough to calculate the others again.
- **Make requests harmless to repeat.** This works for shortening the recovery, where a
  second request has no effect. It isn't possible for "wait four more ticks".

## Open questions

- **How long should a member keep a receipt?** Today the member keeps it until the
  world ends, even if the installation goes away. A persistent world needs a way
  to limit this history without losing a receipt before a client can retry.
- **Can the editor undo a change?** The press can adopt the limit but has no way back.
  Returning to the earlier rule would be another change, with its own check.

## Running the examples

From the root of the repository:

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ultra run examples/press
ultra run examples/lookout
ultra run examples/rulebook
ultra test examples/press/tests/suite.ultra examples/lookout/tests/suite.ultra examples/rulebook/tests/suite.ultra
```

Use `--mcp` on any of the three executables to work with the installed rule.
The press and rulebook also take `--pair` for two clients in one world.
