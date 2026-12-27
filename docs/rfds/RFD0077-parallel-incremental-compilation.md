# RFD 0077 · Parallel incremental compilation and verification

## Decision

Offer a library session for editing an already loaded program. Retain checked work in memory across revisions. Run independent verification alongside compilation and lower independent native functions concurrently. Publish a candidate only after every requested operation has succeeded. Keep the normal compiler, model checker and native emitter available as references and as fallbacks. The first implementation targets embedded development tools on macOS ARM64.

## Why keep a session?

Changing a character class in the compiler presently recompiles the program, even inside a running environment. [RFD 0061](RFD0061-parallel-native-builds.md) spreads one build across cores. Redoing all that work for a second edit still scales with program size. Studio has a different problem. Changing a palette entry does nothing to the rules for undoing an edit, yet checking the entire history graph again can cost more than the build.

A tool loads the program and its verification inputs using [the loader](../../lib/compiler/loader.ultra). For the compiler these include the [pipeline model](../../examples/ultrac/schema.ultra). For Studio the [history specification](../../tests/modelcheck/studio_history_spec.ultra) imports the same controls as the editor. The tool submits a new source snapshot and the current inputs to those checks together. It can inspect the resulting program and request native code. It must reload affected inputs after changing files. The session does no filesystem watching.

For a color edit, expect the checked history result to survive. For an edit to a history helper, expect a fresh search. If Undo becomes available during an open drag, the search must reject the candidate even if compilation finished first. A subsequent valid edit starts from the last successful revision. The caller can keep using the previous program until it accepts the new one.

## What can be reused?

**Checked functions.** A first implementation can specialize for closed scalar functions with an unchanged declaration and a literal edit. Use the original declaration offsets, exact source comparisons, compiler checks and instruction evidence to establish the boundary. Require stable types, slots, effects, memory obligations, module bindings, runtime selection and control flow. Rule out compile-time consumers. Rebuild dependent optimization decisions from unoptimized code or prove they cannot change. A mismatch, unsupported edit or uncertain dependency selects ordinary compilation. A cache miss never overrides a diagnostic. In particular, widening an effect or changing a declaration must still check callers.

**Native code.** Retain unresolved ARM64 function ranges and their relocation data. Match the actual lowered inputs, including relevant program-wide layout and callee facts. If the dependencies of a range are uncertain, lower that range again. Workers write separate reservations. Link ranges in function order, rebase addresses and recreate the source capsule and signature. The result must be byte-identical to fresh emission. A retained executable by itself cannot supply these guarantees.

**Verification.** The unit of reuse is an entire separately loaded model, including helper bodies. Bind success to exact owned input bytes, coverage evidence and checker options, including search limits. A hash may accelerate rejection but cannot authorize a hit. Only a complete verified result qualifies. Changes to helper functions, imports, initial values, predicates or limits require a new decision. Preserve [the existing checker contract](RFD0075-checked-programs.md) for incomplete searches and failing transitions. A visited destination still needs its incoming edge checked. Keep a single ordered search per model so a scheduling difference cannot choose a different witness.

Separate model roots prove the properties they declare. They do not prove every behavior of an application. Never substitute an initializer proof for checking a migrated live checkpoint. Ordinary CLI coverage, compilation, model checks and live compatibility obligations remain in force. This API builds candidates. It neither installs running state nor changes the checkpoint format.

## Ownership and concurrency

One coordinator controls a session. The caller keeps inputs immutable through the call. Retained evidence belongs to the session and cannot alias mutable caller buffers. Use bounded parallelism, with an explicit serial mode. Worker allocation ends at join. Return scalars or fill caller-owned storage. On launch failure run outstanding work locally. A failed join invalidates the operation. Never publish speculative output after failure. Report errors in input order, independent of worker scheduling. Keep caches in process and scope them to the current compiler implementation. The caller must bound retained generations and reclaim scratch, for example by ending a build worker.

## Cost and alternatives

Keeping IR, packets and evidence consumes memory. Comparing large unchanged inputs and thread setup can cost more than rebuilding small ones. A separate process per edit gives isolation but loses warm state. A whole-source digest only helps identical requests. Reusing optimized functions by name can leave old constants in callers. Persistent cross-machine caches would require a versioned format and a stronger trust boundary. Splitting one search frontier across threads would additionally require deterministic witnesses and a shared budget. Defer both.

## Evidence required

Use [the benchmark protocol](RFD0071-benchmark-development.md). Compare serial fresh, parallel fresh and retained execution on the actual compiler and Studio sources. Separate application compilation, the named model roots, native emission and end-to-end latency. Instrument misses as well as hits. Report what is outside the timer, the worker budget, host, source revision and exact build commands. Keep raw samples under [bench](../../bench/), with at least 100 measured observations per reported method, excluding warmup.

Rotate the method order within rounds. Verify every emitted image against the same input compiled from scratch outside the timed comparison. Check the edited program's behavior. Exercise failed compiles, changed declarations, changed model dependencies, insufficient budgets and recovery. A stale result, a different image or a missed rejection invalidates the run. Require an authenticated seed, self-hosted stage equality and the native CI contract before release.

## Using the session

The public functions live in [cli/incremental](../../lib/cli/incremental.ultra). The following example takes the previous successful build, or zero on first use. It loads an unsaved Studio edit and its independent model. The two load operations use the same library root and target. For an edit to an imported control, install the same buffer on both loaders before loading.

```ultra
use cli/incremental

fn preview (previous:UltraBuild, edits:bytes) -> UltraBuild effects(io,state,trap)
  app = uc_loader_new "lib" 3
  rules = uc_loader_new "lib" 3
  edit = uc_loader_edit app "pkg/UltraStudio/session.ultra" edits
  guard edit != 0
  source = "pkg/UltraStudio/main.ultra"
  model = "tests/modelcheck/studio_history_spec.ultra"
  guard uc_load_target_ex app source.ptr source.len (bytes_new 4096) 0
  guard uc_load_target_ex rules model.ptr model.len (bytes_new 4096) 0
  roots = vec_new<UltracLoader>
  vec_push roots rules
  return ultra_build_incremental previous app roots 400000 16
end
```

A loader failure returns zero from this example. Otherwise inspect `result.ok` and `result.error`. Only a successful result carries `image`, `front`, `native` and `proofs`. Treat all four as read-only. Adopt that result as the next base. The earlier build stays intact on rejection. Loaders normalize editor paths and copy their text. A duplicate path, an unapplied buffer, a different target or divergent bytes for the same shared dependency prevent publication. The caller is responsible for obtaining a consistent filesystem snapshot.

The [retained front end](../../lib/compiler/incremental.ultra) accepts up to 32 disjoint edits per request, each changing one same-width integer or simple character literal in a closed pure function of one to eight integer parameters. It checks both versions of each body separately, confirms the old instructions against the checked program and permits only new immediate operands. It repeats global optimization, including caller inlining. A miss anywhere triggers ordinary compilation of the whole candidate. The [emitter](../../lib/compiler/arm64_incremental.ultra) independently matches the resulting IR, layout, live functions and transitive caller dependencies. Even a front-end miss can leave reusable machine code.

The [proof coordinator](../../lib/cli/incremental_models.ultra) always rechecks the application graph. It only reuses complete proofs of independent roots. The state limit applies per graph. A zero-length root list requests only the application check. Lane count one gives serial execution. On larger budgets the coordinator reserves slots for active verification workers before handing the remainder to compilation and emission.

Retained generations share immutable metadata and machine-code packets. Keep the storage for all ancestors alive while a descendant is reachable. Long-lived hosts can periodically replace a worker and begin from a fresh base. This first implementation has no persistent cache or automatic eviction. The [benchmark](../../bench/incremental/) bounds memory by preparing the baseline and its four comparisons within one process per round.
