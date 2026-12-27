# bench

Time an operation with `clock_ns`, then verify what it did. Use one excluded warmup (round zero) and positive, contiguous measured rounds. Print only samples to stdout. The runner captures progress on stderr.

```ultra
use bench

fn main () effects(io)
  for round in 0..8
    start = clock_ns
    data = file_read "pkg/bench/ultra.json"
    elapsed = clock_ns - start
    ok = data != 0 && (mem_find data "ultralang/bench") >= 0
    bench_sample "io" "read-manifest" "native" round elapsed ok 1
    if !ok; return 1; end
  end
  return 0
end
```

`bench_record` returns the same JSON as bytes with one extra input, the number of bytes processed. The schema records the suite, task, variant, round, elapsed nanoseconds, success bit, unit count and byte count. A `BenchSeries` accepts matching records in order, counts failed checks including warmups, and writes nearest-rank statistics to a `JsonOut`. Only publish a series once its expected sample count and zero errors have been checked. The [report generator](../../bench/lab/report.ultra) shows how to do that for a full plan.

A caller supplies the correctness check, isolation, workload identity and repetition policy. This workspace package has no external dependencies.
