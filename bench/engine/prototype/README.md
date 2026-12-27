# Compare a compiled part with model lookup

From the repository root, run the native CLI against this checkout's `lib`.

```sh
ultra run bench/engine/prototype
ultra run bench/engine/prototype -- 36401
```

The optional seed is an integer from 1 through 2147483646. The default
is 2371. Exit 1 means a comparison or allocation check failed. Exit 2
means an invalid seed.

## Correctness

[The reference walker](lookup.ultra) reads the three writers' live
declarations directly. It checks for a nearer rule with the same name,
looks up settings from the creature outwards, and advances one deadline
at a time. It never reads a compiled row or a numeric state.

Each seed generates 64 independent lineages. Each lineage has 32 creatures,
one initial edition and 40 edits. Each edit changes one writer and republishes
that writer and its descendants. Each creature sees 40 step and event pairs
per edition. This gives 3,358,720 events and 81,920 live table replacements.
`editions` counts successful publications across all three levels, including
the initial ones. Many creatures reuse one publication.

The comparison checks the named state, elapsed ticks, payload and effective
bravery after adoption, after each step and after each event. It also checks
whether each event was accepted. A failure prints the seed and the last
successful counts. The trials keep four states live and use one part.
[Unit tests](../../../pkg/UltraEngine/runtime/prototype/tests.ultra) cover
multiple parts, missing states, removal, stale deliveries and signed limits.
These are bounded checks.

## Timing

[The timing loop](timing.ultra) uses a separate fixed workload. Three
writers contribute one event rule each. A single state has one timer.
A matching event re-enters that state. One in four creatures has a local
threshold. The direct walker and compiled paths must agree on the number
of matches. A change to the arena mark during delivery, stepping, sending
or lookup fails this run.

The program reports medians in nanoseconds after three warmups and 21
measured rounds. Each field covers one pass over 10,000 creatures except
for `leaf_build`, which averages 64 publications of the last writer per
round. `deliver` applies the last edition to every creature. `step` and
`send` include the creature API. `raw_step` and `raw_send` use the underlying
actor directly. `walk` sends the same payloads through the source declarations.

Byte counts measure the Ultra arena cursor. The leaf edition includes the
generated table and names. The amount for one creature excludes the outer
vector of handles. The extra cost of the first override includes private
values and presence flags for a one-setting model. All byte counts depend
on the shape of the model. The timing excludes compiler startup, mailbox
traffic, navigation, rendering and I/O.
