# What explicit effects buy Ultra

**The measurable benefit in the compiler is enforcement.** The effect checker
rejected a clock read inserted into a pure compiler helper before activating a
live change. It also blocked the same behavior through a call. A compatible edit
and rollback both succeeded. The new call optimization produced no change in
the compiler executable.

![Native self-build timings with confidence intervals](results/explicit-2026-12-23T21-38-39-402Z-fae780d27.svg)

## Full compiler builds

On one Apple M1 Ultra, 32 measured rounds of four full native builds gave these results.
Positive deltas mean more elapsed time.

| Compiler and source | Median | p95 |
| --- | ---: | ---: |
| Main compiling main | 450.42 ms | 463.17 ms |
| Earlier compiler with inferred effects and 574 declarations rebuilding itself | 455.74 ms | 464.80 ms |
| Compiler with mandatory explicit effects rebuilding itself | 454.95 ms | 460.25 ms |
| Main compiling the same fully annotated source | 454.32 ms | 462.00 ms |

The explicit self-build took **1.01% longer** than main (95% interval +0.63% to
+1.35%). When both compilers built exactly the same annotated source the
difference was **+0.14%** (−0.19% to +0.27%). That comparison includes every
compiler change. It cannot assign the whole difference to effect checking.
All self-builds reproduced their respective stage-three executables byte for byte.

[Raw build measurements](results/explicit-2026-12-23T21-38-39-402Z-fae780d27.json) and
[distribution summary](results/explicit-2026-12-23T21-38-39-402Z-fae780d27.summary.json)
cover the [tested compiler revision](https://github.com/leostera/ultralang/commit/fae780d276b7781432cd256642ff6083d83ff330).

The command `ultrac effects examples/ultrac --lib-dir lib` reports 1,557
declared functions across the merged compiler, including its imports. Of these,
276 declare `pure`. The other 107 internal entries are test blocks. A declaration
is an upper bound. A caller must allow everything its callee promises it might do,
even when the current implementation happens to use less. See the
[language rules](../../docs/rfds/RFD0025-scalar-call-effects.md).

## Where call reuse helps

The [scalar workload](workloads/weight.ultra) asks for the same weight twice
in each of six million iterations. A separate control build disabled the one
reuse condition in a scratch copy of the compiler. Both builders checked all
contracts. Rebuilding the unmodified compiler with each builder produced
identical executables. The workload binaries differed.

| Same calculation | Median loop time | p95 |
| --- | ---: | ---: |
| Two calls with reuse disabled | 31.73 ms | 32.41 ms |
| Two calls declared pure, reuse enabled | 16.96 ms | 17.34 ms |
| Two calls to the same body declared read | 31.81 ms | 32.75 ms |
| One call with its result used twice in source | 16.94 ms | 17.44 ms |

Verified purity saved **46.6%** of loop time here. Writing the calculation once
achieved essentially the same result. All variants returned 393096162304 for
input K. The [control script](self-checks/reuse.sh) rotates and reverses the
four variants, checks every result and records the inner clock. The
[observations](results/reuse-fae780d.tsv) include 16 warm-up rounds numbered
below zero and 32 measured rounds. This deliberately repetitive loop cannot
predict application-wide throughput.

## Live changes

The CLI performed 100 paired checkpoint cycles. Each cycle initialized a
counter, swapped to a different schema, swapped back, rejected an incompatible
schema and inspected the unchanged checkpoint. Each compiler completed all 200
valid swaps and rejected all 100 invalid changes.

| Per CLI operation | Main median | Explicit median | Main p95 | Explicit p95 |
| --- | ---: | ---: | ---: | ---: |
| Successful swap | 2.905 ms | 2.898 ms | 3.445 ms | 3.497 ms |

These numbers include process launch. The median changed by −0.25% and the
p95 increased by about 0.05 ms. The [raw measurements](results/2026-12-23T21-39-50-956Z-fae780d27.json)
and [summary](results/2026-12-23T21-39-50-956Z-fae780d27.summary.json) describe
a small checkpoint. They cannot establish a latency guarantee for a large
running service.

The separate [in-process test](self-checks/compiler-swap.ultra) loaded
2,462,305 bytes of merged compiler source. It inserted `clock_ns` into
`__u_is_alpha` and verified rejection with the epoch, history and behavior
unchanged. It then changed how the function handles an underscore, activated
the update and rolled it back. The observed results were 1 → 0 → 1. This
exercise checks correctness only.

## Reproducing the additional checks

Use a fresh scratch area under the native proof profile. Set `CHECKED` to the
absolute path of the verified strict compiler built from `fae780d`, `SB` to
the native confinement profile, and `WORK` to a new directory permitted by
that profile. From the repository root at this revision with the benchmark files
present, run the following commands.

```sh
export CHECKED SB WORK
sh bench/effects/self-checks/reuse.sh > "$WORK.tsv"
sandbox-exec -f "$SB" "$CHECKED" build --native "$PWD/bench/effects/self-checks/compiler-swap.ultra" --lib-dir "$PWD/lib" -o "$WORK/live"
sandbox-exec -f "$SB" "$WORK/live" "$PWD/lib" "$PWD/examples/ultrac"
cd bench/effects
node run.mjs fae780d 100 live
node report.mjs path/to/raw-live.json
```

## Self-build methodology

The experiment compares three full compiler revisions. **A** is main
(`75a9184`), **B** is the initial checked contracts version (`083758e`),
and **C** is the compiler that requires explicit declarations (measured at `fae780d`).
The runner extracts fresh source snapshots directly from Git. No source files
are edited or stripped. Declaration coverage should be checked separately
with the compiler's own module loader.

## Running the experiment

From this directory use the same verified macOS ARM64 proof and environment
described in [the self-build benchmark](SELF.md). Supply C as a commit in
the local repository. The command prints the raw JSON path first.

```sh
export ULTRA_REPO="/path/to/ultralang"
export ULTRA_PROOF="/path/to/verified/proof"
C=fae780d
node explicit.mjs "$C" 32
node report-explicit.mjs path/to/raw.json
```

The report writes a summary and an SVG next to the raw file. For an optional
plumbing check, `node explicit.mjs --pilot` runs two measured rounds with a
second copy of B in place of C. Exclude pilot numbers from conclusions.

## Reading the results

Each leg names the compiler executable first, then the source tree.
**AA**, **BB** and **CC** each rebuild their own compiler. These timings include
changes in program size. **AC** and **CC** both compile the exact C source,
including every declaration, from the same directory and with the same
library. A treats annotations as comments. Comparing AC to CC captures the
net cost of the compiler changes on that input. Other compiler changes
can also affect this comparison. It cannot isolate an individual pass.

The runner builds each compiler through three stages from the authenticated
producer and requires stage 2 and 3 to be byte-identical. Each timed
self-build must reproduce its own stage 3 digest. AC must match its first
warm-up digest. The measured clock includes process startup, the complete
native build, artifact writing and process exit. Preparation, sandbox launch
and digest verification occur outside the clock.

All four builds run sequentially. Two warm-up rounds precede the measured
rounds. The execution order reverses on alternate rounds and rotates between
pairs. The default 32 rounds balance the four positions. The report computes
median time, p95, change in medians and median paired change. The 95% intervals
use 10,000 bootstrap resamples of adjacent forward and reverse rounds as
blocks. Negative changes indicate less time. The intervals describe sampling
variation on one machine with warmed filesystem caches.
