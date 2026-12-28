# Change a program that others rely on

These examples are small programs whose decisions matter to somebody else. Each one
has to keep working, and keep its promises, while its rules are being changed. They
use the libraries described in [RFD0081](../../docs/rfds/RFD0081-recorded-decisions-and-rule-changes.md) and
[RFD0082](../../docs/rfds/RFD0082-search-from-any-state.md).

| Example | What it does | What it shows |
| --- | --- | --- |
| [Lease](lease/) | Gives one client at a time exclusive use of some data, until a deadline | How a rule, a record, a change of rule and a search work together. This is the best one to read first, at about 290 lines. |
| [Loan](loan/) | Reserves a drill at one service and hands it over at another | How two owners exchange messages, and what happens when a message is late or arrives twice |
| [Lending](lending/) | Lets the members of a club book a drill, and change the rules for booking it | How to change a policy while people have bookings under the old one |

## Who can check the answer?

The [reservation example](reservation/) is the shortest one, at about 130 lines. Clients
reserve slots from a shared pool, and each sees only its own slots. Run `ultra run
examples/chain/reservation` to see that a client can work out the answer when the limit is
for each client, and can't when the limit is for the whole pool.

Run `ultra run examples/chain/audience` to see what happens when the
program hides an earlier event from someone who needs it. The [examples](audience/)
cover a sale, a booking, a club vote, and a sealed bid. They use
[`study_sees`](../../lib/study/README.md#can-each-reader-tell-what-the-rule-will-decide)
to find two histories with the same visible information and different
answers. The [Lending example](lending/#what-can-each-reader-tell) also
checks how much a member can learn by remembering earlier events.

## Lease: shorten a lease that somebody holds

[Client A](lease/main.ultra) has been told that it can use some data until tick 10. An
operator then shortens the length of a lease from ten ticks to five. Both
[versions](lease/models/) pass `ultra check`. If the operator makes the obvious edit,
though, the new version works out that A's lease ended at tick 5, and gives the data to
client B while A is still using it.

The [rules](lease/lease.ultra) include that edit and a better one, which stores the
deadline of each lease so that A keeps its full ten ticks. Before the owner adopts
either of them, it tries the new rule on the lease that A holds. It refuses the first
and accepts the second. A [search](lease/futures.ultra) looks at everything that the
clients and the operator could do over the following ticks, and confirms that A is
safe. When the owner adopts the better edit, the program confirms that the new state is
one of those that the search has already covered.

[A second program](lease/split/main.ultra) shows that the record can be checked by a
different process. Build it and run it twice in an empty folder. The first run saves some
entries, and the second reads them back, replays them and prints the same receipt. You
can build it with `--target wasi` to do either step in WebAssembly.

## Loan: reserve a drill at one service and collect it from another

[In this example](loan/main.ultra), Alex reserves a drill at a desk and collects it from
a locker. The desk and the locker each have their own chain. When the desk accepts
Alex's reservation, it also records a message that asks the locker to hand over the
drill. Sam asks for the same drill a moment later, and the desk refuses because Alex has
reserved it.

In the example, the message reaches the locker after Alex's reservation has expired, so
the locker refuses it. The desk can't find this out by waiting, because a message that
was refused and a message that is still on its way look the same to it. A courier
therefore reports the refusal, and names the reservation that it relates to. The desk
records the report and makes the drill available. Sam can then send the original
request again, and this time the desk accepts it.

The [rules](loan/desk.ultra) receive the time as an input, and it is saved with each
entry. Anyone who replays the record later can therefore check that the deadline
had passed.

This line creates the message for the locker from Alex's reservation. `loan.entry` is
the entry for the reservation, and `0` selects the first message in it:

```ultra
pickup = chain_message loan.entry 0 locker.tip.actor
```

If a message that the locker has accepted is delivered again, the locker recognizes it
and returns its original receipt.

## Lending: change a club's booking rules

[Lending](lending/) has a web page where you can try a new rule on a club's existing
bookings, compare it with the current one, and see what might happen next under
different assumptions. A second program searches for a sequence of requests that causes a
problem, submits those requests to a real owner, and replays the result. [The
guide](lending/GUIDE.md) discusses how to change a program that people are already
relying on.

## Run the examples

Run these commands from the root of the repository, using the verified native tools from
the [primary proof](../../tools/ultraboot/ci/README.md). Set `PROOF` to its output
directory.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ULTRA="$PROOF/current-s3/native-cli/ultra-S3"
"$ULTRA" run examples/chain                      # all three
"$ULTRA" run examples/chain/lease
"$ULTRA" run examples/chain/loan
"$ULTRA" run examples/chain/lending/main.ultra
"$ULTRA" check examples/chain/lease/models/ten.ultra --summary
"$ULTRA" check examples/chain/lease/models/five.ultra --summary
"$ULTRA" test lib/chain lib/study examples/chain/tests/suite.ultra
"$ULTRA" test examples/chain/lending/lending_test.ultra examples/chain/lending/study_test.ultra
```

[Lending](lending/#build-the-web-page) also has a web page and WebAssembly tests, which
are built separately.

## Write your own

Choose a type for the state, and give it a function called `decide`. It receives a request
and the facts that the owner has observed, and returns `chain_accept state reply`,
`chain_refuse reason` or `chain_need fact`. An acceptance can also send messages and name
the rule that will decide the next request. If you expect to change the rule, make the
state an enum with one case for each version, as the [lease](lease/lease.ultra) does. The
[library reference](../../lib/chain/README.md) lists the other functions that the type
needs, and all the calls.

To make a request, use `chain_request who key body`. If the request is an approval, use
`chain_request_at who key body head` instead. `head` is the digest of the entry that the
person was looking at, and the owner refuses the request if a newer entry has been added.
In either case, send the same request again if you don't get a reply.

These examples trust the owner, the installed rules and the identities of the callers. If
you want to check a chain later, keep its latest receipt and a copy of every rule that it
used.
