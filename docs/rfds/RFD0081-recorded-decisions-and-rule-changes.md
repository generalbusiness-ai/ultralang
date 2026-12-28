# RFD0081 - Recorded decisions and safe rule changes

- Feature Name — `chain`
- Status — Draft, with a working library in [`lib/chain`](../../lib/chain/)
- Start Date — 2026-12-23
- Extends — RFD0001 (live modification and replay), RFD0025 (effects)
- Works beside — RFD0019 (actors), [RFD0072](RFD0072-executable-semantics.md)
  (executable semantics)
- Used by — [RFD0082](RFD0082-search-from-any-state.md) (search),
  [RFD0079](RFD0079-recorded-rules-for-avatar-actions.md) (actions in an avatar world)

## Summary

A long-running program makes decisions that people and other programs rely on, such as
granting a lease, approving a change or accepting a payment. These decisions are the
**business logic** of an application, and their rules change while the program is in use.
Ultra can already check a program that is written as a `state` block, and can check that
a new version is safe to continue from its current values. Most business logic is
written as ordinary functions, which these checks don't cover. Ultra also keeps no
record of which version made a decision.

This RFD describes a library, `chain`, for such decisions. You write each one as an
ordinary Ultra function, which we call a **rule**. The library records every accepted
request together with its result and the identity of the rule that accepted it, so that
anyone who has the record can run the decision again and compare the results. When a
rule is replaced, the current rule has to approve the change, and the new rule is first
tried on the state that it would take over.

A second library, `study`, uses the same rules to search for future requests that would
cause a problem. [RFD0082](RFD0082-search-from-any-state.md) describes it. When these
are combined, it becomes possible for people, agents and machines to change the rules of
a shared system while it is in use. We believe this provides useful robustness to
agentic apps.

The two libraries are about 1,250 lines and don't require a compiler update. All of the
participants run in one process today. The design is also intended to support
distributed systems, and [a later section](#distributed-systems) explains which parts
are still missing.

## The problem

Two versions of a program can each be correct, and replacing one with the other can
still break a promise. This section shows how that happens, and why the existing tools
don't notice.

### Example: shortening a lease that someone holds

A lease gives one client exclusive use of something for a limited time. Job queues use
leases to hand out work, and clusters use them to choose a leader. Gray and Cheriton
[define a lease][leases] as "a contract that gives its holder specified rights over
property for a limited period of time." They call it a contract because the client plans
its work around the deadline that it was given.

Suppose that two clients, A and B, share some data, and only one of them may write to it
at a time. We'll call that data a shard. The code below is part of an [Ultra
model](../../examples/chain/lease/models/ten.ultra) of the lease. It shows how client B
acquires the shard, and client A has a matching `tx`. The registers `told_a` and
`told_b` hold the deadline that each client was last given. The invariant says that at
most one of those deadlines can still be in the future.

```ultra
inv one_client expr told_a <= now || told_b <= now

tx ACQUIRE_B () effects(state)
  guard holder == 0 || now >= granted + 10
  holder = 2
  granted = now
  told_b = now + 10
```

A lease in this version lasts ten ticks. `ultra check` explores all 2,035 reachable
states and finds that the invariant always holds.

When a client crashes, nobody else can use the shard until its lease runs out, and the
operator decides that ten ticks is too long to wait. They [change each 10 to a
5](../../examples/chain/lease/models/five.ultra). `ultra check` explores all 3,755
states of the new version, and the invariant holds there as well.

The operator then applies the change to the running system at tick 6. Client A had
acquired the shard at tick 0, and was told that it could use the shard until tick 10. If
client B now asks for the shard, the new code works out when A's lease ends by adding
five to the tick at which it was granted. It concludes that the lease ended at tick 5,
and it gives the shard to B. Client A still believes that it has the shard, so for the
next few ticks both clients may write to the same data.

`ultra check` doesn't find this, because it explores each version from its own defaults.
The failure needs a lease that was granted by the old version and is then interpreted by
the new one. If the shard had been free at the time, the same change would have been
safe. We therefore have to test the change against the state that the program is in when
the change is made.

`ultra live swap` does this for a `state` block. It explores what the new version could do
from the current values of the registers. For this change it reports `unsafe continuation
(one_client)`, with `ACQUIRE_B` as the step that breaks the invariant, and it keeps the
old version. This RFD applies the same idea to decisions that are written as ordinary
functions.

### What the existing tools leave open

The lease is one case of a more general gap. Each of Ultra's tools answers a slightly
different question from the one that matters when a running program evolves:

- `ultra check` explores a model from its declared defaults. A running program may have
  moved on from them, into a state that the new version of the model would never reach
  from its own defaults.
- `ultra live swap` checks a `state` block, whose registers are numbers with declared
  ranges, and explores up to 4,096 states from their current values. Business logic often
  works with records, lists, keys and messages as well. A swap also carries each register
  over by name, so it can't calculate a new value from the old ones, which a new version
  may need if it stores something different.
- The source capsule says what a binary was built from. It leaves open which version was
  active for a transaction in the past.

## The solution

The library is for the parts of a program where these gaps matter, which are the
decisions that may later need justification or proof. The idea is to write each of these
decisions as one function, and then to use that same function for four purposes:

| Part | What it does | What it extends |
| --- | --- | --- |
| **Rule** | Decides one request. The function sees only the current state, the request and a few observed facts, so it can also be run on a copy of the state without affecting the program. | `tx` and effects |
| **Record** | Saves each accepted request together with its result and the identity of the rule that accepted it. Anyone who has the record can run the decision again and compare the results. | The source capsule |
| **Change** | Replaces the rule while the program is running. The current rule has to approve its replacement, and the replacement is first tried on the state that it would take over. | `ultra live swap` |
| **Search** | Runs the rule on many possible future requests, starting from any state, and reports the shortest sequence that breaks a condition you care about. | `ultra check` |

A program can use any one of these without the others. This RFD covers the first three
parts, and [RFD0082](RFD0082-search-from-any-state.md) covers search.

A few terms appear throughout. Each piece of shared state has one **owner**, which is
the only part of the program that can accept requests to change it. In the library, an
owner is an ordinary `Chain` value. The owner saves every request it accepts as an
**entry**. Each entry includes a digest of the entry before it, so together they form a
**chain**. When the owner accepts a request, it returns a **receipt** that identifies
the new entry. To **replay** a chain is to start from its first entry and run every
request again, using the rule that was in force for each one.

### The lease example with the library

The [lease example](../../examples/chain/lease/) tests both the original edit and a
better one against the lease that client A holds. You can run it with `ultra run
examples/chain/lease`, and it prints:

```text
Client A owns the shard until tick 10. Its token is 1.
A lost the reply and asks again. It gets the same deadline and token.
The operator wants five-tick leases. Search from the lease A holds now.
  Edit the term: B gets the shard at tick 5, while A still owns it.
  The owner tries that edit on the same lease and refuses to adopt it.
  Keep each deadline: A is safe in all 90 reachable states.
The owner adopts it. That state was in the search, so A is still safe.
The new rule starts at entry 3. B waits, then owns the shard until tick 15.
A wakes up and writes with its old token. The store refuses.
A reader replays 3 entries, each under the rule in force then, and gets the same receipt.
```

All four parts contribute to this result:

- The **rule** for ten-tick leases decides A's request. The program contains two other
  versions of the lease, and each version is a rule of its own.
- The **record** lets A recover its original deadline when the first reply is lost. It
  also gives the reader enough information to check every decision at the end.
- The **change** step protects A from the first edit. Before it adopts a new rule, the
  owner runs that rule on A's lease, sees that it would admit B too early, and refuses
  to adopt it. The second edit stores the deadline of each lease, so the shorter term
  applies only to leases granted from then on.
- The **search** finds the same failure before anyone submits the change. It also shows
  that, with the check in place, A keeps its full ten ticks whatever the two clients and
  the operator ask for up to tick 12. The search returns the states it reached, so when
  the operator makes the change, the program can confirm that the new state is one of
  them.

## How a rule works

A rule works from three things. The **state** contains everything the rule needs to know
about earlier decisions. The **request** says who is asking, and what for. The **facts**
contain whatever the owner observed when the request arrived, such as the current time
or whether the caller is a member. The function returns one of three answers:

```text
rule(state, request, facts)
  → Accept(new state, reply, sends, next rule)
  | Refuse(reason)
  | Need(fact)
```

The state is an ordinary Ultra type. For the lease, it is an enum with one case for each
version of the rule. All three versions store a holder and a tick, and they disagree
about what the tick means:

```ultra
enum Lease
  Ten(Held)              // when the lease began. It lasts ten ticks.
  Five(Held)             // the obvious edit, which also shortens leases in force
  FiveForNew(Held)       // when the lease ends, so a new term covers new leases
end
```

One function, `decide`, contains every version of the decision. This is the beginning of
it, up to the rule for a ten-tick lease:

```ultra
fn Lease.decide (self, q:ChainInput, clock:bytes) -> ChainDecision<Lease> effects(alloc)
  if clock.len != 8; return chain_need ASK_CLOCK; end
  now = chain_word_at clock 0
  if q.who == (lease_id OPERATOR) && q.body.len == 32
    change = chain_accept self 0
    chain_adopt change q.body
    return change
  end
  if q.body.len != 0; return chain_refuse MALFORMED; end
  match self
    Ten(h) =>
      if h.keeps_out(q.who, now, h.at + 10); return chain_refuse HELD; end
      return chain_accept (Lease.Ten(_held q.who now)) (now + 10)
```

If the clock reading is missing, the rule answers `Need`, and the owner can read the
clock and try again. If another client still holds the shard, the rule answers `Refuse`.
Otherwise it accepts the request, and the reply contains the new deadline. Only an
accepted request is recorded. The type of the answer is kept separate from the number
inside it, so a rule can use zero as a reply, a reason or a question without it being
mistaken for a failure.

An acceptance can do two more things. It can list messages to send to other owners, and
it can name a different rule to use for the next request. The rule only describes these
actions, and the owner carries them out after the entry has been saved. The compiler
enforces this separation. A rule is declared with `effects(alloc)`, which lets it build
new values. If it reads a clock, a file, the network or a register, or calls a function
that does, the program doesn't compile.

`match` has to cover every case of an enum. If somebody adds a version of the lease and
forgets to say how it decides, how it is saved or how it is converted, the program
doesn't compile either.

### Saved bytes and rule IDs

An entry has to be readable by a different program, perhaps years later, so it
identifies a rule by a 32-byte ID and a state by the digest of its bytes. The type
supplies the functions that connect the two forms. `Lease.rule` gives the ID of the rule
in force, `Lease.save` turns a lease into bytes, and `Lease.load` takes an ID and some
bytes and returns the lease, or nothing if this program doesn't have that rule.

The library loads the state from its saved bytes before every decision. If `save` leaves
something out, it is therefore missing from the owner's next decision, from a replay and
from a search in the same way, and an ordinary test that makes two requests in a row can
find the mistake.

### Rules that are added while the program runs

A host may learn which rules exist only after it has started. For this case, the library
also has a registry, `ChainRules`, which connects an ID to a function of bytes by using
`fn_ref`. The loan example and Lending use it, and so does the store in the lease
example, whose state is only a number and a value. An owner, a replay and a search
accept either form, and the entries are the same.

The [library reference](../../lib/chain/README.md) lists the calls for running a rule,
submitting a request, sending messages and restoring a saved chain.

## How an owner records a decision

When a request arrives, the owner first checks whether it has already accepted that
request. If it has, it returns the original receipt without running the rule again, even
if the rule has changed since then. If the request is new, the owner gathers the facts,
runs the current rule and, if the rule accepts, adds an entry.

A caller can also set `based_on` to the entry it was looking at when it made the
request. The owner will then accept the request only if that is still the latest entry,
and otherwise returns `CHAIN_STALE`. This is how someone can approve a change without
accidentally approving something that happened after they looked.

### Why requests and facts are kept apart

Suppose that client A asks for the shard at tick 0, and the reply is lost on the way
back. A sends the same request again at tick 3. By then the clock has moved on, and if
requests are signed, the signature may be different as well. The owner still needs to
recognize this as the request that it has already accepted.

It can do so because the request and the facts are stored separately. When the owner
looks for a repeated request, it compares only the parts that the caller chose. The time
belongs to the facts, so a later time doesn't make the request look new. Both are saved
in the entry, because replay needs both. The separation also protects the owner. Since
it collects the facts itself, a caller can't gain permission by claiming to be a member
or by sending a false time.

### What an entry contains

```text
turn   = parent + request + facts
decide = parent.rule(parent.state, request, facts)
entry  = parent digest + request + facts + accepted result
chain  = the entries of one owner, in order
```

An entry contains the digest of its parent, which is the entry before it. If two clients
are both offered a free shard, both of their entries would have the same parent, and the
owner adds only the first one. The second client's request then has to be decided again,
using the new state.

An entry also contains a digest of the state that resulted from the decision. The state
itself isn't included, which keeps entries small. You can save the state separately if
you want to return to that point quickly, or rebuild it by replaying the chain. The
digest lets you confirm in either case that you have the right state.

Refused requests, and requests that need another fact, leave the chain as it was. A
program that also needs a history of refusals has to keep that itself.

## How a rule is replaced

A rule is replaced by a request, like any other change. The current rule decides whether
to accept that request, and the new rule takes effect from the next one. There are three
steps, and each is a separate piece of code:

1. **The current rule approves the change.** It decides who is allowed to make a change
   and which rule should come next. In the lease example, `decide` accepts such a
   request only from the operator.
2. **The state is converted.** The new rule may store its state differently. The
   ten-tick rule stores the tick at which each lease began, while the improved five-tick
   rule stores the tick at which it ends. The conversion adds ten to the starting tick
   of any lease that is still running, so that its holder keeps the full ten ticks.
3. **A check tries the new rule on that state.** For the lease, the check pretends that
   another client asks for the shard at each tick that the holder was promised, and
   confirms that the new rule refuses every time. It then confirms that the new rule
   lets another client in once the lease has ended. If any of this fails, the owner
   refuses the change and the current rule stays in force.

The second and third steps are in a function called `transfer`, which receives the state
that was just accepted and the ID of the next rule:

```ultra
fn Lease.transfer (self, to:bytes) -> ChainDecision<Lease> effects(alloc)
  match self
    Ten(h) =>
      next = Lease.Five(h)
      if to == (lease_id FIVE_FOR_NEW)
        next = Lease.FiveForNew(_held h.holder (if h.free then 0 else h.at + 10 end))
      elif to != (lease_id FIVE)
        return 0
      end
      if !(next.keeps h (h.at + 10)); return chain_refuse CUTS_SHORT; end
      return chain_accept next 0
    Five(_) => return 0
    FiveForNew(_) => return 0
  end
```

`next.keeps` is the check, and it calls the same `decide` that the owner will call after
the change. Returning 0 means that the program has no way to go from one rule to the
other. The converted state must name the requested rule before it is saved.
Two rules may read the same byte as either the number used or the number left.
The library also confirms that the new rule can load the saved state.
A rule that changes the version of its own state
without going through `transfer` is treated as faulty, and nothing is recorded.

A program that uses the registry supplies the conversion and the check as two functions,
once for each pair of rules, by calling `chain_transfer`.

Approval and the check are separate because they answer different questions. The
operator may be fully entitled to change the length of a lease, and may still make a
mistake that harms a client who already has one. The [guide to changing rules while
people use them](../../examples/chain/lending/GUIDE.md) explores this further, using a
shared booking system in which the promises have been made to people.

Going back to an earlier rule works in the same way. The current rule has to approve it,
the state may need to be converted, and the check runs again. The chain then shows both
changes.

A rule that never accepts a request to replace itself can't be replaced. This can be
useful, since it lets an author guarantee that the terms will stay the same. It can also
happen by accident if the author forgets to handle such a request. The library doesn't
currently warn about this.

## When to use it

### Using only one part

A program can import only the part it needs.

| Part | When it is useful on its own | Call |
| --- | --- | --- |
| Rule | A decision has to be tested thoroughly, or made in more than one place. A client can run a server's rate limiter locally, for example, to predict the answer. | The rule itself |
| Record | Decisions are made outside Ultra, perhaps by a person or a language model, and the program has to keep a reliable history of them. | `chain_bind` |
| Change | A server keeps only its current state, and wants to try a new quota or data format on that state before adopting it. | `rules.trial` |
| Search | You are designing a lock or a commit protocol, or investigating an incident from a state that was captured in production. | `study_always`, `study_can` |

If a machine's state fits in a few scalar registers and it always starts from its
defaults, a plain `state` block is still the better choice. `ultra check` works out
every transition from the source, whereas a search has to be told which requests to try.

### Algorithms that use several parts

Many distributed algorithms have a similar shape. One participant makes a decision,
others act on it, and the way the decision is made changes over the life of the system.
The table shows how the four parts would apply to eight of them. For each one it gives
the decision that the rule makes, what is worth keeping in the record, what is likely to
change later, and a question that a search could answer before that change is made.

| Algorithm | The rule decides | The record keeps | What may change | A search could ask |
| --- | --- | --- | --- | --- |
| Shard lease or leader lock | Who has the lease, and until when | A number for each grant, which storage can use to reject writes from an earlier holder | The length of a lease | Can a holder lose its lease early? |
| Reservation across two services | Whether each service reserves, accepts or releases | The message that led to each decision | The rule of either service | Does each reservation send exactly one pickup request? |
| Rate limiter | Whether the bucket has enough tokens | Usually nothing, because old decisions no longer matter | The rate | Can a burst of requests exceed the limit? |
| Payment that is safe to retry | Whether the balance covers the charge | One receipt for each request, so that a retry isn't charged again | Fees and limits | Can a charge exceed the balance? |
| Two-phase commit | Whether every participant has voted yes | The votes and the outcome | The set of participants | Can a participant that has voted still finish if another one leaves? |
| Online schema migration | Whether a write matches the current format | Which format each write used | The format | Can every existing row still be read? |
| Merge queue | Whether this exact revision has the approvals it needs | Who approved which revision | The number of required reviews | Can an approval be applied to a different revision? |
| Shared bookings | Who may reserve or release a day | Every booking and every change of policy | The policy | Can someone lose a booking that they were promised? |

This repository has working examples of three of these: the
[lease](../../examples/chain/lease/), a [loan that involves two
services](../../examples/chain/loan/), and a [tool library with shared
bookings](../../examples/chain/lending/).

The parts fit together because all of them call the same function and use the same kinds
of request and answer. This has some useful consequences:

- Each entry identifies the rule that produced it, so a reader can run that rule on the
  recorded inputs and compare its answer with the recorded one.
- When a search finds a problem, it reports a list of ordinary requests. You can submit
  those requests to a real owner to reproduce the problem.
- A change of rule is recorded as an entry, in the same sequence as the requests around
  it. RFD0001 promises that a program can be replayed exactly from its event log and its
  swap log. For that to work, the reader also has to know where each swap falls among
  the events, because the same swap made one event earlier can lead to a different
  result. Keeping both in one chain preserves that order.
- When a search reaches a request that changes the rule, it carries on with the new
  rule. It can therefore find problems that appear only after a change.
- Any entry can be the starting point of a search. If you think of a new question today,
  you can ask it about the state the program was in last month.

## Distributed systems

Each owner keeps its own state, and the participants communicate only by exchanging
requests, receipts and saved entries, all of which can be sent as bytes. [A small
program](../../examples/chain/lease/split/main.ultra) tests this with two processes on
one machine. A native macOS build saves three decisions to a file, and a WebAssembly
build replays them and arrives at the same receipt.

Drafts, searches and replays all run on a participant's own copy. An agent could write a
new rule, search for problems starting from the latest entry, and send the rule to a
person, who can repeat the search before approving it. The owner is needed only to adopt
the rule. The approval names the entry that the person was looking at, so the owner
refuses it if the chain has moved on since then.

An owner decides one request at a time, because any request might change the rule.
Lamport, Malkhi and Zhou [take the same approach][reconfig] to changing the members of a
replicated service, and point out that it rules out concurrent processing. Unrelated
decisions can have separate owners, so that they don't delay each other. A message from
one owner to another identifies the entry that sent it, so a reader can trace a cause
from one chain to the next.

A host that runs this across machines still has to provide:

- **Networking and identity.** The host carries requests to the owner and authenticates
  the people who send them.
- **Durable storage.** The storage must add an entry only if the chain still ends at
  that entry's parent, so that two owners can't both extend it. `lib/storage` doesn't
  have this check yet, and Ultra provides `fsync` only in its disk simulator.
- **Failover.** A replacement owner needs the same storage, or a consensus protocol such
  as [Raft][raft]. The digests show when a chain has split in two, but something else
  has to choose which branch to keep.
- **Protection from paused clients.** A client might pause until its lease has ended,
  and then write as though it still held the shard. [Kleppmann][fencing] describes the
  usual solution, in which each grant has a higher number than the last and the storage
  rejects a write with an old one. An entry's position in the chain can serve as that
  number.

A chain is designed for decisions where only one of the competing requests can succeed.
Changes that can be merged in any order, such as two people typing in the same document,
are better suited to a conflict-free replicated data type (CRDT), which also works
offline. A team could write a document using a CRDT and use a chain to agree on which
version to publish.

## Cost and limits

### Time and memory

Recording a decision costs more than running a plain `tx`. The library is meant for
decisions such as granting a lease or approving a payment, which happen at most a few
times for each piece of work. A `tx` is a better choice for an inner loop, or wherever
there is no need to explain the decision later.

For each request, the library loads the state from a copy of its saved bytes, and gives
the rule its own copies of the request and the facts. If the rule accepts, the library
saves the new state, loads it once more to confirm that this is possible, and calculates
a digest of the state and another of the entry. We measured this on an Apple M5 Max. The
state was a single block of bytes, and the requests had an 8-byte body and no facts or
messages:

| | With 8 bytes of state | With 48,000 bytes of state |
| --- | ---: | ---: |
| Time to refuse a request | 0.2 µs | 6 µs |
| Time to accept a request | 1.5 µs | 118 µs |
| Memory kept after a refusal | 1.4 KB | 97 KB |
| Memory kept after an acceptance | 3.8 KB | 196 KB |
| Size of the saved entry | 196 bytes | 196 bytes |

A rule whose state has many parts also takes time to load and save them.

The saved entry stays small because it contains a digest of the state instead of the
state itself. Calculating that digest takes most of the time when the state is large. If
a large state contains parts that have nothing to do with each other, you can give each
part its own owner, so that a request handles only the part it needs. An owner that uses
durable storage also has to wait for the storage to confirm each entry before it
replies.

Memory is the more serious cost at present. An in-memory owner keeps each accepted entry
and its state. The copies that were made for the rule are also kept, even if the request
was refused. The compiler releases a function's memory when it can prove that nothing
allocated there is still in use ([RFD0023](RFD0023-call-local-heap-reclamation.md)). At
present a function that returns a newly allocated value is outside that proof, and so is
every function that calls it, which includes most of this library. A long-running owner
with a large state therefore has to be restarted from its saved entries from time to
time. [What this needs from Ultra](#what-this-needs-from-ultra) describes how this could
improve.

### Other limits

The [library reference](../../lib/chain/README.md#how-an-entry-is-stored) gives the
exact bytes of a saved entry. These limits apply to the current version:

- The memory used by an in-memory owner grows with every request, as described above.
- Entries and receipts are not signed. A host that needs to prove who issued a receipt
  can sign it separately. A reader that needs to know whether it has the latest entry
  has to ask someone it trusts.
- The library trusts the program to connect each digest to the right rule, conversion
  and check.
- A check covers only the cases that its author thought of. The library can confirm that
  a check was passed, but it can't tell whether the check was thorough enough.

## What this needs from Ultra

The library is ordinary Ultra code, and it relies on these features:

- **Type parameters (RFD0058) and functions that belong to a type (RFD0054).** The
  library calls `S.decide` and `S.load` for a type `S` that the program supplies. An
  owner can therefore work with a lease as a lease, and the compiler checks the calls.
- **Payload enums (RFD0030).** These keep the three kinds of answer distinct. They also
  make the list of versions explicit, because the compiler checks that the code handles
  all of them.
- **Effect checks.** These ensure that a decision depends only on the state, the request
  and the facts.
- **Function references.** `fn_ref` and `call_ind` let a program add a rule while it
  runs. `fn_ref` rejects a function that has the `io`, `state` or `trap` effect.
- **BLAKE3.** Every rule, state and entry is identified by a digest. The host currently
  decides how the digest of a rule is calculated, which is discussed under [Open
  questions](#open-questions).

Two limitations of the language make the library slower or less convenient than it could
be.

The first concerns writing to memory. A rule needs the `alloc` effect in order to build
its result, and that effect also allows it to change a buffer that belongs to the
caller. The library works around this by giving the rule its own copies of the state,
the request and the facts, which take time to make and stay in memory afterwards. If the
compiler could show that a rule changes only the values that it created, the copies
wouldn't be needed. If it could follow a returned value into the caller, the memory
could be released after each decision.

The second is that a `tx` can't be used as a rule. A `tx` changes the live registers of
the program, and the compiler correctly excludes it, because trying out a decision
shouldn't change anything. If Ultra had a way to run a `tx` on a set of registers
supplied by the caller, `ultra check` could be applied to a rule directly.

## Alternatives

- **Keep separate logs for events and swaps, as RFD0001 describes.** The program would
  then have to record how the two logs fit together, and a crash between the two writes
  could leave them inconsistent.
- **Check both versions together before deployment.** This finds problems earlier and
  covers every state in which the change could happen, but someone has to write a model
  that includes both versions. The two approaches can be used together.
- **Add a `code_change` function to `lib/actor`.** This would be simpler and more
  flexible, and it would suit a program that needs only its current state. It wouldn't
  provide a history, or test what the new code does next.
- **Use the flight recorder from RFD0009.** The flight recorder overwrites its oldest
  events when it runs out of space. That works well for diagnosing recent problems, but
  replay needs the complete history.
- **Store the full state in every entry.** Returning to an earlier point would need only
  one read. However, a program with a 48 KB list of members would add 48 KB to the chain
  for each request, even when the list hadn't changed.
- **Treat facts as part of the request.** A retry would then look like a new request
  whenever the clock or the signature had changed.
- **Add new syntax for rules.** Ultra would need to define how the new form handles
  scope, control flow and error messages. Ordinary functions already have all of these.
- **Pass every state to the rule as bytes.** An earlier version of the library did this.
  Each rule then had to unpack its own state, and the versions of a rule were separate
  functions that nothing connected. The registry still works in this way.
- **Build this into the runtime.** RFD0020 recommends that features should be provided
  by a library whenever a library can do the job.

## Open questions

- **Should an owner be an RFD0019 actor?** For now, the library doesn't depend on
  `lib/actor`, and a small adapter could connect the two. One difference to resolve is
  that an actor's ID lasts only until the program stops, while the address of a chain is
  permanent and could refer to an owner on another machine.
- **How should a rule be identified?** The three examples each do this differently. The
  lease uses fixed labels, the loan calculates a digest of its source code, and
  Lending's web page calculates a digest of a WebAssembly module. Machines that share a
  chain would need to agree on one method.
- **How long should a promise last?** A check protects existing promises from the next
  rule. The author of that rule could drop the check, which would leave the promises
  unprotected when the rule changes again. Lending deals with this by requiring each new
  rule to keep the same checks. It can test this only for the bookings that exist at the
  time, so a change made while there are no bookings can still drop the checks.
- **Should an operator be able to override a rule that can't be replaced?** If so, the
  chain should show clearly that this has happened.
- **What should happen to a message that was sent before its receiver changed its
  rule?** RFD0007 deals with this for actor protocols by allowing new kinds of message
  to be added, while existing kinds stay the same. A chain treats a request as plain
  bytes, so it would need a similar convention.
- **How many past requests should an owner remember?** Forgetting old requests would
  save memory, but the owner would no longer recognize a retry of a request that it had
  forgotten.

## How this relates to RFD0072

[RFD0072](RFD0072-executable-semantics.md) gives Ultra a precise model of what a
transaction does, with proofs. Its paper on [live
updates](../../formal/papers/02-live-updates.md) studies the same gap that the lease
example shows, for a program written as a `state` block, and proves a condition that
closes it. Suppose that there is a set of states that contains the converted state.
Every state in the set satisfies the invariants, and every accepted transaction from a
state in the set leads to another state in the set. It is then safe to continue.
`ultra live swap` now establishes such a set by searching from the converted state
before it commits.

This library applies the same condition to programs whose decisions are ordinary
functions. A search starts from the state that the program is in. When it finishes, the
states that it reached are such a set, and the program can look up a later state in it.
[RFD0082](RFD0082-search-from-any-state.md#what-a-finished-search-proves) describes
this.

The library also covers three things that are outside the model in RFD0072:

- **A change of rule is one of the steps.** The search follows it, along with the
  requests that come before and after.
- **A conversion can calculate the new state.** A swap keeps the registers whose names
  match and gives new ones their defaults. In the improved lease, the new deadline has
  to be calculated from the old starting tick.
- **The record says what people were told.** An invariant describes the state of the
  program. A promise to client A is part of the history, and a search needs it as a
  starting point.

The proofs in RFD0072 cover its own model of `tx`. We have no proofs about this library.

## How this relates to TLA+, Erlang and Smalltalk

| | Before the program runs | When the code changes | Afterwards |
| --- | --- | --- | --- |
| TLA+ | Explores every state of a fixed model. | Can check an upgrade if one model describes both versions. | A recorded trace can be compared with the model, once someone has written a mapping between them. |
| Erlang/OTP | Relies on other tools for model checking. | The programmer writes a `code_change/3` function to convert the state. | The application can keep its own journal. |
| Smalltalk | Relies on other tools for model checking. | Existing objects are [converted][ingalls] when their class changes. | A [file of changes][tek] records the edits that were made to the code. |
| Ultra today | Explores the model from its defaults. | Carries registers over by name and checks the invariants for the current values. | Keeps up to 16 earlier versions, with the values of their registers. |
| This RFD | Runs the rule on possible future requests. | The current rule approves the change, and the new rule is tried on the state it will take over. | Every entry identifies the rule that decided it. |

**TLA+** can check an upgrade before it is deployed, and [Hayden and others][hayden] did
the same for C by merging both versions into one program. This covers every state in
which the upgrade might happen, but it needs both versions in advance. Ultra is intended
for programs that people and agents keep changing while they run, so this RFD tests each
change when it is made, on the state that the program is in. That covers fewer cases,
but it always includes the one that is about to happen.

**Smalltalk** applies an edit the next time that a matching message is sent, which is
convenient for exploratory work. A chain keeps the same rule until the current request
has been decided. It also records requests and changes of rule in one sequence, so a
reader can rebuild the state as well as the code.

**Erlang/OTP** is the closest relative. Armstrong's [thesis][armstrong] describes a
small server in which each request either updates the state completely or leaves it
unchanged (p. 95). We extend that to the reply, the outgoing messages, the choice of
code and the record. OTP leaves an application to store these separately, which suits a
general platform, because many servers need only the current state. For a program that
needs them all, a crash between two writes can leave them inconsistent. A client might
hold a lease without having been told, or a retry might repeat work that was already
done. A chain saves them together in one entry.

Mailboxes, scheduling, timeouts and supervision stay in `lib/actor`. An actor is a
natural place to put an owner, because RFD0019 runs each actor on at most one thread at
a time.

OTP has been used in production since the 1990s, whereas this design has a few examples
and a set of tests that we wrote ourselves. OTP is also more flexible:

- A callback can call another service and wait for the result. A rule has to send a
  message and handle the answer as a later request.
- An operator can force new code onto a running system, and delete the old code
  afterwards. In a chain, the current rule has to agree, and every version has to be
  kept for as long as someone might want to replay its decisions.
- A supervisor restarts a crashed process with a clean state. An owner that is restored
  from its chain returns to the state it had before, where the same request would make
  the rule crash again. The owner therefore has to limit its retries, and report a crash
  separately from a refusal.

## Prior work

**Leases and changes of membership.** [Gray and Cheriton][leases] introduced leases, and
[Kleppmann][fencing] explains why the storage behind a lease has to check a number that
increases with every grant. [Lamport, Malkhi and Zhou][reconfig] describe how a
replicated service can decide on its own next configuration. We apply the same principle
to the code that makes the decisions.

**Checking a change to running code.** [Gupta, Jalote and Barua][gupta] define what it
means for an online change to be valid, and show that no algorithm can decide this for
every program. [Hayden and others][hayden] verify an update by merging the old and new
programs.

**Comparing a program with its model.** [Cirstea and others][cirstea] compared traces
from distributed programs with TLA+ specifications, and found discrepancies in every
program they tried. [Davis and others][davis] tried this at MongoDB, and found it
impractical when the specification was much more abstract than the program. The approach
in this RFD doesn't need a mapping between the two, because the program that was
recorded is also the one that is replayed.

**Actors.** In [Agha's actor model][agha], an actor decides how it will behave when it
receives its next message. A chain does the same with its rule, and also records the
choice and tests it.

**Recording and replaying programs.** [Reliable State Machines][rsm] save a service's
state and its outgoing messages together. [PeerReview][peer] replays the log of a
machine to detect whether it has behaved incorrectly. [Lamport's work on
ordering][lamport] shows why it is enough to know the order of events on each machine,
along with which message caused which event, in order to trace causes across a whole
system.

[agha]: https://ics.uci.edu/~jajones/INF102-S18/readings/28_Actors-AghaThesis.pdf#page=120
[armstrong]: https://erlang.org/download/armstrong_thesis_2003.pdf
[cirstea]: https://arxiv.org/abs/2404.16075
[davis]: https://arxiv.org/abs/2006.00915
[fencing]: https://martin.kleppmann.com/2016/02/08/how-to-do-distributed-locking.html
[gupta]: https://doi.org/10.1109/32.485222
[hayden]: https://www.cs.umd.edu/~mwh/papers/hayden12dsucorrect.html
[ingalls]: https://smalltalkzoo.computerhistory.org/papers/EvolutionOfSmalltalk.pdf
[lamport]: https://lamport.azurewebsites.net/pubs/time-clocks.pdf#page=2
[leases]: https://www.andrew.cmu.edu/course/15-440/assets/READINGS/gray1989.pdf
[peer]: https://haeberlen.cis.upenn.edu/papers/peerreview-sosp2007.pdf#page=7
[raft]: https://raft.github.io/raft.pdf
[reconfig]: https://lamport.azurewebsites.net/pubs/reconfiguration-tutorial.pdf
[rsm]: https://arxiv.org/pdf/1902.09502#page=5
[tek]: https://ftp.mirrorservice.org/sites/www.bitsavers.org/pdf/tektronix/44xx/070-5606-00_4404_Introduction_to_the_Smalltalk-80_System_Aug85.pdf
