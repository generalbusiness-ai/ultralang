# Why no calls disappeared

Separate, untimed diagnostics for `083758e4c225802ebead9be0a3ef06b6b08a6f6b`
counted static calls after inlining and before dead-code elimination. These are
instruction counts. They say nothing about how often a particular path runs.

| Check | Compiler | Positive control |
| --- | ---: | ---: |
| Functions examined | 1,665 | 2 |
| Direct calls examined | 32,692 | 2 |
| One or two arguments and valid slots | 11,748 | 2 |
| Prior call with matching arguments and result version | 98 | 1 |
| Calls removed | 0 | 1 |

[Compiler sites](compiler.sites) identify the caller, callee and local
instruction offset of each matching call. Of the 98, 76 append Wasm end
instructions, 18 emit other bytes, two advance a temporary slot index and two
allocate checker state. All must run. The [control](weight.sites) repeats
a scalar computation and loses the second call. For each source, the
instrumented and ordinary producers emitted byte-identical executables.

The [negative check](negative.txt) is independent. Adding a clock read to
`__u_is_alpha`, which declares `pure`, makes the compiler reject its own source
before writing an executable. The activation and rollback tests are in
[effect_contracts_test.ultra](../../../tests/compiler/effect_contracts_test.ultra).

## Reproduce

Use the same verified native proof as the [self-build benchmark](../SELF.md).
Set `S3` to that proof's authenticated producer, `CHECKED` to the checked
fixed-point compiler, `SB` to a native confinement profile permitting those
binaries and scratch executables, and `WORK` to a new directory in its
scratch area. Run from this directory with absolute paths in those variables.
Keep the two source copies separate. Only the instrumented producer receives
the counters.

```sh
set -eu
rev=083758e4c225802ebead9be0a3ef06b6b08a6f6b
evidence=$PWD
control=$PWD/../workloads/weight.ultra
mkdir -p "$WORK/instrument" "$WORK/source" "$WORK/plain" "$WORK/counted"
for tree in instrument source; do
  git archive "$rev" lib examples/ultrac | tar xf - -C "$WORK/$tree"
done
cd "$WORK/instrument"
patch -p1 < "$evidence/counters.patch"
export ULTRA_LIB_PATH="$PWD/lib"
sandbox-exec -f "$SB" "$S3" build --native "$PWD/examples/ultrac" --lib-dir "$PWD/lib" -o "$WORK/tracer"
cd "$WORK/source"
export ULTRA_LIB_PATH="$PWD/lib"
for name in compiler weight; do
  entry="$PWD/examples/ultrac"
  if [ "$name" = weight ]; then entry="$control"; fi
  sandbox-exec -f "$SB" "$WORK/tracer" build --native "$entry" --lib-dir "$PWD/lib" -o "$WORK/counted/$name" > "$WORK/$name.counts" 2> "$WORK/$name.stderr"
  sandbox-exec -f "$SB" "$CHECKED" build --native "$entry" --lib-dir "$PWD/lib" -o "$WORK/plain/$name"
  cmp "$WORK/counted/$name" "$WORK/plain/$name"
  grep -E '^(eligible|removed) ' "$WORK/$name.stderr" > "$WORK/$name.sites"
  cmp "$evidence/$name.counts" "$WORK/$name.counts"
  cmp "$evidence/$name.sites" "$WORK/$name.sites"
done
```
