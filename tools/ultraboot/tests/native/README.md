# Native container validation

API: `io ub_validate_native (b:bytes, target_id, e:UbError)` returns `1` on
success, otherwise `0` with the first error retained in `e`. Initialize
`e.code = 0` and `e.offset = 0`. Existing errors short-circuit validation.

Imports: `use ../../validate_native` from this directory, or `use ./validate_native`
from the bootstrapper. Implementation files are `validate_native.ultra` and
`validate_native_{common,macho,elf,pe}.ultra`; only `./base` is required beneath
that module graph. Helper routines have `ubn_` prefixes.

Targets: 0 macOS ARM64, 1 macOS x86-64, 2 universal macOS, 3 Linux ARM64,
4 Linux x86-64, 5 Linux RISC-V64, 6 Windows x86-64, 7 Windows ARM64.
Targets 8/9 and unknown IDs are rejected here (the separate Wasm validator owns them).

Errors: 1000 dispatch; 1100–1199 Mach-O/fat/signature layout; 1200–1299
ELF64; 1300–1399 PE32+. Offsets normally identify the malformed field/table;
for fat children they are translated into offsets in the enclosing fat file.

## Executable evidence

From the repository root:

```sh
OUT=/private/tmp/my-unique-native-proof sh tools/ultraboot/tests/native/run.sh
```

`SEED` defaults to `/tmp/ultralang-bootstrap-v083-seed`. All binaries and proof
output go outside the repository. The script builds each pure-Ultra test driver
**directly with S0** and builds the current `examples/ultrac` compiler from S0,
then emits regular and traced compilers for all eight native targets. Test
binaries run with an empty `PATH`; neither runtime implementation nor fixture
mutation invokes Python, Rust, C, a linker, or an external binary parser.

- `driver.ultra TARGET FILE`: simple CLI adapter, exit 0 iff valid.
- `mutations.ultra TARGET FILE`: positive fixture, nine wrong-target checks,
  every prefix of length 0–511, first-error preservation, and format-specific
  malformed header/range/count/alignment/entry/signature/import mutations.
- `helpers.ultra`: checked table arithmetic, unsigned high-bit virtual addresses,
  exact 2^64 address endpoints, unsigned remainder, and paired-range heap sort.
- `extended.ultra TARGET FILE`: in-memory structural fixtures adding valid
  Mach-O symbols, ELF symbols/string tables, and PE certificates/COFF symbols;
  tests malformed variants, overlapping PE sections, and ELF NOBITS addresses
  ending exactly at 2^64. Fat target only rechecks its positive fixture here;
  its mutations and child identities are covered by `mutations.ultra`.

## Scope

Ports structural checks from `scripts/bootstrap_targets.py`: `parse_macho`,
`macho_signature`, `parse_fat`, `elf_notes`/`parse_elf`, and `parse_pe`, including
architecture and declared import ABI checks. File offsets, complete tables,
command/blob/section subregions, and terminated strings are checked before
access; high-bit file offsets are rejected. Unsigned virtual addresses retain
all 64 bits. PE section overlap detection is O(n log n).

This is **not** instruction/type validation, signature/hash verification, an
OS loader, an execution proof, or arbitrary executable equivalence. Structural
fixtures are not asserted to be signed or runnable. As in the reference,
unused/trailing bytes are permitted, and bounded repeated symbol/import tables
can still cause superlinear work. The public boolean API is the requested
bootstrap gate; callers must not mutate bytes between validation and use.
