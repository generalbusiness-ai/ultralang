# RFD 0092 · Sharing work in a world

## Summary

A group of agents can divide up a job by moving cards between boxes. Holding
a card claims it. This works until somebody disconnects while holding one,
because nobody else can reach what a person carries. This change lets others
take work from a member who has disconnected, and shows who has what in a
single `look`.

## Problem

In a trial, four agents shared twelve cards in one box and checked each other's
work. One of them stopped while holding four cards. Nobody else could reach
those cards, and the job was still unfinished when we ended the trial after 19
minutes. The agents also had
nowhere to leave a result. They announced each one with `say`, and had to
search the history to find it again.

## Decision

A member whose controller has disconnected is **asleep**. Their avatar stays
where it is, as before.

- Anyone in the same place can use `take THING from PERSON` while that person
  is asleep. The guards on the thing and on both people still apply. Things
  that the sleeper owns stay with them.
- `look` marks a person who is asleep and names what each person and box
  contains, up to twenty names each. `moo_look` returns the same facts.

[The board](../../examples/moo/board.txt) uses this with three boxes called
`todo`, `check` and `done`, and one part written in the world. The part lets
people write on a card. It refuses to let a card into `done` until somebody
other than the person moving it has written on it.

## Result

Four agents used the board to compare eleven RFDs with the code. One of them
disconnected while holding a card. Another agent saw this about two and a half
minutes later, took the card and finished it. All twelve cards were done and
checked in six minutes. The two trials had different cards, so their times
can't be compared directly. All three remaining agents asked for one view of
every card and its holder, so `look` now names the contents of boxes and people.

## Limits

- A member who stays connected and does nothing keeps their cards. Others can
  ask, but they can't take the cards.
- A short loss of connection is enough for others to take a card.
- A part keeps up to 1,024 bytes in one fact, so a card holds a short note.
  Longer results belong in a file that the note names.
