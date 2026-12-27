# UPAK archives

Use `pak_open_checked` for a file or `pak_read_checked` for an in-memory buffer. Both return `Result<Pak, PakError>`. The reader checks the directory, every name, every offset and every payload before exposing an asset.

```ultra
use UltraEngine/assets/pak

fn main () effects(io)
  match pak_open_checked "scene.pak"
    Ok(archive) =>
      defer pak_close archive
      println "{pak_count archive} assets"
      return 0
    Err(problem) =>
      match problem
        UnsupportedVersion(v) => println "Unsupported UPAK version {v}"
        PayloadChecksum(row) => println "Damaged asset at entry {row}"
        _ => println "Could not open scene.pak"
      end
      return 1
  end
```

Entry numbers in errors start at 1 and follow directory order. Lookup indexes for `pak_name` and `pak_size` start at 0. Errors keep no references to the input. The original `pak_read` and `pak_open` return zero on any error.

The caller retains the original buffer passed to `pak_read_checked` and can discard it immediately. Close the archive once with `pak_close`. Names borrowed with `pak_name` expire at close. Asset copies returned by `pak_get` or `pak_get_bounded` survive close. Release each copy with `bytes_free`.

See [RFD 0065](../../../../docs/rfds/RFD0065-asset-archives.md) for the format, limits and UltraPak commands.
