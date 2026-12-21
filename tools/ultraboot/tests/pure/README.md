# Pure-Ultra candidate test driver

`pure_tests.ultra` exposes:

```ultra
io ub_run_pure_tests (r:UbRun, compiler:bytes, source_root:bytes)
```

The caller claims `r.out` exclusively before calling, supplies an absolute native
compiler and canonical source root, and leaves `r.policy` empty. The output must
be outside the source tree. The candidate pipeline must expose `source_root`
read-only and prevent concurrent source changes. Each invocation runs with
`cd source_root`, but neither the driver nor the tests may write into that root:
application binaries and evidence go under `r.out`; existing test fixtures and
compiler temporary executables go under the pipeline's private `/tmp`.

The API inherits parent isolation; it does not itself make the filesystem
read-only. macOS policy must deny source-tree writes; Linux must use a read-only
source bind plus its filesystem-write restrictions. Supplemental OS reference
utilities are permitted only by a **separate exact-allowlist test profile**. This
API never relaxes or reuses the strict bootstrap policy.
Return `1` means every positive invocation and controlled negative passed.
Failures preserve the first `UbError`, actual command statuses, and call logs.

## Coverage and evidence

The driver runs recursive `lib`, `tests/lang`, `tests/compiler`, and **each**
immediate `examples/*/tests/suite.ultra`, with suites sorted by full bytewise path.
The deliberately-invalid `tests/fixtures/` and `tests/native_cli/fixtures/` trees
are outside these positive roots. Every
driver compiler command supplies `--lib-dir source_root/lib` explicitly.

Before each invocation it independently inventories root source files and the
transitive, deduplicated import closure. The scanner ignores comments and quoted
fixture text, counts declared test names, resolves bare imports through the
explicit library root and relative imports against their importing file, and
rejects unresolved/unsupported imports, symlinks, or paths outside the source
root. It is deliberately not a replacement compiler parser or an ancestor-library
fallback implementation. New unsupported syntax fails closed.

A successful invocation requires status zero, an exact whole passing summary
parsed with `ubv_test_count`, and exactly one real `PASS` line for every expected
test name. Wrong, duplicate, missing, or unexpected names cannot establish
coverage. A suite with no root declarations cannot pass only via imported tests.
Four controlled negatives require status **1** and the expected diagnostic:
failing assertion, model counterexample, missing source, and an extra CLI path.

`pure-test-inventory.json` includes:

- `totals.canonical_tests`: declarations in requested roots, excluding imported
  duplicates; categories `library_tests`, `root_tests`, and `example_tests`.
- `totals.expected_tests`: expected executions across commands, **including**
  imported tests; `imported_tests` records the difference. Canonical coverage
  follows the discovered source (currently435:377 library +19 project +39 example
  declarations), with no fixed cap. Imported duplicates may raise actual execution
  summaries. Raw observed summaries are reported separately, never substituted
  for canonical coverage or normalized down to conceal extra executions.
- `root_files`: all requested `.ultra` files, including modules without tests;
  `test_files` and category test-file counts only count test-bearing roots.
- Per invocation: target, actual exit code, raw summary operands (`-1` if absent),
  observed pass/fail counts and names, accepted flag, and call-journal index.
- Per source file: canonical path, SHA-256, requested/imported distinction,
  declared names, and count of observed names. A non-test-bearing module is never
  represented as an executed test file.

Positive process failures do not stop the remaining invocations: the final
inventory retains their actual status and totals before error `4908` is set.
Input/inventory/I/O errors fail immediately; already-written `calls.jsonl` and
raw `call-N.log` files remain, but a final inventory is not promised on those
errors. Source hashes describe the bytes inventoried, not an atomic filesystem
snapshot; the caller must prevent concurrent source changes. This runner proves
the declared inline corpus, not coverage equivalence to all legacy Rust/Python
suites, nor semantic correctness of an arbitrarily dishonest compiler.

## Harness environment and legitimate OS oracles

Each invocation uses a quoted `/bin/sh -c` argument vector, changes to the source
root, and explicitly exports:

- `ULTRA_ULTRAC` (the harness's actual compiler selector) and
  `ULTRA_TEST_COMPILER`, both set to the supplied compiler.
- `ULTRA_LIB_DIR=source_root/lib` and `ULTRA_TEST_BIN_DIR=r.out/bins`.
- `PATH=/usr/bin:/bin`, `LC_ALL=C`.

It clears stale `ULTRA_TEST_BIN`, `ULTRA_LIB_PATH`, and `ULTRA_TRACE`. Private bins
inside the exclusively claimed output prevent accidentally testing cached apps.
Spaces/apostrophes in compiler, root, and output paths are supported and tested.

Only the supplemental test profile may permit these exact existing reference
utilities; their use and dependencies must remain disclosed:
`/usr/bin/{awk,diff,find,grep,gzip,sed,shasum,sort,tar,wc}`. Shell-resolved file and
fixture helpers are `rm`, `mkdir`, `ln`, `chmod`, `find`, `head`, and `cat`, plus
shell builtins such as `printf` and `cd`. Find metadata also uses `/usr/bin/stat`
and `/bin/date`; fixtures/actions additionally require `/usr/bin/touch`,
`/bin/dd`, and `/bin/echo` (resolved executable paths must be explicitly allowed).
`shasum` is Perl-backed on macOS (Debian
may require `libdigest-sha-perl`). Perl and external hashing remain forbidden in
the core bootstrap profile. No Python, Rust, C compiler, linker, or compiler
backend change is needed. These references must not be omitted, self-compared,
or used to reduce the discovered canonical corpus. "Pure" describes the
driver/compiler/test source, not
a claim that the pre-existing reference utilities are implemented in Ultra.
BSD product contracts remain authoritative on both hosts. Find uses a cached
GNU/BSD `stat` dialect adapter with nanosecond-preserving metadata; its tests use
independent GNU argument equivalents and explicit BSD traversal/action goldens.
Sed uses `POSIXLY_CORRECT=1` for the GNU N-at-EOF oracle, while split-`-e` text
parsing differences have separate explicit status/output goldens. Wc parses GNU
numeric output into the BSD width-8 layout without changing candidate bytes,
with independent filename/line/UTF-8 and tab-length goldens. No reference shims,
self-comparisons, or omitted original candidate queries are permitted. Remaining
BSD/GNU or `en_US.UTF-8` differences must fail, never be silently skipped.

## Executable validation

Run inline tests using the pinned S0:

```sh
"$S0" test --native --lib-dir "$ROOT/lib" "$ROOT/tools/ultraboot/tests/pure"
```

Build the standalone validation entrypoint, or let the owner's `pure-tests` CLI
call the API. The standalone entrypoint accepts exactly three positional paths:

```sh
"$S0" build --native --lib-dir "$ROOT/lib" \
  "$ROOT/tools/ultraboot/tests/pure" -o "$PROOF/pure-driver"
"$PROOF/pure-driver" "$S3" "$ROOT" "$PROOF/new-run"
```

The optional shell harness is development evidence, **not** a runtime dependency
of the pure-Ultra API or CI command:

```sh
sh tools/ultraboot/tests/pure/run.sh "$S0" "$S3" "$NEW_EXTERNAL_PROOF_DIR"
```

It runs the complete corpus, exercises a diamond-import graph (5 canonical tests,
8 actual executions, 3 imported executions), plants invalid inputs in both excluded
fixture trees, tests quoted paths, verifies that a
status-7 compiler failure retains its inventory while later runs proceed, and
rejects an unresolved import and a symlinked input.

At exact source `18d35dd6f6eeb08b466b5fd65c97ac9b139d3968`, fresh S0→S1→S2→S3
produced `S2 == S3`, S3 SHA-256
`a151e04c3a22184d64f9e4073163fa2eb48c2cbe6b242e645d24a314bd0df5cb`.
Native macOS ARM64 evidence: **426/426** = 368 library + 19 root + 39 example
suite tests; 92 test-bearing files (65 + 8 + 19), 110 requested files (82 + 9 +
19), 21 positive invocations, and four controlled negatives. The current corpus
imports no additional tests beyond those requested roots; the import regression
fixture proves this is measured, not assumed. The older library floor 358 in the
eight historical gates is not the current corpus count. S0 unit output is 9/9
(seven driver tests plus two imported SHA tests). Linux driver cross-compilation
alone is **not** live Linux execution evidence.
