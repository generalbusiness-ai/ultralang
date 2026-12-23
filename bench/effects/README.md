# Explicit effects in Ultra

The [current results](EXPLICIT.md) cover all 1,557 compiler declarations, native self-builds, live swaps and a controlled comparison of repeated calls. See [RFD0025](../../docs/rfds/RFD0025-scalar-call-effects.md) for the rules.

## Earlier inference experiment

[Compiler self-build measurements](SELF.md) cover the follow-up experiment with 574 checked effect declarations. The tests below measure the earlier inference-only version.

![Median and p95 time in milliseconds](results/overview.svg)

**The repeated calculation took 45.9% less time.** A real UltraModel render changed by less than 0.4% with either one or 20 workers. Keep the optimization experimental until a representative application benefits.

The comparison uses corrected baseline `75a918424e66650ec3d7e82929e6dd3bd0d7466d` and effects build `f49bc9f85d19edbcf03e9d839f2137ba75e53579`. The only source changes between those revisions are in the IR simplifier and its tests. See the [decision record](../../docs/rfds/RFD0025-scalar-call-effects.md) and [measurement goal](question.md).

## Evidence

| Run | Measured pairs | Raw data | Distribution summary |
| --- | ---: | --- | --- |
| Original UltraModel driver, 20 workers | 20 | [JSON](results/2026-12-23T20-59-28-624Z-f49bc9f85.json) | [JSON](results/2026-12-23T20-59-28-624Z-f49bc9f85.summary.json) |
| Same scene, one worker | 20 | [JSON](results/2026-12-23T21-00-02-672Z-f49bc9f85.json) | [JSON](results/2026-12-23T21-00-02-672Z-f49bc9f85.summary.json) |
| CLI checkpoint swaps | 100 per direction | [JSON](results/2026-12-23T21-00-47-614Z-f49bc9f85.json) | [JSON](results/2026-12-23T21-00-47-614Z-f49bc9f85.summary.json) |
| Small and UltraModel builds | 100 each | [JSON](results/2026-12-23T21-01-11-723Z-f49bc9f85.json) | [JSON](results/2026-12-23T21-01-11-723Z-f49bc9f85.summary.json) |

The first 20-pair run exceeded the experimental 5% median budget for a small build (+5.21%). The serial run measured −2.17%. Over 100 further pairs the small build changed from 4.066 to 3.944 ms (−2.98%), while the median within-pair change was +0.05%. Its p95 rose from 5.192 to 5.753 ms. Short process launches vary enough that a zero-cost claim would be premature.

An earlier pilot found [an ARM64 code generation bug](https://github.com/leostera/ultralang/issues/5) when parallel PNGs disagreed. Both measured compilers include the fix. All 88 images across these runs, including warm-ups, have the same SHA-256 digest. Every mutation check and incompatible swap rejection passed.

## Method

One Apple M1 Ultra ran each workload sequentially, alternating compiler order per round and workload. Two warm-ups precede each series. One authenticated S3 built both native compilers and the Ultra timer. Each compiler then built its CLI and test programs. The timer measures child execution including process launch and wait inside Seatbelt. The outer sandbox launch is recorded separately. Both source trees come from Git archives.

- **Repeated calculation** calls the same scalar helper twice for each of six million input pairs. A separate calculation checks the result for each seed. The chart uses the inner clock. The raw data also includes launch time.
- **Mutation control** calls an incrementing helper twice per iteration. The final count and sum check that the second call still runs.
- **Rendering** includes scene construction, tracing and PNG encoding for frame zero at 320 × 180, two samples and 997,047 triangles. The serial variant changes only the worker count. Trace-only time is also recorded in whole milliseconds.
- **Builds** use fresh output paths. Every executable must match the initial digest from the same compiler.
- **Swaps** initialize a scalar checkpoint, swap from A to B and back, try an incompatible schema and inspect state. Epoch, history, code identity, count and byte preservation on rejection are checked. The chart pools the two directions. This measures local CLI operations. It provides no service latency guarantee.

Percent changes compare medians. The summaries also report median paired changes, p95, p99 and maximum using linear interpolation. The small samples limit tail estimates. Timing conclusions apply only to this host and workload. The results do not establish a general speedup for Ultra applications.

## Reproduce

Use an Apple silicon Mac with Node, Git, unzip and sandbox-exec. Supply a local repository containing both commits and a completed native proof directory. The runner checks the pinned producer digest, stage equality, seed verification and recorded statuses. If the proof has no adjacent source-head.txt, supply the full producer revision through S3_COMMIT. The archive contains the exact scene and tracer input sources.

```sh
export ULTRA_REPO="/path/to/ultralang"
export ULTRA_PROOF="/path/to/verified/proof"
export ULTRA_BASELINE=75a918424e66650ec3d7e82929e6dd3bd0d7466d
candidate=f49bc9f85d19edbcf03e9d839f2137ba75e53579
ULTRA_RENDER_THREADS=native node run.mjs --check "$candidate"
ULTRA_RENDER_THREADS=native node run.mjs "$candidate" 20
ULTRA_RENDER_THREADS=1 node run.mjs "$candidate" 20
ULTRA_RENDER_THREADS=1 node run.mjs "$candidate" 100 live
ULTRA_RENDER_THREADS=native node run.mjs "$candidate" 100 build
```

Run commands from this directory. The first output line of each timed run names its JSON file. Use `node report.mjs path/to/run.json` for that run. Use `node overview.mjs` to regenerate the comparison from the four checked-in summaries. Reporting needs only Node.

The checked-in runner defaults to the corrected baseline. Run `node archived-runner.mjs` to recover the byte-identical runners used before this default changed. The first three runs used the original runner. The build follow-up added a workload selector. The results replace local directory names with symbolic paths. Scratch binaries and native proof directories stay local.
