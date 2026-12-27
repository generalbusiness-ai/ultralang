# Lowering workloads

Build each file separately with the same verified native compiler and library. Every program prints one signed decimal line and exits successfully. Check the output before timing. See [RFD 0076](../../docs/rfds/RFD0076-evidence-in-lowering.md) for the eligibility rules.

| Source | Work | Expected output |
| --- | --- | ---: |
| [alias](alias.ultra) | Accumulate six second moments from eight million samples | 14673798997504 |
| [bounds](bounds.ultra) | Read three pivots while a vector grows | 9162240000 |
| [escape](escape.ultra) | Count byte collisions using two views per block | 12840413 |
| [unbox](unbox.ultra) | Project 4,194,304 local rectangles to tiles | 65033608 |
| [facts](facts.ultra) | Return a signed sample through a narrow boundary | -6160000000 |
| [mix](mix.ultra) | Accumulate squared differences between signed channels | 9276860702720000 |
| [state](state.ultra) | Follow a table of signed transitions | -8046080 |

On macOS ARM64, use the verified environment and an external scratch directory described in the [benchmark guide](../README.md). From the repository root, run

```sh
for name in alias bounds escape unbox facts mix state; do
  bash bench/macos.sh "$ULTRA_ULTRAC" build --native --lib-dir lib "bench/typed/$name.ultra" -o "$BENCH_WORK/$name"
  bash bench/macos.sh "$BENCH_WORK/$name"
done
```

For a comparison, keep both binaries and run one process at a time. Warm each once. Alternate the order within pairs. Record elapsed time, CPU time, peak resident bytes, executable size, exit status and the output of every run. The wrapper adds startup time. Keep the timing boundary consistent. Use the same input files on both revisions. Measure uncached compiler builds separately, including building each compiler's own source and building one fixed source tree with both compilers. Check stage two against stage three before taking samples.
