# Pure-Ultra archive module

Implementation: `tools/ultraboot/archive.ultra` (imports `./base` and `encoding/zlib`).

```text
io uba_new () -> bytes
io uba_add (archive:bytes, path:bytes, data:bytes, mode, e:UbError) -> 1/0
io uba_finish (archive:bytes, out:bytes, e:UbError) -> 1/0
io uba_extract (gzip:bytes, dest:bytes, e:UbError) -> 1/0
```

`archive` contains unfinished raw USTAR records; do not mutate it directly. Add
immutable snapshots in the owner's sorted order. A final `/` on an add path means
a directory, requiring empty data; otherwise the entry is a regular file. Mode is
a decimal POSIX permission bitmask in `0..511` (`420 = 0644`, `493 = 0755`).
`finish` does not mutate the builder, replaces `out`, and is repeatable; builder
and output must be different handles. Success is `1`; failure is `0` and records
the first error in `e`. Initialize `e.code` and `e.offset` to zero.

## Guarantees and deliberate restrictions

- Deterministic USTAR with uid/gid/mtime zero, caller-selected mode, empty
  owner/group names, USTAR `ustar\0` / `00`, verified checksum and zero padding.
  Deterministic gzip uses the pinned pure-Ultra `encoding/zlib` compressor:
  mtime zero, fixed OS byte, no filename/comment. No external archive process.
- A local bounded RFC1951 decoder accepts stored/fixed/dynamic blocks. Gzip
  accepts standard optional headers including verified FHCRC, validates CRC32
  and ISIZE, and requires exactly one member and exact EOF. Concatenated members
  and trailing bytes are rejected, not silently ignored. CRC32 is error
  detection, **not authentication**.
- Hard limits: compressed input and raw tar at most 128 MiB, at most 100,000
  explicit entries, paths at most 256 bytes. Expansion is bounded *before each
  append*, independently of whether the gzip trailer is truthful. Builder
  reserves two 512-byte EOF blocks; incompressible output exceeding the gzip
  limit fails with cleared output.
- Extraction parses the **entire** tar before filesystem effects, checking
  USTAR magic/version, checksum, bounded octal fields, data spans, padding,
  two EOF blocks, types, linkname, and mode. Only regular files and directories
  are accepted; GNU/PAX extensions, hardlinks, symlinks, devices and other types
  are rejected. EOF may have additional zero blocks, but no nonzero suffix.
- Paths use the portable ASCII `[A-Za-z0-9_.-]` component subset. No absolute
  path, empty component, dot/dotdot component, backslash, colon, control byte,
  trailing dot, DOS-device basename or non-ASCII name is accepted. Duplicate
  explicit paths are rejected case-insensitively, including prefix/name
  aliases. An ancestor cannot be a regular file, regardless of record order.
- **Destination must not already exist.** Existing ancestors are `lstat`-checked
  directories, so symlink ancestors (including macOS `/tmp`) are rejected; use
  `/private/tmp` rather than `/tmp` for the destination. Directory creation uses
  native `dir_create`. Native `file_write` status is checked and every file is
  read back for exact length and byte equality, detecting partial writes.

## Honest filesystem/permission boundary

**Caller must choose a destination below a trusted private parent and prevent
concurrent mutation of that tree.** S0 provides no descriptor-relative
`openat`/`O_NOFOLLOW` or exclusive directory-create primitive, so `lstat` and
creation cannot be made race-free against a concurrent local filesystem writer.
Destination is never reused or merged. If an I/O failure occurs after validation,
a partially extracted new destination can remain; extraction is not transactional.

**No arbitrary chmod is available in S0.** Creation records every caller mode in
`0..0777`, but extraction **fails closed before filesystem mutation** with `3033`
unless the mode equals the native runtime policy: directories `0755`; regular
files starting with Mach-O64 (`CF FA ED FE`), Universal Mach-O (`CA FE BA BE`) or
ELF (`7F 45 4C 46`) magic `0755`; all other regular files `0644` (including PE,
WASM, sources and manifests). This matches S0 `file_write`'s magic-driven policy;
it is not executable-format validation or an executable-equivalence claim.

**Caller must set umask `022`** for regular `0644` files and `0755` directories.
The owner wrapper exclusively creates the trusted parent using native
`/bin/mkdir -m700`, leaving the extraction child absent. The module itself invokes
no process. S0 does not expose permission bits for readback, so mode application
relies on the native runtime plus this caller-controlled umask. Arbitrary chmod
preservation is not claimed, and no runtime/compiler changes or chmod subprocess
workaround is included.

Only the host macOS ARM64 execution is validated here; this does not establish
filesystem-builtin interoperability on other hosts. Memory use is bounded by the
limits but includes full compressed/raw buffers, parsed entry metadata, output
copies and a readback buffer. The builder defensively reparses existing headers
on each insertion (quadratic entry count, not quadratic payload bytes).

## Error families

- `3001..3006`: gzip length/header/optional fields/header CRC/DEFLATE+bound/trailer.
- `3010..3017`: octal, builder path/mode, bound, duplicate, name split, output
  alias/size, compression, file/ancestor conflict.
- `3020..3033`: tar bound/alignment, entry count, EOF, USTAR signature,
  checksum, type/link, numeric fields/mode/size, path, duplicate, ancestor,
  truncation, nonzero data padding, missing EOF, unsupported extraction mode.
- `3040..3045`: directory, destination path, pre-existing destination,
  pre-existing output file, write, readback mismatch.

Offsets for gzip errors refer to compressed bytes, tar errors to raw tar bytes,
and directory/path errors to their path prefix. A prior nonzero error is sticky.

## Executable evidence

From repository root:

```sh
sh tools/ultraboot/tests/archive/run.sh
```

The script invokes only pinned S0 for compilation, with `--native` and explicit
`--lib-dir`; generated drivers run with `env -i PATH=''`. All generated programs,
fixtures, extracted files and system-tar listing stay in a unique
`/private/tmp/ultraboot-archive-proof.*` directory. No Cargo, Python, Rust or C
compiler is invoked. `bun` and system `tar` are **independent test-time oracles
only**, not runtime dependencies.

- `main.ultra`: repeated deterministic finish, fixed metadata, directory/files/
  empty data, long and saturated USTAR names, empty archive, exact readback,
  malformed checksum/path/type/link/numeric/header/EOF/gzip cases, bound checks,
  sticky errors, destination reuse, duplicate/case aliases, and both builder
  ancestor-conflict orders with no mutation on failure.
- `interop.ultra`: isolated fixture adapter compiled directly by S0.
- `verify.mjs`: independent Node zlib/USTAR checks; actual stored/fixed/dynamic
  block coverage, optional-header CRC, binary sizes from 0 through 131,073,
  multi-block/long-history payloads, bounded high-expansion failure, malformed
  headers/paths/modes, pre-existing destination/ancestor symlink boundaries,
  and native magic/mode agreement (including independent filesystem mode checks
  with umask022). Magic probes do not claim executable validity.
- `run.sh`: native build/run and independent system `tar -tzf` interoperability.
