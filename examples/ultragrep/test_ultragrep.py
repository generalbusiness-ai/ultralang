#!/usr/bin/env python3
"""Differential end-to-end tests for examples/ultragrep against /usr/bin/grep."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

GREP = "/usr/bin/grep"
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


def run(cmd: list[str], *, input_bytes: bytes | None = None, cwd: Path | None = None):
    return subprocess.run(
        cmd,
        input=input_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=str(cwd) if cwd else None,
    )


def main() -> int:
    ultra = resolve_ultra(sys.argv)
    if not ultra.exists():
        print(f"error: ultra binary not found: {ultra}", file=sys.stderr)
        return 1

    with tempfile.TemporaryDirectory(prefix="ultragrep_e2e_") as tmp_s:
        tmp = Path(tmp_s)
        bin_path = tmp / "ultragrep"
        build = run(
            [
                str(ultra),
                "build",
                str(SCRIPT_DIR),
                "-o",
                str(bin_path),
            ],
            cwd=REPO_ROOT,
        )
        if build.returncode != 0:
            print("error: ultra build failed", file=sys.stderr)
            print(build.stdout.decode("utf-8", "replace"), file=sys.stderr)
            print(build.stderr.decode("utf-8", "replace"), file=sys.stderr)
            return 1

        # Fixtures
        f_alpha = tmp / "alpha.txt"
        f_beta = tmp / "beta.txt"
        f_no_match = tmp / "none.txt"
        f_ctx = tmp / "ctx.txt"
        f_groups = tmp / "groups.txt"
        f_long = tmp / "long.txt"
        f_no_nl = tmp / "no_nl.txt"
        f_dash = tmp / "dash.txt"
        f_alpha.write_bytes(b"foo\nbar\nFOO\nfood\n")
        f_beta.write_bytes(b"foo\nqux\n")
        f_no_match.write_bytes(b"one\ntwo\nthree\n")
        f_ctx.write_bytes(b"a\nb\nc\nd\ne\n")
        f_groups.write_bytes(b"a\nb\nc\nd\ne\nf\ng\n")
        f_long.write_bytes(b"foo\nbar\nbaz\nfoo\n")
        f_no_nl.write_bytes(b"no newline at end")
        f_dash.write_bytes(b"-foo\nbar\n-foo\n")

        rec_dir = tmp / "tree"
        (rec_dir / "sub").mkdir(parents=True)
        (rec_dir / "top.txt").write_bytes(b"needle\n")
        (rec_dir / "sub" / "nested.txt").write_bytes(b"hay\nneedle\n")
        (rec_dir / "sub" / "other.txt").write_bytes(b"nothing\n")

        # Large files for chunk-boundary / >256KB line / -n fast-path accuracy.
        f_large = tmp / "large_lines.txt"
        f_large.write_bytes(
            b"\n".join(
                [
                    b"a" * 262140 + b"NEEDLE" + b"b" * 1000,
                    b"short NEEDLE here",
                    b"no match",
                    b"x" * 300000 + b"needle" + b"y" * 100,
                ]
            )
        )
        f_many = tmp / "many_lines.txt"
        many = []
        for i in range(7000):
            if i in (0, 2999, 5999, 6999):
                many.append(f"{i:05d} target marker line".encode())
            else:
                many.append(f"{i:05d} filler filler filler filler filler".encode())
        f_many.write_bytes(b"\n".join(many) + b"\n")
        f_bin = tmp / "binary.dat"
        f_bin.write_bytes(b"abc\x00def\nNEEDLE\x00tail\nNEEDLE line\n")
        f_empty = tmp / "empty.txt"
        f_empty.write_bytes(b"")
        f_crlf = tmp / "crlf.txt"
        f_crlf.write_bytes(b"foo\r\nbar\r\nFOO\r\n")
        f_space = tmp / "file with spaces.txt"
        f_space.write_bytes(b"foo\nbar\n")
        f_dashname = tmp / "-dashfile.txt"
        f_dashname.write_bytes(b"foo\nbar\n")
        f_special = tmp / "special.txt"
        f_special.write_bytes(b"a.c\naXc\n.*[]\nfoo_bar\nfoo-bar\n")

        # (description, args, input_bytes_or_None)
        cases: list[tuple[str, list[str], bytes | None]] = [
            ("basic BRE", ["foo"], b"foo\nbar\nfood\n"),
            ("-E ERE", ["-E", "f(o+)d"], b"foo\nfood\nfod\n"),
            ("-F fixed", ["-F", "f.o"], b"f.o\nfoo\n"),
            ("-i ignore case", ["-i", "foo"], b"foo\nFOO\nbar\n"),
            ("-v invert", ["-v", "foo"], b"foo\nbar\nfood\n"),
            ("-n line numbers", ["-n", "foo"], b"foo\nbar\nfoo\n"),
            ("-c count", ["-c", "foo"], b"foo\nbar\nfoo\n"),
            ("-l files with matches", ["-l", "foo", str(f_alpha), str(f_beta)]),
            ("-L files without match", ["-L", "zzz", str(f_alpha), str(f_no_match)]),
            ("-H with filename", ["-H", "foo", str(f_alpha)]),
            ("-h no filename", ["-h", "foo", str(f_alpha), str(f_beta)]),
            ("-o only matching", ["-o", "o", str(f_alpha)]),
            ("-o -n only matching numbered", ["-on", "o", str(f_alpha)]),
            ("-q quiet match", ["-q", "foo", str(f_alpha)]),
            ("-q quiet no match", ["-q", "zzz", str(f_alpha)]),
            ("-w word regexp", ["-w", "foo"], b"foo\nfoobar\nbar foo baz\n"),
            ("-x line regexp", ["-x", "foo"], b"foo\nfoo bar\n"),
            ("-m 2 max count", ["-m", "2", "foo"], b"foo\nfoo\nfoo\nfoo\n"),
            ("multiple -e patterns", ["-e", "foo", "-e", "qux", str(f_alpha), str(f_beta)]),
            ("combined -ni", ["-ni", "foo"], b"foo\nFOO\nbar\n"),
            ("combined -Fvc", ["-Fvc", "foo", str(f_alpha), str(f_beta)]),
            ("combined -cH", ["-cH", "foo", str(f_alpha), str(f_beta)]),
            ("combined -ePAT", ["-nefoo", str(f_alpha)]),
            ("combined -m1", ["-m1", "foo", str(f_long)]),
            ("stdin piping", ["foo"], b"foo\nbar\n"),
            ("multi-file prefixing", ["foo", str(f_alpha), str(f_beta)]),
            ("recursive -r", ["-r", "needle", str(rec_dir)]),
            ("recursive -rl", ["-rl", "needle", str(rec_dir)]),
            ("-A 1 -B 1 context", ["-A", "1", "-B", "1", "c", str(f_ctx)]),
            ("-C 1 context", ["-C", "1", "c", str(f_ctx)]),
            ("-C 1 -n context numbered", ["-C", "1", "-n", "c", str(f_ctx)]),
            ("-C 1 multiple groups", ["-C", "1", "-e", "a", "-e", "g", str(f_groups)]),
            ("-C 1 multi-file context", ["-C", "1", "-n", "b", str(f_ctx), str(f_groups)]),
            ("no-match exit 1", ["zzz", str(f_no_match)]),
            ("missing-file exit 2", ["foo", str(tmp / "does_not_exist.txt")]),
            ("missing-file -s silent", ["-s", "foo", str(tmp / "does_not_exist.txt")]),
            (
                "missing-file continues",
                ["foo", str(tmp / "does_not_exist.txt"), str(f_alpha)],
            ),
            ("invalid-regex exit 2", ["[", str(f_alpha)]),
            ("invalid-regex ERE exit 2", ["-E", "(", str(f_alpha)]),
            ("-- end of options", ["--", "-foo", str(f_dash)]),
            ("--extended-regexp", ["--extended-regexp", "f(o+)d", str(f_alpha)]),
            ("--fixed-strings", ["--fixed-strings", "f.o", str(f_alpha)]),
            ("--ignore-case", ["--ignore-case", "FOO", str(f_alpha)]),
            ("--invert-match", ["--invert-match", "foo", str(f_alpha)]),
            ("--line-number", ["--line-number", "foo", str(f_alpha)]),
            ("--count", ["--count", "foo", str(f_alpha)]),
            ("--files-with-matches", ["--files-with-matches", "foo", str(f_alpha)]),
            ("--files-without-match", ["--files-without-match", "zzz", str(f_no_match)]),
            ("--with-filename", ["--with-filename", "foo", str(f_alpha)]),
            (
                "--no-filename",
                ["--no-filename", "foo", str(f_alpha), str(f_beta)],
            ),
            ("--only-matching", ["--only-matching", "o", str(f_alpha)]),
            ("--quiet", ["--quiet", "foo", str(f_alpha)]),
            ("--silent", ["--silent", "zzz", str(f_alpha)]),
            ("--word-regexp", ["--word-regexp", "foo", str(f_alpha)]),
            ("--line-regexp", ["--line-regexp", "foo", str(f_alpha)]),
            ("--recursive", ["--recursive", "needle", str(rec_dir)]),
            (
                "--no-messages",
                ["--no-messages", "foo", str(tmp / "does_not_exist.txt")],
            ),
            ("--max-count=2", ["--max-count=2", "foo", str(f_long)]),
            ("stdin dash filename", ["foo", "-"], b"foo\nbar\n"),
            ("stdin -H label", ["-H", "foo"], b"foo\n"),
            ("no trailing newline", ["foo", str(f_no_nl)]),
            ("large line >256KB -F -c", ["-F", "-c", "NEEDLE", str(f_large)]),
            ("large line >256KB -F -i -c", ["-F", "-i", "-c", "needle", str(f_large)]),
            ("large line >256KB -E -c", ["-E", "-c", "NEEDLE[0-9]?", str(f_large)]),
            ("large line >256KB -l", ["-l", "NEEDLE", str(f_large)]),
            ("large line >256KB -n", ["-n", "NEEDLE", str(f_large)]),
            ("large line >256KB -F -n", ["-F", "-n", "NEEDLE", str(f_large)]),
            ("-n fast-path accuracy many lines", ["-n", "-F", "target", str(f_many)]),
            ("-n fast-path accuracy many lines ERE", ["-n", "target", str(f_many)]),
            ("-c fast-path accuracy many lines", ["-F", "-c", "target", str(f_many)]),
            ("binary file -F -c", ["-F", "-c", "NEEDLE", str(f_bin)]),
            ("binary file -F -i -c", ["-F", "-i", "-c", "needle", str(f_bin)]),
            ("binary file -E -c", ["-E", "-c", "NEEDLE[ ]", str(f_bin)]),
            ("binary file -l", ["-l", "NEEDLE", str(f_bin)]),
            ("binary file -L", ["-L", "MISSING", str(f_bin)]),
            ("simple regex class+ suffix", ["-E", "-c", "foo[0-9]+bar"], b"foo123bar\nfooXbar\nfoo1bar foo2bar\nxfoo3bar\n"),
            ("simple regex range class", ["-E", "-c", "a[b-d]+z"], b"abz\nabcbdz\naez\n"),
            ("simple regex digits+", ["-E", "-c", "a[0-9]+z"], b"a1z\na12z\naXz\n"),
            ("simple regex prefix+suffix -n", ["-E", "-n", "tx [A-Z_]+"], b"tx FOO\nnope\ntx _BAR\n"),
            # Oracle expansion: regex syntax, edge flags, contexts, recursive/error semantics.
            ("empty pattern matches all", [""], b"a\nb\n\n"),
            ("empty pattern fixed", ["-F", ""], b"a\nb\n"),
            ("invert empty pattern", ["-v", ""], b"a\nb\n"),
            ("empty file -c", ["-c", "x", str(f_empty)]),
            ("empty file -L", ["-L", "x", str(f_empty)]),
            ("empty file -l", ["-l", "x", str(f_empty)]),
            ("empty file -q", ["-q", "x", str(f_empty)]),
            ("BRE anchor start", ["^foo"], b"foo\nbarfoo\nfoo bar\n"),
            ("BRE anchor end", ["bar$"], b"bar\nbarx\nxbar\n"),
            ("BRE dot", ["a.c"], b"abc\naXc\na\nc\n"),
            ("BRE star", ["ab*c"], b"ac\nabc\nabbbc\naxc\n"),
            ("BRE bracket class", ["[a-c]"], b"a\nb\nc\nd\n"),
            ("BRE negated class", ["[^a-c]"], b"a\nb\nd\nz\n"),
            ("BRE escaped group", ["\\(foo\\)"], b"foo\nfoobar\nbar\n"),
            ("ERE alternation", ["-E", "foo|bar"], b"foo\nbar\nbaz\n"),
            ("ERE grouped alternation", ["-E", "(foo|bar)baz"], b"foobaz\nbarbaz\nbaz\n"),
            ("ERE interval", ["-E", "a{2,3}"], b"a\naa\naaa\naaaa\n"),
            ("ERE class range+", ["-E", "[a-c]+"], b"abc\nxyz\nab\n"),
            ("ERE dot star", ["-E", "a.*z"], b"az\nabcz\naxyz\n"),
            ("ERE optional", ["-E", "colou?r"], b"color\ncolour\ncolouur\n"),
            ("empty line regex", ["^$"], b"a\n\nb\n"),
            ("only-matching multiple spans", ["-o", "-E", "[0-9]+"], b"a12b345c6\n"),
            ("only-matching overlapping patterns", ["-o", "-e", "ab", "-e", "bc"], b"abcabc\n"),
            ("only-matching invert", ["-vo", "a"], b"a\nb\nc\n"),
            ("only-matching fixed", ["-oF", "a.c"], b"a.c aXc a.c\n"),
            ("only-matching case-insensitive", ["-oi", "foo"], b"FOO foo FoO\n"),
            ("only-matching word", ["-ow", "foo"], b"foo foo\n"),
            ("only-matching line regexp", ["-ox", "foo"], b"foo\nfoo bar\n"),
            ("word regexp underscore boundary", ["-w", "foo"], b"foo\nfoo_bar\nbar-foo\n"),
            ("word regexp case-insensitive", ["-iw", "foo"], b"FOO\nfoobar\nbar foo\n"),
            ("line regexp case-insensitive", ["-ix", "foo"], b"FOO\nfoo bar\nfoo\n"),
            ("line regexp fixed", ["-Fx", "a.c"], b"a.c\naXc\n"),
            ("count invert", ["-cv", "foo"], b"foo\nbar\nFOO\n"),
            ("files-without-match invert", ["-Lv", "foo", str(f_alpha), str(f_no_match)]),
            ("line-number invert", ["-nv", "foo"], b"foo\nbar\nFOO\n"),
            ("count with line-number", ["-cn", "foo"], b"foo\nbar\nfoo\n"),
            ("max-count invert", ["-m", "1", "-v", "foo"], b"foo\nbar\nbaz\n"),
            ("max-count with count", ["-c", "-m", "2", "foo"], b"foo\nfoo\nfoo\n"),
            ("max-count attached", ["-m2", "foo"], b"foo\nfoo\nfoo\n"),
            ("max-count long space", ["--max-count", "2", "foo"], b"foo\nfoo\nfoo\n"),
            ("max-count multiple files", ["-m", "1", "foo", str(f_long), str(f_alpha)]),
            ("max-count larger than matches", ["-m", "10", "foo"], b"foo\nbar\nfoo\n"),
            ("context zero after", ["-A", "0", "c", str(f_ctx)]),
            ("context zero before", ["-B", "0", "c", str(f_ctx)]),
            ("context zero both", ["-C", "0", "c", str(f_ctx)]),
            ("context attached -A1", ["-A1", "c", str(f_ctx)]),
            ("context attached -B1", ["-B1", "c", str(f_ctx)]),
            ("context attached -C1", ["-C1", "c", str(f_ctx)]),
            ("context 2 groups", ["-A", "2", "-B", "2", "-e", "a", "-e", "g", str(f_groups)]),
            ("context invert", ["-C", "1", "-v", "c", str(f_ctx)]),
            ("context with -H", ["-C", "1", "-H", "c", str(f_ctx)]),
            ("context with -h", ["-C", "1", "-h", "b", str(f_ctx), str(f_groups)]),
            ("context max-count", ["-m", "1", "-A", "1", "c", str(f_ctx)]),
            ("multiple -e fixed", ["-F", "-e", "a.c", "-e", "foo_bar", str(f_special)]),
            ("multiple -e invert", ["-v", "-e", "foo", "-e", "baz"], b"foo\nbar\nbaz\nqux\n"),
            ("multiple -e word", ["-w", "-e", "foo", "-e", "bar"], b"foo bar foobar\n"),
            ("multiple -e line regexp", ["-x", "-e", "foo", "-e", "bar"], b"foo\nbar\nfoo bar\n"),
            ("multiple -e only matching", ["-o", "-e", "a", "-e", "b"], b"abba\n"),
            ("fixed metachars literal", ["-F", ".*[]"], b".*[]\n.*\n[]\n"),
            ("fixed special chars count", ["-F", "-c", "a.c", str(f_special)]),
            ("fixed case-insensitive all letters", ["-F", "-i", "foo"], b"FOO\nfoo\nFoO\nbar\n"),
            ("fixed case-insensitive punctuation", ["-F", "-i", "a.c"], b"A.C\na.c\naXc\n"),
            ("simple regex multiple prefix same line", ["-E", "-c", "foo[0-9]+bar"], b"foo1x foo2bar foo3bar\nfoo1bar foo2bar\n"),
            ("simple regex partial suffix", ["-E", "-c", "ERROR worker-[0-9]+ timeout"], b"ERROR worker- timeout\nERROR worker-12 timeout\nERROR worker-12 timeoutx\nERROR worker-1 timeout\n"),
            ("simple regex prefix mid-line", ["-E", "-c", "tx [A-Z_]+"], b"x tx FOO tx BAR\ntx _\nnotx A\n"),
            ("simple regex list fallback", ["-E", "-l", "tx [A-Z_]+", str(f_ctx), str(f_groups)]),
            ("simple regex quiet fallback", ["-E", "-q", "tx [A-Z_]+"], b"nope\ntx FOO\n"),
            ("stdin dash with -H", ["-H", "foo", "-"], b"foo\nbar\n"),
            ("stdin dash multi files", ["foo", str(f_alpha), "-"], b"foo\n"),
            ("stdin -l", ["-l", "foo"], b"foo\n"),
            ("stdin -L", ["-L", "foo"], b"bar\n"),
            ("crlf line match", ["foo", str(f_crlf)]),
            ("crlf line regexp", ["-x", "foo", str(f_crlf)]),
            ("file with spaces", ["foo", str(f_space)]),
            ("file named dash after --", ["--", "foo", str(f_dashname)]),
            ("recursive -L", ["-r", "-L", "needle", str(rec_dir)]),
            ("recursive -c", ["-r", "-c", "needle", str(rec_dir)]),
            ("recursive -h", ["-r", "-h", "needle", str(rec_dir)]),
            ("recursive -H", ["-r", "-H", "needle", str(rec_dir)]),
            ("recursive -q", ["-r", "-q", "needle", str(rec_dir)]),
            ("recursive on file arg", ["-r", "foo", str(f_alpha)]),
            ("recursive multiple -e", ["-r", "-e", "needle", "-e", "nothing", str(rec_dir)]),
            ("missing-file then match", ["foo", str(tmp / "missing_a"), str(f_alpha)]),
            ("missing-file then no match", ["zzz", str(tmp / "missing_b"), str(f_no_match)]),
            ("quiet missing then match", ["-q", "foo", str(tmp / "missing_c"), str(f_alpha)]),
            ("quiet missing then no match", ["-q", "zzz", str(tmp / "missing_d"), str(f_no_match)]),
            ("silent multiple missing", ["-s", "foo", str(tmp / "missing_e"), str(tmp / "missing_f")]),
            ("invalid option short", ["-Q", "foo"], b"foo\n"),
            ("invalid option long", ["--definitely-not-an-option", "foo"], b"foo\n"),
            ("missing -e arg", ["-e"]),
            ("missing -m arg", ["-m"]),
            ("missing --max-count arg", ["--max-count"]),
            ("fixed invalid regex literal", ["-F", "[", str(f_alpha)]),
            ("invalid regex with valid -e", ["-E", "-e", "[", "-e", "foo", str(f_alpha)]),
            ("count binary fixed NUL", ["-F", "-c", "NEEDLE", str(f_bin)]),
            ("list binary fixed NUL", ["-F", "-l", "NEEDLE", str(f_bin)]),
            ("no-match binary fixed NUL", ["-F", "-c", "MISSING", str(f_bin)]),
            ("long fixed strings + count", ["--fixed-strings", "--count", "foo", str(f_alpha)]),
            ("long invert + line-number", ["--invert-match", "--line-number", "foo", str(f_alpha)]),
            ("long only matching + ignore case", ["--only-matching", "--ignore-case", "FOO", str(f_alpha)]),
            ("long word + line regexp", ["--word-regexp", "--line-regexp", "foo", str(f_alpha)]),
            ("long recursive + files-with-matches", ["--recursive", "--files-with-matches", "needle", str(rec_dir)]),
            ("long recursive + count", ["--recursive", "--count", "needle", str(rec_dir)]),
        ]

        failures = []
        for case in cases:
            desc, args = case[0], case[1]
            input_bytes = case[2] if len(case) > 2 else None
            g = run([GREP, *args], input_bytes=input_bytes)
            u = run([str(bin_path), *args], input_bytes=input_bytes)
            ok = (
                g.returncode == u.returncode
                and g.stdout == u.stdout
                and bool(g.stderr) == bool(u.stderr)
            )
            if not ok:
                failures.append((desc, args, g, u))
        if failures:
            for desc, args, g, u in failures:
                print(f"FAIL: {desc}", file=sys.stderr)
                print(f"  args: {args!r}", file=sys.stderr)
                print(f"  grep  rc={g.returncode} stdout={g.stdout!r} stderr={g.stderr!r}", file=sys.stderr)
                print(f"  ultra rc={u.returncode} stdout={u.stdout!r} stderr={u.stderr!r}", file=sys.stderr)
            print(f"{len(failures)} failures", file=sys.stderr)
            return 1

        # Color semantics per spec (BSD grep adds extra EL sequences, so check
        # the exact requested wrap bytes directly rather than diffing it).
        color_cases = [
            (
                ["--color=always", "foo"],
                b"foo bar foo\n",
                b"\x1b[01;31mfoo\x1b[m bar \x1b[01;31mfoo\x1b[m\n",
            ),
            (
                ["--color=always", "-o", "o"],
                b"foo\n",
                b"\x1b[01;31mo\x1b[m\n\x1b[01;31mo\x1b[m\n",
            ),
            (["--color=never", "foo"], b"foo\n", b"foo\n"),
            (["--color=auto", "foo"], b"foo\n", b"foo\n"),
            (["--color=always", "-C", "1", "c"], b"a\nb\nc\nd\ne\n", b"b\n\x1b[01;31mc\x1b[m\nd\n"),
        ]
        for args, inp, expected in color_cases:
            u = run([str(bin_path), *args], input_bytes=inp)
            if u.returncode != 0 or u.stdout != expected or u.stderr:
                print(f"FAIL: color {args!r}", file=sys.stderr)
                print(f"  expected={expected!r}", file=sys.stderr)
                print(
                    f"  ultra rc={u.returncode} stdout={u.stdout!r} stderr={u.stderr!r}",
                    file=sys.stderr,
                )
                return 1

        # Explicit error message contract for missing files.
        missing = run([str(bin_path), "foo", str(tmp / "does_not_exist.txt")])
        expected_err = f"ultragrep: {tmp / 'does_not_exist.txt'}: No such file or directory\n".encode()
        if missing.returncode != 2 or missing.stderr != expected_err:
            print("FAIL: missing-file stderr message", file=sys.stderr)
            print(
                f"  rc={missing.returncode} stderr={missing.stderr!r}",
                file=sys.stderr,
            )
            return 1

        print(f"ran {len(cases)} differential + {len(color_cases)} color + error message checks")
        print("ultragrep differential e2e passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
