#!/usr/bin/env python3
"""260+ byte-for-byte differential torture tests & 50+ MB benchmarks for examples/ultragrep vs macOS /usr/bin/grep (and rg)."""
from __future__ import annotations

import gzip
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

GREP = "/usr/bin/grep"
EGREP = "/usr/bin/egrep"
FGREP = "/usr/bin/fgrep"


def run_cmd(
    cmd: list[str],
    *,
    input_bytes: bytes | None = None,
    env: dict[str, str] | None = None,
    cwd: str | None = None,
):
    return subprocess.run(
        cmd,
        input=input_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        cwd=cwd,
    )


def main() -> int:
    if len(sys.argv) < 2:
        print(f"usage: {sys.argv[0]} <ultragrep-binary> [--no-bench] [--bench-mb N]", file=sys.stderr)
        return 2
    exe = os.path.abspath(sys.argv[1])
    if not os.path.exists(exe):
        print(f"error: binary not found: {exe}", file=sys.stderr)
        return 2

    run_bench = "--no-bench" not in sys.argv[2:]
    bench_mb = 50
    for idx, arg in enumerate(sys.argv[2:], start=2):
        if arg == "--bench-mb" and idx + 1 < len(sys.argv):
            bench_mb = int(sys.argv[idx + 1])

    passed = 0
    failed = 0

    clean_env = {k: v for k, v in os.environ.items() if k not in ("GREP_OPTIONS", "GREP_COLOR", "GREP_COLORS")}

    def record(name: str, ok: bool, detail: str = "") -> None:
        nonlocal passed, failed
        if ok:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [{name}]: {detail}", file=sys.stderr)

    def diff_case(
        name: str,
        args: list[str],
        *,
        inp: bytes | None = None,
        sort_out: bool = False,
        env: dict[str, str] | None = None,
        cwd: str | None = None,
        ref_bin: str = GREP,
        test_bin: str = exe,
    ) -> None:
        use_env = clean_env if env is None else env
        g = run_cmd([ref_bin, *args], input_bytes=inp, env=use_env, cwd=cwd)
        u = run_cmd([test_bin, *args], input_bytes=inp, env=use_env, cwd=cwd)
        g_out = b"\n".join(sorted(g.stdout.splitlines())) if sort_out else g.stdout
        u_out = b"\n".join(sorted(u.stdout.splitlines())) if sort_out else u.stdout
        ok = (g.returncode == u.returncode) and (g_out == u_out) and (bool(g.stderr) == bool(u.stderr))
        if not ok:
            detail = (
                f"args={args}\n"
                f"  ref ({ref_bin}) rc={g.returncode} out={g.stdout[:200]!r} err={g.stderr[:120]!r}\n"
                f"  ug  ({test_bin}) rc={u.returncode} out={u.stdout[:200]!r} err={u.stderr[:120]!r}"
            )
            record(name, False, detail)
        else:
            record(name, True)

    with tempfile.TemporaryDirectory(prefix="ultragrep_test_") as tmp_s:
        tmp = Path(tmp_s)

        # Core text fixtures
        f_alpha = tmp / "alpha.txt"
        f_beta = tmp / "beta.txt"
        f_none = tmp / "none.txt"
        f_long = tmp / "long.txt"
        f_ctx = tmp / "ctx.txt"
        f_ctx2 = tmp / "ctx2.txt"
        f_no_nl = tmp / "no_nl.txt"
        f_no_nl_hit = tmp / "no_nl_hit.txt"
        f_dash = tmp / "dash.txt"
        f_empty = tmp / "empty.txt"
        f_crlf = tmp / "crlf.txt"
        f_space = tmp / "file with spaces.txt"
        f_dashname = tmp / "-dashfile.txt"
        f_special = tmp / "special.txt"
        f_bin = tmp / "binary.dat"
        f_bin_miss = tmp / "binary_miss.dat"
        f_bin_32767 = tmp / "bin_32767.dat"
        f_bin_32768 = tmp / "bin_32768.dat"
        f_bin_hi = tmp / "bin_hi.dat"
        f_bin_early = tmp / "bin_early.dat"
        f_pats = tmp / "pats.txt"
        f_pats_empty = tmp / "pats_empty.txt"
        f_pats_crlf = tmp / "pats_crlf.txt"
        f_pats_blank = tmp / "pats_blank.txt"
        f_pats_nl_only = tmp / "pats_nl_only.txt"
        f_gz = tmp / "sample.txt.gz"

        f_alpha.write_bytes(b"foo\nbar\nFOO\nfood\n")
        f_beta.write_bytes(b"foo\nqux\n")
        f_none.write_bytes(b"one\ntwo\nthree\n")
        f_long.write_bytes(b"foo\nbar\nbaz\nfoo\nfoo\n")
        f_ctx.write_bytes(b"l1\nl2 match\nl3\nl4\nl5 match\nl6\nl7\nl8 match\nl9\n")
        f_ctx2.write_bytes(b"a\nmatch\nb\n")
        f_no_nl.write_bytes(b"no newline at end")
        f_no_nl_hit.write_bytes(b"line1\nno newline foo")
        f_dash.write_bytes(b"-foo\nbar\n-foo\n")
        f_empty.write_bytes(b"")
        f_crlf.write_bytes(b"foo\r\nbar\r\nFOO\r\n")
        f_space.write_bytes(b"foo\nbar\n")
        f_dashname.write_bytes(b"foo\nbar\n")
        f_special.write_bytes(b"a.c\naXc\n.*[]\nfoo_bar\nfoo-bar\n")
        f_bin.write_bytes(b"abc\x00def\nNEEDLE\x00tail\nNEEDLE line\n")
        f_bin_miss.write_bytes(b"abc\x00def\nnothing here\n")
        f_bin_32767.write_bytes(b"a" * 32767 + b"\x00\nNEEDLE\n")
        f_bin_32768.write_bytes(b"a" * 32768 + b"\x00\nNEEDLE\n")
        f_bin_hi.write_bytes(b"hello \xff\xfe \x01\x07 world\nNEEDLE\n")
        f_bin_early.write_bytes(b"NEEDLE first\nhello\x00world\n")
        f_pats.write_bytes(b"foo\nqux\n")
        f_pats_empty.write_bytes(b"")
        f_pats_crlf.write_bytes(b"foo\r\nbar\r\n")
        f_pats_blank.write_bytes(b"foo\n\nbar\n")
        f_pats_nl_only.write_bytes(b"\n")
        f_gz.write_bytes(gzip.compress(b"first\nneedle in gzip\nlast\n"))

        # Recursive tree fixture + symlink & filter tree
        rec_dir = tmp / "tree"
        (rec_dir / "sub" / "deep").mkdir(parents=True)
        (rec_dir / "top.txt").write_bytes(b"needle\n")
        (rec_dir / "sub" / "nested.txt").write_bytes(b"hay\nneedle\n")
        (rec_dir / "sub" / "other.txt").write_bytes(b"nothing\n")
        (rec_dir / "sub" / "deep" / "leaf.txt").write_bytes(b"deep needle line\n")

        flt_dir = tmp / "flt"
        (flt_dir / "sub" / "deep").mkdir(parents=True)
        (flt_dir / "skipme").mkdir()
        (flt_dir / "a.txt").write_bytes(b"hit\n")
        (flt_dir / "b.log").write_bytes(b"hit\n")
        (flt_dir / "sub" / "c.txt").write_bytes(b"hit\n")
        (flt_dir / "sub" / "deep" / "d.log").write_bytes(b"hit\n")
        (flt_dir / "skipme" / "e.txt").write_bytes(b"hit\n")

        sym_real = tmp / "sym_real"
        sym_real.mkdir()
        (sym_real / "target.txt").write_bytes(b"symhit\n")
        sym_dir = tmp / "sym_dir"
        sym_dir.mkdir()
        (sym_dir / "direct.txt").write_bytes(b"symhit\n")
        os.symlink(sym_real / "target.txt", sym_dir / "link_file.txt")
        os.symlink(sym_real, sym_dir / "link_sub")

        # Large >256 KB lines + many lines for SIMD fast-path & -n / -b accuracy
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
            + b"\n"
        )
        f_many = tmp / "many_lines.txt"
        many = []
        for i in range(7000):
            if i in (0, 2999, 5999, 6999):
                many.append(f"{i:05d} target marker line".encode())
            else:
                many.append(f"{i:05d} filler filler filler filler filler".encode())
        f_many.write_bytes(b"\n".join(many) + b"\n")

        # ------------------------------------------------------------------
        # SECTION 1: Core modes — BRE, -E, -F, -G (20 tests)
        # ------------------------------------------------------------------
        s1 = [
            ("001_basic_bre", ["foo"], b"foo\nbar\nfood\n"),
            ("002_explicit_G", ["-G", "f.*d"], b"foo\nfood\nfod\n"),
            ("003_long_basic_re", ["--basic-regexp", "ab*c"], b"ac\nabc\naxc\n"),
            ("004_ere_plus_group", ["-E", "f(o+)d"], b"foo\nfood\nfod\n"),
            ("005_ere_alt", ["-E", "foo|bar"], b"foo\nbar\nbaz\n"),
            ("006_ere_grouped_alt", ["-E", "(foo|bar)baz"], b"foobaz\nbarbaz\nbaz\n"),
            ("007_ere_interval", ["-E", "a{2,3}"], b"a\naa\naaa\naaaa\n"),
            ("008_ere_optional", ["-E", "colou?r"], b"color\ncolour\ncolouur\n"),
            ("009_ere_class_plus", ["-E", "[0-9]+"], b"abc\n123\nx45y\n"),
            ("010_ere_prefix_prefilter", ["-E", "ERROR worker-[0-9]+ timeout"], b"ERROR worker- timeout\nERROR worker-12 timeout\nINFO ok\nERROR worker-7 timeout\n"),
            ("011_ere_bol_prefilter", ["-E", "^ERROR [0-9]+"], b"x ERROR 12\nERROR 99\nERROR xx\n"),
            ("012_ere_multi_bol", ["-E", "^foo|^bar"], b"foo\nxfoo\nbar\nxbar\n"),
            ("013_bre_anchor_bol", ["^foo"], b"foo\nbarfoo\nfoo bar\n"),
            ("014_bre_anchor_eol", ["bar$"], b"bar\nbarx\nxbar\n"),
            ("015_bre_empty_line", ["^$"], b"a\n\nb\n"),
            ("016_bre_dot_star", ["ab*c"], b"ac\nabc\nabbbc\naxc\n"),
            ("017_bre_bracket_class", ["[a-c]"], b"a\nb\nc\nd\n"),
            ("018_bre_neg_class", ["[^a-c]"], b"a\nb\nd\nz\n"),
            ("019_bre_group", ["\\(foo\\)"], b"foo\nfoobar\nbar\n"),
            ("020_fixed_dot_meta", ["-F", ".*[]"], b".*[]\n.*\n[]\n"),
        ]
        for name, args, inp in s1:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 2: Modifiers — -i, -y, -v, -w, -x, mode overrides (18 tests)
        # ------------------------------------------------------------------
        s2 = [
            ("021_icase_lit", ["-i", "foo"], b"foo\nFOO\nFoO\nbar\n"),
            ("022_icase_y_alias", ["-y", "foo"], b"foo\nFOO\nbar\n"),
            ("023_icase_fixed_punct", ["-Fi", "a.c"], b"A.C\na.c\naXc\n"),
            ("024_icase_ere", ["-Ei", "err(or|no)"], b"ERROR\nErrno\nok\n"),
            ("025_icase_ere_multilit", ["-Ei", "ERROR|WARN|FATAL"], b"error\nwarn\nfatal\ninfo\n"),
            ("026_invert_lit", ["-v", "foo"], b"foo\nbar\nfood\n"),
            ("027_invert_ere", ["-Ev", "^[0-9]+$"], b"123\nabc\n456\n"),
            ("028_invert_fixed", ["-Fv", "a.b"], b"a.b\naxb\n"),
            ("029_word_lit", ["-w", "foo"], b"foo\nfoobar\nbar foo baz\nfoo_bar\nbar-foo\n_foo\nfoo_\n"),
            ("030_word_icase", ["-iw", "foo"], b"FOO\nfoobar\nbar foo\n"),
            ("031_word_ere", ["-Ew", "f[o]+"], b"foo\nfood\nbar fo!\n"),
            ("032_line_x_lit", ["-x", "foo"], b"foo\nfoo bar\nbar foo\n"),
            ("033_line_x_icase", ["-ix", "foo"], b"FOO\nfoo bar\nfoo\n"),
            ("034_line_x_fixed", ["-Fx", "a.c", str(f_special)], None),
            ("035_line_x_ere", ["-Ex", "a|ab"], b"ab\na\nb\n"),
            ("036_line_x_invert", ["-vx", "foo"], b"foo\nfoobar\n"),
            ("037_line_x_overrides_w", ["-xw", "foo bar"], b"foo bar\nfoo bar baz\n"),
            ("038_mode_last_wins_EFG", ["-E", "-F", "a|b"], b"a|b\na\nb\n"),
        ]
        for name, args, inp in s2:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 3: Output control — -c, -n, -b, -l, -L, -q, -h, -H, --null, --label (34 tests)
        # ------------------------------------------------------------------
        s3 = [
            ("039_count_basic", ["-c", "foo"], b"foo\nbar\nfoo\n"),
            ("040_count_icase", ["-ic", "foo", str(f_alpha)], None),
            ("041_count_invert", ["-cv", "foo"], b"foo\nbar\nFOO\n"),
            ("042_count_multi", ["-c", "foo", str(f_alpha), str(f_beta)], None),
            ("043_count_and_l", ["-c", "-l", "foo", str(f_alpha)], None),
            ("044_count_and_L", ["-c", "-L", "zzz", str(f_alpha)], None),
            ("045_line_num_lit", ["-n", "foo"], b"foo\nbar\nfoo\n"),
            ("046_line_num_icase", ["-in", "foo"], b"foo\nbar\nFOO\n"),
            ("047_line_num_invert", ["-nv", "foo"], b"foo\nbar\nFOO\n"),
            ("048_byte_off_lit", ["-b", "foo"], b"abc\nfoo\nbar\nfoo\n"),
            ("049_byte_off_icase", ["-ib", "foo"], b"abc\nFOO\nbar\nfoo\n"),
            ("050_byte_off_re_prefilter", ["-Eb", "ERROR [0-9]+"], b"ok\nERROR 42\nok\nERROR 99\n"),
            ("051_byte_off_re_multilit", ["-Eb", "ERROR|FATAL"], b"ok\nFATAL boom\nERROR x\n"),
            ("052_byte_off_invert", ["-bv", "foo"], b"foo\nbar\nbaz\n"),
            ("053_byte_off_and_lnum_H", ["-Hnb", "foo"], b"abc\nfoo\nxyz\nfoo\n"),
            ("054_byte_off_long", ["--byte-offset", "foo"], b"12345\nfoo\n"),
            ("055_byte_off_empty", ["-b", "foo"], b""),
            ("056_files_with_l", ["-l", "foo", str(f_alpha), str(f_none), str(f_beta)], None),
            ("057_files_without_L", ["-L", "foo", str(f_alpha), str(f_none), str(f_beta)], None),
            ("058_files_without_L_all_miss", ["-L", "zzz", str(f_alpha), str(f_none)], None),
            ("059_files_without_L_invert", ["-Lv", "foo", str(f_alpha), str(f_none)], None),
            ("060_stdin_l", ["-l", "foo"], b"foo\n"),
            ("061_stdin_L", ["-L", "foo"], b"bar\n"),
            ("062_stdin_H", ["-H", "foo"], b"foo\n"),
            ("063_stdin_dash", ["foo", "-"], b"foo\nbar\n"),
            ("064_stdin_dash_multi", ["foo", str(f_alpha), "-"], b"foo\n"),
            ("065_with_filename_H", ["-H", "foo", str(f_alpha)], None),
            ("066_no_filename_h", ["-h", "foo", str(f_alpha), str(f_beta)], None),
            ("067_H_then_h", ["-H", "-h", "foo", str(f_alpha), str(f_beta)], None),
            ("068_quiet_hit_and_miss", ["-q", "foo", str(f_alpha)], None),
            ("069_quiet_miss", ["-q", "zzz", str(f_alpha)], None),
            ("070_quiet_overrides_c_l", ["-q", "-c", "-l", "foo", str(f_alpha)], None),
            ("071_null_H", ["--null", "-H", "foo"], b"foo\n"),
            ("072_null_H_n_b", ["--null", "-H", "-n", "-b", "match", str(f_ctx)], None),
            ("073_null_l", ["--null", "-l", "foo", str(f_alpha), str(f_beta)], None),
            ("074_null_L", ["--null", "-L", "foo", str(f_alpha), str(f_none)], None),
            ("075_null_c_H", ["--null", "-c", "-H", "match", str(f_ctx)], None),
            ("076_label_eq_H", ["--label=MYIN", "-H", "foo"], b"foo\n"),
            ("077_label_sp_l", ["--label", "MYIN", "-l", "foo"], b"foo\n"),
            ("078_label_eq_L", ["--label=MYIN", "-L", "zzz"], b"foo\n"),
            ("079_label_dash_multi", ["--label=STDIN", "foo", str(f_alpha), "-"], b"foo\n"),
            ("080_line_buffered", ["--line-buffered", "-n", "foo"], b"a\nfoo\nb\nfoo\n"),
        ]
        for name, args, inp in s3:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 4: -o (--only-matching) exhaustive matrix (22 tests)
        # ------------------------------------------------------------------
        s4 = [
            ("081_o_lit", ["-o", "o", str(f_alpha)], None),
            ("082_o_num", ["-on", "o", str(f_alpha)], None),
            ("083_o_byte_num", ["-obn", "foo"], b"xx foo yy foo\nbar\nfoo\n"),
            ("084_o_H_null_b", ["--null", "-H", "-o", "-b", "foo"], b"xx foo yy foo\n"),
            ("085_o_ere", ["-oE", "[0-9]+"], b"a12b345c6\n"),
            ("086_o_icase", ["-oi", "foo"], b"FOO foo FoO\n"),
            ("087_o_word", ["-ow", "foo"], b"foobar foo bar-foo\n"),
            ("088_o_fixed", ["-oF", "a.c"], b"a.c aXc a.c\n"),
            ("089_o_line_x", ["-ox", "foo"], b"foo\nfoo bar\n"),
            ("090_o_invert", ["-vo", "a"], b"a\nb\nc\n"),
            ("091_o_empty_pat", ["-o", ""], b"abc\n"),
            ("092_o_empty_plus_pat", ["-o", "-e", "", "-e", "foo"], b"a\nfoo\n"),
            ("093_o_ere_star", ["-oE", "a*"], b"baab\n"),
            ("094_o_ere_leftmost_longest", ["-oE", "ab|abc"], b"abc\n"),
            ("095_o_multi_e_longest", ["-o", "-e", "a", "-e", "ab"], b"ab\n"),
            ("096_o_multi_e_order", ["-o", "-e", "ab", "-e", "a"], b"ab\n"),
            ("097_o_multi_e_overlap", ["-o", "-e", "ab", "-e", "bc"], b"abcabc\n"),
            ("098_o_bol_anchor", ["-o", "^foo"], b"foo foo\nbar foo\n"),
            ("099_o_multi_bol", ["-oE", "^foo|^bar"], b"foo foo\nbar bar\n"),
            ("100_o_max_count", ["-o", "-m", "1", "o"], b"foo\nfoo\n"),
            ("101_o_ctx_1", ["-o", "-C", "1", "match", str(f_ctx)], None),
            ("102_o_b_n_ctx_1", ["-o", "-b", "-n", "-C", "1", "hit"], b"1\nxx hit yy hit\n3\n4\n"),
        ]
        for name, args, inp in s4:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 5: -m (--max-count) matrix (14 tests)
        # ------------------------------------------------------------------
        s5 = [
            ("103_m_2", ["-m", "2", "foo", str(f_long)], None),
            ("104_m_attached", ["-m2", "foo", str(f_long)], None),
            ("105_m_long_eq", ["--max-count=2", "foo", str(f_long)], None),
            ("106_m_long_sp", ["--max-count", "2", "foo", str(f_long)], None),
            ("107_m_with_c", ["-c", "-m", "2", "foo", str(f_long)], None),
            ("108_m_invert", ["-m", "1", "-v", "foo"], b"foo\nbar\nbaz\n"),
            ("109_m_multi_file", ["-m", "1", "foo", str(f_long), str(f_alpha)], None),
            ("110_m_1_A_2", ["-m", "1", "-A", "2", "match", str(f_ctx)], None),
            ("111_m_2_A_2", ["-m", "2", "-A", "2", "match", str(f_ctx)], None),
            ("112_m_1_B_1_A_2", ["-m", "1", "-B", "1", "-A", "2", "match", str(f_ctx)], None),
            ("113_m_1_A_2_n_adj_hit", ["-m", "1", "-A", "2", "-n", "hit"], b"1\nhit1\nhit2\n4\n5\n"),
            ("114_m_1_A_2_nb_adj_hit", ["-m", "1", "-A", "2", "-n", "-b", "hit"], b"1\nhit1\nhit2\n4\n5\n"),
            ("115_m_1_A_2_o_adj_hit", ["-m", "1", "-A", "2", "-o", "hit"], b"1\nhit1\nhit2\n4\n5\n"),
            ("116_m_1_C_1_multi", ["-m", "1", "-C", "1", "match", str(f_ctx), str(f_ctx2)], None),
        ]
        for name, args, inp in s5:
            diff_case(name, args, inp=inp)

        # POSIX/GNU -m 0 tests (macOS BSD grep 2.6.0 has a bug on -m 0 printing all lines)
        u_m0 = run_cmd([exe, "-m", "0", "match", str(f_ctx)], env=clean_env)
        record("117_m_0_prints_nothing_exits_1", u_m0.returncode == 1 and u_m0.stdout == b"" and u_m0.stderr == b"", f"rc={u_m0.returncode} out={u_m0.stdout!r}")
        u_m0c = run_cmd([exe, "-m", "0", "-c", "match", str(f_ctx)], env=clean_env)
        record("118_m_0_c_zero_exits_1", u_m0c.returncode == 1 and u_m0c.stdout == b"0\n", f"rc={u_m0c.returncode} out={u_m0c.stdout!r}")
        u_m0q = run_cmd([exe, "-m", "0", "-q", "match", str(f_ctx)], env=clean_env)
        record("119_m_0_q_silent_exits_1", u_m0q.returncode == 1 and u_m0q.stdout == b"", f"rc={u_m0q.returncode} out={u_m0q.stdout!r}")

        # ------------------------------------------------------------------
        # SECTION 6: Context lines (-A, -B, -C, BSD -NUM, --after/before/context) (26 tests)
        # ------------------------------------------------------------------
        s6 = [
            ("120_A_1", ["-A", "1", "match", str(f_ctx)], None),
            ("121_B_1", ["-B", "1", "match", str(f_ctx)], None),
            ("122_C_1", ["-C", "1", "match", str(f_ctx)], None),
            ("123_C1_attached", ["-C1", "match", str(f_ctx)], None),
            ("124_A2_attached", ["-A2", "hit"], b"1\nhit\n3\n4\n5\n"),
            ("125_B2_attached", ["-B2", "hit"], b"1\n2\n3\nhit\n5\n"),
            ("126_long_after_eq", ["--after-context=1", "match", str(f_ctx)], None),
            ("127_long_after_sp", ["--after-context", "1", "match", str(f_ctx)], None),
            ("128_long_before_eq", ["--before-context=1", "match", str(f_ctx)], None),
            ("129_long_before_sp", ["--before-context", "1", "match", str(f_ctx)], None),
            ("130_long_context_eq", ["--context=1", "match", str(f_ctx)], None),
            ("131_bsd_num_2", ["-2", "match", str(f_ctx)], None),
            ("132_bsd_num_12", ["-12", "foo"], b"a\nfoo\nb\n"),
            ("133_bsd_2n_bundled", ["-2n", "hit"], b"1\n2\n3\nhit\n5\n6\n7\n"),
            ("134_bsd_n2_bundled", ["-n2", "hit"], b"1\n2\n3\nhit\n5\n6\n7\n"),
            ("135_bundled_nC1", ["-nC1", "hit"], b"1\n2\nhit\n4\n5\n"),
            ("136_ctx_1_n_b_H", ["-1", "-n", "-b", "-H", "match", str(f_ctx)], None),
            ("137_ctx_1_null_H_n", ["--null", "-H", "-C", "1", "-n", "match", str(f_ctx)], None),
            ("138_ctx_overlap_A1", ["-A", "1", "hit"], b"hit1\nhit2\n3\n4\nhit3\n"),
            ("139_ctx_overlap_B2", ["-B", "2", "hit"], b"1\nhit1\n3\nhit2\n"),
            ("140_ctx_adjacent_A1_B1", ["-A", "1", "-B", "1", "hit"], b"1\nhit1\n3\n4\nhit2\n"),
            ("141_ctx_gap1_A1_B1", ["-A", "1", "-B", "1", "hit"], b"1\nhit1\n3\n4\n5\nhit2\n"),
            ("142_ctx_C2_A1_order", ["-C", "2", "-A", "1", "hit"], b"1\n2\n3\nhit\n5\n6\n"),
            ("143_ctx_zero_A0_C0_0", ["-A", "0", "-B", "0", "hit"], b"1\nhit1\n3\nhit2\n"),
            ("144_ctx_0_shorthand", ["-0", "hit"], b"1\nhit1\n3\nhit2\n"),
            ("145_ctx_invert", ["-v", "-C", "1", "match", str(f_ctx)], None),
            ("146_ctx_multi_file_sep", ["-C", "1", "match", str(f_ctx), str(f_ctx2)], None),
            ("147_ctx_multi_file_miss_mid", ["-C", "1", "match", str(f_ctx), str(f_none), str(f_ctx2)], None),
            ("148_ctx_multi_file_miss_first", ["-A", "1", "match", str(f_none), str(f_ctx2)], None),
            ("149_ctx_with_c_l", ["-A", "1", "-c", "match", str(f_ctx)], None),
            ("150_ctx_with_l", ["-A", "1", "-l", "match", str(f_ctx)], None),
        ]
        for name, args, inp in s6:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 7: Multiple -e, -f, -f -, CRLF, empty patterns, -- (18 tests)
        # ------------------------------------------------------------------
        s7 = [
            ("151_combined_ivc", ["-ivc", "foo", str(f_alpha), str(f_beta)], None),
            ("152_combined_Fvc", ["-Fvc", "foo", str(f_alpha), str(f_beta)], None),
            ("153_combined_cH", ["-cH", "foo", str(f_alpha)], None),
            ("154_combined_e_attached", ["-nefoo", str(f_alpha)], None),
            ("155_multi_e", ["-e", "foo", "-e", "qux", str(f_alpha), str(f_beta)], None),
            ("156_multi_e_long", ["--regexp=foo", "--regexp", "qux", str(f_alpha), str(f_beta)], None),
            ("157_multi_e_fixed", ["-F", "-e", "a.c", "-e", "foo_bar", str(f_special)], None),
            ("158_multi_e_newline", ["-e", "foo\nbar"], b"foo\nbar\nbaz\n"),
            ("159_multi_e_trailing_nl", ["-e", "foo\n"], b"foo\nbar\n"),
            ("160_multi_e_empty_mid", ["-e", "foo\n\nbar"], b"a\nfoo\n"),
            ("161_pat_file_f", ["-f", str(f_pats), str(f_alpha), str(f_beta)], None),
            ("162_pat_file_long", ["--file=" + str(f_pats), str(f_alpha)], None),
            ("163_pat_file_attached", [f"-f{f_pats}", str(f_alpha)], None),
            ("164_pat_file_stdin", ["-f", "-", str(f_ctx)], b"match\n"),
            ("165_pat_file_empty", ["-f", str(f_pats_empty), str(f_alpha)], None),
            ("166_pat_file_empty_invert", ["-v", "-f", str(f_pats_empty), str(f_alpha)], None),
            ("167_pat_file_crlf", ["-f", str(f_pats_crlf)], b"foo\nfoo\r\nbar\nbar\r\n"),
            ("168_pat_file_blank_line", ["-f", str(f_pats_blank)], b"hello\nfoo\n"),
            ("169_pat_file_nl_only", ["-f", str(f_pats_nl_only)], b"a\nb\n"),
            ("170_e_plus_f_combined", ["-e", "bar", "-f", str(f_pats), str(f_alpha)], None),
            ("171_dashdash_pat", ["--", "-foo", str(f_dash)], None),
            ("172_dashdash_file", ["--", "foo", str(f_dashname)], None),
        ]
        for name, args, inp in s7:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 8: Recursive, -d, -D, symlinks, --include/--exclude/--exclude-dir (24 tests)
        # ------------------------------------------------------------------
        s8 = [
            ("173_recursive_r", ["-r", "needle", str(rec_dir)], True),
            ("174_recursive_rn", ["-rn", "needle", str(rec_dir)], True),
            ("175_recursive_rl", ["-rl", "needle", str(rec_dir)], True),
            ("176_recursive_rL", ["-rL", "needle", str(rec_dir)], True),
            ("177_recursive_rc", ["-rc", "needle", str(rec_dir)], True),
            ("178_recursive_rh", ["-rh", "needle", str(rec_dir)], True),
            ("179_recursive_R", ["-R", "needle", str(rec_dir)], True),
            ("180_recursive_single_file", ["-r", "foo", str(f_alpha)], False),
            ("181_dir_d_skip", ["-d", "skip", "needle", str(rec_dir)], False),
            ("182_dir_d_recurse", ["-d", "recurse", "needle", str(rec_dir)], True),
            ("183_dir_d_recurse_single", ["-d", "recurse", "foo", str(f_alpha)], False),
            ("184_dir_d_read_err", ["-d", "read", "needle", str(rec_dir)], False),
            ("185_dir_long_skip", ["--directories=skip", "needle", str(rec_dir)], False),
            ("186_dir_r_then_d_skip", ["-r", "-d", "skip", "needle", str(rec_dir)], False),
            ("187_dir_d_skip_then_r", ["-d", "skip", "-r", "needle", str(rec_dir)], True),
            ("188_devices_skip", ["-D", "skip", "foo", str(f_alpha)], False),
            ("189_sym_r_no_follow", ["-r", "symhit", str(sym_dir)], True),
            ("190_sym_R_no_follow", ["-R", "symhit", str(sym_dir)], True),
            ("191_sym_r_S_follow", ["-r", "-S", "symhit", str(sym_dir)], True),
            ("192_sym_R_p_no_follow", ["-R", "-p", "symhit", str(sym_dir)], True),
            ("193_include_glob", ["-r", "--include=*.txt", "hit", str(flt_dir)], True),
            ("194_exclude_glob", ["-r", "--exclude=*.log", "hit", str(flt_dir)], True),
            ("195_exclude_dir", ["-r", "--exclude-dir=skipme", "hit", str(flt_dir)], True),
            ("196_inc_then_exc_order", ["-r", "--include=*.txt", "--exclude=a.txt", "hit", str(flt_dir)], True),
            ("197_exc_then_inc_order", ["-r", "--exclude=*", "--include=*.txt", "hit", str(flt_dir)], True),
            ("198_include_path_slash", ["-r", "--include=*/sub/*", "hit", str(flt_dir)], True),
            ("199_include_basename", ["-r", "--include=c.txt", "hit", str(flt_dir)], True),
            ("200_include_without_r", ["--include=*.log", "hit", str(flt_dir / "a.txt")], False),
            ("201_exclude_without_r", ["--exclude=*.txt", "hit", str(flt_dir / "a.txt")], False),
            ("202_exclude_dir_root", ["-r", "--exclude-dir=flt", "hit", str(flt_dir)], True),
        ]
        for name, args, sort_o in s8:
            diff_case(name, args, sort_out=sort_o)
        # Relative path --exclude-dir with slash
        diff_case("203_exclude_dir_rel_slash", ["-r", "--exclude-dir=flt/sub", "hit", "flt"], sort_out=True, cwd=str(tmp))

        # ------------------------------------------------------------------
        # SECTION 9: Binary files (22 tests)
        # ------------------------------------------------------------------
        s9 = [
            ("204_bin_default_hit", ["NEEDLE", str(f_bin)], None),
            ("205_bin_default_miss", ["NEEDLE", str(f_bin_miss)], None),
            ("206_bin_hit_before_nul", ["NEEDLE", str(f_bin_early)], None),
            ("207_bin_nul_at_32767", ["NEEDLE", str(f_bin_32767)], None),
            ("208_bin_nul_at_32768", ["NEEDLE", str(f_bin_32768)], None),
            ("209_bin_hi_bytes_no_nul", ["NEEDLE", str(f_bin_hi)], None),
            ("210_bin_text_a", ["-a", "NEEDLE", str(f_bin)], None),
            ("211_bin_text_long", ["--binary-files=text", "NEEDLE", str(f_bin)], None),
            ("212_bin_without_match_I", ["-I", "NEEDLE", str(f_bin)], None),
            ("213_bin_without_match_long", ["--binary-files=without-match", "NEEDLE", str(f_bin)], None),
            ("214_bin_explicit_binary", ["--binary-files=binary", "NEEDLE", str(f_bin)], None),
            ("215_bin_U_flag", ["-U", "NEEDLE", str(f_bin)], None),
            ("216_bin_c_lit", ["-Fc", "NEEDLE", str(f_bin)], None),
            ("217_bin_c_ci", ["-Fic", "needle", str(f_bin)], None),
            ("218_bin_c_miss", ["-c", "NEEDLE", str(f_bin_miss)], None),
            ("219_bin_l", ["-l", "NEEDLE", str(f_bin)], None),
            ("220_bin_L_hit", ["-L", "NEEDLE", str(f_bin)], None),
            ("221_bin_L_miss", ["-L", "NEEDLE", str(f_bin_miss)], None),
            ("222_bin_q", ["-q", "NEEDLE", str(f_bin)], None),
            ("223_bin_o", ["-o", "NEEDLE", str(f_bin)], None),
            ("224_bin_v", ["-v", "NEEDLE", str(f_bin)], None),
            ("225_bin_H_h", ["-h", "NEEDLE", str(f_bin)], None),
            ("226_bin_I_c_L_v_q", ["-I", "-c", "NEEDLE", str(f_bin)], None),
            ("227_bin_I_L", ["-I", "-L", "NEEDLE", str(f_bin)], None),
            ("228_bin_stdin", ["NEEDLE"], b"a\x00b\nNEEDLE\n"),
            ("229_bin_stdin_label", ["--label=BININ", "NEEDLE"], b"a\x00b\nNEEDLE\n"),
        ]
        for name, args, inp in s9:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 10: Null-data (-z / --null-data) (18 tests)
        # ------------------------------------------------------------------
        s10 = [
            ("230_z_basic", ["-z", "foo"], b"a\nfoo\x00bar\x00foo2\x00"),
            ("231_z_long", ["--null-data", "foo"], b"bar\x00foo\x00"),
            ("232_z_no_trailing_nul", ["-z", "foo"], b"bar\x00foo"),
            ("233_z_empty", ["-z", "foo"], b""),
            ("234_z_c", ["-z", "-c", "foo"], b"foo\x00bar\x00foo2\x00"),
            ("235_z_c_empty", ["-z", "-c", "foo"], b""),
            ("236_z_n", ["-z", "-n", "foo"], b"bar\x00foo\x00"),
            ("237_z_b", ["-z", "-b", "foo"], b"bar\x00foo\x00"),
            ("238_z_v", ["-z", "-v", "foo"], b"foo\x00bar\x00"),
            ("239_z_o", ["-z", "-o", "foo"], b"xx foo yy foo\x00"),
            ("240_z_o_b_n", ["-z", "-o", "-b", "-n", "foo"], b"bar\x00xx foo yy foo\x00"),
            ("241_z_C_1", ["-z", "-C", "1", "foo"], b"a\x00foo\x00b\x00"),
            ("242_z_A_1_non_adj", ["-z", "-A", "1", "hit"], b"hit1\x002\x003\x00hit2\x00"),
            ("243_z_H", ["-z", "-H", "foo"], b"bar\x00foo\x00"),
            ("244_z_H_null", ["-z", "-H", "--null", "foo"], b"bar\x00foo\x00"),
            ("245_z_l", ["-z", "-l", "foo", str(f_alpha)], None),
            ("246_z_l_null", ["-z", "-l", "--null", "foo", str(f_alpha)], None),
            ("247_z_bol_embedded_nl", ["-z", "^foo"], b"a\nfoo\x00bar\x00"),
        ]
        for name, args, inp in s10:
            diff_case(name, args, inp=inp)

        # ------------------------------------------------------------------
        # SECTION 11: Color (--color / --colour / GREP_COLOR) (14 tests)
        # ------------------------------------------------------------------
        s11 = [
            ("248_color_always", ["--color=always", "foo"], b"xx foo yy foo\n", None),
            ("249_colour_always", ["--colour=always", "foo"], b"xx foo yy foo\n", None),
            ("250_color_never", ["--color=never", "foo"], b"xx foo yy foo\n", None),
            ("251_color_auto_pipe", ["--color=auto", "foo"], b"xx foo yy foo\n", None),
            ("252_color_bare_pipe", ["--color", "foo"], b"xx foo yy foo\n", None),
            ("253_color_GREP_COLOR", ["--color=always", "foo"], b"xx foo\n", {**clean_env, "GREP_COLOR": "32"}),
            ("254_color_o", ["--color=always", "-o", "foo"], b"xx foo yy foo\n", None),
            ("255_color_o_b_n", ["--color=always", "-o", "-b", "-n", "foo"], b"xx foo yy foo\n", None),
            ("256_color_C_1", ["--color=always", "-C", "1", "foo"], b"a\nxx foo yy\nb\n", None),
            ("257_color_v", ["--color=always", "-v", "foo"], b"foo\nbar\n", None),
            ("258_color_Fi", ["--color=always", "-Fi", "foo"], b"xx FOO yy FoO\n", None),
            ("259_color_w", ["--color=always", "-w", "foo"], b"foobar foo barfoo\n", None),
            ("260_color_empty_pat", ["--color=always", ""], b"abc\n", None),
            ("261_color_star_re", ["--color=always", "-E", "a*"], b"baab\n", None),
            ("262_color_multi_e", ["--color=always", "-e", "a", "-e", "ab"], b"ab\n", None),
            ("263_color_m1_A2_adj", ["--color=always", "-m", "1", "-A", "2", "hit"], b"1\nhit1\nhit2\n4\n5\n", None),
            ("264_color_z_C1", ["--color=always", "-z", "-C", "1", "foo"], b"a\x00xx foo yy\x00b\x00", None),
        ]
        for name, args, inp, env in s11:
            diff_case(name, args, inp=inp, env=env)

        # ------------------------------------------------------------------
        # SECTION 12: argv[0] Personalities (egrep, fgrep, rgrep, zgrep) & -Z (10 tests)
        # ------------------------------------------------------------------
        pdir = tmp / "personalities"
        pdir.mkdir()
        egrep_ug = pdir / "egrep"
        fgrep_ug = pdir / "fgrep"
        rgrep_ug = pdir / "rgrep"
        zgrep_ug = pdir / "zgrep"
        os.symlink(exe, egrep_ug)
        os.symlink(exe, fgrep_ug)
        os.symlink(exe, rgrep_ug)
        os.symlink(exe, zgrep_ug)

        diff_case("265_pers_egrep_alt", ["foo|bar"], inp=b"foo\nbar\nbaz\n", ref_bin=EGREP, test_bin=str(egrep_ug))
        diff_case("266_pers_egrep_plus", ["f(o+)d"], inp=b"foo\nfood\nfod\n", ref_bin=EGREP, test_bin=str(egrep_ug))
        diff_case("267_pers_egrep_override_F", ["-F", "a|b"], inp=b"a|b\na\nb\n", ref_bin=EGREP, test_bin=str(egrep_ug))
        diff_case("268_pers_fgrep_dot", ["a.b"], inp=b"a.b\naxb\n", ref_bin=FGREP, test_bin=str(fgrep_ug))
        diff_case("269_pers_fgrep_meta", [".*[]"], inp=b".*[]\n.*\n", ref_bin=FGREP, test_bin=str(fgrep_ug))
        diff_case("270_pers_fgrep_override_E", ["-E", "a|b"], inp=b"a|b\na\n", ref_bin=FGREP, test_bin=str(fgrep_ug))
        diff_case("271_Z_decompress_gz", ["-Z", "needle", str(f_gz)])
        diff_case("272_Z_decompress_plain", ["-Z", "foo", str(f_alpha)])
        # rgrep personality (recursively walks dir without -r)
        g_rg = run_cmd([GREP, "-r", "needle", str(rec_dir)], env=clean_env)
        u_rg = run_cmd([str(rgrep_ug), "needle", str(rec_dir)], env=clean_env)
        record(
            "273_pers_rgrep_dir",
            g_rg.returncode == u_rg.returncode
            and sorted(g_rg.stdout.splitlines()) == sorted(u_rg.stdout.splitlines()),
            f"g={g_rg.stdout!r} u={u_rg.stdout!r}",
        )
        # zgrep personality
        g_zg = run_cmd([GREP, "-Z", "needle", str(f_gz)], env=clean_env)
        u_zg = run_cmd([str(zgrep_ug), "needle", str(f_gz)], env=clean_env)
        record(
            "274_pers_zgrep_gz",
            g_zg.returncode == u_zg.returncode and g_zg.stdout == u_zg.stdout,
            f"g={g_zg.stdout!r} u={u_zg.stdout!r}",
        )

        # ------------------------------------------------------------------
        # SECTION 13: Edge cases, large lines, & exit codes (0/1/2) (34 tests)
        # ------------------------------------------------------------------
        s13 = [
            ("275_empty_file_basic", ["x", str(f_empty)], None),
            ("276_empty_file_c", ["-c", "x", str(f_empty)], None),
            ("277_empty_file_L", ["-L", "x", str(f_empty)], None),
            ("278_empty_file_v", ["-v", "x", str(f_empty)], None),
            ("279_empty_pat_bre", [""], b"a\nb\n\n"),
            ("280_empty_pat_fixed", ["-F", ""], b"a\nb\n"),
            ("281_empty_pat_invert", ["-v", ""], b"a\nb\n"),
            ("282_empty_pat_word", ["-w", ""], b"foo\n\n"),
            ("283_empty_pat_x_w", ["-xw", ""], b"a\n\nb\n"),
            ("284_no_trailing_nl_miss", ["foo", str(f_no_nl)], None),
            ("285_no_trailing_nl_hit", ["foo", str(f_no_nl_hit)], None),
            ("286_crlf_match", ["foo", str(f_crlf)], None),
            ("287_crlf_line_x", ["-x", "foo", str(f_crlf)], None),
            ("288_space_filename", ["foo", str(f_space)], None),
            ("289_large_line_cs_c", ["-Fc", "NEEDLE", str(f_large)], None),
            ("290_large_line_ci_c", ["-Fic", "needle", str(f_large)], None),
            ("291_large_line_cs_n", ["-n", "NEEDLE", str(f_large)], None),
            ("292_large_line_ci_n", ["-in", "needle", str(f_large)], None),
            ("293_large_line_cs_b", ["-b", "NEEDLE", str(f_large)], None),
            ("294_many_lines_n_lit", ["-n", "target", str(f_many)], None),
            ("295_many_lines_n_ci", ["-in", "TARGET", str(f_many)], None),
            ("296_many_lines_n_re", ["-En", "target [a-z]+", str(f_many)], None),
            ("297_many_lines_b_lit", ["-b", "target", str(f_many)], None),
            # Error cases (exit 2)
            ("298_err_missing_file", ["foo", str(tmp / "does_not_exist.txt")], None),
            ("299_err_missing_continues", ["foo", str(tmp / "does_not_exist.txt"), str(f_alpha)], None),
            ("300_err_missing_silent", ["-s", "foo", str(tmp / "does_not_exist.txt")], None),
            ("301_err_q_missing_then_hit", ["-q", "foo", str(tmp / "does_not_exist.txt"), str(f_alpha)], None),
            ("302_err_q_hit_then_missing", ["-q", "foo", str(f_alpha), str(tmp / "does_not_exist.txt")], None),
            ("303_err_q_missing_then_miss", ["-q", "zzz", str(tmp / "does_not_exist.txt"), str(f_none)], None),
            ("304_err_dir_without_r", ["foo", str(rec_dir)], None),
            ("305_err_bad_bre", ["[", str(f_alpha)], None),
            ("306_err_bad_ere", ["-E", "(", str(f_alpha)], None),
            ("307_err_bad_short_flag", ["-Q", "foo"], b"foo\n"),
            ("308_err_bad_long_flag", ["--not-a-flag", "foo"], b"foo\n"),
            ("309_err_missing_e_arg", ["-e"], None),
            ("310_err_missing_m_arg", ["-m"], None),
            ("311_err_bad_color", ["--color=bogus", "foo"], b"foo\n"),
            ("312_err_bad_binfiles", ["--binary-files=bogus", "foo"], b"foo\n"),
            ("313_err_bad_dirs", ["-d", "bogus", "foo"], b"foo\n"),
            ("314_err_bad_C_arg", ["-C", "match", str(f_ctx)], None),
            ("315_err_help_rc2", ["--help"], None),
        ]
        for name, args, inp in s13:
            diff_case(name, args, inp=inp)

        # -V / --version exits 0 and prints version string
        u_v = run_cmd([exe, "-V"], env=clean_env)
        u_vv = run_cmd([exe, "--version"], env=clean_env)
        record("316_version_V", u_v.returncode == 0 and len(u_v.stdout) > 0 and u_v.stderr == b"")
        record("317_version_long", u_vv.returncode == 0 and u_vv.stdout == u_v.stdout and u_vv.stderr == b"")
        # POSIX/GNU -ow after non-word intermediate match (macOS BSD grep 2.6.0 stops early on "foo foobar bar-foo")
        u_ow = run_cmd([exe, "-ow", "foo"], input_bytes=b"foo foobar bar-foo\n", env=clean_env)
        record("318_o_word_mid_nonword", u_ow.returncode == 0 and u_ow.stdout == b"foo\nfoo\n", f"rc={u_ow.returncode} out={u_ow.stdout!r}")

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte stdout & exit code vs /usr/bin/grep)")
        if failed:
            return 1

        if not run_bench:
            return 0

        # -------------------------------------------------------------------
        # Benchmarks: 50+ MB generated log corpus + 200-file recursive tree
        # -------------------------------------------------------------------
        corpus = tmp / f"corpus_{bench_mb}mb.log"
        filler = (
            b"2026-04-12T12:00:00Z INFO  worker-042 request_id=9f8e7d6c5b4a latency_ms=14 status=200\n"
            b"2026-04-12T12:00:01Z DEBUG worker-017 cache_hit=true region=us-east-1 bytes=4096 ok\n"
            b"2026-04-12T12:00:02Z INFO  worker-003 queue_depth=12 throughput=98210 req_per_sec\n"
            b"2026-04-12T12:00:03Z TRACE worker-088 retry=0 upstream=db-primary-02 elapsed_ms=19\n"
        )
        hit_err = b"2026-04-12T12:00:04Z ERROR worker-409 timeout_exceeded code=504 critical_alert\n"
        hit_warn = b"2026-04-12T12:00:05Z WARN  worker-111 slow_query code=503 retry_scheduled_now\n"
        # 2 hits every 402 lines (~33.6 KB per block)
        block = filler * 50 + hit_err + filler * 50 + hit_warn
        nblocks = max(1, int((bench_mb * 1024 * 1024) // len(block)))
        with open(corpus, "wb") as f:
            for _ in range(nblocks):
                f.write(block)
        corpus_mb = corpus.stat().st_size / (1024 * 1024)

        # Multi-file directory tree for -r benchmark (200 files across 20 dirs, ~10 MB total)
        tree_bench = tmp / "bench_tree"
        tree_chunk = filler * 150  # ~50 KB per file
        for d in range(20):
            dp = tree_bench / f"pkg_{d:02d}"
            dp.mkdir(parents=True)
            for j in range(10):
                fp = dp / f"mod_{j:03d}.log"
                if (d * 10 + j) % 10 == 0:
                    fp.write_bytes(tree_chunk + hit_err)
                else:
                    fp.write_bytes(tree_chunk)

        rg_path = shutil.which("rg")

        def bench(cmd: list[str], reps: int = 5) -> float:
            subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=clean_env)
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=clean_env)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        def verify_bench_parity(label: str, g_args: list[str], sort_lines: bool = False) -> None:
            g = run_cmd([GREP, *g_args], env=clean_env)
            u = run_cmd([exe, *g_args], env=clean_env)
            g_out = b"\n".join(sorted(g.stdout.splitlines())) if sort_lines else g.stdout
            u_out = b"\n".join(sorted(u.stdout.splitlines())) if sort_lines else u.stdout
            if g.returncode != u.returncode or g_out != u_out:
                raise RuntimeError(
                    f"Benchmark parity mismatch on {label}: grep rc={g.returncode} len={len(g_out)} vs ultra rc={u.returncode} len={len(u_out)}"
                )

        print(f"\n--- BENCHMARKS ({corpus_mb:.1f} MB corpus + 200-file/10 MB -r tree, parity verified on every case) ---")
        header = f"{'workload':<26} {'grep (ms)':>10} {'ultragrep':>10} {'vs grep':>9}"
        if rg_path:
            header += f" {'rg (ms)':>10} {'vs rg':>8}"
        print(header)
        print("-" * len(header))

        workloads: list[tuple[str, list[str], list[str], bool]] = [
            ("lit_cs (-F)", ["-F", "critical_alert", str(corpus)], ["-F", "--no-ignore", "critical_alert", str(corpus)], False),
            ("lit_cs_count (-Fc)", ["-Fc", "critical_alert", str(corpus)], ["-Fc", "--no-ignore", "critical_alert", str(corpus)], False),
            ("lit_cs_lnum (-Fn)", ["-Fn", "critical_alert", str(corpus)], ["-Fn", "--no-ignore", "critical_alert", str(corpus)], False),
            ("lit_ci (-Fi)", ["-Fi", "CRITICAL_ALERT", str(corpus)], ["-Fi", "--no-ignore", "CRITICAL_ALERT", str(corpus)], False),
            ("re_prefilter (-E)", ["-E", "ERROR worker-[0-9]+ timeout", str(corpus)], ["--no-ignore", "ERROR worker-[0-9]+ timeout", str(corpus)], False),
            ("re_grouped_alt (-E)", ["-E", "code=(504|503)", str(corpus)], ["--no-ignore", "code=(504|503)", str(corpus)], False),
            ("re_alt_lines (E|W|F)", ["-E", "ERROR|WARN|FATAL", str(corpus)], ["--no-ignore", "ERROR|WARN|FATAL", str(corpus)], False),
            ("re_alt_rare (-E)", ["-E", "critical_alert|504_rare", str(corpus)], ["--no-ignore", "critical_alert|504_rare", str(corpus)], False),
            ("recursive (-r)", ["-r", "critical_alert", str(tree_bench)], ["--no-ignore", "critical_alert", str(tree_bench)], True),
            ("recursive (-rl)", ["-rl", "critical_alert", str(tree_bench)], ["-l", "--no-ignore", "critical_alert", str(tree_bench)], True),
        ]

        for label, g_args, rg_args, sort_lines in workloads:
            verify_bench_parity(label, g_args, sort_lines=sort_lines)
            tg = bench([GREP, *g_args])
            tu = bench([exe, *g_args])
            row = f"{label:<26} {tg:10.2f} {tu:10.2f} {tg / tu:8.2f}x"
            if rg_path:
                trg = bench([rg_path, *rg_args])
                row += f" {trg:10.2f} {trg / tu:7.2f}x"
            print(row)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
