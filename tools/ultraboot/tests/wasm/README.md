# Seed-only WASM/WASI structural validator tests

Run from any directory:

```sh
sh tools/ultraboot/tests/wasm/run.sh
```

Uses `/tmp/ultralang-bootstrap-v083-seed` (override with `ULTRABOOT_SEED`). Builds the native drivers and fresh WASM/WASI outputs for both `hello.ultra` and the complete `examples/ultrac` compiler with `--native` and the checkout's explicit `--lib-dir`. All generated files/proof go to a new `/private/tmp/ultraboot-wasm.*` directory. Drivers run with an empty environment and `PATH`; no Python, Rust, C, or host WASM runtime is invoked.

`results.txt` contains the total checks then failures: `239`, `0`. Fixtures include 200 explicit byte cases, fresh seed outputs in both ABI modes, fixed-header mutations/truncations, trailing malformed sections, and preservation of an existing error. Coverage includes bounded ULEB32/SLEB32/SLEB64, UTF-8 names, section order/duplicates (including data-count order), all supported value types, imports, limits, exports, start signatures, globals/constant expressions, all eight element layouts, code/locals bounds, and all data layouts/counts.

## Interface and truthful boundary

`io ub_validate_wasm(b:bytes, wasi, e:UbError)` returns `1` on success, `0` otherwise. `wasi=0` requires no imports; `wasi=1` requires WASI imports and `_start`. Errors preserve the first `e.code` and absolute byte `e.offset`. All module helpers use `ubw_`; error codes are in `2000..2999` (currently `2000..2095`). The caller initializes `e.code=0`.

This ports the structural acceptance checks in `scripts/bootstrap_targets.py` (`Reader`, WASM helpers, `parse_wasm`, plus the expected-ABI check). Function bodies validate local declarations, nonempty remaining instructions, and final `end` only. They are **not** decoded or instruction-type-checked. Constant-expression types, table element compatibility and local totals are not inferred beyond the reference's checks. Passing does **not** prove executable validity or arbitrary executable equivalence. A positive fixture intentionally contains opaque invalid opcodes to keep that boundary explicit.

As in the reference, every declared import must be a function from exactly `wasi_snapshot_preview1`; `fd_write` and `proc_exit` must both occur, with exact signatures `(i32,i32,i32,i32)->i32` and `(i32)->()`, and exported `_start` must have `()->()`. Other WASI function names and duplicate imports remain allowed by this generic reference API; it is not the release compiler ABI gate. Duplicate export names are rejected.

## Strict compiler-output WASI ABI gate

`io ub_validate_wasi_compiler_abi(b:bytes, e:UbError)` is a separate, self-contained gate. It first requires `ub_validate_wasm(b, 1, e)`, then parses bounded type/import sections and requires exactly 19 unique function names from exactly `wasi_snapshot_preview1`, each with the exact signature emitted by `lib/compiler/wasm.ultra`'s `__nw_emit_wasi_imports`. It rejects unknown names, duplicate imports, missing/extra entries, and every wrong parameter/result type or arity. Import order and type-index numbering are not ABI identity and need not match the emitter. It adds **no instruction validation**. Existing generic fixtures and acceptance remain unchanged.

`i` means `i32`, `L` means `i64`; all results are `i32` except `proc_exit`, which has none:

| Names | Parameters |
| --- | --- |
| `args_sizes_get`, `args_get`, `environ_sizes_get`, `environ_get`, `fd_filestat_get`, `fd_prestat_get` | `ii` |
| `fd_write`, `fd_read` | `iiii` |
| `fd_close`, `proc_exit` | `i` |
| `fd_readdir` | `iiiLi` |
| `fd_prestat_dir_name`, `path_unlink_file`, `path_remove_directory`, `path_create_directory` | `iii` |
| `path_open` | `iiiiiLLii` |
| `path_filestat_get` | `iiiii` |
| `path_rename` | `iiiiii` |
| `clock_time_get` | `iLi` |

The strict ABI test mutates the actual fresh compiler artifact. `compiler-abi-results.txt` contains `82`, `0`. The fresh compiler satisfies its full ABI and the smaller hello module passes generic WASI validation while failing the compiler gate. Other checks cover unknown, duplicate and wrong-signature mutation for each of the 19 imports; count 18/20; reordered-set positive; out-of-bounds type index; oversized/unterminated parameter counts and oversized result counts; same-arity wrong parameter/result types and wrong parameter/result arities; padded ULEB count positives; bare-WASM rejection; sticky-error preservation; and seven checks that the generic validator still accepts an unknown name, a duplicate and non-required imports' wrong signatures. Driver mode `2` selects the strict API; modes `0` and `1` remain generic.
