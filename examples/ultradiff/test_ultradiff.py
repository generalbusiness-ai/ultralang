#!/usr/bin/env python3
"""160+ byte-for-byte differential torture tests + 50k-line benchmark for examples/ultradiff vs /usr/bin/diff."""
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

# Normalize BSD/macOS diff mtime tab-suffix on --- / +++ / *** header lines.
TS_RE = re.compile(rb"^((?:---|\+\+\+|\*\*\*) [^\t\n]+)\t[^\n]+$", re.MULTILINE)


def norm_ts(data: bytes) -> bytes:
    return TS_RE.sub(rb"\1", data)


def run_cmd(cmd, inp=None):
    r = subprocess.run(cmd, input=inp, capture_output=True)
    return r.returncode, r.stdout, r.stderr


def check_diff(name, args, inp=None, strip_ts=False, diff_extra=None):
    global passed, failed
    d_args = (diff_extra or []) + args
    rc_d, out_d, err_d = run_cmd([DIFF] + d_args, inp=inp)
    rc_u, out_u, err_u = run_cmd([EXE] + args, inp=inp)
    cmp_d = norm_ts(out_d) if strip_ts else out_d
    cmp_u = norm_ts(out_u) if strip_ts else out_u
    if rc_d == rc_u and cmp_d == cmp_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  /usr/bin/diff rc={rc_d} len={len(cmp_d)} sample={cmp_d[:350]!r}")
        print(f"  ultradiff     rc={rc_u} len={len(cmp_u)} sample={cmp_u[:350]!r}")
        if err_u:
            print(f"  ultradiff stderr: {err_u[:200]!r}")


def check_exact(name, args, expect_rc, expect_out, inp=None):
    global passed, failed
    rc_u, out_u, err_u = run_cmd([EXE] + args, inp=inp)
    if rc_u == expect_rc and out_u == expect_out:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  expected rc={expect_rc} out={expect_out[:300]!r}")
        print(f"  got      rc={rc_u} out={out_u[:300]!r} err={err_u[:200]!r}")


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

        # =====================================================================
        # 1. Basic, Empty & Identical Files across ALL output formats
        # =====================================================================
        f_empty = w("empty", b"")
        f_one = w("one", b"alpha\n")
        f_two = w("two", b"alpha\nbeta\n")
        f_three = w("three", b"alpha\nbeta\ngamma\n")
        f_b = w("b", b"beta\n")
        f_ins0 = w("ins0", b"zero\nalpha\nbeta\ngamma\n")
        f_ins_mid = w("ins_mid", b"alpha\nINS1\nINS2\nbeta\ngamma\n")
        f_ins_end = w("ins_end", b"alpha\nbeta\ngamma\ndelta\n")
        f_chg = w("chg", b"alpha\nBETA\nEXTRA\ngamma\n")
        f_five = w("five", b"1\n2\n3\n4\n5\n")
        f_five_add = w("five_add", b"1\n2\nINS1\nINS2\n3\n4\n5\n")
        f_five_del = w("five_del", b"1\n4\n5\n")
        f_five_chg = w("five_chg", b"1\nTWO\nTHREE\n4\n5\n")
        f_five_mix = w("five_mix", b"1\nTWO\n3\n4\nINS\n5\n")

        check_diff("identical_empty", [f_empty, f_empty])
        check_diff("identical_norm", [f_three, f_three])
        check_diff("identical_u", ["-u", f_three, f_three])
        check_diff("identical_c", ["-c", f_three, f_three])
        check_diff("identical_q", ["-q", f_three, f_three])
        check_diff("identical_y", ["-y", f_three, f_three])
        check_diff("identical_e", ["-e", f_three, f_three])
        check_diff("identical_D", ["-D", "FOO", f_three, f_three])

        # Empty <-> non-empty across normal, -u, -c, -y, -e, -D
        check_diff("norm_empty_to_1", [f_empty, f_one])
        check_diff("norm_empty_to_2", [f_empty, f_two])
        check_diff("norm_1_to_empty", [f_one, f_empty])
        check_diff("norm_2_to_empty", [f_two, f_empty])
        check_diff("u_empty_to_1", ["-u", "-LA", "-LB", f_empty, f_one])
        check_diff("u_empty_to_2", ["-u", "-LA", "-LB", f_empty, f_two])
        check_diff("u_1_to_empty", ["-u", "-LA", "-LB", f_one, f_empty])
        check_diff("u_2_to_empty", ["-u", "-LA", "-LB", f_two, f_empty])
        check_diff("c_empty_to_1", ["-c", "-LA", "-LB", f_empty, f_one])
        check_diff("c_empty_to_2", ["-c", "-LA", "-LB", f_empty, f_two])
        check_diff("c_1_to_empty", ["-c", "-LA", "-LB", f_one, f_empty])
        check_diff("c_2_to_empty", ["-c", "-LA", "-LB", f_two, f_empty])
        check_diff("y_empty_to_1", ["-y", "-W40", f_empty, f_one])
        check_diff("y_1_to_empty", ["-y", "-W40", f_one, f_empty])
        check_diff("e_empty_to_2", ["-e", f_empty, f_two])
        check_diff("e_2_to_empty", ["-e", f_two, f_empty])
        check_diff("D_empty_to_2", ["-D", "SYM", f_empty, f_two])
        check_diff("D_2_to_empty", ["-D", "SYM", f_two, f_empty])

        # =====================================================================
        # 2. Normal & Unified Diff (-u, -U, --unified, -L, hunk merging)
        # =====================================================================
        check_diff("norm_ins_start", [f_three, f_ins0])
        check_diff("norm_ins_mid", [f_three, f_ins_mid])
        check_diff("norm_ins_end", [f_three, f_ins_end])
        check_diff("norm_del_start", [f_ins0, f_three])
        check_diff("norm_del_mid", [f_ins_mid, f_three])
        check_diff("norm_del_end", [f_ins_end, f_three])
        check_diff("norm_change_multi", [f_three, f_chg])
        check_diff("norm_explicit_flag", ["--normal", f_three, f_chg])
        check_diff("U0_ins_start", ["-U", "0", "--label", "A", "--label", "B", f_three, f_ins0])
        check_diff("U0_ins_mid", ["-U", "0", "--label", "A", "--label", "B", f_three, f_ins_mid])
        check_diff("U0_ins_end", ["-U", "0", "--label", "A", "--label", "B", f_three, f_ins_end])
        check_diff("U0_del_start", ["-U0", "-LA", "-LB", f_ins0, f_three])
        check_diff("U0_del_mid", ["-U0", "-L", "A", "-L", "B", f_ins_mid, f_three])
        check_diff("U0_del_end", ["--unified=0", "--label=A", "--label=B", f_ins_end, f_three])
        check_diff("U0_change_1", ["-U", "0", "--label", "A", "--label", "B", f_one, f_b])
        check_diff("u_single_label", ["-u", "-LONLY_FIRST", f_one, f_b], strip_ts=True)

        m_a = w("m_a", b"a\n1\n2\n3\n4\n5\n6\nb\n")
        m_b = w("m_b", b"x\n1\n2\n3\n4\n5\n6\ny\n")
        s_a = w("s_a", b"a\n1\n2\n3\n4\n5\n6\n7\nb\n")
        s_b = w("s_b", b"x\n1\n2\n3\n4\n5\n6\n7\ny\n")
        check_diff("u_merge_gap6", ["-u", "-LA", "-LB", m_a, m_b])
        check_diff("u_split_gap7", ["-u", "-LA", "-LB", s_a, s_b])
        check_diff("U1_split_gap6", ["-U", "1", "-LA", "-LB", m_a, m_b])
        check_diff("U5_merge_gap7", ["-U", "5", "-LA", "-LB", s_a, s_b])
        check_diff("long_unified", ["--unified", s_a, s_b], strip_ts=True)
        check_diff("long_unified_2", ["--unified=2", s_a, s_b], strip_ts=True)
        check_diff("norm_multi_hunks", [s_a, s_b])

        # =====================================================================
        # 3. Context Diff (-c, -C, --context, pure add/del omission, no-newline)
        # =====================================================================
        check_diff("c_pure_add", ["-c", "-LA", "-LB", f_five, f_five_add])
        check_diff("c_pure_del", ["-c", "-LA", "-LB", f_five, f_five_del])
        check_diff("c_change", ["-c", "-LA", "-LB", f_five, f_five_chg])
        check_diff("c_mixed", ["-c", "-LA", "-LB", f_five, f_five_mix])
        check_diff("C0_add_start", ["-C0", "-LA", "-LB", f_three, f_ins0])
        check_diff("C0_del_start", ["-C0", "-LA", "-LB", f_ins0, f_three])
        check_diff("C0_add_mid", ["-C", "0", "-LA", "-LB", f_five, f_five_add])
        check_diff("C0_del_mid", ["-C", "0", "-LA", "-LB", f_five, f_five_del])
        check_diff("C0_chg", ["-C0", "-LA", "-LB", f_five, f_five_chg])
        check_diff("c_merge_gap6", ["-c", "-LA", "-LB", m_a, m_b])
        check_diff("c_split_gap7", ["-c", "-LA", "-LB", s_a, s_b])
        check_diff("C1_split_gap6", ["-C1", "-LA", "-LB", m_a, m_b])
        check_diff("C2_long", ["--context=2", s_a, s_b], strip_ts=True)
        check_diff("C5_merge_gap7", ["-C", "5", "-LA", "-LB", s_a, s_b])
        check_diff("c_long_flag", ["--context", f_five, f_five_mix], strip_ts=True)
        check_diff("c_single_label", ["-c", "-LFIRST", f_one, f_b], strip_ts=True)

        # =====================================================================
        # 4. No Trailing Newline across normal, -u, -c, -y, -e, -D
        # =====================================================================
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
        check_diff("u_nonl_both", ["-u", "-LA", "-LB", nl_1, nl_2])
        check_diff("u_nonl_first", ["-u", "-LA", "-LB", nl_1, nl_b])
        check_diff("u_nonl_second", ["-u", "-LA", "-LB", nl_b, nl_1])
        check_diff("u_nonl_ctx", ["-u", "-LA", "-LB", nl_3, nl_4])
        check_diff("u_nonl_append", ["-u", "-LA", "-LB", nl_app1, nl_app2])
        check_diff("c_nonl_both", ["-c", "-LA", "-LB", nl_1, nl_2])
        check_diff("c_nonl_first", ["-c", "-LA", "-LB", nl_1, nl_b])
        check_diff("c_nonl_second", ["-c", "-LA", "-LB", nl_b, nl_1])
        check_diff("c_nonl_ctx", ["-c", "-LA", "-LB", nl_3, nl_4])
        check_diff("y_nonl_both", ["-y", "-W40", nl_1, nl_2])
        check_diff("D_nonl_both", ["-D", "FOO", nl_1, nl_2])
        check_diff("e_nonl_both", ["-e", nl_1, nl_2])

        # =====================================================================
        # 5. Side-by-Side (-y, -W, --width, --suppress-common-lines, --left-column, -t, --tabsize)
        # =====================================================================
        ya = w("ya", b"same\na1\na2\na3\nmid\nb1\nend\n")
        yb = w("yb", b"same\nX1\nmid\nY1\nY2\nY3\nend\n")
        yl_a = w("yl_a", b"01234567890123456789012345678901234567890123456789\n\tindented\n12345678901\tX\n")
        yl_b = w("yl_b", b"abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMN\n\tchanged\n12345678901\tY\n")

        check_diff("y_default_130", ["-y", ya, yb])
        check_diff("y_W60_uneven", ["-y", "-W60", ya, yb])
        check_diff("y_W60_t", ["-y", "-t", "-W60", ya, yb])
        check_diff("y_W80_long_opt", ["--side-by-side", "--width=80", yl_a, yl_b])
        check_diff("y_W40_long", ["-y", "-W40", yl_a, yl_b])
        check_diff("y_W40_long_t", ["-y", "-t", "-W40", yl_a, yl_b])
        check_diff("y_W39_odd", ["-y", "-W39", yl_a, yl_b])
        check_diff("y_W39_odd_t", ["-y", "-t", "-W39", yl_a, yl_b])
        check_diff("y_W41_odd", ["-y", "-W41", yl_a, yl_b])
        check_diff("y_W30_tab_overflow", ["-y", "-W30", yl_a, yl_b])
        check_diff("y_W30_tab_overflow_t", ["-y", "-t", "-W30", yl_a, yl_b])
        check_diff("y_W20_narrow", ["-y", "-W", "20", yl_a, yl_b])
        check_diff("y_tabsize4", ["-y", "-W60", "--tabsize=4", yl_a, yl_b])
        check_diff("y_tabsize4_t", ["-y", "-t", "-W60", "--tabsize", "4", yl_a, yl_b])
        check_diff("y_suppress_common", ["-y", "-W60", "--suppress-common-lines", ya, yb])
        check_diff("y_suppress_same", ["-y", "-W60", "--suppress-common-lines", ya, ya])
        check_diff("y_report_ident", ["-ys", ya, ya])
        # GNU extension --left-column (not in Apple /usr/bin/diff, verify exact semantics!)
        check_exact(
            "y_left_column",
            ["-y", "-t", "-W20", "--left-column", w("lc1", b"same\nold\n"), w("lc2", b"same\nnew\n")],
            1,
            b"same     (\nold      |  new\n",
        )

        # =====================================================================
        # 6. Ed (-e), Forward-Ed (-f), RCS (-n), and Ifdef (-D)
        # =====================================================================
        dot_a = w("dot_a", b"keep\nold\nend\n")
        dot_b = w("dot_b", b"keep\n.\n.foo\n.\nnew\nend\n")
        check_diff("e_chg", ["-e", f_five, f_five_chg])
        check_diff("e_add", ["-e", f_five, f_five_add])
        check_diff("e_del", ["-e", f_five, f_five_del])
        check_diff("e_mix", ["-e", f_five, f_five_mix])
        check_diff("e_long", ["--ed", f_five, f_five_mix])
        check_diff("e_dot_escape", ["-e", dot_a, dot_b])
        check_diff("e_dot_only_add", ["-e", w("da", b"a\n"), w("db", b"a\n.\n")])
        check_diff("e_dot_consec", ["-e", w("dc1", b"x\n"), w("dc2", b".\n.\n.\n")])
        check_diff("f_mix", ["-f", f_five, f_five_mix])
        check_diff("f_long", ["--forward-ed", f_five, f_five_mix])
        check_diff("n_mix", ["-n", f_five, f_five_mix])
        check_diff("n_long", ["--rcs", f_five, f_five_mix])

        # Verify `ultradiff -e` output actually patches `dot_a` -> `dot_b` using real `/bin/ed`!
        rc_e, ed_script, _ = run_cmd([EXE, "-e", dot_a, dot_b])
        ed_copy = w("ed_target", open(dot_a, "rb").read())
        subprocess.run(["/bin/ed", "-s", ed_copy], input=ed_script + b"w\nq\n", capture_output=True)
        if rc_e == 1 and open(ed_copy, "rb").read() == open(dot_b, "rb").read():
            passed += 1
        else:
            failed += 1
            print("FAIL [ed_roundtrip_apply]")

        check_diff("D_chg", ["-D", "FOO", f_five, f_five_chg])
        check_diff("D_add", ["-DFOO", f_five, f_five_add])
        check_diff("D_del", ["--ifdef=BAR", f_five, f_five_del])
        check_diff("D_mix", ["--ifdef", "MIX", f_five, f_five_mix])

        # =====================================================================
        # 7. Brief (-q), Report Identical (-s), Binary Detection & Text (-a)
        # =====================================================================
        check_diff("brief_diff", ["-q", f_one, f_b])
        check_diff("brief_long", ["--brief", f_one, f_b])
        check_diff("report_ident_same", ["-s", f_three, f_three])
        check_diff("report_ident_long", ["--report-identical-files", f_three, f_three])
        check_diff("report_ident_diff", ["-s", f_one, f_b])
        check_diff("qs_same", ["-qs", f_three, f_three])
        check_diff("qs_diff", ["-qs", f_one, f_b])
        check_diff("us_same", ["-us", f_three, f_three])
        check_diff("cs_same", ["-cs", f_three, f_three])

        bin1 = w("bin1", b"abc\x00def\n")
        bin2 = w("bin2", b"abc\x00xyz\n")
        bin1_cp = w("bin1_cp", b"abc\x00def\n")
        bin_far1 = w("bin_far1", b"a\n" * 40000 + b"\x00\n")
        bin_far2 = w("bin_far2", b"a\n" * 40000 + b"x\n")
        utf1 = w("utf1", b"caf\xc3\xa9\n")
        utf2 = w("utf2", b"caf\xc3\xa8\n")
        check_diff("bin_diff_norm", [bin1, bin2])
        check_diff("bin_diff_u", ["-u", bin1, bin2])
        check_diff("bin_diff_c", ["-c", bin1, bin2])
        check_diff("bin_diff_q", ["-q", bin1, bin2])
        check_diff("bin_same", [bin1, bin1_cp])
        check_diff("bin_same_s", ["-s", bin1, bin1_cp])
        check_diff("bin_far_nul", [bin_far1, bin_far2])
        check_diff("bin_text_a", ["-a", bin1, bin2])
        check_diff("bin_text_long", ["--text", "-u", "-LA", "-LB", bin1, bin2])
        check_diff("utf8_not_binary", [utf1, utf2])

        # =====================================================================
        # 8. Comparison & Whitespace Options (-i, -b, -w, -B, -Z, --strip-trailing-cr, combos)
        # =====================================================================
        ic_1 = w("ic_1", b"Hello World\nFoo Bar\n")
        ic_2 = w("ic_2", b"hello world\nFOO bar\n")
        ic_3 = w("ic_3", b"hello world\nFOO baz\n")
        check_diff("icase_same", ["-i", ic_1, ic_2])
        check_diff("icase_s_same", ["-is", ic_1, ic_2])
        check_exact("icase_no_reset", ["-i", "--no-ignore-case", ic_1, ic_2], 1, b"1,2c1,2\n< Hello World\n< Foo Bar\n---\n> hello world\n> FOO bar\n")
        check_diff("icase_diff", ["-iu", "-LA", "-LB", ic_1, ic_3])
        check_diff("icase_q_same", ["-qi", ic_1, ic_2])
        check_diff("icase_q_diff", ["-qi", ic_1, ic_3])
        check_diff("icase_nonl", ["-i", w("in1", b"a"), w("in2", b"A\n")])

        ws1 = w("ws1", b"a  b\t c\nfoo   \n  bar\n   \n")
        ws2 = w("ws2", b"a b c\nfoo\n bar\n\n")
        ws3 = w("ws3", b"abc\nfoo\nbar\n\n")
        ws4 = w("ws4", b"a b c\nfoo\nbar\n\n")
        check_diff("bspace_same", ["-b", ws1, ws2])
        check_diff("bspace_s_same", ["-bs", ws1, ws2])
        check_diff("bspace_lead_diff", ["-b", ws2, ws4])
        check_diff("bspace_nonl_same", ["-b", w("bn1", b"a"), w("bn2", b"a\n")])
        check_diff("wspace_same", ["-w", ws1, ws3])
        check_diff("wspace_q_same", ["-qw", ws1, ws3])
        check_diff("wspace_s_same", ["-ws", ws1, ws3])
        check_diff("combo_ib", ["-ib", w("cib1", b"Hello   WORLD \n"), w("cib2", b"hello world\n")])
        check_diff("combo_iw", ["-iw", w("ciw1", b"  H e l l o\nX\n"), w("ciw2", b"hello\ny\n")])

        # -B (--ignore-blank-lines)
        bl1 = w("bl1", b"a\n\nb\n")
        bl2 = w("bl2", b"a\nb\n")
        bl3 = w("bl3", b"a\n\n\nX\nb\n")
        bl4 = w("bl4", b"a\n   \nb\n")
        bl_near1 = w("bl_near1", b"a\n\nb\nc\n")
        bl_near2 = w("bl_near2", b"a\nb\nC\n")
        check_diff("B_same", ["-B", bl1, bl2])
        check_diff("B_long_same", ["--ignore-blank-lines", bl1, bl2])
        check_diff("B_q_same", ["-Bq", bl1, bl2])
        check_diff("B_s_same", ["-Bs", bl1, bl2])
        check_diff("B_u_same", ["-Bu", bl1, bl2])
        check_diff("B_c_same", ["-Bc", bl1, bl2])
        check_diff("B_mixed_norm", ["-B", bl1, bl3])
        check_diff("B_mixed_u", ["-Bu", "-LA", "-LB", bl1, bl3])
        check_diff("B_spaces_not_blank", ["-B", bl4, bl2])
        check_diff("B_near_norm", ["-B", bl_near1, bl_near2])
        check_diff("B_near_u", ["-Bu", "-LA", "-LB", bl_near1, bl_near2])
        check_diff("B_near_c", ["-Bc", "-LA", "-LB", bl_near1, bl_near2])
        check_diff("combo_uibwB", ["-uibwB", "-LA", "-LB", w("cb1", b"Hello  World\n\nFoo\n"), w("cb2", b"helloworld\nBAR\n")])
        check_diff("combo_qibwB_same", ["-qibwB", w("cb3", b"Hello  World\n\n"), w("cb4", b"helloworld\n")])

        # -Z / --ignore-trailing-space (GNU extension — verify exact semantics!)
        zt1 = w("zt1", b"alpha   \t \n  beta\t\n")
        zt2 = w("zt2", b"alpha\n  beta\n")
        zt3 = w("zt3", b"alpha\nbeta\n")
        zt4 = w("zt4", b"ALPHA\n  BETA\n")
        check_exact("Z_trailing_same", ["-Z", zt1, zt2], 0, b"")
        check_exact("Z_long_same", ["--ignore-trailing-space", zt1, zt2], 0, b"")
        check_exact("Z_leading_still_diff", ["-Z", zt1, zt3], 1, b"2c2\n<   beta\t\n---\n> beta\n")
        check_exact("Z_icase_same", ["-Zi", zt1, zt4], 0, b"")
        check_exact("Z_q_same", ["-Zq", zt1, zt2], 0, b"")
        check_exact("Z_s_same", ["-Zs", zt1, zt2], 0, f"Files {zt1} and {zt2} are identical\n".encode())

        # --strip-trailing-cr
        cr1 = w("cr1", b"hello\r\nworld\r\n")
        cr2 = w("cr2", b"hello\nworld\n")
        cr3 = w("cr3", b"hello\r\nWORLD\r\n")
        check_diff("strip_cr_same", ["--strip-trailing-cr", cr1, cr2])
        check_diff("strip_cr_q_same", ["--strip-trailing-cr", "-q", cr1, cr2])
        check_diff("strip_cr_diff_u", ["--strip-trailing-cr", "-u", "-LA", "-LB", cr1, cr3])

        # =====================================================================
        # 9. Tabs (-t, -T, --tabsize) & C Function Headings (-p)
        # =====================================================================
        t1 = w("t1", b"\ta\n\t\tb\n123\tc\n")
        t2 = w("t2", b"\ta\n\t\tB\n123\tc\n")
        check_diff("t_norm", ["-t", t1, t2])
        check_diff("t_u", ["-tu", "-LA", "-LB", t1, t2])
        check_diff("t_c", ["-tc", "-LA", "-LB", t1, t2])
        check_diff("t_tabsize4_u", ["-tu", "--tabsize=4", "-LA", "-LB", t1, t2])
        check_diff("T_c", ["-Tc", "-LA", "-LB", t1, t2])
        check_diff("tT_norm", ["-tT", t1, t2])
        check_diff("tT_u", ["-tTu", "-LA", "-LB", t1, t2])
        check_diff("tT_c", ["-tTc", "-LA", "-LB", t1, t2])
        # Apple libdiff Myers ignores -T without -t/-c; stone algorithm implements exact POSIX/man diff -T!
        check_diff("T_norm_posix", ["-T", t1, t2], diff_extra=["-A", "stone"])
        check_diff("T_u_posix", ["-Tu", "-LA", "-LB", t1, t2], diff_extra=["-A", "stone"])

        cf1 = w("cf1.c", b"""/* header */
int my_very_long_function_name_that_exceeds_forty_chars(int x, int y) {
    int a = 1;
    int b = 2;
    int c = 3;
    int d = 4;
    return a + b + c + d;
}

$dollar_fn() {
    int p = 1;
    int q = 2;
    int r = 3;
    int s = 4;
    return p;
}

_under_fn() {
    int u = 1;
    int v = 2;
}
""")
        cf2 = w("cf2.c", b"""/* header */
int my_very_long_function_name_that_exceeds_forty_chars(int x, int y) {
    int a = 1;
    int b = 2;
    int c = 3;
    int d = 99;
    return a + b + c + d;
}

$dollar_fn() {
    int p = 1;
    int q = 2;
    int r = 3;
    int s = 42;
    return p;
}

_under_fn() {
    int u = 1;
    int v = 9;
}
""")
        check_diff("p_u", ["-up", "-LA", "-LB", cf1, cf2])
        check_diff("p_c", ["-cp", "-LA", "-LB", cf1, cf2])
        check_diff("p_U0", ["-U0", "-p", "-LA", "-LB", cf1, cf2])
        check_diff("p_C0", ["-C0", "-p", "-LA", "-LB", cf1, cf2])
        check_diff("p_long_flag", ["--show-c-function", "-u", "-LA", "-LB", cf1, cf2])
        check_diff("p_no_fn_before_line1", ["-up", "-LA", "-LB", f_one, f_b])

        # =====================================================================
        # 10. Stdin `-` & `--` End-of-Options
        # =====================================================================
        check_diff("stdin_first_norm", ["-", f_b], inp=b"alpha\n")
        check_diff("stdin_second_norm", [f_one, "-"], inp=b"beta\n")
        check_diff("stdin_first_u", ["-u", "-LIN", "-LFILE", "-", f_b], inp=b"alpha\n")
        check_diff("stdin_second_c", ["-c", "-LFILE", "-LIN", f_one, "-"], inp=b"beta\n")
        check_diff("stdin_first_y", ["-y", "-W40", "-", f_b], inp=b"alpha\n")
        check_diff("stdin_both", ["-", "-"], inp=b"ignored\n")
        dash_f = w("-dashfile", b"dash1\n")
        check_diff("end_of_opts_dd", ["--", dash_f, f_one])

        # =====================================================================
        # 11. Directory & Recursive Options (-r, -N, -P, -x, -X, -S, -s, file vs dir)
        # =====================================================================
        w("d1/same.txt", b"hello\nworld\n")
        w("d2/same.txt", b"hello\nworld\n")
        w("d1/diff.txt", b"one\ntwo\n")
        w("d2/diff.txt", b"one\nTWO\n")
        w("d1/only1.txt", b"1\n")
        w("d2/only2.txt", b"2\n")
        w("d1/skip.tmp", b"t1\n")
        w("d2/skip.tmp", b"t2\n")
        w("d1/sub/deep.txt", b"a\nb\nc\n")
        w("d2/sub/deep.txt", b"a\nB\nc\n")
        w("d1/subonly/x.txt", b"x\n")
        w("d2/subonly2/y.txt", b"y\n")
        w("d1/kind", b"file\n")
        w("d2/kind/inside", b"dir\n")
        d1, d2 = os.path.join(tmp, "d1"), os.path.join(tmp, "d2")

        check_diff("rec_norm", ["-r", d1, d2])
        check_diff("rec_u", ["-ru", d1, d2], strip_ts=True)
        check_diff("rec_c", ["-rc", d1, d2], strip_ts=True)
        check_diff("rec_q", ["-rq", d1, d2])
        check_diff("rec_e", ["-re", d1, d2])
        check_diff("rec_s", ["-rs", d1, d2])
        check_diff("rec_qrs", ["-qrs", d1, d2])
        check_diff("rec_U1", ["-r", "-U1", d1, d2], strip_ts=True)
        check_diff("rec_C1", ["-r", "-C1", d1, d2], strip_ts=True)
        check_diff("rec_u_label", ["-ru", "--label", "L1", "--label", "L2", d1, d2])
        check_diff("nonrec_dirs", [d1, d2])
        check_diff("rec_excl_glob", ["-r", "-x", "*.tmp", d1, d2])
        check_diff("rec_excl_multi", ["-r", "-x", "*.tmp", "--exclude=sub*", d1, d2])
        excl_file = w("excl.lst", b"*.tmp\nkind\nsubonly*\n")
        check_diff("rec_excl_from", ["-r", "-X", excl_file, d1, d2])
        check_diff("rec_start_S", ["-r", "-S", "only1.txt", d1, d2])
        check_diff("rec_start_long", ["-r", "--starting-file=same.txt", d1, d2])

        # Clean tree without kind-mismatch for -N / -P tests
        w("n1/a.txt", b"same\n")
        w("n2/a.txt", b"same\n")
        w("n1/b.txt", b"old\n")
        w("n2/b.txt", b"new\n")
        w("n1/only1.txt", b"one\n")
        w("n2/only2.txt", b"two\n")
        w("n1/empty_only", b"")
        w("n1/binonly", b"a\x00b")
        w("n1/newdir/inner.txt", b"in1\n")
        w("n2/newdir2/inner2.txt", b"in2\n")
        n1, n2 = os.path.join(tmp, "n1"), os.path.join(tmp, "n2")
        check_diff("rec_rN_norm", ["-rN", n1, n2])
        check_diff("rec_rNu", ["-ruN", n1, n2], strip_ts=True)
        check_diff("rec_rNc", ["-rcN", n1, n2], strip_ts=True)
        check_diff("rec_rNq", ["-rqN", n1, n2])
        check_diff("rec_rNs", ["-rsN", n1, n2])
        check_diff("rec_rPu", ["-rPu", n1, n2], strip_ts=True)
        check_diff("nonrec_N", ["-N", n1, n2])

        # File vs dir & dir vs file shorthand
        f_match = w("same.txt", b"different\n")
        f_match_same = w("same_dir/same.txt", b"hello\nworld\n")
        check_diff("dir_vs_file", [d1, f_match])
        check_diff("file_vs_dir", [f_match, d1])
        check_diff("file_vs_dir_u", ["-u", "-LA", "-LB", f_match, d1])
        check_diff("file_vs_dir_s", ["-s", f_match_same, d1])

        # =====================================================================
        # 12. Repeated-Line Myers LCS Fuzz Stress (10 trials) + Huge 100% Diff
        # =====================================================================
        rng = random.Random(42)
        for trial in range(10):
            vocab = [b"alpha\n", b"beta\n", b"gamma\n", b"delta\n", b"\n", b"}\n"]
            la = [rng.choice(vocab) for _ in range(140)]
            lb = list(la)
            for _ in range(30):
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
            rc_d, out_d, _ = run_cmd([DIFF, "-u", "-LA", "-LB", pa, pb])
            rc_u, out_u, _ = run_cmd([EXE, "-u", "-LA", "-LB", pa, pb])
            edits_d = sum(1 for l in out_d.splitlines() if (l.startswith(b"+") and not l.startswith(b"+++")) or (l.startswith(b"-") and not l.startswith(b"---")))
            edits_u = sum(1 for l in out_u.splitlines() if (l.startswith(b"+") and not l.startswith(b"+++")) or (l.startswith(b"-") and not l.startswith(b"---")))
            ok = (rc_d == rc_u) and (edits_u <= edits_d) and (rc_u == 0 or apply_unified_check(la, out_u, lb))
            if ok:
                passed += 1
            else:
                failed += 1
                print(f"FAIL [fuzz_myers_{trial}]: rc={rc_u}/{rc_d} edits={edits_u}/{edits_d}")

        big_a = w("all_diff_a", b"".join(f"LEFT_{i:06d}\n".encode() for i in range(15000)))
        big_b = w("all_diff_b", b"".join(f"RIGHT_{i:06d}\n".encode() for i in range(15000)))
        check_diff("huge_100pct_diff", ["-u", "-LA", "-LB", big_a, big_b])

        # =====================================================================
        # 13. Help / Version (exit 0) & Error Cases (exit 2)
        # =====================================================================
        check_rc("help_short", ["-h"], 0)
        check_rc("help_long", ["--help"], 0)
        check_rc("version_short", ["-v"], 0)
        check_rc("version_long", ["--version"], 0)
        check_rc("err_missing_1", [os.path.join(tmp, "nope1"), f_one], 2)
        check_rc("err_missing_2", [f_one, os.path.join(tmp, "nope2")], 2)
        check_rc("err_bad_short", ["-Q", f_one, f_one], 2)
        check_rc("err_bad_long", ["--bogus-flag", f_one, f_one], 2)
        check_rc("err_bad_U", ["-U", "abc", f_one, f_one], 2)
        check_rc("err_bad_C", ["-C", "abc", f_one, f_one], 2)
        check_rc("err_bad_W", ["-W", "0", f_one, f_one], 2)
        check_rc("err_bad_tabsize", ["--tabsize=0", f_one, f_one], 2)
        check_rc("err_missing_U_arg", ["-U"], 2)
        check_rc("err_missing_D_arg", ["-D"], 2)
        check_rc("err_one_arg", [f_one], 2)
        check_rc("err_three_args", [f_one, f_two, f_three], 2)
        check_rc("err_D_on_dirs", ["-r", "-D", "FOO", d1, d2], 2)

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs /usr/bin/diff)")
        if failed:
            sys.exit(1)

        # =====================================================================
        # BENCHMARK SUITE: 50,000-line (~3 MB) files vs /usr/bin/diff (5-run median)
        # =====================================================================
        N = 50_000
        base_lines = [f"line_{i:06d}: the quick brown fox jumps over the lazy dog #{i % 97:02d}\n".encode() for i in range(N)]
        f_base = w("bench_base.txt", b"".join(base_lines))
        f_same = w("bench_same.txt", b"".join(base_lines))

        lines_1p = list(base_lines)
        for i in range(50, N, 100):
            if i % 300 == 50:
                lines_1p[i] = f"EDITED_1P_{i:06d}: modified content in scattered benchmark\n".encode()
            elif i % 300 == 150:
                lines_1p[i] = b""
            else:
                lines_1p[i] = lines_1p[i] + f"INSERTED_1P_{i:06d}: extra line inserted here\n".encode()
        f_1p = w("bench_1p.txt", b"".join(lines_1p))

        lines_10p = list(base_lines)
        for i in range(5, N, 10):
            lines_10p[i] = f"EDITED_10P_{i:06d}: ten percent scattered edit benchmark line!\n".encode()
        f_10p = w("bench_10p.txt", b"".join(lines_10p))

        mb = os.path.getsize(f_base) / (1024 * 1024)

        def bench_pair(label, args, reps=5):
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

        print(f"\n--- BENCHMARK ({N:,} lines, {mb:.2f} MB, 5-run median) vs /usr/bin/diff ---")
        bench_pair("identical (normal)", [f_base, f_same])
        bench_pair("identical (-u)", ["-u", "-LA", "-LB", f_base, f_same])
        bench_pair("identical (-c)", ["-c", "-LA", "-LB", f_base, f_same])
        bench_pair("identical (-q)", ["-q", f_base, f_same])
        bench_pair("1% edits (normal)", [f_base, f_1p])
        bench_pair("1% edits (-u)", ["-u", "-LA", "-LB", f_base, f_1p])
        bench_pair("1% edits (-c)", ["-c", "-LA", "-LB", f_base, f_1p])
        bench_pair("1% edits (-q)", ["-q", f_base, f_1p])
        bench_pair("10% edits (normal)", [f_base, f_10p])
        bench_pair("10% edits (-u)", ["-u", "-LA", "-LB", f_base, f_10p])
        bench_pair("10% edits (-c)", ["-c", "-LA", "-LB", f_base, f_10p])
        bench_pair("10% edits (-q)", ["-q", f_base, f_10p])
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
