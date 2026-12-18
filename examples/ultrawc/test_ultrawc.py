#!/usr/bin/env python3
"""Differential end-to-end tests for examples/ultrawc against /usr/bin/wc."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

WC = "/usr/bin/wc"
REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_DIR = Path(__file__).resolve().parent


def resolve_ultra(argv: list[str]) -> Path:
    raw = argv[1] if len(argv) > 1 else "./target/release/ultra"
    p = Path(raw)
    if p.is_absolute():
        return p
    cwd_p = Path.cwd() / p
    if cwd_p.exists():
        return cwd_p.resolve()
    root_p = REPO_ROOT / p
    if root_p.exists():
        return root_p.resolve()
    return cwd_p


def run(cmd: list[str], *, input_bytes: bytes | None, cwd: Path, env: dict[str, str]):
    kwargs: dict = {
        "stdout": subprocess.PIPE,
        "stderr": subprocess.PIPE,
        "cwd": str(cwd),
        "env": env,
    }
    if input_bytes is None:
        kwargs["stdin"] = subprocess.DEVNULL
    else:
        kwargs["input"] = input_bytes
    return subprocess.run(cmd, **kwargs)


def main() -> int:
    ultra = resolve_ultra(sys.argv)
    if not ultra.exists():
        print(f"error: ultra binary not found: {ultra}", file=sys.stderr)
        return 1

    with tempfile.TemporaryDirectory(prefix="ultrawc_e2e_") as tmp_s:
        tmp = Path(tmp_s)
        bin_path = tmp / "ultrawc"
        build = subprocess.run(
            [str(ultra), "build", str(SCRIPT_DIR), "-o", str(bin_path)],
            cwd=REPO_ROOT,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        if build.returncode != 0:
            print("error: ultra build failed", file=sys.stderr)
            print(build.stdout.decode("utf-8", "replace"), file=sys.stderr)
            print(build.stderr.decode("utf-8", "replace"), file=sys.stderr)
            return 1

        # Fixtures
        empty = tmp / "empty.bin"
        empty.write_bytes(b"")

        one_nl = tmp / "one_nl.txt"
        one_nl.write_bytes(b"hello world\n")

        one_no_nl = tmp / "one_no_nl.txt"
        one_no_nl.write_bytes(b"hello world")

        multi = tmp / "multi.txt"
        multi.write_bytes(b"alpha beta\ngamma\ndelta epsilon zeta\n")

        spaces = tmp / "spaces.txt"
        spaces.write_bytes(b"  a\t\tb   c\n\n\t x  y \n")

        utf8 = tmp / "utf8.txt"
        utf8.write_bytes("héllo wörld\n日本語\n".encode("utf-8"))

        maxline = tmp / "maxline.txt"
        maxline.write_bytes(b"abc\n" + b"x" * 120 + b"\nshort\n")

        large = tmp / "large.txt"
        line = b"alpha beta gamma delta epsilon zeta eta theta iota kappa\n"
        large.write_bytes(line * 3000)  # 186000 bytes, crosses multiple 64KB chunks

        dash = tmp / "-dash.txt"
        dash.write_bytes(b"-dash\nsecond line\n")

        # Run both tools under a UTF-8 locale so macOS `wc -m` counts
        # characters (matching the scanner's UTF-8 codepoint count).
        env = os.environ.copy()
        env["LC_ALL"] = "en_US.UTF-8"

        cases: list[tuple[str, list[str], bytes | None]] = [
            # empty file
            ("empty default", ["empty.bin"], None),
            ("empty -l", ["-l", "empty.bin"], None),
            ("empty -L", ["-L", "empty.bin"], None),
            # single line with / without trailing newline
            ("single line with newline", ["one_nl.txt"], None),
            ("single line without newline", ["one_no_nl.txt"], None),
            ("single line -l", ["-l", "one_nl.txt"], None),
            ("single line no-newline -l", ["-l", "one_no_nl.txt"], None),
            ("single line -w", ["-w", "one_nl.txt"], None),
            ("single line -c", ["-c", "one_nl.txt"], None),
            ("single line -m", ["-m", "one_nl.txt"], None),
            ("single line -L", ["-L", "one_nl.txt"], None),
            # multi-line
            ("multi-line default", ["multi.txt"], None),
            ("multi-line -l", ["-l", "multi.txt"], None),
            ("multi-line -w", ["-w", "multi.txt"], None),
            ("multi-line -c", ["-c", "multi.txt"], None),
            ("multi-line -L", ["-L", "multi.txt"], None),
            # tabs / multiple spaces
            ("tabs and spaces default", ["spaces.txt"], None),
            ("tabs and spaces -w", ["-w", "spaces.txt"], None),
            ("tabs and spaces -l", ["-l", "spaces.txt"], None),
            ("tabs and spaces -L", ["-L", "spaces.txt"], None),
            # UTF-8 multibyte
            ("utf8 -m chars", ["-m", "utf8.txt"], None),
            ("utf8 -c bytes", ["-c", "utf8.txt"], None),
            ("utf8 default", ["utf8.txt"], None),
            ("utf8 -L", ["-L", "utf8.txt"], None),
            # -L max line length
            ("-L longest line", ["-L", "maxline.txt"], None),
            ("-L combined with -l", ["-lL", "maxline.txt"], None),
            # large file crossing 64KB chunks
            ("large default", ["large.txt"], None),
            ("large -l", ["-l", "large.txt"], None),
            ("large -w", ["-w", "large.txt"], None),
            ("large -c", ["-c", "large.txt"], None),
            ("large -m", ["-m", "large.txt"], None),
            ("large -L", ["-L", "large.txt"], None),
            # single flags
            ("single -l", ["-l", "multi.txt"], None),
            ("single -w", ["-w", "multi.txt"], None),
            ("single -c", ["-c", "multi.txt"], None),
            ("single -m", ["-m", "multi.txt"], None),
            ("single -L", ["-L", "maxline.txt"], None),
            # combined flags
            ("combined -lw", ["-lw", "multi.txt"], None),
            ("combined -wc", ["-wc", "multi.txt"], None),
            ("combined -lL", ["-lL", "maxline.txt"], None),
            ("combined -lwcL", ["-lwcL", "maxline.txt"], None),
            # -c / -m mutually exclusive, last wins
            ("-cm last m wins", ["-cm", "utf8.txt"], None),
            ("-mc last c wins", ["-mc", "utf8.txt"], None),
            ("-c -m separate last wins", ["-c", "-m", "utf8.txt"], None),
            ("-m -c separate last wins", ["-m", "-c", "utf8.txt"], None),
            # stdin piping
            ("stdin default", [], b"one two\nthree\n"),
            ("stdin -l", ["-l"], b"one two\nthree\n"),
            ("stdin -w", ["-w"], b"one two\nthree\n"),
            ("stdin -c", ["-c"], b"one two\nthree\n"),
            ("stdin -m", ["-m"], b"one two\nthree\n"),
            ("stdin -L", ["-L"], b"one two\nthree\n"),
            # 2-file and 3-file totals
            ("two files total", ["one_nl.txt", "multi.txt"], None),
            ("two files total -l", ["-l", "one_nl.txt", "multi.txt"], None),
            (
                "three files total",
                ["one_nl.txt", "multi.txt", "spaces.txt"],
                None,
            ),
            (
                "three files total -c",
                ["-c", "one_nl.txt", "multi.txt", "spaces.txt"],
                None,
            ),
            (
                "three files total -L",
                ["-L", "one_nl.txt", "maxline.txt", "spaces.txt"],
                None,
            ),
            # missing file / error handling
            ("missing file exit 1", ["does_not_exist.txt"], None),
            (
                "missing file continues",
                ["does_not_exist.txt", "one_nl.txt"],
                None,
            ),
            (
                "two missing files total row",
                ["does_not_exist.txt", "also_missing.txt"],
                None,
            ),
            # -- separator and filename starting with -
            ("-- filename starting with -", ["--", "-dash.txt"], None),
            ("-- filename starting with - with -l", ["-l", "--", "-dash.txt"], None),
            # invalid flag
            ("invalid flag exit 1", ["-q", "one_nl.txt"], None),
        ]

        failures: list[str] = []
        for desc, args, input_bytes in cases:
            ref = run([WC, *args], input_bytes=input_bytes, cwd=tmp, env=env)
            got = run([str(bin_path), *args], input_bytes=input_bytes, cwd=tmp, env=env)
            ok = ref.stdout == got.stdout and ref.returncode == got.returncode
            if not ok:
                failures.append(
                    f"{desc}: args={args}\n"
                    f"  ref rc={ref.returncode} stdout={ref.stdout!r}\n"
                    f"  got rc={got.returncode} stdout={got.stdout!r}\n"
                    f"  got stderr={got.stderr!r}"
                )
            if desc.startswith("invalid flag") and not got.stderr:
                failures.append(f"{desc}: expected error message on stderr")
            if desc.startswith("missing file") and not got.stderr:
                failures.append(f"{desc}: expected error message on stderr")

        if failures:
            print(f"{len(failures)} differential test(s) failed:", file=sys.stderr)
            for failure in failures:
                print(failure, file=sys.stderr)
            return 1

        print("ultrawc differential e2e passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
