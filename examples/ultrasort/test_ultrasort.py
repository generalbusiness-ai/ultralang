#!/usr/bin/env python3
"""Comprehensive 180+ differential torture suite + 200k-line 5-run median benchmark
comparing examples/ultrasort byte-for-byte against LC_ALL=C /usr/bin/sort."""

import os
import random
import statistics
import subprocess
import sys
import tempfile
import time

REF_SORT = "/usr/bin/sort"
ULTRASORT = sys.argv[1] if len(sys.argv) > 1 else "/tmp/ultrasort"
C_ENV = dict(os.environ, LC_ALL="C")


def run_cmd(exe, args, stdin_bytes=b""):
    return subprocess.run(
        [exe] + args,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=C_ENV,
    )


def b(s):
    return s.encode("latin1") if isinstance(s, str) else s


# Build deterministic fuzz datasets
def make_fuzz_cases():
    rng = random.Random(2025045)
    out = []

    # 1. Fuzz general lex / -r / -f / -b / -d / -i / -u / -s
    alphabet = "abcABC012 \t-_!.[]"
    lines = [
        "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 14))) + "\n"
        for _ in range(150)
    ]
    data = "".join(lines)
    for flags in [[], ["-r"], ["-f"], ["-b"], ["-d"], ["-i"], ["-df"], ["-bi"], ["-dfi"], ["-bdfir"], ["-fu"], ["-ru"], ["-fs"], ["-frs"], ["-du"], ["-iu"]]:
        out.append((f"fuzz_text_{'_'.join(flags) or 'lex'}", flags, data))

    # 2. Fuzz numeric -n
    nums = []
    for _ in range(150):
        kind = rng.randint(0, 5)
        if kind == 0:
            nums.append(f"{rng.randint(-1000, 1000)} tag{rng.randint(0,9)}\n")
        elif kind == 1:
            nums.append(f"{rng.choice(['', '-', '  ', '\\t'])}{rng.randint(0,50)}.{rng.randint(0,999):03d}\n")
        elif kind == 2:
            nums.append(f"{rng.choice(['', '-'])}0000000000000{rng.randint(0,99)}\n")
        elif kind == 3:
            nums.append(f"{rng.choice(['', '-'])}{rng.randint(10**22, 10**25)}\n")
        elif kind == 4:
            nums.append(rng.choice(["0\n", "-0\n", "0.0\n", "-0.0\n", "+5\n", "foo\n", "bar\n", ".5\n", "-.5\n"]))
        else:
            nums.append(f"  {rng.randint(-5, 5)}.{rng.randint(0, 9)}\n")
    ndata = "".join(nums)
    for flags in [["-n"], ["-nr"], ["-nu"], ["-nru"], ["-ns"], ["-nrs"]]:
        out.append((f"fuzz_num_{'_'.join(flags)}", flags, ndata))

    # 3. Fuzz multi-key CSV
    csv_lines = []
    for i in range(150):
        c1 = rng.choice(["alpha", "Alpha", "beta", "BETA", "gamma", "a-b", "a b"])
        c2 = str(rng.randint(-20, 20))
        c3 = rng.choice(["100", "1K", "2k", "5M", "-1K", "0", "foo"])
        c4 = rng.choice(["JAN", "feb", "MAR", "dec", "xxx"])
        csv_lines.append(f"{c1},{c2},{c3},{c4},{i}\n")
    cdata = "".join(csv_lines)
    for name, flags in [
        ("fuzz_csv_k2n_k1r", ["-t,", "-k2,2n", "-k1,1r"]),
        ("fuzz_csv_k1f_k2nr", ["-t,", "-k1,1f", "-k2,2nr"]),
        ("fuzz_csv_k3h_k4M", ["-t,", "-k3,3h", "-k4,4M"]),
        ("fuzz_csv_k4M_k2n_u", ["-t,", "-k4,4M", "-k2,2n", "-u"]),
        ("fuzz_csv_k1d_k2n_s", ["-t,", "-k1,1d", "-k2,2n", "-s"]),
    ]:
        out.append((name, flags, cdata))

    return out


GNULIB_V_LINES = "\n".join([
    "", ".", "..", "...", "....", ".....", ".0", ".9", ".A", ".Z", ".a~", ".a", ".b~", ".b", ".b#",
    ".z", ".zz~", ".zz", ".zz.~1~", ".zz.0", "..0", "..1", "..a", "..+", "...1", "...a", "...+", "....1",
    "0", "9", "A", "Z", "a~", "a~~", "a~1", "a~~1", "a~a", "a", "a.", "a..", "a...", "a....",
    "a.1", "a..1", "a...1", "a.a", "a..a", "a...a", "a.a.", "a.a..", "a.a..b", "a.a..+", "a.a.+",
    "a.b~", "a.b", "a.b1", "a.b2", "a.b10", "a.bc~", "a.bc", "a+", "a.+", "a01", "a001", "a1",
    "a01.b", "a1.b", "a01.1", "a1.1", "b~", "b", "#.b#",
    "sort-1.022.tgz", "sort-1.23.tgz", "sort-1.23.1.tgz", "sort-1.024.tgz",
    "sort-1.024.003.", "sort-1.024.003.tgz", "sort-1.024.07.tgz", "sort-1.024.009.tgz",
    "gcc-c++-10.fc9.tar.gz", "gcc-c++-10.fc9.tar.gz.~1~", "gcc-c++-10.fc9.tar.gz.~2~",
    "gcc-c++-10.8.12-0.7rc2.fc9.tar.bz2", "glibc-common-11b.ebuild", "glibc-common-11-0.6rc2.ebuild",
]) + "\n"

GEN_NUM_LINES = "\n".join([
    "", "foo", "bar", "+", "-", ".", "\x0b3", "\x0c2", "\x0d1",
    "nan", "NaN", "-nan", "+nan", "nan(1)", "nanfoo",
    "-1e5000", "-1e400", "-1e309", "-inf", "-INF", "-infinity",
    "-1.7976931348623157e308", "-1e308", "-1e100", "-2.5E+3", "-10", "-5", "-0x1p2", "-1.5", "-0.5",
    "-1e-5", "-1e-100", "-1e-308", "-1e-320", "-5e-324",
    "-1e-325", "-1e-400", "-0", "-0.0", "0", "0.0", "+0", ".0", "0x0", "0xzz", "1e-400", "1e-325",
    "5e-324", "1e-320", "1e-308", "1e-100", "1e-5", "0x1p-1", "0.5", "1.5", "0x1.8p1", "2", "0x2", "+5",
    "10", "0x10", "0x1p4", "1e100", "1e308", "1.7976931348623157e308",
    "inf", "INF", "infinity", "1e309", "1e400", "1e5000",
]) + "\n"

HUMAN_LINES = (
    "100\n1K\n1k\n12345K\n1M\n2M\n1G\n1T\n1P\n1E\n1Z\n1Y\n"
    "0\n-0\n-1K\n-1M\n-100\n-500\n500\nfoo\n1.5K\n1.05K\n"
    "1Ki\n1kB\n1m\n1g\n0K\n-0K\n0M\n-1.5M\n-1000K\n-2K\n"
    "-1.5K\n-.5K\n-0.5K\n-0.0K\n0.0K\n.5K\n0.5K\n001K\n1.0K\n"
    "1.000\n1\n+1K\n+2M\n1 K\n1B\n1b\n1R\n1Q\n"
)

MONTH_LINES = (
    "DEC\njan\nFeb\nMAR\n  apr\nMay\njune\njuly\nAug\nsep\nOCT\nnov\n"
    "foo\nbar\n\nJANX\nJA\nJanuary\nJAN\n\tdecember\n"
)

CASES = [
    # --- Basic & structural ---
    ("empty", [], ""),
    ("single", [], "hello\n"),
    ("single_empty_line", [], "\n"),
    ("multi_empty_lines", [], "\n\n\n"),
    ("no_trailing_nl", [], "b\na\nc"),
    ("single_no_trailing_nl", [], "x"),
    ("basic_lex", [], "banana\napple\ncherry\ndate\n"),
    ("reverse", ["-r"], "banana\napple\ncherry\ndate\n"),
    ("unique", ["-u"], "b\na\nb\nc\na\na\n"),
    ("rev_uniq", ["-ru"], "b\na\nb\nc\na\n"),
    ("stable_lex", ["-s"], "b\na\nb\nc\na\n"),
    ("nul_inside_lines", [], "a\x00b\na\x00a\na\n\x00\na\x00\x00\x00\x00x\na\x00\x00\x00\x00a\n"),
    ("binary_bytes", [], "".join(chr(c) + "\n" for c in [255, 128, 127, 1, 0, 32, 65, 97, 200, 129])),
    ("shared_prefixes", [], "aaaa1\naaaa3\naaaa2\naaaa0\naaaa10\naaab\naaaa\n"),
    ("long_lines", [], ("x" * 200 + "b\n") + ("x" * 200 + "a\n") + ("x" * 200 + "c\n")),
    ("all_equal", [], "same\n" * 50),
    ("already_sorted", [], "".join(f"line_{i:04d}\n" for i in range(200))),
    ("reverse_sorted", [], "".join(f"line_{i:04d}\n" for i in range(200, 0, -1))),
    ("long_opts_ru", ["--reverse", "--unique"], "b\na\nc\nb\n"),
    ("tuning_flags_ST", ["-S", "10M", "-T", "/tmp", "--mergesort", "--parallel=2", "--mmap"], "c\na\nb\n"),

    # --- Text modifiers: -f, -b, -d, -i and combinations ---
    ("fold_basic", ["-f"], "Banana\napple\nCherry\nAPRICOT\n"),
    ("fold_punct_uppercase", ["-f"], "a\nA\nb\nB\n_\n[\n]\n`\n^\nZ\nz\n"),
    ("fold_uniq", ["-fu"], "apple\nAPPLE\nApple\nbanana\n"),
    ("fold_rev_uniq", ["-fru"], "b\nB\na\nA\n"),
    ("fold_stable", ["-fs"], "b\nB\na\nA\n"),
    ("fold_rev_stable", ["-frs"], "b\nB\na\nA\n"),
    ("fold_rev_tiebreak", ["-fr"], "b\nB\na\nA\n"),
    ("blanks_basic", ["-b"], "  b\na\n\tc\n   a\n"),
    ("blanks_empty_lines", ["-b"], "   \n \n\n a\na\n"),
    ("blanks_nonblank_ws", ["-b"], "\x0ba\n\x0ca\n\ra\n a\na\n"),
    ("blanks_uniq", ["-bu"], "  a\na\n a\n"),
    ("dict_basic", ["-d"], "a-b\nab\na b\na_b\na!b\nA-B\n1-2\n12\n"),
    ("dict_chars", ["-d"], "".join(chr(c) + "\n" for c in [9, 11, 12, 13, 32, 33, 48, 65, 95, 97])),
    ("dict_uniq", ["-du"], "a-b\nab\na_b\n"),
    ("dict_fold", ["-df"], "a-b\nA_B\na b\nab\n"),
    ("ignore_nonprint", ["-i"], "a\x01b\nab\na\x7fb\na\x1fb\na b\na\tb\na\x80b\na\xffb\na~b\n"),
    ("ignore_nonprint_uniq", ["-iu"], "a\x01b\nab\na\x7fb\n"),
    ("blanks_ignore", ["-bi"], "  \x01a\n\x01  a\n  b\na\n"),
    ("dict_fold_ignore", ["-dfi"], "a-b\nA\x01B\na b\nab\n"),
    ("dict_ignore_tab", ["-di"], "a\tb\na b\nab\n"),
    ("long_opt_dict_ignore", ["--dictionary-order", "--ignore-nonprinting", "--ignore-case"], "a-b\nA\x01B\na b\nab\n"),

    # --- Numeric -n ---
    ("num_basic", ["-n"], "10\n2\n1\n100\n20\n0\n-5\n-100\n"),
    ("num_rev", ["-rn"], "10\n2\n1\n100\n-5\n0\n"),
    ("num_decimals", ["-n"], "-0.5\n-0.05\n0\n-0\n0.0\n-0.0\n0.05\n0.5\n1.2\n1.10\n+5\n+0\n-0.00\nfoo\nbar\n.5\n-.5\n0.\n-0.\n"),
    ("num_big_30d", ["-n"], "999999999999999999999999999999\n1000000000000000000000000000000\n999999999999999999999999999998\n-999999999999999999999999999999\n-1000000000000000000000000000000\n"),
    ("num_leading_zeros_15", ["-n"], "0000000000000005\n6\n00000000000000010\n-0000000000000005\n-6\n"),
    ("num_ws_and_text", ["-n"], "  42 foo\n3 bar\nalpha\n-7 baz\n0003 qux\n\t 10\n\x0b5\n\r3\n"),
    ("num_plus_sign", ["-n"], "+10\n+2\n-1\n0\n1\n5\n"),
    ("num_tiebreak", ["-n"], "0001\n1\n1.0\n01.00\n-0\n0\nfoo\nbar\n"),
    ("num_rev_tiebreak", ["-nr"], "0001\n1\n1.0\n01.00\n-0\n0\nfoo\nbar\n"),
    ("num_stable", ["-ns"], "0001\n1\n1.0\n01.00\n-0\n0\nfoo\nbar\n"),
    ("num_uniq", ["-nu"], "0001\n1\n1.0\n01.00\n-0\n0\nfoo\nbar\n"),
    ("num_rev_uniq", ["-nru"], "0001\n1\n1.0\n01.00\n-0\n0\nfoo\nbar\n"),
    ("num_long_opt", ["--numeric-sort"], "10\n2\n1\n"),
    ("num_sort_eq", ["--sort=numeric"], "10\n2\n1\n"),
    ("num_with_dfi", ["-ndfi"], "10\n2\n-5\n0\n"),
    ("num_with_d_dec", ["-nd"], "-5.2\n-5.9\n51\n53\n"),
    ("num_with_i_ctrl", ["-ni"], "\x01-5\n2\n10\n"),
    ("gen_with_d", ["-gd"], "10\n2\n-5\n0\n"),
    ("human_with_d", ["-hd"], "10\n2\n-5\n0\n1K\n-1K\n"),
    ("month_with_d", ["-Md"], "-JAN\nFEB\nDEC\n10\n2\n"),
    ("ver_with_d", ["-Vd"], "10\n2\n-5\n0\n"),
    ("key_num_with_d", ["-t,", "-k2,2nd"], "a,10\nb,2\nc,-5\nd,0\n"),
    ("key_num_with_i", ["-t,", "-k2,2ni"], "a,\x01-5\nb,2\nc,10\n"),
    ("key_num_leading_zeros", ["-t,", "-k2,2n"], "a,0000000000000005\nb,6\nc,00000000000000010\n"),
    ("key_end_field_past_eol", ["-t,", "-k1,5.2"], "b,1\na,2\nc,3\n"),
    ("key_c1_cross_field", ["-t,", "-k1.4,2.2"], "ab,cd12\nab,cd01\nab,cd99\n"),
    ("key_b_then_f", ["-k1,1b", "-k2,2f"], "  a B\na a\n  b A\nb b\n"),
    ("key_c12_with_global_b", ["-k1.2,1.2", "-b"], "  zb\n aa\nzc\n"),
    ("key_k2_k1n_global_r", ["-k2,2", "-k1,1n", "-r"], "2 a\n10 a\n1 b\n"),

    # --- General numeric -g ---
    ("gen_full", ["-g"], GEN_NUM_LINES),
    ("gen_rev", ["-gr"], GEN_NUM_LINES),
    ("gen_uniq", ["-gu"], GEN_NUM_LINES),
    ("gen_rev_uniq", ["-gru"], GEN_NUM_LINES),
    ("gen_stable", ["-gs"], "foo\nbar\n0\n-0\n0.0\n0e0\nnan\nNaN\ninf\nINF\n1e400\n1e500\n"),
    ("gen_long_opt", ["--general-numeric-sort"], "1e-5\n-2.5E+3\ninf\n-inf\nnan\nfoo\n0\n"),
    ("gen_sort_eq", ["--sort=general-numeric"], "1e2\n2\n1e-1\n"),

    # --- Human numeric -h ---
    ("human_full", ["-h"], HUMAN_LINES),
    ("human_rev", ["-hr"], HUMAN_LINES),
    ("human_uniq", ["-hu"], HUMAN_LINES),
    ("human_rev_uniq", ["-hru"], HUMAN_LINES),
    ("human_stable", ["-hs"], "1k\n1K\n1.0K\n0K\n0M\n0\nfoo\n"),
    ("human_long_opt", ["--human-numeric-sort"], "1M\n2K\n100\n-1G\n"),
    ("human_sort_eq", ["--sort=human-numeric"], "1M\n2K\n100\n"),

    # --- Month -M ---
    ("month_full", ["-M"], MONTH_LINES),
    ("month_rev", ["-Mr"], MONTH_LINES),
    ("month_uniq", ["-Mu"], MONTH_LINES),
    ("month_rev_uniq", ["-Mru"], MONTH_LINES),
    ("month_stable", ["-Ms"], "jan\nJAN\nJanuary\nfoo\nbar\n"),
    ("month_long_opt", ["--month-sort"], "DEC\nJAN\nFEB\n"),
    ("month_sort_eq", ["--sort=month"], "DEC\nJAN\nFEB\n"),

    # --- Version -V ---
    ("ver_man_example", ["-V"], "sort-1.022.tgz\nsort-1.23.tgz\nsort-1.23.1.tgz\nsort-1.024.tgz\nsort-1.024.003.\nsort-1.024.003.tgz\nsort-1.024.07.tgz\nsort-1.024.009.tgz\n"),
    ("ver_gnulib_86", ["-V"], GNULIB_V_LINES),
    ("ver_rev", ["-Vr"], GNULIB_V_LINES),
    ("ver_uniq", ["-Vu"], "a01\na1\na001\na1\nfoo\nfoo\n"),
    ("ver_stable", ["-Vs"], "a01\na1\na2\na10\na1\n"),
    ("ver_long_opt", ["--version-sort"], "v1.10\nv1.2\nv1.0\nv1.0~rc1\n"),

    # --- Multi-key -k & -t ---
    ("key_col2_ws", ["-k", "2,2"], "x 3\ny 1\nz 2\n"),
    ("key_col2_num", ["-k", "2,2n"], "alice 100\nbob 20\ncarol 3\ndave 20\n"),
    ("key_col2_num_rev", ["-k", "2,2nr"], "alice 100\nbob 20\ncarol 3\n"),
    ("key_csv_col2", ["-t", ",", "-k", "2,2"], "a,zebra,1\nb,apple,2\nc,mango,3\n"),
    ("key_csv_col3_num", ["-t,", "-k3,3n"], "a,x,100\nb,y,9\nc,z,42\nd,w,9\n"),
    ("key_csv_col2_fold", ["-t:", "-k2,2f"], "1:Beta\n2:alpha\n3:Gamma\n"),
    ("key_missing_field", ["-t,", "-k3,3"], "a,b,2\nx\nc,d,1\n"),
    ("key_open_end", ["-t,", "-k2"], "z,b,1\na,a,9\nm,a,2\n"),
    ("key_uniq", ["-t,", "-k1,1", "-u"], "a,2\nb,1\na,1\nc,3\n"),
    ("key_uniq_first", ["-k1,1", "-u"], "a 3\na 1\na 2\nb 2\nb 1\n"),
    ("key_rev_uniq_first", ["-k1,1", "-r", "-u"], "a 3\na 1\na 2\nb 2\nb 1\n"),
    ("key_stable", ["-k1,1", "-s"], "a 3\na 1\na 2\nb 2\nb 1\n"),
    ("key_rev_stable", ["-k1,1", "-r", "-s"], "a 3\na 1\na 2\nb 2\nb 1\n"),
    ("key_k1r_tiebreak", ["-k1,1r"], "a 2\na 1\nb 2\nb 1\n"),
    ("key_k1r_stable", ["-k1,1r", "-s"], "a 2\na 1\nb 2\nb 1\n"),
    ("key_k1r_uniq", ["-k1,1r", "-u"], "a 2\na 1\nb 2\nb 1\n"),
    ("key_multi_2n_1r", ["-t,", "-k2,2n", "-k1,1r"], "a,2\nb,2\nc,1\na,1\n"),
    ("key_multi_passwd", ["-t:", "-k4,4n", "-k3,3nr", "-k1,1"], "root:x:0:0:root\ndaemon:x:1:1:daemon\nbin:x:2:1:bin\nadm:x:3:4:adm\nsync:x:5:0:sync\n"),
    ("key_global_r_override_k1n", ["-r", "-k1,1n"], "1 b\n1 a\n2 z\n2 y\n10 c\n"),
    ("key_global_n_override_k1f", ["-n", "-k1,1f"], "10 b\n2 a\n1 c\n"),
    ("key_global_r_k1_k2n", ["-r", "-k1,1", "-k2,2n"], "a 2\na 10\nb 1\n"),
    ("key_global_r_k2n_k1", ["-k2,2n", "-k1,1", "-r"], "a 1\nb 1\nc 2\nd 2\n"),
    ("key_global_b_k1r", ["-b", "-k1,1r"], "  z\n a\nb\n"),
    ("key_global_b_k1br", ["-b", "-k1b,1r"], "  z\n a\nb\n"),
    ("key_global_r_k1b", ["-r", "-k1,1b"], "  a 1\n b 2\nc 3\n"),
    ("key_global_f_k1b", ["-f", "-k1,1b"], "  b\n c\nA\n"),
    ("key_char_offset_ws", ["-k2.2,2.3"], "x abc\ny aac\nz azc\n"),
    ("key_char_offset_csv", ["-t,", "-k2.2,2.3"], "x,abc\ny,aac\nz,azc\n"),
    ("key_char_offset_b1", ["-k2.2b,2.3"], "x  abc\ny aac\nz   azc\n"),
    ("key_char_offset_b2", ["-k2.2,2.3b"], "x  abc\ny aac\nz   azc\n"),
    ("key_char_offset_b12", ["-k2.1b,2.2b"], "x   ab\ny  cd\nz ef\n"),
    ("key_char_end_only", ["-t,", "-k2,2.2"], "a,bc,1\na,ba,2\na,bb,3\n"),
    ("key_char_end_zero", ["-t,", "-k1.2,1.0"], "ab,2\naa,1\nac,3\n"),
    ("key_end_before_start", ["-t,", "-k2,1"], "b,1\na,2\n"),
    ("key_beyond_field", ["-t,", "-k1.5,1.6"], "ab,cd12\nab,cd01\nab,cd99\n"),
    ("key_beyond_line", ["-t,", "-k1.10,1.20"], "b,1\na,2\n"),
    ("key_missing_high", ["-t,", "-k5,5"], "b,1\na,2\nc,3\n"),
    ("key_cross_field_ws", ["-k1.2,2.2"], "xa 123\nxb 123\nxa 012\n"),
    ("key_ws_span_1_2", ["-k1,2"], "a b 3\na  b 1\na b 2\n"),
    ("key_ws_no_b_vs_b", ["-k2b,2"], "a   2\nb  1\nc 3\n"),
    ("key_mode_M", ["-k2,2M"], "x DEC\ny JAN\nz FEB\nw foo\n"),
    ("key_mode_h", ["-k2,2h"], "x 1M\ny 2K\nz 100\nw -5K\n"),
    ("key_mode_g", ["-k2,2g"], "x 1e2\ny 2\nz 1e-1\nw nan\nv -inf\n"),
    ("key_mode_V", ["-k2,2V"], "x v10\ny v2\nz v1\nw v1~rc1\n"),
    ("key_mode_d", ["-k2,2d"], "x a-b\ny a b\nz ab\n"),
    ("key_mode_i", ["-k2,2i"], "x a\x01b\ny a b\nz ab\n"),
    ("key_mode_df", ["-k2,2df"], "x A-b\ny a b\nz ab\n"),
    ("key_sep_empty_nul", ["-t", "", "-k2,2"], "a\x00b\nc\x00a\n"),
    ("key_sep_esc_nul", ["-t", "\\0", "-k2,2"], "a\x00b\nc\x00a\n"),
    ("key_long_opts", ["--key=2,2n", "--field-separator=,"], "a,10\nb,2\nc,1\n"),
    ("key_sep_override", ["-t,", "-t:", "-k2,2"], "a:2\nb:1\n"),

    # --- Zero-terminated -z ---
    ("zero_basic", ["-z"], "b\x00a\x00c\x00"),
    ("zero_no_trailing", ["-z"], "b\x00a\x00c"),
    ("zero_embedded_nl", ["-z"], "b\nx\x00a\ny\x00"),
    ("zero_empty", ["-z"], ""),
    ("zero_single_nul", ["-z"], "\x00"),
    ("zero_rev_uniq", ["-zru"], "b\x00a\x00b\x00c\x00"),
    ("zero_num", ["-zn"], "10\x002\x00-5\x000\x00"),
    ("zero_key_csv", ["-z", "-t,", "-k2,2n"], "a,10\x00b,2\x00c,1\x00"),
    ("zero_long_opt", ["--zero-terminated"], "b\x00a\x00"),

    # --- Check mode -c / -C ---
    ("check_empty", ["-c"], ""),
    ("check_single", ["-c"], "a\n"),
    ("check_uniq_single", ["-cu"], "a\n"),
    ("check_sorted_ok", ["-c"], "a\nb\nc\n"),
    ("check_sorted_dups", ["-c"], "a\na\nb\n"),
    ("check_unsorted", ["-c"], "a\nc\nb\n"),
    ("check_uniq_dups", ["-cu"], "a\na\nb\n"),
    ("check_num_ok", ["-cn"], "-10\n0\n2\n10\n"),
    ("check_num_fail", ["-cn"], "10\n2\n"),
    ("check_rev_ok", ["-cr"], "z\nm\na\n"),
    ("check_rev_fail", ["-cr"], "a\nz\n"),
    ("check_gen_ok", ["-cg"], "foo\nnan\n-inf\n-1\n0\n1e5\ninf\n"),
    ("check_gen_fail", ["-cg"], "1e5\n1\n"),
    ("check_human_ok", ["-ch"], "-1M\n-1K\n0\n100\n1K\n1M\n"),
    ("check_human_fail", ["-ch"], "1M\n1K\n"),
    ("check_month_ok", ["-cM"], "foo\nJAN\nFEB\nDEC\n"),
    ("check_month_fail", ["-cM"], "DEC\nJAN\n"),
    ("check_ver_ok", ["-cV"], "a1\na2\na10\n"),
    ("check_ver_fail", ["-cV"], "a10\na2\n"),
    ("check_key_tiebreak_fail", ["-c", "-k1,1"], "a 2\na 1\nb 1\n"),
    ("check_key_stable_ok", ["-c", "-k1,1", "-s"], "a 2\na 1\nb 1\n"),
    ("check_key_uniq_fail", ["-c", "-k1,1", "-u"], "a 1\na 2\nb 1\n"),
    ("check_key_uniq_ok", ["-c", "-k1,1", "-u"], "a 2\nb 1\n"),
    ("check_key_num_ok", ["-c", "-t,", "-k2,2n"], "b,1\na,2\nc,10\n"),
    ("check_key_num_fail", ["-c", "-t,", "-k2,2n"], "b,10\na,2\n"),
    ("check_zero_ok", ["-cz"], "a\x00b\x00c\x00"),
    ("check_zero_fail", ["-cz"], "b\x00a\x00"),
    ("check_silent_ok", ["-C"], "a\nb\nc\n"),
    ("check_silent_fail", ["-C"], "b\na\n"),
    ("check_long_quiet_fail", ["--check=quiet"], "b\na\n"),
    ("check_long_silent_fail", ["--check=silent"], "b\na\n"),
    ("check_long_diag_fail", ["--check=diagnose-first"], "b\na\n"),
]

CASES.extend(make_fuzz_cases())

ERROR_CASES = [
    ("err_missing_file", ["/nonexistent_ultrasort_file_xyz_999"], ""),
    ("err_bad_short_flag", ["-Z"], "a\n"),
    ("err_bad_long_flag", ["--definitely-not-a-flag"], "a\n"),
    ("err_k_zero", ["-k", "0"], "a\n"),
    ("err_k_abc", ["-k", "abc"], "a\n"),
    ("err_k_c1_zero", ["-k", "2.0,2"], "a\n"),
    ("err_k_f2_zero", ["-k", "1,0"], "a\n"),
    ("err_k_bad_mod", ["-k", "1,1x"], "a\n"),
    ("err_k_bad_c1", ["-k", "1.a"], "a\n"),
    ("err_k_bad_c2", ["-k", "1,2.a"], "a\n"),
    ("err_t_multi", ["-t", "ab"], "a\n"),
    ("err_o_missing", ["-o"], "a\n"),
    ("err_t_missing", ["-t"], "a\n"),
    ("err_k_missing", ["-k"], "a\n"),
    ("err_check_bogus", ["--check=bogus"], "a\n"),
    ("err_sort_version", ["--sort=version"], "a\n"),
    ("err_mutex_ng", ["-n", "-g"], "10\n2\n"),
    ("err_mutex_nh", ["-n", "-h"], "10\n2\n"),
    ("err_mutex_nM", ["-n", "-M"], "10\n2\n"),
    ("err_mutex_nV", ["-n", "-V"], "10\n2\n"),
    ("err_mutex_k_ng", ["-k1,1ng"], "10\n2\n"),
]


def is_check_args(args):
    for a in args:
        if a in ("-c", "-C", "--check", "--check=quiet", "--check=silent", "--check=diagnose-first"):
            return True
        if a.startswith("-") and not a.startswith("--") and ("c" in a or "C" in a):
            return True
    return False


def is_silent_check(args):
    for a in args:
        if a in ("-C", "--check=quiet", "--check=silent"):
            return True
        if a.startswith("-") and not a.startswith("--") and "C" in a:
            return True
    return False


def run_file_and_merge_tests():
    passed = 0
    failed = 0

    def check_diff(name, args, stdin_bytes=b""):
        nonlocal passed, failed
        r_ref = run_cmd(REF_SORT, args, stdin_bytes)
        r_got = run_cmd(ULTRASORT, args, stdin_bytes)
        if r_ref.stdout == r_got.stdout and r_ref.returncode == r_got.returncode:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [{name}] args={args}")
            print(f"  rc:  ref={r_ref.returncode} got={r_got.returncode}")
            print(f"  ref: {r_ref.stdout[:200]!r}")
            print(f"  got: {r_got.stdout[:200]!r}")
            if r_got.stderr:
                print(f"  err: {r_got.stderr!r}")

    with tempfile.TemporaryDirectory() as td:
        f1 = os.path.join(td, "f1.txt")
        f2 = os.path.join(td, "f2.txt")
        f3 = os.path.join(td, "f3.txt")
        fempty = os.path.join(td, "empty.txt")
        fdash = os.path.join(td, "-dashfile")
        fout = os.path.join(td, "out.txt")

        open(f1, "wb").write(b"delta\nalpha\n")
        open(f2, "wb").write(b"charlie\nbravo\n")
        open(fempty, "wb").write(b"")
        open(fdash, "wb").write(b"z\na\nm\n")

        # Multi-file & `-` stdin & `--` end-of-options
        check_diff("multi_file", [f1, f2])
        check_diff("multi_file_with_empty", [f1, fempty, f2])
        check_diff("multi_file_with_stdin", [f1, "-", f2], b"echo\nfoxtrot\n")
        check_diff("end_of_opts_dashfile", ["--", fdash])

        # `-o` separate & in-place `-o f f` & `--output=`
        r_ref = run_cmd(REF_SORT, [f1, f2])
        r_out = run_cmd(ULTRASORT, ["-o", fout, f1, f2])
        if r_out.returncode == 0 and open(fout, "rb").read() == r_ref.stdout:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [out_file] rc={r_out.returncode}")

        r_out2 = run_cmd(ULTRASORT, [f"--output={fout}", "-r", f1, f2])
        r_ref2 = run_cmd(REF_SORT, ["-r", f1, f2])
        if r_out2.returncode == 0 and open(fout, "rb").read() == r_ref2.stdout:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [long_output_eq] rc={r_out2.returncode}")

        # In-place `-o f1 f1 f2`
        r_inp = run_cmd(ULTRASORT, ["-o", f1, f1, f2])
        if r_inp.returncode == 0 and open(f1, "rb").read() == r_ref.stdout:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [in_place_o] rc={r_inp.returncode}")

        # Single file in-place `-o f2 f2`
        r_ref_f2 = run_cmd(REF_SORT, [f2])
        r_inp2 = run_cmd(ULTRASORT, ["-o", f2, f2])
        if r_inp2.returncode == 0 and open(f2, "rb").read() == r_ref_f2.stdout:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [in_place_single] rc={r_inp2.returncode}")

        # `-m` merge tests!
        m1 = os.path.join(td, "m1.txt")
        m2 = os.path.join(td, "m2.txt")
        m3 = os.path.join(td, "m3.txt")
        m4 = os.path.join(td, "m4.txt")
        open(m1, "wb").write(b"a 1\nc 1\ne 1\ng 1\n")
        open(m2, "wb").write(b"a 2\nb 2\nd 2\nh 2\n")
        open(m3, "wb").write(b"b 3\nc 3\nf 3\ni 3\n")
        open(m4, "wb").write(b"")

        check_diff("merge_1_file", ["-m", m1])
        check_diff("merge_2_files", ["-m", m1, m2])
        check_diff("merge_3_files", ["-m", m1, m2, m3])
        check_diff("merge_with_empty", ["-m", m4, m1, m4, m2, m3])
        check_diff("merge_long_opt", ["--merge", m1, m2, m3])
        check_diff("merge_k1_uniq", ["-m", "-k1,1", "-u", m1, m2, m3])
        check_diff("merge_k1_stable", ["-m", "-k1,1", "-s", m1, m2, m3])
        check_diff("merge_k1_tiebreak", ["-m", "-k1,1", m1, m2, m3])

        # Reverse pre-sorted merge
        mr1 = os.path.join(td, "mr1.txt")
        mr2 = os.path.join(td, "mr2.txt")
        open(mr1, "wb").write(b"e\nc\na\n")
        open(mr2, "wb").write(b"f\nd\nb\n")
        check_diff("merge_rev", ["-mr", mr1, mr2])

        # Numeric pre-sorted merge
        mn1 = os.path.join(td, "mn1.txt")
        mn2 = os.path.join(td, "mn2.txt")
        open(mn1, "wb").write(b"-10\n0\n5\n100\n")
        open(mn2, "wb").write(b"-5\n0\n2\n50\n")
        check_diff("merge_num", ["-mn", mn1, mn2])
        check_diff("merge_num_uniq", ["-mnu", mn1, mn2])

        # CSV key pre-sorted merge
        mc1 = os.path.join(td, "mc1.txt")
        mc2 = os.path.join(td, "mc2.txt")
        open(mc1, "wb").write(b"a,1\nc,5\ne,20\n")
        open(mc2, "wb").write(b"b,2\nd,5\nf,100\n")
        check_diff("merge_csv_k2n", ["-m", "-t,", "-k2,2n", mc1, mc2])

        # Zero-terminated merge
        mz1 = os.path.join(td, "mz1.txt")
        mz2 = os.path.join(td, "mz2.txt")
        open(mz1, "wb").write(b"a\x00c\x00e\x00")
        open(mz2, "wb").write(b"b\x00d\x00f\x00")
        check_diff("merge_zero", ["-mz", mz1, mz2])

        # `-c` on 2 sorted files (macOS checks first file -> rc=0)
        r_ref_c2 = run_cmd(REF_SORT, ["-c", m1, m2])
        r_got_c2 = run_cmd(ULTRASORT, ["-c", m1, m2])
        if r_ref_c2.returncode == r_got_c2.returncode:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [check_2_files] ref={r_ref_c2.returncode} got={r_got_c2.returncode}")

        # `--help` and `--version` exit 0 with non-empty stdout
        for hflag in ("--help", "--version"):
            r_h = run_cmd(ULTRASORT, [hflag])
            if r_h.returncode == 0 and len(r_h.stdout) > 0:
                passed += 1
            else:
                failed += 1
                print(f"FAIL [{hflag}] rc={r_h.returncode} out={r_h.stdout!r}")

    return passed, failed


def run_benchmarks():
    print("\n--- BENCHMARK (200,000 lines, 5-run median) ---")
    rng = random.Random(42)
    words = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet"]
    n = 200_000
    lines_lex = [f"{rng.choice(words)}_{rng.randint(0, 999999):06d}_{i:06d}\n" for i in range(n)]
    lines_uniq = [f"{rng.choice(words)}_{rng.randint(0, 20000):05d}\n" for i in range(n)]
    lines_num = [f"{rng.randint(-1000000, 1000000)} item_{i:06d}\n" for i in range(n)]
    lines_csv = [f"{rng.choice(words)},{rng.randint(-100000, 100000)},row_{i:06d}\n" for i in range(n)]

    with tempfile.TemporaryDirectory() as td:
        p_lex = os.path.join(td, "lex.txt")
        p_uniq = os.path.join(td, "uniq.txt")
        p_num = os.path.join(td, "num.txt")
        p_csv = os.path.join(td, "csv.txt")
        p_sorted = os.path.join(td, "sorted.txt")
        p_m1 = os.path.join(td, "m1.txt")
        p_m2 = os.path.join(td, "m2.txt")
        p_m3 = os.path.join(td, "m3.txt")
        p_m4 = os.path.join(td, "m4.txt")

        open(p_lex, "w").writelines(lines_lex)
        open(p_uniq, "w").writelines(lines_uniq)
        open(p_num, "w").writelines(lines_num)
        open(p_csv, "w").writelines(lines_csv)
        open(p_sorted, "w").writelines(sorted(lines_lex))
        chunk = n // 4
        for path, sl in [
            (p_m1, lines_lex[0:chunk]),
            (p_m2, lines_lex[chunk:2*chunk]),
            (p_m3, lines_lex[2*chunk:3*chunk]),
            (p_m4, lines_lex[3*chunk:]),
        ]:
            open(path, "w").writelines(sorted(sl))

        benches = [
            ("lex_200k", [], [p_lex]),
            ("rev_200k", ["-r"], [p_lex]),
            ("uniq_200k", ["-u"], [p_uniq]),
            ("num_200k", ["-n"], [p_num]),
            ("fold_200k", ["-f"], [p_lex]),
            ("csv_k2n_200k", ["-t,", "-k2,2n"], [p_csv]),
            ("merge4_200k", ["-m"], [p_m1, p_m2, p_m3, p_m4]),
            ("check_200k", ["-c"], [p_sorted]),
        ]

        print(f"  {'Workload':16s} | {'sort (ms)':>10s} | {'ultrasort (ms)':>14s} | {'Speedup':>8s}")
        print(f"  {'-'*16}-+-{'-'*10}-+-{'-'*14}-+-{'-'*8}")
        for bname, bargs, bfiles in benches:
            full_args = bargs + bfiles
            o_ref = run_cmd(REF_SORT, full_args)
            o_got = run_cmd(ULTRASORT, full_args)
            assert o_ref.returncode == o_got.returncode, f"Bench rc mismatch on {bname}!"
            assert o_ref.stdout == o_got.stdout, f"Bench stdout mismatch on {bname}!"

            def median_ms(exe):
                times = []
                for _ in range(5):
                    t0 = time.perf_counter()
                    r = run_cmd(exe, full_args)
                    dt = (time.perf_counter() - t0) * 1000.0
                    assert r.returncode == 0
                    times.append(dt)
                return statistics.median(times)

            t_ref = median_ms(REF_SORT)
            t_got = median_ms(ULTRASORT)
            print(f"  {bname:16s} | {t_ref:10.2f} | {t_got:14.2f} | {t_ref / t_got:7.2f}x")


def main():
    passed = 0
    failed = 0

    for name, args, inp in CASES:
        data = b(inp)
        r_ref = run_cmd(REF_SORT, args, data)
        r_got = run_cmd(ULTRASORT, args, data)
        if is_check_args(args):
            ok = (r_ref.returncode == r_got.returncode) and (r_got.stdout == b"")
            if ok and r_ref.returncode == 1:
                if is_silent_check(args):
                    ok = (r_got.stderr == b"")
                else:
                    ok = (len(r_got.stderr) > 0)
        else:
            ok = (r_ref.stdout == r_got.stdout) and (r_ref.returncode == r_got.returncode)
        if not ok:
            failed += 1
            print(f"FAIL [{name}] args={args}")
            print(f"  rc:  ref={r_ref.returncode} got={r_got.returncode}")
            print(f"  ref: {r_ref.stdout[:240]!r}")
            print(f"  got: {r_got.stdout[:240]!r}")
            if r_got.stderr:
                print(f"  err: {r_got.stderr[:240]!r}")
        else:
            passed += 1

    for name, args, inp in ERROR_CASES:
        data = b(inp)
        r_ref = run_cmd(REF_SORT, args, data)
        r_got = run_cmd(ULTRASORT, args, data)
        ok = (r_ref.returncode == r_got.returncode) and (r_got.stdout == b"") and (len(r_got.stderr) > 0)
        if not ok:
            failed += 1
            print(f"FAIL [{name}] args={args}")
            print(f"  rc:  ref={r_ref.returncode} got={r_got.returncode}")
            print(f"  out: {r_got.stdout!r}")
            print(f"  err: {r_got.stderr!r}")
        else:
            passed += 1

    fp, ff = run_file_and_merge_tests()
    passed += fp
    failed += ff

    print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs LC_ALL=C {REF_SORT})")
    if failed:
        sys.exit(1)

    if "--no-bench" not in sys.argv:
        run_benchmarks()


if __name__ == "__main__":
    main()
