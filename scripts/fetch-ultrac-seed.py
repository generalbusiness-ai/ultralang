#!/usr/bin/env python3
"""Retrieve ONLY the pinned trust-root seed. No compilation; bootstrap.py builds offline."""
import argparse
from pathlib import Path
import os
import tempfile
import urllib.error
import urllib.request

from bootstrap import MANIFEST, digest, host_target, read_seed, verify_seed


def fetch(manifest: Path, target: str, destination: Path) -> Path:
    seed = read_seed(manifest, target)
    if destination.exists():
        return verify_seed(destination, seed)
    destination.parent.mkdir(parents=True, exist_ok=True)
    request = urllib.request.Request(seed.url, headers={"User-Agent": "ultralang-seed-fetch/1"})
    with urllib.request.urlopen(request, timeout=60) as response:
        if not response.url.startswith("https://"):
            raise RuntimeError("refusing non-HTTPS seed redirect")
        data = response.read(seed.size_bytes + 1)
    if len(data) != seed.size_bytes:
        raise RuntimeError("downloaded seed size mismatch")
    with tempfile.NamedTemporaryFile(dir=destination.parent, prefix=".seed-", delete=True) as tmp:
        tmp.write(data)
        tmp.flush()
        path = Path(tmp.name)
        if digest(path) != seed.sha256:
            raise RuntimeError("downloaded seed SHA-256 mismatch")
        path.chmod(0o755)
        # Atomic, no-clobber publication. A conflicting cache file is never replaced.
        os.link(path, destination)
    return verify_seed(destination, seed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, default=MANIFEST)
    parser.add_argument("--target", default=None)
    parser.add_argument("--dest", type=Path, default=None)
    args = parser.parse_args()
    target = args.target or host_target()
    seed = read_seed(args.manifest, target)
    dest = args.dest or Path.home() / ".cache/ultralang/bootstrap" / seed.sha256 / seed.filename
    print(fetch(args.manifest, target, dest))


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError, ValueError, urllib.error.URLError) as error:
        raise SystemExit(f"error: {error}")
