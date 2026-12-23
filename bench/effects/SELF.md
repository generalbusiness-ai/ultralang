# Historical self-builds with inferred effects

See the [current self-build comparison](EXPLICIT.md) for mandatory declarations and direct checks.

![A comparison of six full builds](results/self-2026-12-23T21-15-34-956Z-083758e4c.svg)

On one Apple M1 Ultra the checked compiler took **455.30 ms** to rebuild
itself, against **451.05 ms** for main. The difference was +4.25 ms
(+0.94%, 95% interval +0.34% to +1.64%). This includes compiling the
larger compiler. The original inference-only branch took 454.12 ms.

The same checked compiler needed 453.54 ms when only the 574 declarations
were removed. Keeping the declarations and enforcing them added 1.75 ms
(+0.39%, 95% interval −0.05% to +0.94%). The declarations add 15,584
source bytes. Without declarations, whole-graph checking is skipped.
The observed cost is small and the interval includes zero.

Main and the checked compiler emitted byte-identical binaries for each
shared input, both the original and the annotated program. The
[call counters](self-checks/README.md) explain why. All 98 calls matching
the reuse rule had effects. The compiler gained a way to catch incorrect
effect declarations with no measurable self-compilation speedup.

[Raw measurements](results/self-2026-12-23T21-15-34-956Z-083758e4c.json) · [Summary](results/self-2026-12-23T21-15-34-956Z-083758e4c.summary.json) · [Design](../../docs/rfds/RFD0025-scalar-call-effects.md)

The recorded comparison used 36 measured rounds and two excluded warm-ups.
Each build command ran 36 times, with each of the six order positions used
equally often. These are warm-cache local timings. The compiler check adds
no new runtime dispatch to the emitted programs.

This experiment measures the elapsed time to launch an already self-hosted
`ultrac`, build `examples/ultrac` natively with its complete library inputs,
write a new compiler executable and wait for the process to exit.

## Reproduce

Use the verified macOS ARM64 bootstrap proof described in [README.md](README.md).
Run these commands beside `run.mjs` and `workloads/timer.ultra` in a trusted
checkout containing all three revisions. Supply a committed C revision that
descends from B and includes effect declarations on compiler headers.

```sh
export ULTRA_REPO="/path/to/ultralang"
export ULTRA_PROOF="/path/to/verified/proof"
node self.mjs --pilot
C=083758e4c225802ebead9be0a3ef06b6b08a6f6b
node self.mjs "$C" 36
```

Every timed run prints its JSON path on the first line. Pass that path to
`node report-self.mjs path/to/run.json` to generate the distribution summary
and SVG alongside the original file. The reporter requires only Node and a
complete JSON file. The two-round pilot inserts a synthetic declaration into
a copy of B for C. Pilot results exercise all six build paths and are excluded
from performance conclusions.

## Inputs

- **A** is main at `75a918424e66650ec3d7e82929e6dd3bd0d7466d`.
- **B** is inferred effects at `63dc1dac7cee5a4232b43f17c39c37d7810fd5f6`.
- **C** is the committed compiler that checks effect declarations.
- **U** uses C's source with only trailing `# @effects(...)` declarations
  removed from function headers in `lib/compiler/*.ultra` and
  `examples/ultrac/main.ultra`. It includes the same checking implementation.

The runner extracts each compiler source tree from Git. It ignores all local
edits. The raw file records the exact commits, source digests, number of header
declarations and file sizes. Each child uses its own source root as its working
directory and the matching absolute `ULTRA_LIB_PATH` and `--lib-dir`.

Before timing, the runner invokes the existing proof preflight. The authenticated
S3 builds a shared Ultra timing shim and an initial compiler for each revision.
Each initial compiler rebuilds its own source, then its output repeats the build.
Stages 2 and 3 must match exactly. Only the fixed-point stage 3 producer for
each revision runs timed builds. The sandbox denies networking and external
compilers, confines writes to benchmark outputs and restricts execution to the
verified compiler and generated programs.

## Read the comparisons

The first letter of a leg names the compiler executable. The second names the
source tree. All six builds run sequentially in each round.

| Pair | What changes |
| --- | --- |
| AA → BB | Self-build with inferred effects, including changes to compiler source |
| AA → CC | Self-build with declared effects, including changes to compiler source |
| BB → CC | Increment from the inferred to the declared version |
| CU → CC | Identical compiler on C with and without header declarations |
| AA → CA | Different compilers on the same original source |
| AC → CC | Different compilers on the same annotated source |

CU → CC includes parsing, checking, any resulting optimization changes and
the extra source bytes. It cannot isolate a single compiler phase. The
two same-input comparisons hold the program being built constant. The
self-build comparisons include source growth as well as any compiler speedup.

## Measurement and checks

Two warm-up rounds precede 32 measured rounds by default. The leg order
rotates between pairs of rounds and reverses in the second round of each pair.
This balances pairwise execution order. Each build has a fresh output
directory. The three self-builds must reproduce the fixed point. Each cross-build
must reproduce its own first warm-up digest. Hashing and output cleanup occur
outside the timed interval. The raw file preserves every sample, including
warm-ups, and records outer sandbox launch time separately.

The report gives the change in median time, the median within-round change,
and both percentage intervals. Negative changes mean less time. The 95%
percentile intervals use 10,000 deterministic bootstrap samples of adjacent
forward and reverse round pairs, preserving all six observations in each
round. These intervals characterize sampling variability on this host.
They do not cover environmental changes or other hosts. Small-sample p95
and p99 estimates are noisy. The workload measures full native compilation
with a warm filesystem cache. It does not measure incremental builds,
startup bootstrap cost, swap latency, or code running inside a live service.
