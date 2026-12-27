# RFD 0090 · Growing a world

## Decision

Keep [direct checkpoints](RFD0086-keeping-a-world.md). Bound the answers kept for each member, permit explicit growth when opening a copy, and preserve a way back for every member. Version 3 also records the information needed for [room observations](RFD0089-hearing-the-room.md) and for distinguishing old locks from new decorations.

## Getting back

A member can always say `home`. Move the member directly to the Deck through the usual offer, release, admission and position messages. Bypass every movement guard, including the member's own. Parts cannot request this command. If the Deck has a finite limit, every member away from it counts as one reserved place. Check reservations when building an exit, admitting an object, changing the limit or adding a member. On import, raise an older insufficient limit just enough for everyone to return.

Ownership permits edits by address from any location. This includes stripping a faulty part and removing an owned exit by number from outside its room. A visitor cannot repair another person's lock. Physical actions still require local access. A type actor can be renamed, extended or retired. It has no place for a lamp or a description in the spatial world.

## Limits that survive a restart

Each member owns a ring of 256 replies and a monotonically increasing request number. A successful numbered command stores its exact input and reply. A failed one consumes no number. The oldest retained number follows from the last accepted number and the ring length. Read the ring before resolving names or running parts. Refuse expired numbers, gaps and reuse with a different command. This bounds retry storage for a busy agent while keeping a lost reply recoverable for its next 255 successes. The input log and notice window have their own bounds.

A 4,096-address example should be able to grow without rewriting links or giving an old address to a new object. `moo_load_capacity` constructs a private candidate with the requested larger limit. `--upgrade OLD NEW --capacity N` requires a fresh destination. Refuse shrinkage. Keep removed addresses as tombstones. Raise the library ceiling to 1,000,000. The scheduler rounds the ready queue up to a power of two, reserving 8 MiB at that ceiling. Mailboxes and actor state cost memory as addresses are issued. This limit does not promise performance with a million live actors. Saving still takes time proportional to the state written.

Recurring activity should reuse storage. The clock remembers one alarm per installation and indexes only active alarms, preserving their current order in the snapshot. Wakeups remove active slots before posting new mail. Reuse fact buffers and alternate setting values only after a full publication has drained. Detaching copies the effective settings so recycling a former model's storage cannot change a detached object.

## Addresses in records

Extend [the scalar codecs](RFD0085-values-and-editions.md) with `object`, stable type −4, edition 1. The text and JSON representations use a canonical number such as `#9`. Check addresses in declarations, record fields, explicit settings and restored values. An address must already be issued and must name the Deck or a later participant-created address. The internal clock and models stay private. References can outlive an object without keeping it alive. They convey no authority. An older record type named `object` remains available by its pinned type number.

## Reading old worlds

Preserve the framed JSON rows and both digest checks. Load version 2 state without interpreting commands or part bodies. Import version 1 only from a trusted file by replaying the old commands once. Keep the retained original answers. In either case the next store writes version 3. Direct upgrades should go to a different file so the earlier program can still open the original.

- The world row adds a stable timeline for personal histories. A prior file's verified digest supplies its initial identity. A new served world creates one before accepting subscriptions. A pure simulation can use the empty identity.
- A receipt row includes the absolute number. The retained rows must form the complete consecutive tail, in order. Version 2 stored every reply in order and needs only a running count during import.
- A notice row adds the initiating actor, UTC milliseconds and a broadcast flag. A private row must target its recipient. Version 2 notices were public and have no UTC sample.
- A fit row can retain an implicit guard on a legacy exit. Only previously installed user programs keep it. The stock lamp is a decoration. A new installation must opt in with `before move`, even on an exit. Tying compatibility to the installation avoids turning every other copy of the same program into a guard.

The [upgrade tests](../../examples/moo/tests/suite.ultra) use a file created by the earlier executable. The [library tests](../../lib/moo/snapshot_tests.ultra) exercise repeated wraps, stale numbers, full capacity and tombstones. Keep one writer per file and independent backups. A verified replacement has no power-loss guarantee.
