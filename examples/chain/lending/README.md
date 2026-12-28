# Lending: change a tool library's rules while people have bookings

A club owns one workshop drill, and its members book it by the day. Una has booked it
for Monday, Tuesday and Thursday. Rita wants to limit bookings to two. This example
lets you see what that would mean for Una and for everyone else, before the club
decides.

There are two versions. The web page lets you explore the change by hand, and the
command-line program searches for problems automatically. Both use the same rules,
which are written in Ultra. [The guide](GUIDE.md) discusses the ideas behind the
example.

## Explore the change on a web page

[Build the page](#build-the-web-page) and open `Library.html`. The green column shows
what would happen under the draft rule. Until you adopt the draft, everything you try
leaves the club's real bookings as they are.

1. **See what might happen next.** Suppose that Una would like Friday, and that she is
   willing to give up another day to get it. Under the draft she releases Monday, and
   Vic can then book it. Now select **Una keeps her days**. The rule is the same, but
   Vic can no longer have Monday, because you have changed the assumption about what
   Una will do.
2. **Compare with the past.** Expand **How would the draft judge earlier requests?**
   The draft would have refused Una's third booking if it had been in force at the
   time. If the club adopts it today, however, Una keeps all three bookings, because
   the limit applies only to new ones.
3. **See what Vic can work out for himself.** Change the limit so that it counts
   bookings for **the club**, and select **Show personal bookings and the requested
   day only**. The consultation sees Vic's own bookings and whether Friday is free.
   It asks for the club total. With all the occupied days Vic could count it.
4. **Adopt the draft.** Change the limit back to **the member**. If you try to adopt
   the draft as Vic, the current rule refuses, because Vic isn't a steward. Then try
   as Rita, and look at entry 4. It records that the change was decided by the old
   rule. It also has the same state digest as entry 3, which confirms that the
   bookings stayed the same.
5. **Try the new limit.** Una can't book Friday, because she already has three days.
   Release Monday and try again, and then release Tuesday. She now has one booking, so
   she can book Friday. **Replay** checks the whole history, using the rule that made
   each decision.
6. **Save a copy.** You can open the copy without a network connection, and continue
   from the same entry. From then on the two copies are independent. A real club would
   need to agree on which one was the official record.

## What can each reader tell?

Run `ultra run examples/chain/lending/views`. Three members can book and
release three days. The steward can change the rule. For every reachable
calendar and rule, the [example](visibility.ultra) tries each reservation
and shows it to the borrower and both other members. A view includes the
reader's own dates, the rule, the borrower, the requested day and the
availability indicated below. A view is unclear if the desk gives different
answers for the same information.

| Reader and extra information | One each | Two each | Two for the club |
| --- | ---: | ---: | ---: |
| Borrower, requested day free or taken | 0 of 99 | 0 of 99 | 27 of 99 |
| Borrower, every day free or taken | 0 of 234 | 0 of 234 | 0 of 234 |
| Another member, every day free or taken | 90 of 468 | 18 of 468 | 0 of 468 |
| Borrower, no extra information | 36 of 63 | 36 of 63 | 36 of 63 |

The example prints the two histories behind a disagreement. The page uses
the same [calendar function](display.ultra) for the first row. The search
compares the current views only. It does not track earlier conversations,
replies or what somebody remembers. See the [guide](GUIDE.md#consider-what-each-person-can-see)
for why a change of reader can reverse the result.

## What if a member remembers earlier answers?

Run `ultra run examples/chain/lending/memory`. The [program](recall.ultra)
starts two books empty. It follows two histories together as long as the
same person could see the same sequence of changes in both. Without a
counter, an invisible step can advance one book alone. With a counter,
an accepted step must advance both. There are only 183 possible states
on each side, so the program can check every reachable pair.

The table counts current views that still allow two answers after the
reader takes their memory into account. The borrower tracks one requested
day throughout. The other member tracks availability on every day. Each
row adds to what the reader remembers.

| Information remembered | Borrower, two for the club | Other member, one each | Other member, two each |
| --- | ---: | ---: | ---: |
| Changes to the calendar and the rule | 27 | 90 | 18 |
| Also my own requests and their answers | 27 | 90 | 18 |
| Also a count of accepted entries | 21 | 90 | 18 |
| Also the kind of each entry | 0 | 90 | 18 |
| Also who made each entry | 0 | 0 | 0 |

Why does the counter clear six cases? The steward knows how many entries
were rule edits because only the steward can make one. Each remaining
entry adds or removes one booking. Starting from zero, an odd count means
an odd number of bookings. Suppose the steward holds Monday and wants
Wednesday, which is free. There must be either one or two bookings. The
count tells the steward whether Tuesday is taken. There are three choices
of day held and two of day requested.

A particular refusal can teach someone something. In this world refusals
leave the book and its counter unchanged, and nobody has to make a
particular request. The search can find histories with no earlier refusal
for every ambiguous view in the first row.

## Search for a problem

```sh
ultra run examples/chain/lending/main.ultra
```

This program sets up a small club with three members and three days, and [lists the
requests](scenario.ultra) that the members could make. It then asks whether anyone can
ever have more bookings than the limit allows.

If the limit is fixed at two, the search reaches 61 different sets of bookings, and
everyone stays within the limit. If the limit can be changed, the search finds three
requests that lead to a member being over it: the member makes two bookings, and then
the limit is reduced to one. The program submits those three requests to a real owner
and replays the result. It also confirms that each of the booked days could be freed if
the member who booked it left the club.

It then tests a more useful condition, which is that a member who is over the limit
can never get further over it. The search tries every combination of rule and bookings
that it can reach, 183 in total, and the condition always holds.

[RFD0082](../../../docs/rfds/RFD0082-search-from-any-state.md#finding-the-right-claim)
explains why the first condition was the wrong one to test.

## Build the web page

Run this from the root of the repository. Set `S3` to the absolute path of the verified
native compiler from [the primary proof](../../../tools/ultraboot/ci/README.md), and
choose an output directory that doesn't exist yet. You also need Node.

```sh
sh examples/chain/lending/check.sh "$S3" /tmp/ultra-lending
```

The script runs the tests for the [rules](lending_test.ultra), the
[search](study_test.ultra) and the [WebAssembly programs](test.mjs). It also confirms
that the compiler rejects a rule that uses a register, and it repeats the history
experiment described below. Finally, it writes the page to
`/tmp/ultra-lending/Library.html`.

## Ask a question about past bookings

In an earlier version of Lending, only the person who had booked a day could release
it. We wanted to know whether that could leave a day permanently blocked.

[The experiment](tests/history.mjs) generates 300 entries from six members using that
earlier version. For each entry, and each day that was booked at the time, it asks
whether the day could be freed. It does this twice, first assuming that everyone stays
in the club, and then assuming that the person who booked the day has left for good.
In the second case, none of the days could be freed. The current version therefore
lets another member reclaim a day from someone who has left.

`check.sh` runs a quick form of the experiment, which looks for a single request that
would free the day. To allow for other days being freed first, which takes much
longer, run:

```sh
node examples/chain/lending/tests/history.mjs /tmp/ultra-lending --all-days
```

To repeat the experiment on the records that we used originally, add the directory of
that archive after the build directory. It has to contain `session.json` and the
original `member.wasm` and `shared.wasm`.

If you write your own study with [these functions](study.mjs), use `over` for a claim
about states or requests, and `exitsOver` to run a separate search for each booked day.
The key that you supply has to include anything in the world that can change. Before
you rely on a result, check how many requests were tried and how many were accepted.

## How the example is organized

- [`lending.ultra`](lending.ultra) contains the policy itself, written with ordinary
  Ultra types. It decides who may book, release or reclaim a day.
- [`rule.ultra`](rule.ultra) turns that policy into a rule for a chain. It applies the
  decision to a copy of the calendar and returns a `ChainDecision`.
- [`promises.ultra`](promises.ultra) contains the examples that a new rule has to pass
  before it can be adopted. The new rule also has to require them of the rule that
  replaces it.
- [`owner.ultra`](owner.ultra) records the decisions. [`environment.mjs`](environment.mjs)
  runs the rules for the owner, and also for previews, searches and replays.
- [`checked.ultra`](checked.ultra) limits the effects that a rule can have. The
  JavaScript code also creates a fresh instance of the rule for each call, so that a
  value left in memory by a preview can't affect a real decision.
- [`tests/notify.ultra`](tests/notify.ultra) is a version of the rule with an extra
  request, which books a day and also sends a notice. It shows that a new rule can add
  messages, and change how proposals are encoded, without any change to the owner.

Every new request uses `based_on` to say which entry the caller was looking at.
Records from an earlier version of Lending stored this at the start of the request
instead, and the reader still accepts them.

The example is deliberately small. It has one drill, days numbered from 1 to 100, a
fixed list of members and a fixed date. Bookings for past days stay in the history and
stop counting towards the limit. Saved copies are unsigned, so if you receive one from
somebody else, compare its receipt with one that you trust. The example also relies on
the authors of rules to write them honestly, and to make sure that they finish.

[RFD0081](../../../docs/rfds/RFD0081-recorded-decisions-and-rule-changes.md) describes rules and chains, and
[RFD0082](../../../docs/rfds/RFD0082-search-from-any-state.md) describes searches.
