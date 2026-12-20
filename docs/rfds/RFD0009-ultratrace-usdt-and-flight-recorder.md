# RFD0009 - UltraTrace: Zero-SIP Flight Recorder, Self-Patching Probes & Native OS Profilers (`.note.stapsdt` + `LC_SYMTAB`)

- Feature Name: `ultratrace-usdt-and-flight-recorder`
- Status: Wave 1 Implemented (`lib/trace/{lib,recorder,usdt}.ultra`, `ext:0`); Wave 2 Compiler & Binfmt Wiring Planned
- Author: `trace-W1` (Observability & Systems Tracing Engineer)
- Start Date: `2026-12-20`
- Extends: `RFD0004` (`std-self-hosting-compiler`), `RFD0005` (`zero-toolchain-bootstrap-cutover`), `RFD0006` (`stackless-fibers-and-actors`), `RFD0008` (`any-to-any-cross-compilation`)

## Summary

Zero-`cc` UltraLang binaries compile directly to standalone executables across all 10 targets (`RFD0008`) without `cc`, `ld`, or `libc`, but currently ship without function symbol tables or static tracepoints. Meanwhile, macOS System Integrity Protection (SIP) blocks DTrace by default on developer machines, and Linux production fleets rely on `bpftrace` / `perf` USDT probes for zero-overhead live introspection.

**UltraTrace** solves observability across every UltraLang target with a **2-tier, zero-C-runtime (`ext:0`) tracing architecture** and a **4-token language statement (`probe "name" a0 a1`)**:

1. **Compact 4-Token Language Surface:** `probe "name" a0 a1` — minimal token footprint for agents and humans, compiling to a single architectural `nop` when tracing is inactive (`0` runtime cycles when off).
2. **Tier 1 (Zero-SIP, All 10 Targets):** Lock-free fixed-capacity userland ring-buffer flight recorder (`ULTRA_TRACE=time|alloc|trace.json|flame.folded`), activated via startup self-patching (`nop` → `bl` on writable text; slab-guarded fast path under strict Apple Silicon W^X), emitting:
   - Instant terminal **Top-10 Self-Time & Top-10 Allocator** summary (`tr_summary_text`),
   - **Perfetto / Chrome Trace Event JSON** (`tr_to_perfetto_json`, viewable directly at `ui.perfetto.dev`), and
   - **Folded FlameGraph Stacks** (`tr_to_flamegraph_folded` / `tr_to_flamegraph_alloc_folded`, directly consumable by `flamegraph.pl`, `inferno`, and `speedscope`).
3. **Tier 2 (Native OS Profilers, Zero External Linker):**
   - **Linux ELF `.note.stapsdt` USDT Notes (`NT_STAPSDT = 3`):** Bit-exact SystemTap SDT v3 ABI across `linux-arm64`, `linux-x86_64`, and `linux-riscv64` for `bpftrace`, `perf probe`, and `readelf -n`.
   - **macOS Mach-O `LC_SYMTAB` Function Symbol Table (`nlist_64`):** Bit-exact 16-byte `nlist_64` + `_sym` string table inside `__LINKEDIT` across `macos-arm64`, `macos-x86_64`, and `macos-universal` for Apple `Instruments`, `xctrace`, `sample`, `nm`, and `atos`.

---

## 1. Motivation & Design Constraints

| Problem | Root Cause | UltraTrace Solution |
|---|---|---|
| **macOS SIP blocks DTrace** | Attaching DTrace to userland binaries requires disabling SIP | **Tier 1 Flight Recorder** works out-of-the-box with zero privileges on all 10 targets via `ULTRA_TRACE=...` |
| **Zero-overhead in production** | Unconditional branch-and-log instrumentation taxes hot loops | **Self-patching `nop` → `bl` sites** cost `0` cycles when `ULTRA_TRACE` is unset |
| **Hidden allocation leaks (e.g., `192 B/req`)** | CPU profilers miss small per-request heap leaks | **First-class `TRACE_ALLOC` attribution** computes exact total bytes, allocation counts, and `avg B/call` per function & call stack |
| **Stripped zero-`cc` binaries** | `lib/binfmt/macho.ultra` and `elf.ultra` emit raw `.text` without symbol or USDT metadata | **Tier 2 `.note.stapsdt` + `LC_SYMTAB`** emitted in pure UltraLang (`lib/trace/usdt.ultra`, `ext:0`) |
| **Agent token budget** | Verbose tracing frameworks burn LLM context | **4-token `probe "name" a0 a1`** statement + 1 env var (`ULTRA_TRACE=...`) |

---

## 2. Language Surface: Compact 4-Token `probe` Statement

```ultra
io handle_request (conn_fd, payload_len)
  probe "http_req" conn_fd payload_len
  # ...
  return 200
```

- **Grammar:** `probe <string-literal> <expr-a0> <expr-a1>` (4 tokens in canonical form; optional 2-token `probe "name"` or 3-token `probe "name" a0` desugar missing args to `0`).
- **Scope:** Valid inside `io` and `fiber` bodies (pure `fn` remains strictly side-effect-free and total).
- **Canonical IR Lowering (Wave 2):** Lowers to a single IR opcode `OP_PROBE(sym_id, a0, a1)` without affecting COI model checking (`state`/`tx`/`inv` remain untouched).
- **Dual-Tier Semantics:**
  - **Tier 1 active:** records `(TRACE_USER_PROBE, sym_id, a0, a1, clock_ns())` into the userland ring buffer.
  - **Tier 2 (Linux ELF):** emits a `.note.stapsdt` `NT_STAPSDT` descriptor pointing at the `nop` PC with architecture-native register spec for `(a0, a1)` so `bpftrace` / `perf` can attach dynamically without restarting or setting `ULTRA_TRACE`.

---

## 3. Tier 1: Lock-Free Userland Flight Recorder (`ULTRA_TRACE=...`)

### 3.1 Activation & Output Modes

A single environment variable controls recording and automatic report emission at process exit (or `SIGTERM`/`SIGINT`):

| `ULTRA_TRACE` Value | Behavior on Exit | Target Consumers |
|---|---|---|
| *(unset / empty)* | Disabled (`0` cycles; patch sites remain raw `nop`) | Production default |
| `time` | Prints **Top-10 Self-Time & Top-10 Allocator** table to `stderr` | Instant terminal triage |
| `alloc` | Prints **Top-10 Allocator** (total B, allocs, calls, avg B/call) + Self-Time table to `stderr` | Memory / leak hunting (`192 B/req`) |
| `<path>.json` (e.g., `trace.json`) | Writes **Perfetto / Chrome Trace Event JSON** (`{"traceEvents":[...]}`) | `ui.perfetto.dev`, `chrome://tracing` |
| `<path>.folded` (e.g., `flame.folded`) | Writes **Folded FlameGraph stacks** (`main;http_parse;vec_new 192`) | `flamegraph.pl`, `inferno`, `speedscope` |

Optional ring capacity override: `ULTRA_TRACE_CAP=<N>` (default `65536` events = `2.5 MiB` fixed anonymous `mmap`, zero dynamic reallocation).

### 3.2 Self-Patching `nop` → `bl` Hook Design (`0` Cycles When Off)

To guarantee zero steady-state overhead when tracing is off, the compiler emits fixed-width patchable NOP slots at instrumented points (function entry/exit, allocator entrypoints, fiber yields, actor sends, and `probe "name" a0 a1` sites) and stores a read-only `.ultratrace_sites` descriptor table:

```
struct UltraTraceSite (16 bytes, read-only):
  [0..8]   code_off : u64   # byte offset of NOP slot from start of .text
  [8..12]  sym_id   : u32   # index into embedded symbol string table
  [12..14] kind     : u16   # 1=ENTER, 2=EXIT, 3=ALLOC, 4=FIBER_YIELD, 5=ACTOR_SEND, 6=PROBE
  [14..16] flags    : u16   # target ISA encoding / arg register mask
```

| Target ISA | Dormant Instruction (`ULTRA_TRACE` unset) | Patched Active Instruction (`ULTRA_TRACE` set) |
|---|---|---|
| **AArch64** (`linux-arm64`, `macos-arm64` dev, `windows-arm64`) | `0xD503201F` (`nop`, 4 B) | `bl __ultratrace_trampoline_<kind>` (`0x94000000 \| imm26`) |
| **x86-64** (`linux-x86_64`, `macos-x86_64`, `windows-x86_64`) | `0F 1F 44 00 00` (5-byte canonical `nop`) | `E8 <rel32>` (`call __ultratrace_trampoline_<kind>`) |
| **RISC-V 64** (`linux-riscv64`) | `0x00000013` × 2 (`nop; nop`, 8 B) | `auipc t6, hi; jalr t6, t6, lo` |
| **WASM32 / WASI** (`wasm`, `wasi`) | Guarded by immutable `global $trace_active` | Calls `$__ultratrace_record` when enabled |

**Startup Patching Protocol (`_start`, before `main`):**
1. Inspect `envp` for `ULTRA_TRACE=`. If absent, skip directly to `main` — **zero memory allocated, zero pages touched, `0` cycles spent at every probe site**.
2. If present:
   - Allocate the fixed-capacity ring buffer via anonymous `mmap` (`MAP_PRIVATE | MAP_ANONYMOUS`).
   - On Linux / Windows / unsigned dev binaries: `mprotect(text_page, len, PROT_READ | PROT_WRITE)` → iterate `.ultratrace_sites`, compute exact PC-relative displacement to `__ultratrace_trampoline_<kind>` → patch instruction word → flush I-cache (`isb` / `__builtin___clear_cache` / `fence.i`) → `mprotect(..., PROT_READ | PROT_EXEC)` (restoring strict W^X before any user code runs).
   - **Apple Silicon Strict W^X Note:** Signed macOS Mach-O `__TEXT` pages cannot be remapped `PROT_WRITE` without `com.apple.security.cs.allow-unsigned-executable-memory`. For signed `macos-arm64` / `macos-universal` binaries, Wave 2 pairs the `nop` site with an optional single-flag slab guard (`ldr x16, [x28, #64]; cbz x16, +8; bl trampoline`) OR emits an unsigned `-g`/traceable build mode that self-patches directly — keeping macOS binaries `codesign -v` compliant under default SIP.

### 3.3 Ring-Buffer Event Schema (`lib/trace/recorder.ultra`)

Implemented in 100% pure UltraLang (`ext:0`, zero dependencies) as `struct TraceRecorder`:

- **Event Kinds:**
  - `TRACE_FN_ENTER = 1` — function entry (`sym_id`, `ts_ns`)
  - `TRACE_FN_EXIT = 2` — function exit (`sym_id`, `ts_ns`)
  - `TRACE_ALLOC = 3` — heap/buffer allocation (`sym_id`, `a0 = nbytes`, `ts_ns`)
  - `TRACE_FIBER_YIELD = 4` — stackless fiber suspension (`sym_id`, `a0 = fiber_id`, `a1 = reason`, `ts_ns`)
  - `TRACE_ACTOR_SEND = 5` — typed actor message send (`sym_id`, `a0 = target_pid`, `a1 = tag`, `ts_ns`)
  - `TRACE_USER_PROBE = 6` — `probe "name" a0 a1` (`sym_id`, `a0`, `a1`, `ts_ns`)
- **Fixed-Capacity Lock-Free Ring Layout:**
  - 5 parallel pre-allocated vectors of length `cap`: `(ev_kind, ev_sym, ev_a0, ev_a1, ev_ts)` (40 bytes/event in SoA layout; zero allocation during recording).
  - `head`, `count`, `total_written` track oldest slot, retained count (`<= cap`), and monotonic write count (`dropped = total_written - count`).
  - Wraparound overwrites the oldest event in O(1); chronological event `i` (`0 <= i < count`) lives at `(head + i) % cap`.
- **Exact Inclusive vs. Exclusive Self-Time & Allocator Attribution:**
  - Replays chronological events with a shadow call stack `(stk_sym, stk_enter_ts, stk_child_ns)` and per-symbol recursion depth `rec_depth[sym]`.
  - On `TRACE_FN_EXIT(sym, ts)`:
    - Unwinds to the matching `sym` frame (gracefully ignoring orphan exits caused by ring-buffer wraparound!).
    - `dur = max(0, ts - enter_ts)`
    - `self = max(0, dur - child_ns)`
    - `self_ns[sym] += self`; `calls[sym] += 1`
    - `rec_depth[sym] -= 1`; if `rec_depth[sym] == 0`, `incl_ns[sym] += dur` (prevents recursive double-counting!)
    - If caller frame exists: `caller.child_ns += dur`.
  - On `TRACE_ALLOC(sym, nbytes, ts)`:
    - Attributes `nbytes` to `sym` (falling back to top-of-stack frame if `sym < 0`), increments `alloc_count`, and computes `avg_B/call = alloc_bytes / calls` (or `/ alloc_count` when recorded without enter/exit spans).

### 3.4 Exporter Formats

1. **Instant Terminal Summary (`tr_summary_text`):**
   - Sorted descending by `self_ns` (Top-10 Self-Time) and descending by `alloc_bytes` (Top-10 Allocators), reporting `calls`, `self_ns`, `incl_ns`, `alloc_B`, and `avg_B/call`.
2. **Perfetto / Chrome Trace Event JSON (`tr_to_perfetto_json`):**
   - Emits RFC 8259 valid `{"traceEvents":[...]}` with:
     - `ph:"B"` / `ph:"E"` (`cat:"fn"`) for enter/exit spans,
     - `ph:"C"` (`cat:"alloc"`, `args:{"bytes":N,"total_bytes":CUM}`) for allocation counters,
     - `ph:"i"`, `s:"t"` (`cat:"probe"|"fiber"|"actor"`) for instant probes, fiber yields, and actor sends,
     - `ts` in microseconds (exact integer or `.nnn` fractional µs preserving nanosecond resolution), `pid`, `tid`, JSON-escaped `name`, and `args`.
3. **Folded FlameGraph Stacks (`tr_to_flamegraph_folded` & `tr_to_flamegraph_alloc_folded`):**
   - Reconstructs exact semicolon-delimited call stacks (e.g., `main;http_parse;vec_new 192`), aggregates identical stacks deterministically, and emits sorted `<stack> <weight>\n` lines compatible with `flamegraph.pl`, `inferno`, and `speedscope`.

---

## 4. Tier 2: Native OS Profilers (`lib/trace/usdt.ultra`)

### 4.1 Linux ELF `.note.stapsdt` USDT Notes (`linux-arm64`, `linux-x86_64`, `linux-riscv64`)

Conforms bit-for-bit to the **SystemTap SDT v3 ABI** (`<sys/sdt.h>`, `NT_STAPSDT = 3`), recognized natively by `bpftrace`, `perf probe`, `readelf -n`, and `gdb`:

```
Offset   Size    Field        Value / Description (Little-Endian)
──────   ─────   ──────────   ───────────────────────────────────────────────────────
0x00     4       n_namesz     8  (len("stapsdt\0"), including NUL)
0x04     4       n_descsz     24 + len(provider)+1 + len(name)+1 + len(args)+1  (UNPADDED)
0x08     4       n_type       3  (NT_STAPSDT)
0x0C     8       name         "stapsdt\0"  (8 bytes; already 4-byte aligned)
0x14     8       loc_vaddr    64-bit virtual address of probe NOP instruction in .text
0x1C     8       base_vaddr   64-bit virtual address of _.stapsdt.base anchor in .rodata
0x24     8       sem_vaddr    64-bit virtual address of 2-byte semaphore (or 0 if unused)
0x2C     var     strings      provider\0 || name\0 || args_spec\0
end      0..3    desc_pad     0..3 zero bytes so total note length is 4-byte aligned
```

- **Target Argument Spec Strings (`args_spec`):**
  - `linux-arm64`: `"8@x0 8@x1"`
  - `linux-x86_64`: `"-8@%rdi -8@%rsi"`
  - `linux-riscv64`: `"8@a0 8@a1"`
- **ELF64 Container Integration (Wave 2 in `lib/binfmt/elf.ultra`):**
  - Emit a non-allocatable `.note.stapsdt` section (`sh_type = SHT_NOTE [7]`, `sh_flags = 0`, `sh_addralign = 4`) containing concatenated 4-byte-aligned notes produced by `stapsdt_emit_note` / `stapsdt_append_note`, plus a `_.stapsdt.base` 1-byte anchor in `.rodata` (referenced by `base_vaddr`).
  - Usage on Linux:
    ```sh
    readelf -n ./app
    bpftrace -l 'usdt:./app:*'
    sudo bpftrace -e 'usdt:./app:ultralang:http_req { @bytes = hist(arg1); }'
    ```

### 4.2 macOS Mach-O `LC_SYMTAB` Function Symbol Table (`macos-arm64`, `macos-x86_64`, `macos-universal`)

Emits standard Mach-O 64-bit symbol and string tables inside `__LINKEDIT` (immediately preceding `LC_CODE_SIGNATURE`) so Apple `Instruments`, `xctrace`, `sample`, `nm`, and `atos` symbolize every UltraLang function with zero DWARF/dsymutil overhead:

1. **Load Command (`struct symtab_command`, 24 bytes, little-endian):**
   - `cmd = 0x00000002` (`LC_SYMTAB`)
   - `cmdsize = 24`
   - `symoff` (`u32`): file offset of `nlist_64[]` array inside `__LINKEDIT`
   - `nsyms` (`u32`): number of `nlist_64` records
   - `stroff` (`u32`): file offset of string table immediately after `nlist_64[]`
   - `strsize` (`u32`): byte length of string table (8-byte padded)

2. **Symbol Table Entries (`struct nlist_64`, 16 bytes each, little-endian):**
   ```
   Offset   Size   Field      Value / Description
   ──────   ────   ────────   ─────────────────────────────────────────────────
   0x00     4      n_strx     u32 LE byte offset into strtab (>= 1)
   0x04     1      n_type     0x0F = N_SECT (0x0E) | N_EXT (0x01)
   0x05     1      n_sect     1-based section index (1 = __TEXT,__text)
   0x06     2      n_desc     0x0000 (REFERENCE_FLAG_DEFINED)
   0x08     8      n_value    u64 LE function virtual address (0x100000400 + off)
   ```

3. **String Table (`strtab`):**
   - Byte `0` is always `0x00` (Mach-O ABI reserves offset `0` for empty string).
   - Each function `<name>` is encoded as `"_" + <name> + "\0"` (Mach-O C/ABI leading underscore prefix), matching `nm -n` and Apple `Instruments` / `sample` symbol demangling bit-for-bit.
   - Zero-padded to an 8-byte boundary before `LC_CODE_SIGNATURE` (`CS_SuperBlob`) is appended and hashed.
   - Usage on macOS:
     ```sh
     nm -n ./app
     sample <pid> 5
     xcrun xctrace record --template 'Time Profiler' --launch -- ./app
     ```

---

## 5. Module Layout & Phased Delivery

### Wave 1 (This Delivery — `lib/trace/`, 12th Zero-Registration Package, `ext:0`)
- `lib/trace/recorder.ultra` — Fixed-capacity ring buffer, exact inclusive/exclusive self-time & allocator profiler, `tr_summary_text`, `tr_to_perfetto_json`, `tr_to_flamegraph_folded`, `tr_to_flamegraph_alloc_folded`.
- `lib/trace/usdt.ultra` — Bit-exact `NT_STAPSDT` ELF `.note.stapsdt` builder/validator and Mach-O `LC_SYMTAB` (`nlist_64` + `_sym` strtab + `symtab_command`) builder/validator.
- `lib/trace/lib.ultra` — Umbrella re-export (`use ./recorder`, `use ./usdt`) + end-to-end integration test.

### Wave 2 (Next Integration Step — Compiler & Binary Containers)
1. Parse `probe "name" a0 a1` in `crates/ultra-ir` and `lib/compiler/ir.ultra` → `OP_PROBE`.
2. Wire `ULTRA_TRACE=...` startup initialization, self-patching `nop` → `bl` / slab-guarded trampolines, and exit dump into `lib/compiler/{arm64,x86_64,riscv64,wasm}.ultra`.
3. Wire `lib/trace/usdt.ultra` into `lib/binfmt/elf.ultra` (`.note.stapsdt` section) and `lib/binfmt/macho.ultra` (`LC_SYMTAB` inside `__LINKEDIT` before `LC_CODE_SIGNATURE`).

---

## 6. Executable Verification Plan

| Layer | Proof Command | Pass Criterion |
|---|---|---|
| **Static Type & Soundness** | `ultra check lib/trace/lib.ultra` | `ext:0`, `exhaustive:true` |
| **Unit & Integration Suites (JIT & AOT)** | `ultra test lib/trace/` & `ultra test --aot lib/trace/` | **100% PASS** across nested stacks, self-time vs inclusive math, `192 B/req` allocator leak detection, ring-buffer wraparound, Perfetto JSON, Folded FlameGraphs, `NT_STAPSDT` binary layout, and `nlist_64` binary layout |
| **Zero-`cc` Native Runner** | `ultrac test --native lib/trace` | **100% PASS** with zero Rust / zero C / zero `cc` |
| **Perfetto JSON RFC 8259 Check** | Pipe `tr_to_perfetto_json` output through `python3 -m json.tool` | Exit `0`, valid `traceEvents` array with `B`/`E`/`C`/`i` events |
| **Wave 2 Native OS Profilers** | Linux `readelf -n` / `bpftrace -l`; macOS `nm -n` / `codesign -v` / `sample` | Valid USDT probes + full function symbolization |
