#!/usr/bin/env python3
"""Differential test suite + 50k-line benchmark for examples/ultradiff vs /usr/bin/diff."""
import os
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1]
DIFF = "/usr/bin/diff"
passed = 0
failed = 0

TS_RE = re.compile(rb"^((?:---|\+\+\+) [^\t\n]+)\t[^\n]+$", re.MULTILINE)


def norm_ts(data: bytes) -> bytes:
    """Strip BSD/GNU diff mtime tab-suffix on --- / +++ header lines for timestamp-agnostic parity."""
    return TS_RE.sub(rb"\1", data)


def run_cmd(cmd, inp=None):
    r = subprocess.run(cmd, input=inp, capture_output=True)
    return r.returncode, r.stdout, r.stderr


def check_diff(name, args, inp=None, strip_ts=False):
    global passed, failed
    rc_d, out_d, err_d = run_cmd([DIFF] + args, inp=inp)
    rc_u, out_u, err_u = run_cmd([EXE] + args, inp=inp)
    cmp_d = norm_ts(out_d) if strip_ts else out_d
    cmp_u = norm_ts(out_u) if strip_ts else out_u
    if rc_d == rc_u and cmp_d == cmp_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  /usr/bin/diff rc={rc_d} len={len(cmp_d)} sample={cmp_d[:300]!r}")
        print(f"  ultradiff     rc={rc_u} len={len(cmp_u)} sample={cmp_u[:300]!r}")
        if err_u:
            print(f"  ultradiff stderr: {err_u[:200]!r}")


def check_rc(name, args, expect_rc, inp=None):
    global passed, failed
    rc_u, out_u, err_u = run_cmd([EXE] + args, inp=inp)
    if rc_u == expect_rc:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args} rc={rc_u} (expected {expect_rc}) err={err_u!r}")


def apply_unified_check(a_lines, diff_bytes, b_lines):
    """Verify a unified diff is a 100% valid patch transforming a_lines -> b_lines."""
    out = []
    ai = 0
    lines = diff_bytes.splitlines(keepends=True)
    i = 0
    while i < len(lines) and not lines[i].startswith(b"@@"):
        i += 1
    while i < len(lines):
        hdr = lines[i].decode("utf-8")
        m = re.match(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", hdr)
        assert m, f"bad hunk header: {hdr!r}"
        a_start = int(m.group(1))
        a_cnt = 1 if m.group(2) is None else int(m.group(2))
        a_idx = a_start if a_cnt == 0 else a_start - 1
        if a_cnt == 0 and a_start == 1 and len(a_lines) > 0 and ai == 0:
            # Handle FreeBSD 1,0 at start of non-empty file
            a_idx = 0
        while ai < a_idx:
            out.append(a_lines[ai])
            ai += 1
        i += 1
        while i < len(lines) and not lines[i].startswith(b"@@"):
            ln = lines[i]
            if ln.startswith(b" "):
                assert a_lines[ai] == ln[1:], f"ctx mismatch at {ai}"
                out.append(a_lines[ai])
                ai += 1
            elif ln.startswith(b"-"):
                assert a_lines[ai] == ln[1:], f"del mismatch at {ai}"
                ai += 1
            elif ln.startswith(b"+"):
                out.append(ln[1:])
            i += 1
    while ai < len(a_lines):
        out.append(a_lines[ai])
        ai += 1
    return out == b_lines


def main():
    global passed, failed
    tmp = tempfile.mkdtemp(prefix="ultradiff_test_")
    try:
        def w(rel, data: bytes):
            p = os.path.join(tmp, rel)
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "wb") as f:
                f.write(data)
            return p

        # --- Basic & edge files ---
        f_empty = w("empty", b"")
        f_one = w("one", b"alpha\n")
        f_two = w("two", b"alpha\nbeta\n")
        f_three = w("three", b"alpha\nbeta\ngamma\n")
        f_b = w("b", b"beta\n")
        f_ins0 = w("ins0", b"zero\nalpha\nbeta\ngamma\n")
        f_ins_mid = w("ins_mid", b"alpha\nINS1\nINS2\nbeta\ngamma\n")
        f_ins_end = w("ins_end", b"alpha\nbeta\ngamma\ndelta\n")
        f_chg = w("chg", b"alpha\nBETA\nEXTRA\ngamma\n")

        # 1-4: Identical & empty files
        check_diff("identical_empty", [f_empty, f_empty])
        check_diff("identical_norm", [f_three, f_three])
        check_diff("identical_u", ["-u", f_three, f_three])
        check_diff("identical_q", ["-q", f_three, f_three])

        # 5-12: Empty <-> non-empty (normal + unified)
        check_diff("norm_empty_to_1", [f_empty, f_one])
        check_diff("norm_empty_to_2", [f_empty, f_two])
        check_diff("norm_1_to_empty", [f_one, f_empty])
        check_diff("norm_2_to_empty", [f_two, f_empty])
        check_diff("u_empty_to_1", ["-u", "--label", "A", "--label", "B", f_empty, f_one])
        check_diff("u_empty_to_2", ["-u", "--label", "A", "--label", "B", f_empty, f_two])
        check_diff("u_1_to_empty", ["-u", "--label", "A", "--label", "B", f_one, f_empty])
        check_diff("u_2_to_empty", ["-u", "--label", "A", "--label", "B", f_two, f_empty])

        # 13-22: Pure insert / pure delete / change (normal, -u, -U 0, -U 1)
        check_diff("norm_ins_start", [f_three, f_ins0])
        check_diff("norm_ins_mid", [f_three, f_ins_mid])
        check_diff("norm_ins_end", [f_three, f_ins_end])
        check_diff("norm_del_start", [f_ins0, f_three])
        check_diff("norm_del_mid", [f_ins_mid, f_three])
        check_diff("norm_del_end", [f_ins_end, f_three])
        check_diff("norm_change_multi", [f_three, f_chg])
        check_diff("U0_ins_start", ["-U", "0", "--label", "A", "--label", "B", f_three, f_ins0])
        check_diff("U0_ins_mid", ["-U", "0", "--label", "A", "--label", "B", f_three, f_ins_mid])
        check_diff("U0_ins_end", ["-U", "0", "--label", "A", "--label", "B", f_three, f_ins_end])
        check_diff("U0_del_start", ["-U0", "-LA", "-LB", f_ins0, f_three])
        check_diff("U0_del_mid", ["-U0", "-L", "A", "-L", "B", f_ins_mid, f_three])
        check_diff("U0_del_end", ["--unified=0", "--label=A", "--label=B", f_ins_end, f_three])
        check_diff("U0_change_1", ["-U", "0", "--label", "A", "--label", "B", f_one, f_b])

        # 23-29: Multiple hunks, hunk merging (gap=6 vs gap=7), -U 1, -U 5, --unified
        m_a = w("m_a", b"a\n1\n2\n3\n4\n5\n6\nb\n")
        m_b = w("m_b", b"x\n1\n2\n3\n4\n5\n6\ny\n")
        s_a = w("s_a", b"a\n1\n2\n3\n4\n5\n6\n7\nb\n")
        s_b = w("s_b", b"x\n1\n2\n3\n4\n5\n6\n7\ny\n")
        check_diff("u_merge_gap6", ["-u", "--label", "A", "--label", "B", m_a, m_b])
        check_diff("u_split_gap7", ["-u", "--label", "A", "--label", "B", s_a, s_b])
        check_diff("U1_split_gap6", ["-U", "1", "--label", "A", "--label", "B", m_a, m_b])
        check_diff("U5_merge_gap7", ["-U", "5", "--label", "A", "--label", "B", s_a, s_b])
        check_diff("long_unified", ["--unified", s_a, s_b], strip_ts=True)
        check_diff("long_unified_2", ["--unified=2", s_a, s_b], strip_ts=True)
        check_diff("norm_multi_hunks", [s_a, s_b])

        # 30-37: No trailing newline (`\ No newline at end of file`)
        nl_1 = w("nl_1", b"a\nb")
        nl_2 = w("nl_2", b"a\nc")
        nl_b = w("nl_b", b"a\nb\n")
        nl_3 = w("nl_3", b"a\nb\nc")
        nl_4 = w("nl_4", b"x\nb\nc")
        nl_app1 = w("nl_app1", b"x")
        nl_app2 = w("nl_app2", b"x\ny\n")
        check_diff("norm_nonl_both", [nl_1, nl_2])
        check_diff("norm_nonl_first", [nl_1, nl_b])
        check_diff("norm_nonl_second", [nl_b, nl_1])
        check_diff("u_nonl_both", ["-u", "--label", "A", "--label", "B", nl_1, nl_2])
        check_diff("u_nonl_first", ["-u", "--label", "A", "--label", "B", nl_1, nl_b])
        check_diff("u_nonl_second", ["-u", "--label", "A", "--label", "B", nl_b, nl_1])
        check_diff("u_nonl_ctx", ["-u", "--label", "A", "--label", "B", nl_3, nl_4])
        check_diff("u_nonl_append", ["-u", "--label", "A", "--label", "B", nl_app1, nl_app2])

        # 38-49: Brief (-q), Case (-i), Whitespace (-b, -w, combos)
        check_diff("brief_diff", ["-q", f_one, f_b])
        check_diff("brief_long", ["--brief", f_one, f_b])
        ic_1 = w("ic_1", b"Hello World\nFoo Bar\n")
        ic_2 = w("ic_2", b"hello world\nFOO bar\n")
        ic_3 = w("ic_3", b"hello world\nFOO baz\n")
        check_diff("icase_same", ["-i", ic_1, ic_2])
        check_diff("icase_diff", ["-iu", "--label", "A", "--label", "B", ic_1, ic_3])
        check_diff("icase_q_same", ["-qi", ic_1, ic_2])
        check_diff("icase_q_diff", ["-qi", ic_1, ic_3])
        check_diff("icase_nonl", ["-i", w("in1", b"a"), w("in2", b"A\n")])

        ws1 = w("ws1", b"a  b\t c\nfoo   \n  bar\n   \n")
        ws2 = w("ws2", b"a b c\nfoo\n bar\n\n")
        ws3 = w("ws3", b"abc\nfoo\nbar\n\n")
        ws4 = w("ws4", b"a b c\nfoo\nbar\n\n")
        check_diff("bspace_same", ["-b", ws1, ws2])
        check_diff("bspace_lead_diff", ["-b", ws2, ws4])
        check_diff("bspace_nonl_same", ["-b", w("bn1", b"a"), w("bn2", b"a\n")])
        check_diff("wspace_same", ["-w", ws1, ws3])
        check_diff("wspace_q_same", ["-qw", ws1, ws3])
        check_diff("combo_ib", ["-ib", w("cib1", b"Hello   WORLD \n"), w("cib2", b"hello world\n")])
        check_diff("combo_iw", ["-iw", w("ciw1", b"  H e l l o\nX\n"), w("ciw2", b"hello\ny\n")])

        # 50-54: Stdin `-` and `--` end-of-options
        check_diff("stdin_first_norm", ["-", f_b], inp=b"alpha\n")
        check_diff("stdin_second_norm", [f_one, "-"], inp=b"beta\n")
        check_diff("stdin_first_u", ["-u", "--label", "IN", "--label", "FILE", "-", f_b], inp=b"alpha\n")
        check_diff("stdin_both", ["-", "-"], inp=b"ignored\n")
        dash_f = w("-dashfile", b"dash1\n")
        check_diff("end_of_opts_dd", ["--", dash_f, f_one])

        # 55-61: Recursive & directory diff (-r, -ru, -rq, -r -U1, non-rec, dir vs file)
        w("d1/same.txt", b"hello\nworld\n")
        w("d2/same.txt", b"hello\nworld\n")
        w("d1/diff.txt", b"one\ntwo\n")
        w("d2/diff.txt", b"one\nTWO\n")
        w("d1/only1.txt", b"1\n")
        w("d2/only2.txt", b"2\n")
        w("d1/sub/deep.txt", b"a\nb\nc\n")
        w("d2/sub/deep.txt", b"a\nB\nc\n")
        w("d1/subonly/x.txt", b"x\n")
        w("d1/kind", b"file\n")
        w("d2/kind/inside", b"dir\n")
        d1, d2 = os.path.join(tmp, "d1"), os.path.join(tmp, "d2")
        check_diff("rec_norm", ["-r", d1, d2])
        check_diff("rec_u", ["-ru", d1, d2], strip_ts=True)
        check_diff("rec_q", ["-rq", d1, d2])
        check_diff("rec_U1", ["-r", "-U1", d1, d2], strip_ts=True)
        check_diff("rec_u_label", ["-ru", "--label", "L1", "--label", "L2", d1, d2])
        check_diff("nonrec_dirs", [d1, d2])
        f_match = w("same.txt", b"different\n")
        check_diff("dir_vs_file", [d1, f_match])
        check_diff("file_vs_dir", [f_match, d1])

        # 62-66: Repeated-line / Myers LCS stress tests (comparing exact edit length & valid patch)
        rng = random.Random(42)
        for trial in range(5):
            # Repeated small alphabet (heavy duplicate lines!)
            vocab = [b"alpha\n", b"beta\n", b"gamma\n", b"delta\n", b"\n", b"}\n"]
            la = [rng.choice(vocab) for _ in range(120)]
            lb = list(la)
            # Apply random deletes, inserts, replacements
            for _ in range(25):
                op = rng.randint(0, 2)
                idx = rng.randint(0, max(0, len(lb) - 1))
                if op == 0 and lb:
                    lb.pop(idx)
                elif op == 1:
                    lb.insert(idx, rng.choice(vocab))
                elif lb:
                    lb[idx] = rng.choice(vocab)
            pa = w(f"fuzz_{trial}_a", b"".join(la))
            pb = w(f"fuzz_{trial}_b", b"".join(lb))
            rc_d, out_d, _ = run_cmd([DIFF, "-u", "--label", "A", "--label", "B", pa, pb])
            rc_u, out_u, _ = run_cmd([EXE, "-u", "--label", "A", "--label", "B", pa, pb])
            # Verify exit code, valid patch reconstruction, AND optimal SES edit distance!
            edits_d = sum(1 for l in out_d.splitlines() if (l.startswith(b"+") and not l.startswith(b"+++")) or (l.startswith(b"-") and not l.startswith(b"---")))
            edits_u = sum(1 for l in out_u.splitlines() if (l.startswith(b"+") and not l.startswith(b"+++")) or (l.startswith(b"-") and not l.startswith(b"---")))
            ok = (rc_d == rc_u) and (edits_u <= edits_d) and (rc_u == 0 or apply_unified_check(la, out_u, lb))
            if ok:
                passed += 1
            else:
                failed += 1
                print(f"FAIL [fuzz_myers_{trial}]: rc={rc_u}/{rc_d} edits={edits_u}/{edits_d}")

        # 67-73: Error cases (exit code 2)
        check_rc("err_missing_1", [os.path.join(tmp, "nope1"), f_one], 2)
        check_rc("err_missing_2", [f_one, os.path.join(tmp, "nope2")], 2)
        check_rc("err_bad_short", ["-Z", f_one, f_one], 2)
        check_rc("err_bad_long", ["--bogus-flag", f_one, f_one], 2)
        check_rc("err_bad_U", ["-U", "abc", f_one, f_one], 2)
        check_rc("err_missing_U_arg", ["-U"], 2)
        check_rc("err_one_arg", [f_one], 2)
        check_rc("err_three_args", [f_one, f_two, f_three], 2)

        # 74: Completely different large files (tests D_CAP graceful fallback — no OOM/hang!)
        big_a = w("all_diff_a", b"".join(f"LEFT_{i:06d}\n".encode() for i in range(15000)))
        big_b = w("all_diff_b", b"".join(f"RIGHT_{i:06d}\n".encode() for i in range(15000)))
        check_diff("huge_100pct_diff", ["-u", "--label", "A", "--label", "B", big_a, big_b])

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs /usr/bin/diff)")
        if failed:
            sys.exit(1)

        # =====================================================================
        # BENCHMARK SUITE: 50,000-line (~3 MB) files vs /usr/bin/diff
        # =====================================================================
        N = 50_000
        base_lines = [f"line_{i:06d}: the quick brown fox jumps over the lazy dog #{i % 97:02d}\n".encode() for i in range(N)]
        f_base = w("bench_base.txt", b"".join(base_lines))
        f_same = w("bench_same.txt", b"".join(base_lines))

        # 1% scattered edits (500 lines modified/inserted/deleted every 100 lines)
        lines_1p = list(base_lines)
        for i in range(50, N, 100):
            if i % 300 == 50:
                lines_1p[i] = f"EDITED_1P_{i:06d}: modified content in scattered benchmark\n".encode()
            elif i % 300 == 150:
                lines_1p[i] = b""  # delete
            else:
                lines_1p[i] = lines_1p[i] + f"INSERTED_1P_{i:06d}: extra line inserted here\n".encode()
        f_1p = w("bench_1p.txt", b"".join(lines_1p))

        # 10% scattered edits (5,000 lines modified every 10 lines)
        lines_10p = list(base_lines)
        for i in range(5, N, 10):
            lines_10p[i] = f"EDITED_10P_{i:06d}: ten percent scattered edit benchmark line!\n".encode()
        f_10p = w("bench_10p.txt", b"".join(lines_10p))

        mb = os.path.getsize(f_base) / (1024 * 1024)

        def bench_pair(label, args, reps=7):
            # Mandatory output parity check on every benchmark!
            rc_d, out_d, _ = run_cmd([DIFF] + args)
            rc_u, out_u, err_u = run_cmd([EXE] + args)
            if rc_d != rc_u or norm_ts(out_d) != norm_ts(out_u):
                print(f"BENCH PARITY FAIL [{label}]: rc={rc_u}/{rc_d} len={len(out_u)}/{len(out_d)} err={err_u!r}")
                sys.exit(1)

            td_list, tu_list = [], []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run([DIFF] + args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                td_list.append((time.perf_counter() - t0) * 1000.0)
                t0 = time.perf_counter()
                subprocess.run([EXE] + args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                tu_list.append((time.perf_counter() - t0) * 1000.0)
            td = statistics.median(td_list)
            tu = statistics.median(tu_list)
            print(f"  {label:<22} | diff={td:7.2f} ms | ultradiff={tu:7.2f} ms | {td/tu:6.2f}x | parity=OK ({len(out_u):,}B)")

        print(f"\n--- BENCHMARK ({N:,} lines, {mb:.2f} MB) vs /usr/bin/diff (with byte-for-byte parity) ---")
        bench_pair("identical (-u)", ["-u", "--label", "A", "--label", "B", f_base, f_same])
        bench_pair("identical (-q)", ["-q", f_base, f_same])
        bench_pair("1% edits (-u)", ["-u", "--label", "A", "--label", "B", f_base, f_1p])
        bench_pair("1% edits (-q)", ["-q", f_base, f_1p])
        bench_pair("10% edits (-u)", ["-u", "--label", "A", "--label", "B", f_base, f_10p])
        bench_pair("10% edits (-q)", ["-q", f_base, f_10p])
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
