# RFD 0065 · Pack game assets into one file

## Decision

Ship a scene's shader and sound clips together so play and capture load the same assets regardless of the working directory. [UltraEngine](../../pkg/UltraEngine/assets/pak/lib.ultra) owns the UPAK format and lookup rules. [UltraPak](../../pkg/UltraStudio/pak/main.ultra) can pack any tree of regular files. Each game decides which entries it needs and how to interpret them.

## UPAK version 1

The same keys and bytes produce an identical archive in any insertion order. Keys are case-sensitive relative UTF-8 paths up to 4,096 bytes. Use `/` between components. Reject duplicate keys, empty components, `.`, `..`, control characters, backslashes and colons.

All integers are unsigned little-endian 32-bit words. The archive holds at most 65,536 entries and occupies at most 1 GiB including the index.

| Region | Contents in order |
| --- | --- |
| 24-byte header | `UPAK`, version, entry count, first payload offset, total byte length, directory CRC-32 |
| Index row per entry | Key byte length, absolute payload offset, payload byte length, payload CRC-32, raw key bytes |
| Payloads | Uncompressed bytes in the same bytewise key order as the index, without padding |

The directory checksum covers the first 20 bytes followed by the entire index. Opening an archive checks every checksum, key and offset before exposing any entry. Gaps, overlaps and trailing data fail the whole read. CRC-32 detects accidental damage. Only load game shaders from trusted archives.

## Memory and lookup

`pak_add` snapshots its inputs. Finishing the archive allocates a second buffer. Readers keep the whole file in memory for binary search by key. `pak_name` borrows a string until `pak_close`. `pak_get` returns an owned copy that survives close, including for an empty file. A missing key returns zero. `pak_get_bounded` also rejects entries above the caller's limit before copying.

## Tools and games

```sh
UltraPak pack assets scene.pak
UltraPak verify scene.pak
UltraPak list scene.pak
UltraPak extract scene.pak audio/rain.wav rain.wav
```

Packing walks the tree recursively and rejects symlinks. Keys omit the source directory. Packing and extraction require new output paths. Extraction writes only the named entry to the destination chosen by the caller.

The [native games](../../bench/showcases/native/README.md) use `--cook NEW.pak` to generate assets and accept `--pak FILE.pak` before play or capture options. Otherwise a bundled game reads its archive from `Contents/Resources` and a standalone build generates assets in memory. A missing or invalid selected archive stops startup.

The [loader](../../bench/showcases/native/content.ultra) caps archives at 64 MiB and requires a nonempty UTF-8 shader of at most 2 MiB without embedded NULs. Every [sound cue](../../bench/showcases/native/sound/pack.ultra) must match its expected WAV header and duration.

## Verification

Archive tests cover deterministic ordering, ownership, size bounds, every truncation of a fixture, byte corruption and malformed indexes with recomputed checksums. CLI tests walk nested binary and empty files with spaces and Unicode in paths. [Audio tests](../../bench/showcases/native/sound/lib.ultra) compare the generated and packed mixes sample for sample across 660 frames in each game.
