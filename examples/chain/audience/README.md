# Who can check a decision?

Run `ultra run examples/chain/audience` from the repository root.
The program searches three small worlds. Each has an earlier event
that someone needs in order to check a later decision. The first search
shows every participant the event. The second shows it only to its author.
Everyone else can still see that an entry exists.

| World | Earlier event | Later request | Who loses information |
| --- | --- | --- | --- |
| Sale | Bob offers for a lot | Alice accepts an offer | Alice |
| Booking | Alice records a booking | Alice frees a booking | Bob |
| Club | Alice changes Bob's standing | Bob votes on Dana's application | Bob and Dana |

These are [small Ultra models](cases.ultra) of three experiments in DAP,
a project about shared applications. The scenarios give the search the
possible moves. They do not give it two histories to compare. The
[tests](../tests/suite.ultra) submit each history the search finds to a
fresh chain owner and check the answer.

The assumptions keep each search finite. In Sale there are two lots and
at most three offers. More than one offer can concern the same lot.
In Booking one room has two possible booking numbers, each usable once.
In Club one application is pending. Alice can record up to three changes
of standing. Bob can vote once if his membership is current.

## What else did the decision do?

The [sealed auction](sealed.ultra) asks whether Cy can tell who won when
the seller closes. Ann and Bob can bid one or two. Cy knows whether each
has bid. Each successful close replies 0 and sends a message. Ann wins
a tie, so changing Bob's bid from one to two can change the recipient
without changing the reply.

`Onlooker.sees` describes what Cy can see before the sale closes.
`Onlooker.result` selects the recipient of the outgoing message. If Cy
needs only the reply, the first check is clear. If Cy also needs the
winner, the search finds two answers. Revealing the bids lets Cy work
out the winner, at the cost of disclosing the bids.

See [RFD0091](../../../docs/rfds/RFD0091-checking-decisions-with-partial-information.md) for the
decision to make the result explicit, and the [library guide](../../../lib/study/README.md)
for the calling convention.
