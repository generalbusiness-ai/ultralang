# What does it cost to name the outcomes?

The [rate limiter](../../examples/rate_limiter/core.ultra) used to encode a denial
as `-(tokens_left + 1)` and a missing bucket as `-999999`. Denying a request with
999998 tokens left therefore reported a missing bucket. The new `Decision`
keeps `Deny(999998)` distinct from `UnknownBucket`. Peeking distinguishes
`Some(0)` from `None`, and creating a bucket returns `Result<i64, CreateError>`.

The [task queue](../../examples/task_queue/schema.ultra) stores `Vec<JobStatus>`.
Only `Leased(owner, until_ms)` carries a worker and a deadline. A claim can find
an empty queue, encounter an unknown worker, or return a slot, including slot
zero. The [HTTP router](../../examples/http_server/router.ultra) likewise uses
`Option<i64>` for a slot. A malformed or overflowing id reaches the same 404
response as a missing item.

## Source size

Each row covers all four top-level `.ultra` files in the example, with
`da78e9d8` as the baseline for [#131](https://github.com/leostera/ultralang/issues/131).
The changes also reuse the strict decimal parser and remove redundant fields
and branches. These counts measure the whole rewrite.

| Program | Ultra tokens before | After | o200k_base before | After |
|---|---:|---:|---:|---:|
| rate_limiter | 2,163 | 2,037 | 3,487 | 3,252 |
| task_queue | 2,730 | 2,614 | 4,509 | 4,208 |
| http_server | 1,438 | 1,352 | 2,596 | 2,445 |
| Total | 6,331 | 6,003 | 10,592 | 9,905 |

The three `tests/suite.ultra` files separately went from 1,654 to 1,986
o200k_base tokens as coverage grew. Including the tests, the total fell from
12,246 to 11,891.

## Reproduce

Use the [verified native CLI](../README.md) from the repository root. Run
the same counter on both sets of sources. It tokenizes each physical line
with the Ultra compiler, excluding comments and imported files.

```bash
export BENCH_WORK=$(mktemp -d)
before="$BENCH_WORK/base"
mkdir "$before"
git archive da78e9d8 examples/{rate_limiter,task_queue,http_server} | tar -xf - -C "$before"
for app in rate_limiter task_queue http_server; do
  bench/macos.sh "$ULTRA" run bench/adt/count.ultra -- "$before/examples/$app/"*.ultra
  bench/macos.sh "$ULTRA" run bench/adt/count.ultra -- examples/"$app/"*.ultra
  bench/macos.sh "$ULTRA" check "examples/$app"
  bench/macos.sh "$ULTRA" test "examples/$app/tests/suite.ultra"
done
```

For the agent token counts, use the [repository evaluator's encoding](../../evals/token-eval.ts)
on the complete UTF-8 text of each file, including whitespace and comments.
Sum each file's token count independently.
