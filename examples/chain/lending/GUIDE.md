# Changing the rules while people are using them

Ultra lets you replace the code of a running program. For a program written as a `state`
block, `ultra live swap` checks whether the new version can continue safely from the
program's current values. When other people depend on
the program, two more questions come up. Who is allowed to make the change? And what
happens to the promises that the program has already made?

This guide works through those questions using [Lending](README.md), a small tool
library whose members can change its rules while they have bookings. The same
questions arise when a team shortens a [lease](../lease/), reduces a customer's
quota, or changes the number of reviews that a merge needs.
[RFD0081](../../../docs/rfds/RFD0081-recorded-decisions-and-rule-changes.md) describes the library that this
example uses.

The club owns one workshop drill, which members book by the day. Una has booked it
for Monday, Tuesday and Thursday. Rita, who is the club's steward, wants to limit
bookings to two. Before the club agrees to this, its members will want to know what
it means. Can Una keep all three of her days? Can she still give one of them back?
Can Vic book Friday? The answers depend on whether Rita means two bookings **for
each member** or two **for the whole club**.

Lending lets any member try either version on the club's current bookings, show the
results to everyone else, and then propose that exact change. While this is going
on, everybody keeps the bookings that they have.

## Work out who is affected by each change

Some changes affect only the person who makes them, and others affect everyone. It
helps to separate them, because they need different kinds of agreement.

| What is being changed | Who can decide | What happens to everyone else |
| --- | --- | --- |
| How I view the calendar, or a search that I run for myself | I can | Nothing changes for them. |
| A draft of a new rule, or a test of what it would do | Anyone who has a copy of the records | Nothing changes until somebody proposes the draft and it is accepted. |
| The rule for booking the drill | The current rule, which checks who is asking and what they propose | The change is recorded, and the next request is decided by the new rule. |
| A booking that has already been made | The person who made it, under the terms they were given | The new rule has to honor the booking, unless the club settles it in some other way or that person agrees to give it up. |

The last two rows are easy to confuse. A limit is a condition on **making a new
booking**. If Lending applied the limit to its saved data, Una's third booking would
become an error as soon as the limit was reduced to two. If it applied the limit to
every request, she might not even be able to give a day back. Lending therefore
checks the limit only when somebody makes a booking. Whatever the limit is, a
person who has booked a day can always release it.

Some programs need to promise more than this. Suppose that a library charges fees
for late returns, and that each loan keeps the fees that applied when it was made.
The program then has to store those terms with each loan, or store a reference to
them. Keeping only the amount owed wouldn't be enough, because the program couldn't
work out later what the borrower had agreed to.

## Identify exactly what you are changing

A proposal needs to be precise, so that everyone is discussing the same thing. In
Lending, a proposal refers to three things:

- **The set of bookings.** This is identified by the digest of its first entry. Two
  clubs can use the same program and still have separate bookings.
- **The rule.** This is identified by a digest of the limit and the compiled
  WebAssembly program. The exact bytes of the program are saved. If you compile the
  source again and get different bytes, the result is a new rule, and it has to be
  proposed like any other.
- **The point in time.** This is the receipt for the latest entry that the person was
  looking at. Every new request in Lending includes one, using `based_on`. If
  somebody changes the rule and then changes it back, an approval that was given
  before both changes is still out of date, even though the bookings are the same.

Requiring the latest receipt for every request suits a small club. In a busier
system, requests would often be rejected because something unrelated had happened in
the meantime. Such a system could instead have its rule check only the information
that matters to each request.

It's also useful to separate a person from the device or key that they use. One
member can have several keys, and losing one of them doesn't cancel any bookings. If
someone leaves the club, another member can reclaim the days that they had booked,
but only after the owner has confirmed that the person has left. The fact that Una
hasn't replied to a message isn't enough.

## Let people try a change by themselves

Nobody needs permission to try out a draft. A member can run it on a copy of the
club's records, search for problems that it might cause, and share the results along
with the receipt that they started from. Several members can try different ideas at
the same time on their own machines. The owner of the club's records becomes involved
only when somebody proposes that the club should adopt one of them.

In the demo, all of this happens on one web page. The members are part of the same
program, but they communicate only by exchanging requests, receipts and saved
entries, as they would if they were on separate machines.

## Consider what each person can see

Before you change a rule, check whether it will depend on information
that people could previously keep private. Someone who can check today's
answer may need to ask the desk tomorrow.

Vic has no bookings. He wants to reserve Friday, which is free. Can he tell
whether the club will accept his request? First say which calendar he sees.

- **His bookings and Friday's availability.** Vic can apply a two-per-member
  limit. Under a club limit of two, an empty calendar and a calendar with
  Monday and Tuesday booked by Una look the same to him. The desk gives
  different answers. The consultation on the page asks for the club total.
- **His bookings and every day's availability.** One drill means one booking
  per occupied day. Vic can count the club total himself. A third member who
  sees the same availability and their own dates may still be unable to check
  a limit on Vic. They need to know how many days belong to Vic.
- **His bookings alone.** Even under a personal limit, Vic may have no way
  to tell whether somebody else has taken Friday.

The checkbox simulates the first view for each question. The page has the full
book. A person who can check every day at the same revision can learn more
than this single consultation reveals. Being offline matters only insofar as
it changes what that person knows and how current it is.

Run the [three-day study](README.md#what-can-each-reader-tell) to find pairs
of histories like these. When two answers fit one view, learning the actual
answer distinguishes the histories. The club should decide whether to share
that information. Agreement alone cannot tell the club whether its rule is
right.

## Keep permission to act outside the rule

A web form, an automated assistant, a simulation and the real owner all call the same
rule. They get the same answers from it, but only the owner can make a decision
count. The owner is the one that authenticates the caller, recognizes repeated
requests, checks `based_on`, collects the facts and saves the result. An assistant can
therefore be allowed to propose changes without being allowed to make them.

A request can also fail for reasons that have nothing to do with the rule's decision.
The program for the current rule might be missing, it might have a bug, or the owner
might not have supplied a fact that it needs. Each of these has to be fixed in a
different way, so the library reports them separately from a refusal.

The demo creates a fresh copy of the rule's WebAssembly program for every call. This
prevents a preview from leaving something behind in the program's memory that would
affect a real request later.

## What this example leaves out

- **Changing the format of the data.** Lending accepts a new rule only if it stores
  bookings in the same format and keeps them exactly as they are. Another program
  could supply a function to convert its data, along with a check that nothing was
  lost. If the old and new rules can't be reconciled at all, it may be better to start
  a separate set of records.
- **Security.** The demo trusts its owner and the programs that come with it. It also
  assumes that members' numbers never change, that the clock never goes backwards and
  that information about who has left is truthful. Replaying the records confirms
  that each decision follows from this information, but it can't confirm that the
  information is true.
- **Promises that aren't in use.** When the rule changes, the new rule has to pass a
  set of examples based on the current bookings, and it has to agree to apply the
  same examples to the rule after it. If there are no bookings at the time, there are
  no examples to run. A change that is made then could drop this protection, and
  nobody would be warned.

## Further reading

The distinction between personal and shared changes comes from Ink & Switch's essay
on [malleable software](https://www.inkandswitch.com/essay/malleable-software/). Their
[Cambria](https://www.inkandswitch.com/cambria/) project looks at how to translate
data between different versions of a format. These tools can show people what a change
would do. The people affected still have to decide which promises they are willing to
change.
