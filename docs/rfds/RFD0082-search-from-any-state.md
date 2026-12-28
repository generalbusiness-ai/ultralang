# RFD0082 - Searching for problems from any state of a program

- Feature Name — `study`
- Status — Draft, with a working library in [`lib/study`](../../lib/study/)
- Start Date — 2026-12-24
- Builds on — [RFD0081](RFD0081-recorded-decisions-and-rule-changes.md) (recorded decisions)
- Works beside — [RFD0072](RFD0072-executable-semantics.md) (executable semantics)
- Used by — [RFD0079](RFD0079-recorded-rules-for-avatar-actions.md) (actions in an avatar
  world)

## Summary

`ultra check` finds out whether any sequence of transactions can break an invariant of a
program, and it always begins with the program's declared defaults. A running program
has usually moved far away from its defaults. When its rules are about to change, the
question is what could go wrong from the state that it is in now.

This RFD describes a library, `study`, that can start from any state: the current one,
one that was recorded last month, or the one that a new version would take over. You
give it a rule as described in
[RFD0081](RFD0081-recorded-decisions-and-rule-changes.md), a starting point, a list of
the requests that people might make, and a condition to test. It tries those requests in
every order, by calling the same function that makes the real decisions. If the
condition can be broken, it returns a shortest sequence of requests that breaks it.

If one of the requests replaces the rule, the search carries on with the new rule. If
the search finishes without finding a problem, it returns the states that it reached,
which can be used later to approve a change without searching again.

The library is about 430 lines of Ultra, and it adds no new syntax.

## The problem

RFD0081 begins with [an
example](RFD0081-recorded-decisions-and-rule-changes.md#example-shortening-a-lease-that-someone-holds)
in which client A holds a lease on a shard until tick 10. An operator then shortens the
length of a lease from ten ticks to five. Both versions pass `ultra check`, which
explores every state that can be reached from their defaults. We want to know something
different: could the new version take the shard away from A before tick 10?

`ultra check` can't answer this, because it has no way to know that a lease already
exists, or that A has been told it will last until tick 10. It would need to start from
a state in which both of these are true.

The same need arises in three common situations:

- **People already rely on the program.** Their expectations come from decisions that
  have already been made, so a search has to start from the current state instead of the
  defaults.
- **The rule itself is about to change.** A failure may need some requests before the
  change and some after it, so a search has to follow the change into the new rule.
- **Someone might be slow, or might leave.** The program can't see this for itself, so
  whoever runs a search has to say what to assume.

## The solution

With `study`, we start the search from the lease that A holds:

```ultra
start = lease_start FIVE owner.tip.state 3 first.entry.reply
answer = study_always rules start (alloc NeverCutShort) 4000
```

The search finds a problem that takes only one request. If client B asks for the shard
at tick 5, the new version gives it to B.

A search can also include the change of rule. In the lease example, we allow the
operator to ask for either of two edits at any tick. The owner's own check refuses the
bad edit, and the search confirms that A is never cut short in any of the 90 states that
can be reached. If we remove the check, the search finds a failure that takes two
requests.

You can also ask such a question long after a decision was made. A test that somebody
writes today can be run on a state that was recorded last month.

The next sections explain how to describe a search and how to read its answer. After
that, two examples show how a search helps to find the right condition, and what can be
learned from old records.

### When to use `ultra check` and when to use `study`

`ultra check` is the better choice for a machine that is written as a `state` block and
always starts from its defaults. It finds every possible transition by reading the
source, whereas `study` tries only the requests that you list. When you replace such a
machine while it is running, `ultra live swap` makes the same kind of check from its
current values.

`study` is useful in these cases:

| What you have | Where the search starts | What it can tell you |
| --- | --- | --- |
| A rule that is still being designed | Its initial state | Whether a lock, a handshake or a commit protocol can go wrong |
| A state captured from a running program | That state | How an incident could have developed, and which requests would resolve it |
| A current rule and a proposed replacement | The state that the replacement would take over | Whether a new quota, time limit or storage format would harm anyone |
| A chain of recorded decisions | Any entry in the chain | The answer to a question that nobody thought to ask at the time |

## How to describe a search

A search needs a starting point, a scenario and a claim:

```ultra
start = study_start rule_id state world
answer = study_can rules start (held_by B) 4000
```

The **starting point** combines three things. The first two are the rule that is in
force and the state that it has reached. The third, `world`, holds anything else that
affects what happens next but that the rule doesn't store, such as the current time, the
list of members or a message that hasn't arrived yet. The search needs this because two
identical states can have different futures. If client A has crashed, for example,
nobody will renew its lease, although the owner's state looks exactly the same.

The **scenario** is a function of the world's type, called `moves`. It lists the
requests that could be made next from a given point. For each request it also supplies
the facts that the owner would observe, such as the time, and the world that would
follow. This is part of the scenario for the lease, in which either client may ask for
the shard at any later tick:

```ultra
fn World.moves (p:StudyPoint<Lease, World>) -> Vec<StudyMove<World>> effects(alloc)
  moves = vec_new<StudyMove<World>>
  told = p.world.told
  for t in p.world.now..(LAST_TICK + 1)
    vec_push moves (study_move (acquire A 1) (tick t) (world t told))
    vec_push moves (study_move (acquire B 1) (tick t) (world t told))
```

The **claim** is a type with a function called `holds`, which tests a condition at one
point. For the lease, the condition is that client A keeps the shard until the tick that
it was told:

```ultra
fn NeverCutShort.holds (self, p:StudyPoint<Lease, World>) effects(alloc)
  return p.world.now >= p.world.told || p.state.held.holder == (lease_id A)
```

The point gives the claim the state and the world as ordinary values. It also has a
field called `from`, which contains the request that led to this point and the point
before it. A claim can use `from` to compare the two. There are two questions to ask
about a claim:

| Call | What it asks | Example | How it is settled |
| --- | --- | --- | --- |
| `study_always` | Does the claim hold at the start, and after every accepted request? | Client A is never cut short. A member who already has more bookings than a new limit allows never gets any more. | One request that leads to a failure disproves it. |
| `study_can` | Can the requests lead to a point where the claim holds? | Client B can still get the shard eventually. | One sequence of requests that gets there proves it. |

The last argument, 4000 in this example, limits how many requests the search will try.

### What the answers mean

A search gives one of three answers. The claim **holds**, it is **broken**, or it is
**unsettled**. The third answer matters because a search can stop before it has looked
at everything. It might reach its limit, or the rule might need a fact that the scenario
didn't supply, or it might reach a rule that isn't available. In each case the search
reports that the question is unsettled, and gives the reason.

The answer also includes the number of states that were reached, the number of requests
that were tried and the number that were accepted. It's worth looking at these. A claim
can hold simply because the rule refused every request in the scenario, which usually
means that the scenario has a mistake in it.

Neither question can tell you that something **will** eventually happen. `study_can`
shows that a sequence of requests exists, but nobody is obliged to make those requests.
If something has to happen by a certain time, you can give the rule a deadline and test
what it does when the deadline passes.

### What a finished search proves

When `study_always` finishes and the claim holds, the result includes every point that
the search reached. We call this set of points the **region**. The claim holds
throughout the region, and every request in the scenario leads from a point in the
region to another point in the region. However long the program runs, it stays inside,
as long as the only requests are ones that the scenario lists.
[RFD0072](RFD0072-executable-semantics.md) proves the same property for a `state` block,
and calls such a set a region as well.

The library has two functions that make use of this:

- **`study_covers result start`** says whether a later state is in the region. In the
  lease example, the search begins with the ten-tick rule at tick 3 and reaches 90
  points. At tick 4 the owner adopts the improved rule. The resulting state is one of
  the 90, so the program knows that A is still safe without running another search.
- **`study_confirm rules result claim`** checks a region again. It takes the points one
  at a time, tests the claim, runs every request in the scenario, and confirms that the
  result is also in the region. It doesn't depend on the order in which the search
  visited the points, so it would notice if the search had skipped one.

A region is only as good as its scenario. In RFD0072, the proof also has to show that
the list of actions is complete, and this can be done for a `tx` because its parameters
have declared ranges. A scenario is a list that a person wrote. The result for the lease
says that A is safe until tick 12, for the requests that these two clients and the
operator are assumed to make.

The rule in force is part of every point, so a region can include points from before and
after a change of rule. If you alter the code of a rule, the scenario or the claim, the
region no longer applies and you need a new search.

### Including other machines in the scenario

A rule knows only about its own state and the request in front of it. If the system
includes other machines, the scenario has to represent what they might do.

For example, the scenario for the lease tries each request at every tick from now until
tick 12. This covers the case in which a request is delayed on its way to the owner.
`world` can record that a message has been sent and hasn't arrived, or that a client is
paused. The search also considers sequences in which a message never arrives, because it
doesn't require any particular request to be made. You don't need to include repeated
requests, since the owner recognizes those before it runs the rule.

Each search follows a single owner. If you need to test how several owners interact,
Ultra's [deterministic fiber scheduler](../../lib/fiber/dst.ultra) can run them together
and vary the order in which they act.

## Finding the right claim

The first condition that you write down is often slightly wrong, and a search can help
you to discover that. [Lending](../../examples/chain/lending/) is an example of a tool
library with one drill, which its members can book by the day. One of the members, Rita,
is a steward and can change how many days each person may book. Our
[scenario](../../examples/chain/lending/scenario.ultra) has three members and three
days.

We begin with a limit of two days each that can't be changed. The search reaches 61
states. It tries 1,098 requests, of which 270 are accepted, and it confirms that nobody
ever has more bookings than the limit allows.

Next, we let Rita change the limit. The same claim now fails after three requests: Una
books Monday, Una books Tuesday, and Rita reduces the limit to one. Una has two bookings
under a limit of one, although the program has done nothing wrong. She made both
bookings when they were allowed, and the club should honor them. It was our claim that
needed to change.

What we want to know is whether anyone who is over the limit can go further over it. To
test that, we compare each member's bookings before and after every accepted request,
and require that `after ≤ max(before, limit)`. The search now reaches 183 combinations
of rule and bookings. It tries 3,843 requests, of which 1,233 are accepted, and the
claim holds for all of them.

The claim makes this comparison by using `from`. You can see it by running `ultra run
examples/chain/lending/main.ultra`. The program finds the three requests, submits them
to a real owner, and then replays the entries. The result applies only to this scenario,
with three members who all stay in the club and three days that can be booked. A larger
scenario would be needed to say anything about a fourth day or about a member who
leaves.

## Asking questions about the past

Each entry in a chain records the request, the facts that the owner used and a digest of
the state that resulted. With a saved copy of that state, or by replaying the chain up
to that point, you can start from any entry. This allows you to ask several kinds of
question:

| Question | Where to start | What to do |
| --- | --- | --- |
| Is this record correct? | The first entry | Replay every request, using the rule that was in force at the time. |
| Did we keep a promise that we made? | Any part of the chain that has been replayed | Test a claim on each recorded request. |
| What would have been different under a new rule? | The state before each request, taken one at a time | Give that request and its original facts to the new rule. |
| What could happen next? | Any entry, including an old one | Run a search with a scenario of your choice. |

As an experiment, we generated [a chain of 300
entries](../../examples/chain/lending/tests/history.mjs) and used it to evaluate a
proposed limit. Four of the entries are changes of rule, and the other 296 are bookings
and releases. The proposed rule would have refused 33 of those 296 requests. It would
also have accepted 516 of the 894 requests that had been refused at the time. A chain
contains only accepted requests, so we had to keep a separate list of the refused ones
in order to calculate the second figure.

### An example: could every booking still be released?

In the first version of Lending, only the person who booked a day could release it. We
used the same chain to ask whether that could cause a problem. For every entry, and for
every day that was booked at that point, we searched for a sequence of requests that
would free the day. The scenario allowed members to release their own bookings, and to
try to reclaim a day from someone who had left the club.

| Assumption | Booked days that could be freed | Booked days that could not |
| --- | ---: | ---: |
| Everyone stays in the club | 2,024 | 0 |
| The person who booked the day has left for good | 0 | 2,024 |

This shows that the problem existed from the very first booking. If Una had left the
club while she had the drill booked for a day, nobody could ever have freed it. We
couldn't have learned this from the chain alone, because it doesn't say who might leave.
It was also important for the scenario to say that the person had left permanently. If
the search had been allowed to bring Una back, it would have reported that she could
release the day herself.

We fixed this by allowing another member to reclaim a day, once the owner has confirmed
that the person who booked it has left.

## Using searches to approve a change

A search can take a long time, and its result depends on the scenario that somebody
chose. We therefore recommend using searches to inform people who are considering a
change, and using a smaller, fixed check to decide whether the change is allowed.

Lending works in this way. When someone asks to change the rule, the current rule
provides [a short list of examples](../../examples/chain/lending/promises.ultra) for
each day that is booked. The new rule has to let the person who booked that day release
it, and it has to let another member reclaim the day if that person has left. Each
example is run on a copy of the state, and must free that day without affecting any
other booking.

The new rule must also agree to apply the same examples when it is replaced in turn.
Otherwise, a new rule could behave well now and still allow the rule after it to ignore
the existing bookings.

These examples are intended to catch honest mistakes. They can't protect against an
author who writes a rule that recognizes the examples and treats them differently from
real requests.

If a group's decision depends on the result of a wider search, the result should be kept
with the proposal. It should say which entry the search started from, which rule was
tested, what was claimed, what was assumed, how far the search went and what it found.
Including a digest of this report in the proposal shows which version of it people were
looking at when they voted. Replaying the chain later doesn't repeat the search.

## What this needs from Ultra

`study` uses type parameters ([RFD0058](RFD0058-type-parameters.md)) and functions that
belong to a type ([RFD0054](RFD0054-type-functions.md)). A scenario and a claim receive
the program's own types, and the compiler reports an error if one of their functions is
missing. An earlier version of the library passed them as function references, which are
plain integers, so a function with the wrong arguments could be passed by mistake.

The search saves every point as bytes and loads it again before using it. Two points are
the same only if those bytes are the same. A field that somebody forgets to save is
therefore missing from every later step, and the search never treats two different
points as one. This costs time, and it means that each world needs a `save` and a `load`
function. If Ultra could derive these two functions from a type, a scenario would be
shorter.

It may eventually be possible to generate some requests automatically from the types of
a request and its facts. A type can't express everything that a scenario does, however.
It can't say that someone who has left the club stays away, or how Una is likely to
react when her request is refused.

We considered adding a `spec` syntax or an option to `ultra check`. A library is enough
for now, and it leaves the language unchanged.

## Prior work

**Starting from a real state.** [CrystalBall][crystalball] explored possible failures
starting from snapshots of a running distributed system. [Foundry][foundry] can run the
tests for a smart contract against a copy of a blockchain at a chosen block.
[Arvo][arvo], the kernel of Urbit, calculates its state from a log of events.

**Checking that a change is safe to continue from.** RFD0072's paper on [live
updates](../../formal/papers/02-live-updates.md) proves which states a program can
safely resume from after its code has been replaced.

**Checking recorded events.** [PObserve][pobserve] checks the events that a service has
logged against a specification written in P. [CCF][ccf] checks traces of its
implementation against a TLA+ model. In our approach, the recorded program itself
determines what can happen next, and a separate claim says what is desirable.

**Reasoning about incomplete information.** [Schneider][schneider] explains which
properties can be enforced by watching a program and stopping it when it is about to do
something wrong. [Bauer, Leucker and Schallhart][bauer] use three possible answers when
only part of a program's behavior has been observed. We also use three, and a search
that reaches its limit is one more reason for an answer to be unsettled.

**Keeping a record of decisions.** The [decision logs][opa] in Open Policy Agent show
how useful it is to keep the inputs and results of each decision. They also show that
such records can contain private information, which has to be protected.

[arvo]: https://docs.urbit.org/urbit-os/kernel/arvo
[bauer]: https://www.isp.uni-luebeck.de/sites/default/files/publications/TUM-I0724_1.pdf
[ccf]: https://ccf.dev/main/architecture/verification.html
[crystalball]: https://www.usenix.org/legacy/events/nsdi09/tech/full_papers/yabandeh/yabandeh_html/
[foundry]: https://www.getfoundry.sh/guides/fork-testing
[opa]: https://www.openpolicyagent.org/docs/management-decision-logs
[pobserve]: https://p-org.github.io/P/advanced/pobserve/gettingstarted/
[schneider]: https://www.cs.cornell.edu/fbs/publications/EnfSecPols.pdf
