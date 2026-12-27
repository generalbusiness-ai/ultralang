# Incremental native builds

This workload asks how quickly a tool with the source already loaded can produce a verified, signed macOS ARM64 image after an edit. It compares four paths through the compiler embedded in the [driver](main.ultra). The inputs are the compiler and the Studio application, including their dependencies.

| Application | Loaded entry | Edit to an existing function | Separate model |
|---|---|---|---|
| Compiler | [examples/ultrac](../../examples/ultrac) | In [uc_is_ident_start](../../lib/compiler/loader.ultra), replace the underscore test with a dollar sign test | [Pipeline transitions](../../examples/ultrac/schema.ultra) |
| UltraStudio | [pkg/UltraStudio/main.ultra](../../pkg/UltraStudio/main.ultra) | In [workspace_swatch](../../pkg/UltraStudio/session.ultra), change the first color from `0xe6b362` to `0xe6b368` | [History and frame navigation](../../tests/modelcheck/studio_history_spec.ultra) |

The compiler workload rebuilds the self-hosted compiler with a different source rule. The development tool executes the compiler library directly. Normal process startup and whole-toolchain bootstrapping have separate measurements. The [earlier compiler swap](../evolution/) changes a different helper and measures the interpreted environment.

## Run

Start in a clean checkout on Apple Silicon. Follow the [native proof guide](../../tools/ultraboot/ci/README.md) to authenticate the seed and verify the native toolchain for this checkout. Supply a new absolute path for each output. Use a quiet machine. The script runs the two workloads sequentially. It keeps binaries and scratch data outside the source tree.

```bash
export ULTRA="$PROOF/current-s3/native-cli/ultra-S3"
export ULTRA_ULTRAC="$PROOF/bootstrap/stages/S3"
ROUNDS=100 bash bench/incremental/run.sh "$OUT/my-run"
bash bench/incremental/replay.sh "$OUT/my-replay" "$OUT/my-run"
```

To recompute the published report from the [saved data](../results/incremental/), run `bash bench/incremental/replay.sh "$OUT/published"`. Use the commit in [manifest.json](../results/incremental/manifest.json) to reproduce the measured source versions. For a future collection, copy only `manifest.json`, `compiler.jsonl`, `studio.jsonl` and `report.json` into `bench/results/incremental/` after reviewing the checks. [The full collector](../collect.sh) also includes this group.

## Comparison

Every matched round starts its own process. The tool loads two snapshots through the ordinary loader and an unsaved buffer, and prepares a verified, unedited base. Each method receives exactly the same edited inputs. Neither retained method can see the other method’s output. The order rotates one position per round and the first application alternates. Round zero is excluded from all distributions. A measured run requires 100 to 1,000 complete rounds.

| Method | Compilation | Verification |
|---|---|---|
| Fresh serial | Full compiler and serial emitter | Check the program and the separate model in order |
| Fresh parallel | Existing parallel compilation and native jobs | Overlap the two checks with compilation and emission |
| Retained serial | Recheck the edited leaf and reuse eligible code with one lane | Recheck the program and look up the separate model by exact inputs |
| Retained parallel | Same retained path with a budget of 16 lanes | Run outstanding checks while compiling |

Fresh parallel uses the stock job policies for range analysis, simplification, capsule compression and lowering, plus up to two model workers. Retained parallel reserves the launched model workers from its lane budget. Individual passes can use fewer lanes. Different paths can therefore use different numbers of cores.

Each timer starts after loading and preparation. It includes matching inputs, copying the edited source, compiling, verifying the application and the named model, native code generation, relinking, rebuilding the source capsule, signing in memory and joining workers. It ends before behavioral probes, image comparison, logging or any executable file write. Every method must own its source buffer independently of the other methods and the loader. The driver checks both addresses and contents after timing.

The editor window, live checkpoint migration, GPU and launch latency are outside this workload. These small same-width edits exercise the reuse path. Changing signatures or performing broad refactors can require a full compile.

## Reading the records

Each JSON line identifies the task, method, position and round. The [reporter](report.ultra) requires full ordered series, matching images, stable work counters and successful checks. It reports wall percentiles and candidate-minus-reference differences within each matched round. Negative differences mean the candidate finished sooner. Every matched pair is retained, including outliers.

- `elapsedNs` is wall time. The other clocks overlap when workers run, so adding their medians would be misleading.
- `compileNs` includes checked IR and whole-program optimization. `emitNs` includes range analysis, collecting or lowering native functions, relocation and image construction.
- `appVerifyNs` measures coverage and model checking on the entire changed program, always rerun. `proofNs` measures compilation, coverage and exhaustive search for the separate model. A reusable result has zero new search time. Matching, copying and dispatch remain inside wall time.
- `appStates` and `states` refer to distinct proof scopes. The compiler already imports its pipeline schema. The standalone check is a second entry point into related behavior. Never add those counts together. Studio keeps its history specification outside its executable.
- `units` counts checked functions. `compiled` counts candidate bodies, excluding the extra isolated check of the old body. `nativeReused` and `lowered` count live functions after target-specific elimination. The sets differ.
- `imageBLAKE3` identifies the edited native bytes. Every method must first pass an exact in-memory byte comparison to the fresh serial image and match its canonical compiler hash. The driver calls the edited function and checks an unaffected input in the compiled environment. It also checks the unedited environment before and after each round. A failed check aborts collection.

For the API, fallback boundaries and storage lifetime, see [RFD 0077](../../docs/rfds/RFD0077-parallel-incremental-compilation.md).
