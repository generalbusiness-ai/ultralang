#!/usr/bin/env python3
"""Differential test suite + 500k-line benchmark comparing examples/ultrasort against LC_ALL=C /usr/bin/sort."""

import os
import random
import subprocess
import sys
import tempfile
import time

REF_SORT = "/usr/bin/sort"
ULTRASORT = sys.argv[1] if len(sys.argv) > 1 else "/tmp/ultrasort"
C_ENV = dict(os.environ, LC_ALL="C")

CASES = [
    ("empty", [], ""),
    ("single", [], "hello\n"),
    ("no_trailing_nl", [], "b\na\nc"),
    ("basic_lex", [], "banana\napple\ncherry\ndate\n"),
    ("reverse", ["-r"], "banana\napple\ncherry\ndate\n"),
    ("unique", ["-u"], "b\na\nb\nc\na\na\n"),
    ("rev_uniq", ["-ru"], "b\na\nb\nc\na\n"),
    ("ignore_case", ["-f"], "Banana\napple\nCherry\nAPRICOT\n"),
    ("ignore_case_u", ["-fu"], "apple\nAPPLE\nApple\nbanana\n"),
    ("leading_blanks", ["-b"], "  b\na\n\tc\n   a\n"),
    ("numeric_basic", ["-n"], "10\n2\n1\n100\n20\n0\n-5\n-100\n"),
    ("numeric_rev", ["-rn"], "10\n2\n1\n100\n-5\n0\n"),
    ("numeric_floats", ["-n"], "1.5\n1.05\n1.50\n-0.5\n0\n-0.0\n2.1\n10.0\n"),
    ("numeric_big", ["-n"], "99999999999999999999\n100000000000000000000\n99999999999999999998\n"),
    ("numeric_ws_and_text", ["-n"], "  42 foo\n3 bar\nalpha\n-7 baz\n0003 qux\n"),
    ("numeric_uniq", ["-nu"], "1\n01\n1.0\n2\n002\n"),
    ("key_col2_ws", ["-k", "2,2"], "x 3\ny 1\nz 2\n"),
    ("key_col2_num", ["-k", "2,2n"], "alice 100\nbob 20\ncarol 3\ndave 20\n"),
    ("key_col2_num_rev", ["-k", "2,2nr"], "alice 100\nbob 20\ncarol 3\n"),
    ("key_csv_col2", ["-t", ",", "-k", "2,2"], "a,zebra,1\nb,apple,2\nc,mango,3\n"),
    ("key_csv_col3_num", ["-t,", "-k3,3n"], "a,x,100\nb,y,9\nc,z,42\nd,w,9\n"),
    ("key_csv_col2_fold", ["-t:", "-k2,2f"], "1:Beta\n2:alpha\n3:Gamma\n"),
    ("key_missing_field", ["-t,", "-k3,3"], "a,b,2\nx\nc,d,1\n"),
    ("key_open_end", ["-t,", "-k2"], "z,b,1\na,a,9\nm,a,2\n"),
    ("key_uniq", ["-t,", "-k1,1", "-u"], "a,2\nb,1\na,1\nc,3\n"),
    ("check_sorted_ok", ["-c"], "a\nb\nc\n"),
    ("check_sorted_dups", ["-c"], "a\na\nb\n"),
    ("check_unsorted", ["-c"], "a\nc\nb\n"),
    ("check_uniq_dups", ["-cu"], "a\na\nb\n"),
    ("check_num_ok", ["-cn"], "-10\n0\n2\n10\n"),
    ("check_num_fail", ["-cn"], "10\n2\n"),
    ("check_rev_ok", ["-cr"], "z\nm\na\n"),
    ("shared_prefixes", [], "aaaa1\naaaa3\naaaa2\naaaa0\naaaa10\naaab\naaaa\n"),
    ("long_lines", [], ("x" * 200 + "b\n") + ("x" * 200 + "a\n") + ("x" * 200 + "c\n")),
    ("all_equal", [], "same\n" * 50),
    ("already_sorted", [], "".join(f"line_{i:04d}\n" for i in range(200))),
    ("reverse_sorted", [], "".join(f"line_{i:04d}\n" for i in range(200, 0, -1))),
    ("long_opts", ["--reverse", "--unique"], "b\na\nc\nb\n"),
]


def run_cmd(exe, args, stdin_bytes):
    return subprocess.run(
        [exe] + args,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=C_ENV,
    )


def main():
    passed = 0
    failed = 0
    for name, args, inp in CASES:
        data = inp.encode("utf-8")
        r_ref = run_cmd(REF_SORT, args, data)
        r_got = run_cmd(ULTRASORT, args, data)
        # For -c, only return code matters (stderr text differs between BSD/GNU)
        if "-c" in args or "-cu" in args or "-cn" in args or "-cr" in args:
            ok = (r_ref.returncode == r_got.returncode) and (r_got.stdout == b"")
        else:
            ok = (r_ref.stdout == r_got.stdout) and (r_ref.returncode == r_got.returncode)
        if not ok:
            failed += 1
            print(f"FAIL [{name}] args={args}")
            print(f"  rc:  ref={r_ref.returncode} got={r_got.returncode}")
            print(f"  ref: {r_ref.stdout[:200]!r}")
            print(f"  got: {r_got.stdout[:200]!r}")
            if r_got.stderr:
                print(f"  err: {r_got.stderr!r}")
        else:
            passed += 1

    # Multi-file + in-place `-o` test
    with tempfile.TemporaryDirectory() as td:
        f1 = os.path.join(td, "f1.txt")
        f2 = os.path.join(td, "f2.txt")
        fo = os.path.join(td, "out.txt")
        with open(f1, "wb") as fp:
            fp.write(b"delta\nalpha\n")
        with open(f2, "wb") as fp:
            fp.write(b"charlie\nbravo\n")
        r_ref = run_cmd(REF_SORT, [f1, f2], b"")
        r_got = run_cmd(ULTRASORT, [f1, f2], b"")
        if r_ref.stdout == r_got.stdout and r_ref.returncode == r_got.returncode:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [multi_file] ref={r_ref.stdout!r} got={r_got.stdout!r}")

        # `-o` same file as input!
        r_out = run_cmd(ULTRASORT, ["-o", f1, f1, f2], b"")
        with open(f1, "rb") as fp:
            got_out = fp.read()
        if r_out.returncode == 0 and got_out == r_ref.stdout:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [in_place_o] rc={r_out.returncode} got={got_out!r}")

    print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs LC_ALL=C {REF_SORT})")
    if failed:
        sys.exit(1)

    # Benchmark on 500,000 random lines (~18 MB)!
    print("\n--- BENCHMARK (500,000 lines) ---")
    rng = random.Random(42)
    words = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet"]
    lines_lex = [f"{rng.choice(words)}_{rng.randint(0, 999999):06d}_{i:06d}\n" for i in range(500000)]
    lines_num = [f"{rng.randint(-1000000, 1000000)} item_{i:06d}\n" for i in range(250000)]
    with tempfile.TemporaryDirectory() as td:
        p_lex = os.path.join(td, "lex.txt")
        p_num = os.path.join(td, "num.txt")
        with open(p_lex, "w") as fp:
            fp.writelines(lines_lex)
        with open(p_num, "w") as fp:
            fp.writelines(lines_num)

        benches = [
            ("lex_500k", [], p_lex),
            ("lex_rev_500k", ["-r"], p_lex),
            ("lex_fold_500k", ["-f"], p_lex),
            ("num_250k", ["-n"], p_num),
        ]
        for bname, bargs, bfile in benches:
            o_ref = run_cmd(REF_SORT, bargs + [bfile], b"").stdout
            o_got = run_cmd(ULTRASORT, bargs + [bfile], b"").stdout
            assert o_ref == o_got, f"Bench mismatch on {bname}!"

            def best_ms(exe):
                best = 1e9
                for _ in range(3):
                    t0 = time.perf_counter()
                    r = run_cmd(exe, bargs + [bfile], b"")
                    dt = (time.perf_counter() - t0) * 1000.0
                    assert r.returncode == 0
                    best = min(best, dt)
                return best

            t_ref = best_ms(REF_SORT)
            t_got = best_ms(ULTRASORT)
            print(f"  {bname:15s}: sort={t_ref:7.2f} ms | ultrasort={t_got:7.2f} ms | {t_ref / t_got:5.2f}x")


if __name__ == "__main__":
    main()
