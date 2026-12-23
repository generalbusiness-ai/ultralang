# Full compiler builds with explicit effect declarations

The experiment compares three full compiler revisions. **A** is main
(`75a9184`), **B** is the initial checked contracts version (`083758e`),
and **C** is the supplied descendant that requires explicit declarations.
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
