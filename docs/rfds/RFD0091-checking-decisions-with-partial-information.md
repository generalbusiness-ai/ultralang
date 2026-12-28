# RFD0091 - Checking whether people can work out a decision from what they see

- Feature name — `study_sees`
- Status — Draft, with a [working library](../../lib/study/)
- Start date — 2026-12-28
- Builds on [recorded decisions](RFD0081-recorded-decisions-and-rule-changes.md) and [search from a saved state](RFD0082-search-from-any-state.md)

## Summary

A club lends out one drill by the day. Vic can see his bookings and whether
Friday is free. That's enough to check a limit of two bookings per member.
If the club changes the limit to two bookings in total, the desk can still
apply the rule correctly. Vic may lose the ability to check its answer.

This proposal adds a library function that finds two histories that look
the same to someone but lead to different answers. It names the person,
shows both histories, and says how the answers differ. No change to the
language or compiler is needed.

## The problem

Suppose Vic holds Monday and asks for Friday. Friday is free.

| What the desk knows | What Vic sees | Answer under the club limit |
| --- | --- | --- |
| Only Vic holds a day | I hold Monday. Friday is free. | Accept |
| Vic holds Monday and Una holds Tuesday | I hold Monday. Friday is free. | Refuse |

A test of the desk should pass in both cases. Yet no program working from
Vic's information alone can give the right answer in both.

Now let Vic see every occupied day. With one drill, he can count the
bookings. What about another member watching Vic's request? They can count
the bookings too. But if the club switches back to a personal limit, they
may need to know which days belong to Vic.

This question arose in DAP, a project that tests shared applications in
which people receive different parts of a history. One experiment hid a
change in a voter's standing. Both the voter and the applicant could see
the vote. Both lost information they needed to check it. Testing only the
person who made the request would have missed the applicant.

## What the author supplies

The [chain library](../../lib/chain/) lets a program decide a request with
an ordinary function of the current state, the request, and the facts
supplied with it. The function may accept, refuse, or ask for a missing
fact. An acceptance can change the state, send messages, or replace the rule.

A [study](../../lib/study/) starts from a saved state. The author lists
what people can do next. The library tries each request against the real
rule and follows each acceptance. It visits a saved state only once for
the same rule and surrounding world. Each request it tries is an *attempt*.
Refusals count too.

For this check, the author also names each *reader* who needs to judge an
attempt. A reader's *view* is the information available to that reader
before learning the answer. The author writes two functions.

- `sees` returns a name and the visible information for each reader.
- `result` selects any facts they need to work out in addition to the
  reply or the refusal reason.

Here is the [three-day example](../../examples/chain/lending/visibility.ultra).
The club has three members. A request whose first byte is 1 is a booking.
The second byte names the day. The rule, the borrower, and the day are
public. Each person also gets their own calendar. No one needs to learn
anything beyond the reply or reason, so `result` returns empty bytes.

```ultra
use ./scenario
use ./display

struct ClubView (detail)

fn ClubView.sees (self, p:StudyPoint<bytes, Club>, m:StudyMove<Club>) -> Vec<StudyView> effects(alloc)
  readers = vec_new<StudyView>
  act = m.request.body
  if act[0] != 1; return readers; end
  for member in 1..4
    dates = show_calendar p.state member act[1] self.detail
    if dates == 0; return 0; end
    shown = chain_copy p.rule_id
    bytes_push_u8 shown m.request.who[0]
    bytes_push_u8 shown act[1]
    bytes_push shown dates
    vec_push readers (study_view (fmt "{member}") shown)
  end
  return readers

fn ClubView.result (self, p:StudyPoint<bytes, Club>, m:StudyMove<Club>, d:ChainDecision<bytes>) -> bytes effects(alloc)
  return bytes_new 0

fn club_sight (detail) -> StudySight<Club> effects(alloc)
  view = alloc ClubView
  view.detail = detail
  return study_sees lending_rules (opening 1) view 4000
```

`club_sight ASKED_DAY` checks the first calendar. The page and the study
use the same [function](../../examples/chain/lending/display.ultra) to
select the dates a person sees. Choose the required readers independently
of successful delivery. Otherwise hiding a message could also remove the
reader from the check. An empty list deliberately skips a request.

## What counts as a different answer?

Suppose a seller closes a sealed sale. Both bidders have submitted bids.
Cy can see that both bids arrived. The rule replies 0 to the seller and
sends a message to the winner. If Cy needs to know who won, comparing
replies alone misses the problem.

The [sale](../../examples/chain/audience/sealed.ultra) selects the recipient
from the message the rule actually produced. A refusal sends no prize.
A successful close with no single recipient makes the study invalid.

```ultra
fn Onlooker.result (self, p:StudyPoint<bytes, Auction>, m:StudyMove<Auction>, d:ChainDecision<bytes>) -> bytes effects(alloc)
  c = chain_change d
  if c == 0 || !self.ask_winner; return bytes_new 0; end
  if c.sends.len != 1; return 0; end
  return c.sends[0].to
```

Ann wins a tie. When both bid one, Ann gets the message. When Ann bids
one and Bob bids two, Bob gets it. Cy sees the same two bid flags and the
reply stays 0. The recipient differs.

The library copies the views before calling `result`. The two functions
get separate copies of the starting point and the proposed move. Only
`result` gets the decision, including the encoded state after a rule
change, the outgoing messages, and the next rule if one was adopted.
Both functions must be deterministic. Use separate studies when different
people need to work out different facts about the same request.

## How the search decides

Group attempts by reader and exact visible bytes. Within a group, compare
the outcome, the full numeric reply or refusal reason, and the selected
result bytes. A group is *unclear* if two answers differ. The search
retains the first attempt and the first one that disagrees with it.
Following the links back to the start recovers both histories. A history
ends just before the request in question.

A pair establishes a disagreement even if the search later reaches its
budget. For a positive answer the search must finish and cover at least one
request with a named reader. A missing fact, an unavailable rule, or an
exhausted budget prevents a positive answer. Invalid input, including a
failed `result`, invalidates the study. The [library guide](../../lib/study/README.md#can-each-reader-tell-what-the-rule-will-decide)
describes the return values.

Run `ultra run examples/chain/audience` to search three small models of
the DAP experiments. Bob can offer for either lot, Alice can record either
booking, and a member's standing can change before a vote. The search
chooses both histories. It reports an unclear view for Alice in Sale,
Bob in Booking, and Bob and Dana in Club. Restoring the earlier events
clears each case. The models cover just these decisions and their
declared moves. They do not search all of DAP.

## Cost

The search calls the rule once per attempt. It groups the answers as it
goes, so it need not compare every pair of histories. It does extra work
to make copies, calculate each view, and look up the visible bytes.
Each distinct view keeps up to two examples. The histories share the
search tree. Allocations for intermediate values also contribute to peak
memory.

Run `ultra run examples/chain/lending/views` for the three-day world.
The requested-day check visits 183 states and tries 3,843 requests. Of
these, 1,647 are bookings. Three readers per booking give 4,941 judgments
and 891 distinct views. Each *judgment* checks one answer for one
reader. The other requests can change which bookings become possible.

In a local macOS ARM64 trial, expanding the same scenario to five days
gave 2,118 states, 69,894 attempts, and 95,310 judgments. The median
of five searches with the compiled program was about 65 ms. Peak process
memory was 368 MB. Checking only the existing limit claim took about
48 ms and 208 MB. These figures describe that example on one machine.
The budget limits attempts, so a large audience can still be expensive.

## Alternatives and limits

**Always include the request and the active rule.** A reader might see
neither. Adding them would give the reader information the application
withholds. If people do see them, include them explicitly. Otherwise
different requests can appear identical. A unique receipt can create
the opposite problem. It can distinguish every pair of histories without
helping a person apply the rule. Say whether the check covers the bytes
on the wire or the information the application presents.

**Compare the entire new state.** Cy might need to know who won without
learning the losing bid. Comparing the entire state would treat a change
to a private bid as a problem even when the winner stayed the same.
The author chooses the facts that matter.

**Give everyone a memory.** People remember different things. The
ordinary check compares what is visible now. The separate [memory
example](../../examples/chain/lending/README.md#what-if-a-member-remembers-earlier-answers)
walks pairs of histories whose observations match at every step. Run
`ultra run examples/chain/lending/memory`. Of 27 unclear borrower views,
21 remain when the borrower also sees a counter of accepted entries.
The steward can subtract their own rule edits. Every other entry adds
or removes one booking. In six cases the odd or even count settles
whether the last unknown day is taken.

**What a clear view means.** The answer is determined by the declared
information in this scenario. A client can still compute it incorrectly.
All readers can also agree on an admission that the club should have
refused. Keep a separate claim about the rule itself. When two histories
give different answers, telling someone the answer distinguishes them.
The club must decide whether that disclosure is appropriate.
