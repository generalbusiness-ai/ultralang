#!/usr/bin/env python3
"""Differential test suite + 50k-line benchmark for examples/ultrased vs /usr/bin/sed."""
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1]
SED = "/usr/bin/sed"
passed = 0
failed = 0


def check_stdin(name, args, stdin_data):
    global passed, failed
    r_s = subprocess.run([SED] + args, input=stdin_data, capture_output=True)
    r_u = subprocess.run([EXE] + args, input=stdin_data, capture_output=True)
    if r_s.returncode == r_u.returncode and r_s.stdout == r_u.stdout:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  sed     rc={r_s.returncode} out={r_s.stdout[:120]!r}")
        print(f"  ultrased rc={r_u.returncode} out={r_u.stdout[:120]!r} err={r_u.stderr[:120]!r}")


def check_file(name, args, content):
    global passed, failed
    tmp = tempfile.mkdtemp(prefix="ultrased_f_")
    try:
        fp = os.path.join(tmp, "in.txt")
        with open(fp, "wb") as f:
            f.write(content)
        r_s = subprocess.run([SED] + args + [fp], capture_output=True)
        r_u = subprocess.run([EXE] + args + [fp], capture_output=True)
        if r_s.returncode == r_u.returncode and r_s.stdout == r_u.stdout:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [{name}]: args={args}")
            print(f"  sed     rc={r_s.returncode} out={r_s.stdout[:120]!r}")
            print(f"  ultrased rc={r_u.returncode} out={r_u.stdout[:120]!r} err={r_u.stderr[:120]!r}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main():
    global passed, failed
    sample = b"alpha 100 foo\nbeta 200 bar\ngamma 300 foo foo\ndelta 400 baz\nepsilon 500 FOO\n"

    # 1. Core substitutions: first, global, custom delim, &, empty repl, ERE, icase, -n + p
    check_stdin("sub_first", ["s/foo/XXX/"], sample)
    check_stdin("sub_global", ["s/foo/XXX/g"], sample)
    check_stdin("sub_delim_pipe", ["s|foo|bar/baz|g"], sample)
    check_stdin("sub_amp_backref", ["-E", "s/[0-9]+/[&]/g"], sample)
    check_stdin("sub_empty_repl", ["s/foo//g"], sample)
    check_stdin("sub_icase", ["s/foo/Z/gi"], sample)
    check_stdin("sub_ere_alt", ["-E", "s/(alpha|delta)/HEAD/"], sample)
    check_stdin("sub_quiet_p", ["-n", "s/foo/HIT/gp"], sample)
    check_stdin("sub_anchor_bol", ["s/^/>> /"], sample)
    check_stdin("sub_anchor_eol", ["s/$/ !/"], sample)

    # 2. Addresses: line num, range, range to $, $, /regex/
    check_stdin("del_line2", ["2d"], sample)
    check_stdin("del_last", ["$d"], sample)
    check_stdin("del_range", ["2,4d"], sample)
    check_stdin("del_range_end", ["3,$d"], sample)
    check_stdin("del_regex", ["/foo/d"], sample)
    check_stdin("print_quiet_range", ["-n", "2,4p"], sample)
    check_stdin("print_quiet_regex", ["-n", "-E", "/(beta|delta)/p"], sample)
    check_stdin("print_quiet_last", ["-n", "$p"], sample)
    check_stdin("quit_line3", ["3q"], sample)
    check_stdin("addr_sub_line3", ["3s/foo/THREE/g"], sample)
    check_stdin("addr_sub_regex", ["/gamma/s/foo/G/g"], sample)

    # 3. Multiple commands (-e and ;)
    check_stdin("multi_e", ["-e", "s/foo/F/g", "-e", "/delta/d"], sample)
    check_stdin("semicolon_chain", ["s/foo/F/g; 1d; s/bar/B/"], sample)
    check_stdin("multi_sub_chain", ["-E", "-e", "s/[0-9]+/NUM/", "-e", "s/NUM/<&>/"], sample)

    # 4. Edge cases: empty input, no trailing newline, escaped delim, literal &
    check_stdin("empty_input", ["s/a/b/g"], b"")
    check_stdin("no_trailing_nl", ["s/foo/bar/g"], b"foo 1\nfoo 2")
    check_stdin("escaped_amp", ["s/foo/a\\&b/g"], b"x foo y\n")
    check_stdin("single_empty_line", ["s/^/X/"], b"\n")
    check_stdin("file_input", ["-E", "s/[0-9]+/N/g"], sample)

    # 5. In-place edit (-i)
    tmp = tempfile.mkdtemp(prefix="ultrased_ip_")
    try:
        fp = os.path.join(tmp, "edit.txt")
        with open(fp, "wb") as f:
            f.write(b"one foo\ntwo foo\n")
        r = subprocess.run([EXE, "-i", "s/foo/BAR/g", fp], capture_output=True)
        got = open(fp, "rb").read()
        if r.returncode == 0 and got == b"one BAR\ntwo BAR\n":
            passed += 1
        else:
            failed += 1
            print(f"FAIL [in_place]: rc={r.returncode} got={got!r} err={r.stderr!r}")

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs /usr/bin/sed)")
        if failed:
            sys.exit(1)

        # Benchmark on 50,000 lines (~2.6 MB)!
        bf = os.path.join(tmp, "big.txt")
        with open(bf, "wb") as f:
            for i in range(50000):
                f.write(f"row_{i:05d} user=alice status=ok amount={i * 7} tag=foo\n".encode())

        def bench(cmd, reps=7):
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        print("\n--- BENCHMARK (50,000 lines, ~2.6 MB) vs /usr/bin/sed ---")
        for label, args in [
            ("sub_literal ", ["s/alice/bob/", bf]),
            ("sub_ere_num ", ["-E", "s/[0-9]+/NUM/g", bf]),
            ("filter_quiet", ["-n", "/row_123/p", bf]),
            ("delete_range", ["10000,40000d", bf]),
        ]:
            ts = bench([SED] + args)
            tu = bench([EXE] + args)
            print(f"  {label}: sed={ts:6.2f} ms | ultrased={tu:6.2f} ms | {ts/tu:5.2f}x")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
