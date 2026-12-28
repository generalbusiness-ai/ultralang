# RFD0086 - Keeping a world

- Date — 2026-12-27
- Revises [RFD0080](RFD0080-worlds-made-of-actors.md)
- Depends on [RFD0085](RFD0085-values-and-editions.md)

A builder who hands over a lantern expects it to stay where it was put.
Changing the wording of a past answer, adding a command to help, or
changing the interpreter should leave that choice alone. The first
version reissued all successful commands and compared every answer. A
single changed sentence could prevent opening a whole world.

## What is authoritative

At a quiet boundary the host saves state. It records one row per actor or
retired address, the two forests (location and model), type editions,
published parts, fitted editions, local settings, facts, the calendar,
private receipts and the bounded personal notice rings. It retains the
order of contents, facts and simultaneous alarms. A shared edition appears
once, however many actors use it. Descriptors, controller sessions, native
pointers, bytecode and derived model images never cross the boundary.

Each file begins with a BLAKE3 digest of the remaining bytes, a newline
and `UltraMOO/3`. The following lines are JSON arrays. A tag identifies
the record kind. The world row stores capacity, mailbox depth, address
high-water mark, last recorded logical time, change number, last issued
part edition and the identity of its event history. Actor numbers never move. A retired slot reserves its number
so that receipts, references and old actions cannot name a replacement.
The capacity still bounds all addresses issued during the world's lifetime.

The short log at the end is for inspection. The newest checkpoint comes
first. Each row contains the change number, digest of the exact resulting
state and up to 16 recent inputs from that batch. The file-backed server
checkpoints after each change. A host saving in-memory work less often
has several operations per checkpoint. After 16 checkpoints the oldest
row expires. Each member's last 256 numbered replies are kept separately,
as described in RFD0090. A retained reply stays as it was given, even if
the world later changes its vocabulary.

Opening a snapshot checks the envelope before decoding. The loader builds
a private world, checks identities and references, and walks both forests
iteratively. It rejects cycles, orphaned occupants, overfull containers,
invalid type references and reminders without a receiver. Followers with
no overrides borrow the immutable image of their model. This saves two
private arenas for each such follower. Installed sources are compiled only
on use. A broken program can be stripped in a stopped-clock session.

## Time

The clock keeps its earliest deadline. Passing quiet seconds changes only
the running clock. The next accepted change includes the elapsed logical
time, and firing an alarm commits the resulting state immediately.
Restarting resumes from the last checkpoint. A quiet interval after that
checkpoint and time while the host was down do not advance the calendar.

## Upgrading and recovering

Only the old command journal requires a one-time import. Authenticate its
checksum and reissue its inputs in order, accepting the recorded wording
for numbered receipts. Use `moo --upgrade OLD NEW` on a trusted file.
This leaves the source intact and refuses to replace an existing target.
Historical programs can run during import. Some changes in the meaning of
an old command can still require the original host to interpret it.

The process owns one file and writes a new complete image to an exclusive
staging name. It reads that file back and checks the prior file against
the last saved digest before replacing it. A stale writer stops without
acknowledging an uncommitted change. These checks detect damage and stale
local copies. They do not authenticate authors, provide distributed
locking or guarantee recovery from a power failure. Full-file writes
cost time proportional to live state and retained receipts. A later
storage engine can checkpoint less often using committed state changes
as deltas, while preserving the same boundary for program upgrades.

## Evidence to keep checking

The [snapshot tests](../../lib/moo/snapshot_tests.ultra) open a save
whose installed source no longer compiles, exercise invalid graphs even
with fresh checksums, and check the timer and both histories. The
[process tests](../../examples/moo/tests/suite.ultra) import a file with
different reply prose, restart, and protect an older file from a stale
writer. The [lifecycle tests](../../lib/moo/lifecycle_tests.ultra) cover
retired addresses, ownership and closing ways.
