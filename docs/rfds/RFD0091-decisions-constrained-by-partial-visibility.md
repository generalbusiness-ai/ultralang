# RFD0091 - Decisions constrained by partial visibility

- Feature name — `study_sees`
- Status — Draft, with a [working library](../../lib/study/)
- Start date — 2026-12-28
- Builds on [recorded decisions](RFD0081-recorded-decisions-and-rule-changes.md) and [search from a saved state](RFD0082-search-from-any-state.md)

## Summary

The rules in an application's business logic often depend on data that only some of its
users can see. Suppose that a service lets its clients reserve slots from a shared pool,
and that each client can see only the slots that it holds itself. If the service allows
two slots for each client, a client can work out for itself whether its next request will
be accepted. If the service allows four slots in total, the client can't, because the
answer depends on what the other clients hold. The service applies both rules correctly,
so testing the rule doesn't reveal the difference.

This RFD adds a function called `study_sees` to the `study` library. The author of a rule
says who needs to work out its decisions, and what each of them can see. The function
then searches for two situations that look the same to one of those people or programs
but lead to different answers. If it finds a pair, it reports who is affected and the
requests that led to each situation. It needs no change to the language or the compiler.

## The problem

A limit of two slots for each client leaves slots idle when only one client is busy. The
operator therefore replaces it with a limit of four slots for the whole pool. Client B,
which holds no slots, now asks for one:

| What the service knows | What B sees | Answer under the new rule |
| --- | --- | --- |
| Nobody holds a slot | I hold none | Accept |
| A holds four slots | I hold none | Refuse |

B sees the same thing in both cases, so no program that works only from B's information
can give the right answer in both. That matters whenever a decision is worked out
somewhere other than the service that makes it, for example:

- by a client that checks a request before sending it, or that shows the expected result
  while it waits for the answer,
- by a replica or an auditor that receives part of the data and checks the decisions that
  were made,
- by a person or an agent choosing what to ask for next.

The operator could solve B's problem by showing every client how many slots are in use.
This works for the limit on the pool, but it isn't enough for the limit on each client.
If C watches A ask for a slot, and knows only that two slots are in use, C can't tell
whether A already holds both of them.

So whether somebody can work out a decision depends on the rule, on who they are and on
what they can see. A change to any of these can cause a problem that wasn't there before.

The question arose in DAP, a project that tests shared applications in which people
receive different parts of a history. In one experiment, a change to a voter's standing
was hidden from everyone except its author. The voter and the applicant could both see
the vote that followed, and neither had the information to check whether it was valid. A
test that covered only the person making the request would have missed the applicant.

## What the author supplies

The [chain library](../../lib/chain/) lets a program decide each request with an ordinary
function of the current state, the request, and any facts supplied with it. The function
accepts, refuses, or asks for a missing fact. When it accepts, it can change the state,
send messages, or replace the rule. These are the two rules for the pool:

```ultra
fn two_each (held:bytes, q:ChainInput, facts:bytes) -> ChainDecision<bytes> effects(alloc)
  if q.body[0] == RESERVE && held[q.who[0] - 'A'] >= 2; return chain_refuse AT_LIMIT; end
  return _apply held q

fn four_in_total (held:bytes, q:ChainInput, facts:bytes) -> ChainDecision<bytes> effects(alloc)
  if q.body[0] == RESERVE && (in_use held) >= 4; return chain_refuse AT_LIMIT; end
  return _apply held q
```

A [study](../../lib/study/) starts from a saved state and a list of what can happen next,
which here is that any client can reserve or release a slot. It tries every request
against the real rule, and continues from each state that an accepted request leads to.
Each request that it tries is called an *attempt*, including those that the rule refuses.

For this check, the author also names the *readers*, who are the people or programs that
need to work out the answer to an attempt. A reader's *view* is the information that the
reader has before learning the answer. The author describes both in two functions:

- `sees` returns the name of each reader and what that reader can see.
- `result` selects anything that the readers need to work out about the result, in
  addition to the reply or the reason for a refusal.

This is the view from the [reservation example](../../examples/chain/reservation/pool.ultra).
Its two options choose whether the reader is the client that asked or one of the others,
and whether readers can see how many slots are in use:

```ultra
struct ClientView (others, pool_total)

fn ClientView.sees (self, p:StudyPoint<bytes, Clients>, m:StudyMove<Clients>) -> Vec<StudyView> effects(alloc)
  readers = vec_new<StudyView>
  if m.request.body[0] != RESERVE; return readers; end
  for client in 0..3
    name = 'A' + client
    is_other = name != m.request.who[0]
    if is_other != self.others; continue; end
    shown = bytes_new 3
    bytes_push_u8 shown m.request.who[0]
    bytes_push_u8 shown p.state[client]
    if self.pool_total; bytes_push_u8 shown (in_use p.state); end
    reader = bytes_new 1
    bytes_push_u8 reader name
    vec_push readers (study_view reader shown)
  end
  return readers

fn ClientView.result (self, p:StudyPoint<bytes, Clients>, m:StudyMove<Clients>, d:ChainDecision<bytes>) -> bytes effects(alloc)
  return bytes_new 0
```

A client only needs to know whether a reservation is accepted, so `result` returns empty
bytes. Run `ultra run examples/chain/reservation` to try both rules with three clients. It
reports how many of the readers' views are *unclear*, which means that the same view can
go with different answers:

| Who works out the answer, and what they see | Two for each client | Four in total |
| --- | ---: | ---: |
| The client that asks sees its own slots | 0 of 9 | 12 of 15 |
| The client that asks also sees how many are in use | 0 of 45 | 0 of 45 |
| Another client sees its own slots and how many are in use | 36 of 90 | 0 of 90 |

For each unclear view it can also show a pair of situations, such as the two in which B
asks for a slot.

The check covers only the readers that `sees` returns. Choose them by asking who needs to
work out the decision, and don't derive the list from who received the messages. If a
missing message also removed its reader from the list, the check would miss the problem
that it was meant to find. To leave a request out of the check, return an empty list.

## A larger example

The [Lending example](../../examples/chain/lending/README.md#what-can-each-reader-tell)
applies the same check to a club that lends out one drill by the day. Its members can
book and release days, and its steward can change the rule while people have bookings.
The rule can limit each member to one or two bookings, or the whole club to two.

A member who sees only their own bookings, and whether the day that they want is free,
can work out the answer under either personal limit. Under the club limit, 27 of 99 views
are unclear. The web page and the study use the same [function](../../examples/chain/lending/display.ultra)
to choose what a member sees, so the check describes what the page really shows.

## What counts as a different answer?

The reply to a request doesn't always say what the decision did. Suppose that a seller
closes a sealed sale after Ann and Bob have both submitted bids. The rule replies 0 to the
seller and sends a message to the winner. Cy can see that both bids arrived, and needs to
know who won. Comparing only the replies would miss the fact that Cy can't tell.

The [sale](../../examples/chain/audience/sealed.ultra) therefore uses `result` to select
the recipient of the message that the rule produced. If a sale closes without exactly one
recipient, `result` returns 0, which makes the study invalid:

```ultra
fn Onlooker.result (self, p:StudyPoint<bytes, Auction>, m:StudyMove<Auction>, d:ChainDecision<bytes>) -> bytes effects(alloc)
  c = chain_change d
  if c == 0 || !self.ask_winner; return bytes_new 0; end
  if c.sends.len != 1; return 0; end
  return c.sends[0].to
```

Ann wins a tie. If both of them bid one, the message goes to Ann. If Ann bids one and Bob
bids two, it goes to Bob. The reply is 0 in both cases and Cy sees the same thing, but the
recipient is different, so the check reports the view as unclear.

The library copies the views before it calls `result`, so the decision can't influence
what a reader is said to have seen. Each function gets its own copy of the starting point
and the proposed request. Only `result` gets the decision, which includes the new state,
the outgoing messages, and the next rule if the request changed it. Both functions must
return the same bytes whenever they are given the same input. If different readers need to
work out different facts about the same request, use a separate study for each.

## How the search decides

The search groups attempts by the reader and the exact bytes that the reader can see.
Within a group it compares three things: whether the request was accepted, the reply or
the reason for refusal, and the bytes selected by `result`. If two attempts in a group
differ, the view is unclear. The search keeps the first attempt in the group and the first
one that disagrees with it. It can then trace each of them back to the start, which gives
the accepted requests that led to the point where the request in question was made.

One pair is enough to show that a view is unclear, even if the search later runs out of
its budget of attempts. To report that every view is clear, the search must finish and
must include at least one request with a reader. A missing fact, an unavailable rule or an
exhausted budget prevents that report. An invalid input, including a `result` of 0, makes
the whole study invalid. The [library guide](../../lib/study/README.md#can-each-reader-tell-what-the-rule-will-decide)
describes the values that it returns.

`ultra run examples/chain/audience` applies the check to three small models of the DAP
experiments. In Sale, Bob can offer for either of two lots. In Booking, Alice can record
either of two bookings. In Club, a member's standing can change before a vote. When the
earlier event is hidden, the search finds an unclear view for Alice in Sale, for Bob in
Booking, and for both Bob and Dana in Club. When the event is visible, every view is
clear. These models cover only the decisions and requests that they declare, which is a
small part of DAP.

## Cost

The search calls the rule once for each attempt. It groups the answers as it goes, so it
doesn't need to compare every pair of histories. The extra work is in copying the inputs,
calculating each view and looking it up. Each distinct view keeps at most two examples,
and their histories share the search's own record of how it reached each state.
Intermediate values add to the peak memory.

In the three-day Lending example, the check for the requested day visits 183 states and
tries 3,843 requests, of which 1,647 are bookings. With three readers for each booking,
that makes 4,941 judgments, where a *judgment* is one answer checked for one reader. They
fall into 891 distinct views.

Expanding the same example to five days gives 2,118 states, 69,894 attempts and 95,310
judgments. On one macOS ARM64 machine, the median of five searches was about 65 ms, with a
peak process memory of 368 MB. Checking only the existing claim about limits took about
48 ms and 208 MB. The budget limits the number of attempts, so a check with many readers
can still be expensive.

## Alternatives and limits

**Always include the request and the active rule in the view.** Some readers can't see
them, and adding them would give those readers information that the application withholds.
If your readers do see them, include them in `sees`. Otherwise, two different requests can
look like the same one. The opposite mistake is to include a value that is different in
every history, such as a unique receipt. The check would then find every view clear, even
though the receipt doesn't help anyone to apply the rule. When you report a result, say
whether the view describes the raw data that was sent or the information that the
application presents.

**Compare the whole of the new state.** In the sealed sale, Cy might need to know who won
without learning the losing bid. If the check compared the whole state, it would report a
problem whenever a private bid changed, even if the winner stayed the same. The author
therefore chooses which facts matter.

**Take account of what readers remember.** The check compares what readers can see at the
time of the request. Different people remember different things, so memory has to be
described separately. The [memory example](../../examples/chain/lending/README.md#what-if-a-member-remembers-earlier-answers)
does this for the lending club, by following pairs of histories that look the same to one
member at every step. It shows that a small addition can matter. If members can also see a
counter of accepted entries, the number of unclear views for the borrower falls from 27
to 21.

**What a clear view tells you.** If every view is clear, the declared information is enough
to work out the answer in this scenario. A client can still calculate it incorrectly, and
everyone can agree on a decision that the rule should never have allowed. Keep a separate
claim about the rule itself. An unclear view also has a consequence for privacy: telling a
reader the answer reveals something that they couldn't have worked out. The author has to
decide whether that is acceptable.
