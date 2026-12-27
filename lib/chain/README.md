# Use `chain`

`chain` is a library for decisions that other people or programs rely on. You
write each decision as an ordinary Ultra function, called a **rule**. The library
runs the rule, records each request that it accepts, and can run the recorded
requests again later to check them.

This page is a reference for the calls. [RFD0075](../../docs/rfds/RFD0075-recorded-decisions-and-rule-changes.md)
explains the design and defines the terms, and the
[lease](../../examples/chain/lease/) is the smallest complete example.

## Choose what to import

The library is divided into modules, so that a program can use one part of it
without the rest.

| Import | What it is for |
| --- | --- |
| `chain/decision` | Building requests and the three kinds of answer. |
| `chain/rules` | Connecting an ID to each rule, and trying a rule or a change of rule without recording anything. |
| `chain/record` | Building a new entry, and reading saved entries. |
| `chain/owner` | Recognizing repeated requests, adding entries to a chain, and restoring or checking a saved chain. It works with rules that are run outside Ultra. |
| `chain` | Everything above, plus calls that submit or replay a request in one step using rules written in Ultra. |
| [`study`](../study/) | [Searching](../../docs/rfds/RFD0076-search-from-any-state.md) the requests that could follow, using the same rules. |

Because a rule is an ordinary function, there are several ways to call it:

| What you want to do | What you call |
| --- | --- |
| Run the rule once on values you supply | `lease.decide request clock` |
| Do the same from a saved state, and also test any change of rule that results | `rules.trial id state request clock` |
| Submit a request to an owner, which records it if it is accepted | `chain_submit owner rules request clock` |
| Run a recorded request again and compare the result | `chain_replay reader rules entry` |
| Search the requests that could follow | `study_always rules start claim budget` or `study_can rules start claim budget` |

## Write a rule

Choose a type for the state, and give it these functions. The compiler reports an
error if one is missing.

| Function | What it does |
| --- | --- |
| `S.decide (self, q:ChainInput, facts:bytes) -> ChainDecision<S>` | Decides one request. |
| `S.rule (self) -> bytes` | Returns the 32-byte ID of the rule in force. |
| `S.save (self) -> bytes` | Turns the state into bytes. An entry contains the digest of these bytes. |
| `S.load (rule:bytes, state:bytes) -> Option<S>` | Turns an ID and some bytes back into a state. Returns `None` if the program doesn't have that rule or can't read the bytes. |
| `S.transfer (self, to:bytes) -> ChainDecision<S>` | Converts the state for the rule `to`, and checks the result. Returns 0 if the program has no way to go from one to the other. |

If there are several versions of the rule, make `S` an enum with one case for each.
`match` then has to handle every version. [`lease.ultra`](../../examples/chain/lease/lease.ultra)
does this. Declare the functions with `effects(alloc)` or less, so that a decision can't
depend on a clock, a file or a register.

Create the rules for an owner with `rules = chain_versions<S>`.

`decide` returns one of three answers:

- `chain_accept new_state reply` accepts the request.
- `chain_refuse reason` turns it down.
- `chain_need question` says that the rule can't decide until the owner supplies
  another fact.

An acceptance can also list messages to send to other owners, and it can name the
rule that will decide the next request. Both are optional:

```ultra
decision = chain_accept post_state reply
chain_send decision recipient payload
chain_adopt decision successor
return decision
```

If the rule refuses, the caller receives `CHAIN_REFUSED` and can read the reason
from `result.reason`. If the rule needs a fact, the caller receives `CHAIN_NEED`
and can read which one from `result.question`. Neither answer adds an entry, so
the caller can use the same request number again.

### Convert the state when the rule changes

When an accepted request names another rule with `chain_adopt`, the library passes the
new state to `transfer`. Return `chain_accept converted 0` to go ahead. To stop the
change, return `chain_refuse reason`, and the original request is then refused with that
reason. `transfer` is the place to try the new rule on the converted state, by calling
`converted.decide` with requests that matter to the people who hold a promise.

### Add rules while the program runs

`ChainRules` is a registry for rules that take and return bytes. Use it if the program
doesn't know all of its rules when it is compiled, or if the state is so simple that a
type would add nothing:

```ultra
rules = chain_rules
chain_define rules id (fn_ref(run))
chain_transfer rules old next (fn_ref(convert)) (fn_ref(check)) reason
```

`run` takes `(state:bytes, q:ChainInput, facts:bytes)` and returns a
`ChainDecision<bytes>`. `convert` takes the approved state and returns it in the form
that the next rule expects. `check` takes the approved state, the converted state and
the next rule, and returns 1 if the change may go ahead. It can call the next rule with
`chain_decide next state request facts`. If the state needs no conversion, use
`fn_ref(chain_keep)`.

The compiler can't check the arguments of a function that is passed with `fn_ref`, so
use exactly these. Every call in this library that has a `rules` argument accepts either
`ChainVersions<S>` or `ChainRules`, and the entries are the same.

## Submit a request

If the owner keeps its chain in memory, `chain_submit` does everything in one
call. An owner that uses durable storage has to save each entry before it replies,
so it takes these steps one at a time:

1. **Authenticate the caller, then look for a repeated request.** Call
   `chain_lookup book request`. If the owner has already accepted this request, the
   result is `CHAIN_REPEAT` with the original entry. If the caller has used the same
   request number for something different, the result is `CHAIN_CONFLICT`. A new
   request gives `CHAIN_READY`.
2. **Gather the facts and run the rule.** Use the entry returned by the lookup as
   `previous`. `chain_turn previous request facts` puts the inputs together,
   `chain_judge rules turn` runs the rule on its own copies of them, and
   `chain_step effect` builds the new entry. The chain hasn't changed yet.
3. **Save the entry.** Append `candidate.frame` to your storage, on condition that
   the last entry there is still `candidate.parent`. If you want to be able to
   restore this state without replaying the chain, also save `candidate.state`
   under the name `candidate.state_id`. If you can't tell whether the append
   succeeded, load the chain from storage again and look up the request.
4. **Update the owner.** `chain_publish book candidate` checks the parent once more
   and adds the entry to the chain in memory. After it succeeds, you can reply to
   the caller and deliver the entry's messages.

There are two ways to build a request. `chain_request who key body` can be decided
whatever the latest entry is. `chain_request_at who key body basis` is accepted only
if `basis` is still the latest entry, and otherwise gives `CHAIN_STALE`. Use the
second form for an approval, so that it applies only to what the person was looking
at.

If your rules are run outside Ultra, use `chain_bind turn decision` in place of
`chain_judge`. [Lending's page](../../examples/chain/lending/environment.mjs) does
this in order to run rules that were saved as WebAssembly modules. In that case the
chain records which rule the host says it used. A reader who wants to confirm this
has to run the rule again.

Two results point to a problem with the program itself. `CHAIN_UNSUPPORTED` means
that the program doesn't have the current rule, can't read the saved state, or has no
way to convert the state for the next rule. `CHAIN_INVALID` means that the rule returned
nothing, returned an acceptance that can't be recorded, produced a state that can't be
loaded again, or changed the version of its own state without `chain_adopt`.

Entries can't be modified once they have been built. If you receive entries from
somewhere else, read them with `chain_fold`, which checks that each one follows
from the one before.

## Send messages between owners

When a rule accepts a request, it can include messages for other owners. After the
entry has been saved, `chain_message entry ordinal destination` turns one of those
messages into a request that you can submit to its destination. `ordinal` is the
message's position in the list, starting from zero.

The request identifies the chain, the entry and the ordinal that it came from. The
receiving owner can therefore accept messages in any order, and it recognizes one
that is delivered twice. If a message with the same identity arrives with different
contents, the result is `CHAIN_CONFLICT`. The receiver should also confirm that the
sending chain really contains the message, using a copy of that chain that it
trusts.

The [loan example](../../examples/chain/loan/) shows how to deal with a message that
arrives too late. A desk reserves a drill for a borrower and sends a message to a
locker, which refuses the pickup if its deadline has passed. The desk can't tell a
refusal from a delay, because in both cases it hears nothing. A courier that the
desk trusts reports the refusal, naming the reservation it relates to, and the desk
then makes the drill available again.

## Restore, load and replay

**To restart an owner from saved entries**, call `chain_restore book frames through
expected checkpoint`. It confirms that the entries form an unbroken chain from the
first one to position `through`, and that the last one matches `expected`. Keep the
expected digest separately from the entries. If the end of a file is lost, the
entries that remain are still consistent with each other, so the digest is the only
sign that something is missing. A missing entry gives `CHAIN_INCOMPLETE`, and a
wrong digest or a duplicate request gives `CHAIN_MISMATCH`. If the call fails, the
owner stays as it was.

**To recover the state**, pass a saved copy of it as `checkpoint`, or attach it
afterwards with `chain_load entry state`. Both compare the copy with the digest in
the entry. Without the state, the owner can still recognize repeated requests, but
it answers a new one with `CHAIN_INCOMPLETE`.

**To check the decisions**, open a second owner with only the first entry, and call
`chain_replay book rules row` for each of the others in order. This runs the rule
that was in force on the recorded request and facts, builds the entry again, and
compares it with the saved one byte by byte. If the rule isn't available, the result
is `CHAIN_UNSUPPORTED`. If anything is different, the result is `CHAIN_MISMATCH`.

Replay shows that each decision follows from the request and the facts that were
recorded with it. To show that those are the original request and facts, compare the
final digest with one that you trust. Restoring and replaying a chain never deliver
its messages.

## How an entry is stored

An entry is stored as a sequence of bytes that we call its frame. All integers are
signed 64-bit values in little-endian order. Digests are 32 bytes long and use
BLAKE3. A `blob` is a length followed by that many bytes. The digest of an entry
is calculated from the exact bytes of its frame.

```text
genesis = "UCH3" 0 seed initialRule stateDigest
entry   = tag position parentDigest nextRule stateDigest
          caller requestNumber ordinal [causeDigest]
          blob(request) blob(facts) reply
          sendCount (destination blob(payload))*
```

Every frame starts with a four-character tag. `UCH4` marks a request that was
made with `based_on`, and `UCH3` marks everything else. A `UCH4` frame doesn't
need a separate field for `based_on`, because the owner accepts such a request
only when `based_on` is the same as the parent digest.

The first frame of a chain is called its genesis. It contains a 32-byte seed,
which the host chooses so that two chains with the same rule and initial state
remain distinct. The digest of this frame is the permanent address of the chain.

The fields that identify the caller depend on where the request came from. For a
direct request, the caller is a digest that the host has chosen to represent a
person or a device, the request number is a positive number chosen by that caller,
the ordinal is −1, and there is no cause. For a message from another owner, the
caller is the address of the sending chain, the request number is the position of
the entry that sent the message, the ordinal says which of that entry's messages
it was (starting from zero), and the cause is the digest of that entry.
