# RFD 0068 · Select declarations by target

## Proposal

Allow `@target(wasm)` on a complete top-level `use`, `const` or `fn`. The compiler selects declarations for the requested output before resolving imports. The rest of the program sees ordinary Ultra names, types and explicit effects. The examples below use proposed syntax.

## One clock, two platforms

A browser may resume after a tab has been hidden for minutes. A game can cap the elapsed time it feeds into the simulation. The browser and desktop versions can share the clock even if they choose different limits.

```
@target(wasm)
const STEP_LIMIT_MS = 100

@target(macos-arm64)
const STEP_LIMIT_MS = 40

fn clamp (dt:i64) -> i64 effects(pure)
  if dt > STEP_LIMIT_MS
    return STEP_LIMIT_MS
  end
  return dt
end

fn main () effects(pure)
  return clamp 75
end
```

For `wasm`, `main` returns 75. For `macos-arm64` it returns 40. Checking this file for `wasi` reports an undefined `STEP_LIMIT_MS` at its first use and names the target. Adding a third platform requires an explicit choice.

For a platform API, select a whole function or give two modules the same local name. This excerpt from `main.ultra` exposes one `present` function to the game.

```
@target(wasm)
use ./web as display

@target(macos-arm64)
use ./metal as display

@target(wasm)
fn present (frame:i64) effects(io)
  display.flush_canvas frame
end

@target(macos-arm64)
fn present (frame:i64) effects(io)
  display.commit_frame frame
end
```

With `ultra build main.ultra --target wasm`, the loader skips `use ./metal` entirely. `metal.ultra` could still enter the build via another active import or as a source file in an explicitly requested directory. A macOS ARM64 build must resolve `./metal`.

A runtime `if` cannot express this requirement because the [loader](../../lib/compiler/loader.ultra) resolves imports before the program can run. A package's [target list](../../lib/cf/ultra.json) already restricts where the package can be used. It cannot select individual imports in a caller.

## What a target means

Use the exact, case-sensitive [compiler spelling](../../lib/compiler/targets.ultra) for a concrete output. The initial set is `wasm`, `wasi`, `macos-arm64`, `macos-x86_64`, `linux-arm64`, `linux-x86_64`, `linux-riscv64`, `windows-arm64` and `windows-x86_64`. Hyphens belong to the name. Profiles do not affect selection. Other backends, including GPU and bare-metal targets, reject files containing `@target` until they support selection.

Both `ultra` and `ultrac` must pass the output target to the loader. A default native build, check, run or test uses the host target. Cross-compilation uses the requested target even when the compiler runs on a different machine.

`all` requests the standard output matrix. `macos-universal` requests one binary with two slices. Neither is a valid annotation. Select `macos-arm64` and `macos-x86_64` independently before combining the images. Checking or building for `all` must agree with checking or building each requested output separately. Report failures with the affected targets. Identical active programs may share front-end work when dependency constraints and verification inputs agree.

## Selection and errors

* Write one `@target(name)` on its own line before the declaration and its other attributes. Comments and blank lines may intervene. Reject a missing declaration, repeated annotation, unknown name, list, wildcard or negation.
* Only whole imports, ordinary constants and ordinary functions may carry the annotation. Reject it on parameters, fields, expressions, statements, types, registers and model declarations. Existing `comptime const` and `comptime for` keep their meanings.
* In every reached file, parse the annotations and declaration boundaries even for excluded items. Diagnose malformed structure there. Follow the language grammar for nested blocks, optional `end` and strings. Preserve original file and line locations.
* Resolve only active imports. Excluded declarations introduce no names, type obligations, effects or generated code. Apply the usual name, type, effect and model checks to everything selected. An unannotated declaration is always active. If two active definitions in a module share a name, report a duplicate and show both locations.
* A single-target check says nothing about the other implementations. Check every supported target in CI. A broken call in an inactive function must fail when its target is checked.

## Packages, verification and updates

[Package maintenance](../../lib/cli/pkg_cmd.ultra) must retain the union of dependencies across supported targets. Running `ultra mod tidy` on a Mac must preserve a browser-only dependency. Each build checks selected packages against their manifests. In a universal build, a package may permit the requested slice by its concrete name or by `macos-universal`. That aggregate entry alone does not permit a standalone slice build.

The compiler and [model coverage checker](../../lib/cli/model_coverage.ultra) must agree on the active source lines before parallel work begins. Cache reuse must account for the selection and all inputs to verification. A proof for one implementation cannot cover another by name alone.

A recoverable artifact should carry the selected program. `ultra pull` can then recover the implementation that was built. Keep the original multi-target sources in version control. For [live checkpoints](../../lib/cli/live.ultra), require the same concrete target across initialization, swap and rollback, with all existing compatibility checks. Reject target-dependent live inputs until that identity can be enforced.

## Why declarations

Separate entry files, as in [the browser games](RFD0053-browser-games.md), remain a good fit for different applications. Sharing a single clock across those files is harder when the only difference is one number. A block can group several imports under one condition.

```
comptime if target == .wasm
  use ./web as display
elif target == .macos-arm64
  use ./metal as display
end
```

An inline branch also needs rules for local scope, effect checking and nested blocks. Conditional parameters would take this further by making callers reconstruct the signature. With `@target` the signature stays whole. When many imports vary together, group them in a platform module and select its `use`.

## Measurements

Two experimental loaders based on [c2178e06](https://github.com/leostera/ultralang/tree/c2178e0615a09557764981fe3a4c4d5763f4f927) supported explicit Wasm and macOS ARM64 targets. The annotation prototype added 37 net non-comment lines and the block prototype added 66. The latter also handled one level of inline branching. Both used restricted syntax and explicit function endings. These counts describe the prototypes only.

| Median wall time | Baseline at `c2178e06` | `@target` | `comptime if` blocks |
| --- | ---: | ---: | ---: |
| Unchanged `examples/ultrac`, macOS ARM64 | 472.06 ms | 472.63 ms | 473.16 ms |
| `examples/ui_web`, stripped Wasm | 136.50 ms | 137.46 ms | 136.97 ms |

Each cell covers 36 randomized builds on an M1 Ultra, with a fresh process and package cache, a warm filesystem and output writes included. The paired 95% bootstrap intervals for the differences between syntaxes included zero. Each row produced byte-identical outputs across all three forms. Separate tests compared 60 Wasm frames pixel for pixel and checked 205 clock inputs per implementation on each target. All matched the controls. Multi-target builds and live updates were unmeasured.

With `o200k_base`, one import took 11 source tokens with an annotation and 18 with a block. Three imports per platform took 74 and 64 respectively. The largest saving came from sharing the clock body.

| Clock implementation | Source tokens | Add Linux | Change shared logic |
| --- | ---: | ---: | ---: |
| `@target` on the constant | 194 | 105 | 120 |
| `comptime if` around the constants | 204 | 100 | 120 |
| `comptime if` inside the function | 201 | 115 | 112 |
| `@target` on two copies of the function | 340 | 221 | 224 |

Edit counts use unified diffs with three lines of context. They measure how much code an agent would have to write in that format. Agent reasoning time and success rates remain unknown.

## Open question

Should `check --target all` also require matching signatures and declared effects for public functions with the same name across targets? This proposal checks each target independently. A stricter rule would catch accidental differences in public APIs while limiting intentional platform-specific interfaces.

## Validation

Before shipping, compare each selected program with its hand-selected equivalent, exercise inactive imports and active errors, and check universal slices, model coverage, package retention and live rejection. Repeat the unchanged compiler build with a proposed median overhead budget of 1%. Measure `all` separately.
