#!/usr/bin/env python3
"""220+ byte-for-byte differential torture tests + 50k-200k line benchmarks for examples/ultrased vs macOS /usr/bin/sed."""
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
failures = []


def record(ok, name, detail=""):
    global passed, failed
    if ok:
        passed += 1
    else:
        failed += 1
        msg = f"FAIL [{name}]: {detail}"
        failures.append(msg)
        print(msg)


def check_stdin(name, args, stdin_data, env=None):
    r_s = subprocess.run([SED] + args, input=stdin_data, capture_output=True, env=env)
    r_u = subprocess.run([EXE] + args, input=stdin_data, capture_output=True, env=env)
    ok = (r_s.returncode == r_u.returncode) and (r_s.stdout == r_u.stdout)
    if not ok:
        record(False, name, f"args={args!r}\n  sed     rc={r_s.returncode} out={r_s.stdout[:160]!r} err={r_s.stderr[:120]!r}\n  ultrased rc={r_u.returncode} out={r_u.stdout[:160]!r} err={r_u.stderr[:120]!r}")
    else:
        record(True, name)


def check_err(name, args, stdin_data=b"a\nb\n"):
    """Verify both /usr/bin/sed and ultrased exit with non-zero error code (and matching stdout)."""
    r_s = subprocess.run([SED] + args, input=stdin_data, capture_output=True)
    r_u = subprocess.run([EXE] + args, input=stdin_data, capture_output=True)
    ok = (r_s.returncode != 0) and (r_u.returncode != 0) and (r_s.stdout == r_u.stdout)
    if not ok:
        record(False, name, f"args={args!r}\n  sed     rc={r_s.returncode} out={r_s.stdout!r} err={r_s.stderr[:120]!r}\n  ultrased rc={r_u.returncode} out={r_u.stdout!r} err={r_u.stderr[:120]!r}")
    else:
        record(True, name)


def check_files(name, args, file_contents):
    """Compare stdout & rc across 1+ input files."""
    tmp = tempfile.mkdtemp(prefix="ultrased_tf_")
    try:
        paths = []
        for idx, data in enumerate(file_contents):
            if data is None:
                paths.append(os.path.join(tmp, f"missing_{idx}.txt"))
            else:
                p = os.path.join(tmp, f"f_{idx}.txt")
                with open(p, "wb") as f:
                    f.write(data)
                paths.append(p)
        r_s = subprocess.run([SED] + args + paths, capture_output=True)
        r_u = subprocess.run([EXE] + args + paths, capture_output=True)
        ok = ((r_s.returncode == 0) == (r_u.returncode == 0)) and (r_s.stdout == r_u.stdout)
        if not ok:
            record(False, name, f"args={args!r}\n  sed     rc={r_s.returncode} out={r_s.stdout[:160]!r}\n  ultrased rc={r_u.returncode} out={r_u.stdout[:160]!r} err={r_u.stderr[:120]!r}")
        else:
            record(True, name)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def check_inplace(name, args, file_contents, ext):
    """Compare -i / -I in-place edits (edited files + backup files) against /usr/bin/sed."""
    tmp_s = tempfile.mkdtemp(prefix="ultrased_ips_")
    tmp_u = tempfile.mkdtemp(prefix="ultrased_ipu_")
    try:
        ps, pu = [], []
        for idx, data in enumerate(file_contents):
            p1 = os.path.join(tmp_s, f"f_{idx}.txt")
            p2 = os.path.join(tmp_u, f"f_{idx}.txt")
            open(p1, "wb").write(data)
            open(p2, "wb").write(data)
            ps.append(p1)
            pu.append(p2)
        r_s = subprocess.run([SED] + args + ps, capture_output=True)
        r_u = subprocess.run([EXE] + args + pu, capture_output=True)
        ok = (r_s.returncode == r_u.returncode) and (r_s.stdout == r_u.stdout)
        for p1, p2 in zip(ps, pu):
            if open(p1, "rb").read() != open(p2, "rb").read():
                ok = False
            if ext:
                b1, b2 = p1 + ext, p2 + ext
                if os.path.exists(b1) != os.path.exists(b2):
                    ok = False
                elif os.path.exists(b1) and open(b1, "rb").read() != open(b2, "rb").read():
                    ok = False
        if not ok:
            record(False, name, f"args={args!r} rc=({r_s.returncode},{r_u.returncode}) err={r_u.stderr[:120]!r}")
        else:
            record(True, name)
    finally:
        shutil.rmtree(tmp_s, ignore_errors=True)
        shutil.rmtree(tmp_u, ignore_errors=True)


def check_wfile(name, script_template, extra_args, stdin_data):
    """Compare `w` / `s///w` file creation and contents byte-for-byte vs /usr/bin/sed."""
    tmp = tempfile.mkdtemp(prefix="ultrased_wf_")
    try:
        ws = os.path.join(tmp, "out_sed.txt")
        wu = os.path.join(tmp, "out_ultra.txt")
        as_args = extra_args + [s.replace("{W}", ws) for s in script_template]
        au_args = extra_args + [s.replace("{W}", wu) for s in script_template]
        r_s = subprocess.run([SED] + as_args, input=stdin_data, capture_output=True)
        r_u = subprocess.run([EXE] + au_args, input=stdin_data, capture_output=True)
        ex_s, ex_u = os.path.exists(ws), os.path.exists(wu)
        c_s = open(ws, "rb").read() if ex_s else None
        c_u = open(wu, "rb").read() if ex_u else None
        ok = (r_s.returncode == r_u.returncode) and (r_s.stdout == r_u.stdout) and (ex_s == ex_u) and (c_s == c_u)
        if not ok:
            record(False, name, f"rc=({r_s.returncode},{r_u.returncode}) ex=({ex_s},{ex_u}) c=({c_s!r},{c_u!r}) err={r_u.stderr[:120]!r}")
        else:
            record(True, name)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main():
    sample = b"alpha 100 foo\nbeta 200 bar\ngamma 300 foo foo\ndelta 400 baz\nepsilon 500 FOO\n"
    abc = b"a\nb\nc\n"
    abcd = b"a\nb\nc\nd\n"
    nums = b"1\n2\n3\n4\n5\n"

    # =====================================================================
    # 1. `s///` substitutions (50 tests)
    # =====================================================================
    check_stdin("s_first", ["s/foo/XXX/"], sample)
    check_stdin("s_global", ["s/foo/XXX/g"], sample)
    check_stdin("s_delim_pipe", ["s|foo|bar/baz|g"], sample)
    check_stdin("s_delim_hash", ["s#foo#HASH#g"], sample)
    check_stdin("s_delim_at", ["s@foo@AT@"], sample)
    check_stdin("s_delim_pct", ["s%200%TWO%"], sample)
    check_stdin("s_delim_plus_ere", ["-E", r"s+a\+b+X+"], b"a+b aab\n")
    check_stdin("s_esc_delim_slash", [r"s/a\/b/c\/d/"], b"a/b\n")
    check_stdin("s_esc_delim_hash", [r"s#a\#b#c\#d#"], b"a#b\n")
    check_stdin("s_delim_in_bracket", ["s#[^#]+#X#g"], b"abc#def#ghi\n")
    check_stdin("s_amp", ["-E", "s/[0-9]+/[&]/g"], sample)
    check_stdin("s_amp_multi", ["s/foo/[&:&]/g"], b"foo bar\n")
    check_stdin("s_esc_amp", [r"s/foo/a\&b/g"], b"x foo y\n")
    check_stdin("s_esc_bs", [r"s/b/X\\Y/"], b"b\n")
    check_stdin("s_esc_n", [r"s/b/X\nY/"], abc)
    check_stdin("s_esc_t", [r"s/b/X\tY/"], abc)
    check_stdin("s_esc_r", [r"s/b/X\rY/"], abc)
    check_stdin("s_esc_literal_nl", ["s/b/X\\\nY/"], abc)
    check_stdin("s_esc_unknown", [r"s/b/X\xY/"], b"b\n")
    check_stdin("s_empty_repl", ["s/foo//g"], sample)
    check_stdin("s_icase_i", ["s/foo/Z/gi"], sample)
    check_stdin("s_icase_I", ["s/foo/Z/gI"], sample)
    check_stdin("s_icase_cap_bre", [r"s/\(foo\)/[\1]/gi"], b"FOO foo FoO\n")
    check_stdin("s_icase_cap_ere", ["-E", r"s/(foo)/[\1]/gI"], b"FOO foo FoO\n")
    check_stdin("s_nth_1", ["s/a/X/1"], b"a a a a\n")
    check_stdin("s_nth_2", ["s/a/X/2"], b"a a a a\n")
    check_stdin("s_nth_3", ["s/a/X/3"], b"a a a a\n")
    check_stdin("s_nth_miss", ["s/a/X/9"], b"a a a\n")
    check_stdin("s_nth_p", ["-n", "s/a/X/2p"], b"a a a\na\n")
    check_stdin("s_quiet_p_g", ["-n", "s/foo/HIT/gp"], sample)
    check_stdin("s_p_same_repl", ["-n", "s/foo/foo/p"], sample)
    check_stdin("s_bol", ["s/^/>> /"], sample)
    check_stdin("s_eol", ["s/$/ !/"], sample)
    check_stdin("s_bol_g", ["s/^/X/g"], b"abc\n")
    check_stdin("s_eol_g", ["s/$/X/g"], b"abc\n")
    check_stdin("s_bol_a_star_g", ["s/^a*/X/g"], b"ab\n")
    check_stdin("s_zero_a_star_bab", ["s/a*/X/g"], b"bab\n")
    check_stdin("s_zero_a_star_aa", ["s/a*/X/g"], b"aa\n")
    check_stdin("s_zero_a_star_ab", ["s/a*/X/g"], b"ab\n")
    check_stdin("s_zero_a_star_ba", ["s/a*/X/g"], b"ba\n")
    check_stdin("s_zero_a_star_bb", ["s/a*/X/g"], b"bb\n")
    check_stdin("s_zero_a_star_empty", ["s/a*/X/g"], b"\n")
    check_stdin("s_zero_a_star_2", ["s/a*/X/2"], b"bab\n")
    check_stdin("s_zero_a_star_3", ["s/a*/X/3"], b"bab\n")
    check_stdin("s_zero_a_star_4", ["s/a*/X/4"], b"bab\n")
    check_stdin("s_zero_a_star_2_aa", ["s/a*/X/2"], b"aa\n")
    check_stdin("s_zero_a_star_2_ba", ["s/a*/X/2"], b"ba\n")
    check_stdin("s_zero_nested_star", ["-E", r"s/(a*)*/[\1]/g"], b"bab\n")
    check_stdin("s_empty_reuse_addr", ["/b/s//B/"], abc)
    check_stdin("s_empty_reuse_sub", ["s/a/A/; s//Z/"], b"aa\nb\n")
    check_stdin("s_ere_alt_caret", ["-E", "s/(^a|b)/X/g"], b"a b a\n")
    check_stdin("s_ere_alt_dollar", ["-E", "s/(a|b$)/X/g"], b"b a b\n")
    check_stdin("s_repl_bs_bs_n", [r"s/a/\\n/"], b"a\n")
    check_stdin("s_repl_bs_bs_1", [r"s/\(a\)/\\1/"], b"a\n")
    check_stdin("s_range_tab_cr_safe", ["s/[\t-\r]/X/g"], b"a\nb\n")
    check_stdin("s_N_range_tab_cr", ["N; s/[\t-\r]/X/g"], b"a\nb\n")
    check_stdin("s_N_resets_t", ["s/a/A/; N; t skip\ns/b/B/\n:skip"], b"a\nb\n")
    check_stdin("y_empty_strings", ["y///"], b"abc\n")
    check_stdin("text_a_blank_line", ["2a\\\n\n3p"], abc)
    check_stdin("text_c_two_ranges", ["/a/,/b/c\\\nR"], b"x\na\ny\nb\nz\na\nb\nw\n")
    check_stdin("cmd_q_beyond_eof", ["9q"], abc)
    check_stdin("cmd_d_open_range_eof", ["1,9d"], abc)
    check_stdin("br_jump_out_of_brace", ["1{ s/a/A/\nb end\n s/A/BAD/; }\n:end"], abc)
    check_stdin("br_jump_into_brace", ["b inside\n1{ :inside\ns/^/>/; }"], abc)

    # =====================================================================
    # 2. Capture groups \1..\9, BRE vs ERE, backrefs, char classes (32 tests)
    # =====================================================================
    check_stdin("cap_bre_swap", [r"s/\(a\)\(b\)/\2\1/"], b"ab\n")
    check_stdin("cap_bre_nested", [r"s/\(\(a\)\(b\)\)/\1:\2:\3/"], b"ab\n")
    check_stdin("cap_bre_words", [r"s/\([a-z]*\) \([0-9]*\)/\2=\1/"], sample)
    check_stdin("cap_bre_9groups", [r"s/\(a\)\(b\)\(c\)\(d\)\(e\)\(f\)\(g\)\(h\)\(i\)/\9\8\7\6\5\4\3\2\1/"], b"abcdefghi\n")
    check_stdin("cap_bre_global", [r"s/\([a-z]\)\([0-9]\)/\2\1/g"], b"a1 b2 c3\n")
    check_stdin("cap_bre_repeat_ref", [r"s/\([a-z]*\)/<\1|\1>/"], b"hello\n")
    check_stdin("cap_bre_reuse_group", [r"/\(b\)/s//[\1]/"], abc)
    check_stdin("cap_ere_swap", ["-E", r"s/(a)(b)/\2\1/"], b"ab\n")
    check_stdin("cap_r_flag", ["-r", r"s/([a-z]+) ([0-9]+)/\2:\1/"], sample)
    check_stdin("cap_ere_alt_longest", ["-E", r"s/(foo|foobar)/[\1]/"], b"foobar\n")
    check_stdin("cap_ere_alt_pick", ["-E", r"s/(alpha|delta)/HEAD:\1/"], sample)
    check_stdin("cap_ere_opt_unmatched", ["-E", r"s/(a)?(b)/[\1][\2]/"], b"b\nab\n")
    check_stdin("cap_ere_plus_qmark", ["-E", r"s/([0-9]+)(x)?/(\1,\2)/g"], b"12 34x 5\n")
    check_stdin("cap_ere_bounds", ["-E", r"s/([a-z]{2,3})([0-9]{2})/\2-\1/g"], b"ab12 xyz34 a5\n")
    check_stdin("cap_ere_reuse_group", ["-E", r"/(b)/s//[\1]/"], abc)
    check_stdin("cap_bre_pat_backref", [r"s/\(.\)\1/DUP/g"], b"aabccdeeff\n")
    check_stdin("cap_bre_pat_backref_repl", [r"s/\([a-z]\)\1/[\1]/g"], b"aabbcc\n")
    check_stdin("cap_ere_no_H_backref", ["-E", r"s/(.)\1/X/"], b"abbc\n")
    check_stdin("cap_ere_H_backref", ["-E", "-H", r"s/(.)\1/X/"], b"abbc\n")
    check_stdin("bre_quant_exact", [r"s/a\{3\}/X/"], b"aa aaa aaaa\n")
    check_stdin("bre_quant_range", [r"s/a\{2,3\}/X/g"], b"a aa aaa aaaa\n")
    check_stdin("bre_quant_min", [r"s/a\{2,\}/X/g"], b"a aa aaaa\n")
    check_stdin("bre_lit_meta", ["s/a+b?c|d(e){2}/OK/"], b"a+b?c|d(e){2}\n")
    check_stdin("bre_star_first", ["s/*a/X/"], b"*a aa\n")
    check_stdin("bre_caret_mid", ["s/a^b/X/"], b"a^b ab\n")
    check_stdin("bre_dollar_mid", ["s/a$b/X/"], b"a$b ab\n")
    check_stdin("cls_posix_digit", [r"s/[[:digit:]]/D/g"], b"a1b2c\n")
    check_stdin("cls_posix_alpha_cap", ["-E", r"s/([[:alpha:]]+)/<\1>/g"], b"hi 123 bye\n")
    check_stdin("cls_posix_space", ["-E", r"s/[[:space:]]+/_/g"], b"a  \t b\n")
    check_stdin("cls_neg_bracket", ["s/[^0-9]/./g"], b"a1b2c3\n")
    check_stdin("cls_rbracket_first", ["s/[]a]/X/g"], b"a]b\n")
    check_stdin("cls_dash_edge", ["s/[-a]/X/g"], b"-ab\n")

    # =====================================================================
    # 3. `y///` transliteration (10 tests)
    # =====================================================================
    check_stdin("y_basic", ["y/abc/XYZ/"], b"abcdef\n")
    check_stdin("y_upper", ["y/abcdefghijklmnopqrstuvwxyz/ABCDEFGHIJKLMNOPQRSTUVWXYZ/"], sample)
    check_stdin("y_delim_pipe", ["y|a/b|X_Y|"], b"a/b/a\n")
    check_stdin("y_esc_delim", [r"y/a\/b/X_Y/"], b"a/b\n")
    check_stdin("y_esc_bs", [r"y/a\\/XY/"], b"a\\b\n")
    check_stdin("y_esc_tab", [r"y/\t/ /"], b"a\tb\tc\n")
    check_stdin("y_esc_nl", [r"y/a\nb/X_Y/"], b"a\nb\n")
    check_stdin("y_multiline_nl", ["N", "-e", r"y/\n/:/"], b"a\nb\nc\nd\n")
    check_stdin("y_addr", ["2y/a-z/A-Z/"], b"abc\na-z\nxyz\n")
    check_stdin("y_dup_src", ["y/aa/bc/"], b"aaa\n")

    # =====================================================================
    # 4. Addresses & ranges & `!` negation (30 tests)
    # =====================================================================
    check_stdin("addr_line_2", ["-n", "2p"], nums)
    check_stdin("addr_line_0", ["-n", "0p"], nums)
    check_stdin("addr_line_0_range", ["-n", "0,2p"], nums)
    check_stdin("addr_line_oob", ["-n", "99p"], nums)
    check_stdin("addr_dollar", ["-n", "$p"], nums)
    check_stdin("addr_range_num", ["-n", "2,4p"], nums)
    check_stdin("addr_range_dollar", ["-n", "3,$p"], nums)
    check_stdin("addr_range_rev", ["-n", "3,1p"], nums)
    check_stdin("addr_range_same", ["-n", "2,2p"], nums)
    check_stdin("addr_plus_2", ["-n", "2,+2p"], nums)
    check_stdin("addr_plus_0", ["-n", "2,+0p"], nums)
    check_stdin("addr_re_plus", ["-n", "/2/,+2p"], nums)
    check_stdin("addr_re_slash", ["-n", "/foo/p"], sample)
    check_stdin("addr_re_icase_I", ["-n", "/FOO/Ip"], sample)
    check_stdin("addr_re_alt_hash", ["-n", r"\#b#p"], abc)
    check_stdin("addr_re_alt_pipe", ["-n", r"\|bar|p"], sample)
    check_stdin("addr_re_alt_esc", ["-n", r"\#a\#b#p"], b"a#b\naxb\n")
    check_stdin("addr_re_alt_icase", ["-n", r"\@FOO@Ip"], sample)
    check_stdin("addr_range_re_re", ["-n", "/a/,/b/p"], b"x\na\ny\nb\nz\na\nw\n")
    check_stdin("addr_range_re_same", ["-n", "/a/,/a/p"], b"a\nb\na\nc\n")
    check_stdin("addr_range_num_re", ["-n", "2,/b/p"], b"a\nb\nc\nb\nd\n")
    check_stdin("addr_range_re_num_past", ["-n", "/c/,2p"], abcd)
    check_stdin("addr_range_re_num_fut", ["-n", "/b/,4p"], b"1\nb\n3\n4\n5\n")
    check_stdin("addr_range_re_dollar", ["-n", "/gamma/,$p"], sample)
    check_stdin("addr_empty_after_s", ["s/a/A/; //p"], b"a\nb\n")
    check_stdin("neg_1addr", ["-n", "2!p"], abc)
    check_stdin("neg_dollar", ["-n", "$!p"], abc)
    check_stdin("neg_range_num", ["-n", "2,4!p"], nums)
    check_stdin("neg_range_re", ["-n", "/b/,/c/!p"], abcd)
    check_stdin("neg_double_bang_space", ["-n", "2 ! ! p"], abc)

    # =====================================================================
    # 5. Core commands: d, D, p, P, =, n, N, q, l (32 tests)
    # =====================================================================
    check_stdin("cmd_d_single", ["2d"], abc)
    check_stdin("cmd_d_dollar", ["$d"], abc)
    check_stdin("cmd_d_range", ["2,4d"], nums)
    check_stdin("cmd_d_re", ["/foo/d"], sample)
    check_stdin("cmd_d_neg", ["/foo/!d"], sample)
    check_stdin("cmd_D_single", ["D"], abc)
    check_stdin("cmd_D_multi", ["N; D"], abc)
    check_stdin("cmd_P_single", ["-n", "P"], abc)
    check_stdin("cmd_P_multi", ["-n", "N; P"], abcd)
    check_stdin("cmd_eq_all", ["="], abc)
    check_stdin("cmd_eq_quiet", ["-n", "/foo/="], sample)
    check_stdin("cmd_eq_dollar", ["-n", "$="], sample)
    check_stdin("cmd_n_default", ["n"], abc)
    check_stdin("cmd_n_quiet", ["-n", "n; p"], abcd)
    check_stdin("cmd_n_eof_odd", ["-n", "n; p"], abc)
    check_stdin("cmd_n_with_sub", ["n; s/^/>/"], abcd)
    check_stdin("cmd_N_1line", ["N"], b"only\n")
    check_stdin("cmd_N_2lines", ["N"], b"one\ntwo\n")
    check_stdin("cmd_N_3lines", ["N"], b"one\ntwo\nthree\n")
    check_stdin("cmd_N_3lines_p", ["p; N"], b"one\ntwo\nthree\n")
    check_stdin("cmd_N_quiet", ["-n", "N; p"], abc)
    check_stdin("cmd_N_sub_nl", ["N; s/a\\nb/AB/"], b"a\nb\nc\nd\n")
    check_stdin("cmd_N_dot_nl", ["N; s/a.b/AB/"], b"a\nb\n")
    check_stdin("cmd_N_caret_dollar", ["N; s/^b/B/; s/a$/A/"], b"a\nb\n")
    check_stdin("cmd_q_line3", ["3q"], nums)
    check_stdin("cmd_q_quiet", ["-n", "2p; 3q"], nums)
    check_stdin("cmd_q_empty", ["q"], b"")
    check_stdin("cmd_l_escapes", ["-n", "l"], b"a\tb\\c\r\x07\x08\x0b\x0c\x01\x1b$\x7f\n", env={"LC_ALL": "C"})
    check_stdin("cmd_l_multiline", ["-n", "N; l"], b"a\nb\n", env={"LC_ALL": "C"})
    check_stdin("cmd_l_fold_58", ["-n", "l"], (b"a" * 58) + b"\n", env={"LC_ALL": "C"})
    check_stdin("cmd_l_fold_59", ["-n", "l"], (b"a" * 59) + b"\n", env={"LC_ALL": "C"})
    check_stdin("cmd_l_fold_60", ["-n", "l"], (b"a" * 60) + b"\n", env={"LC_ALL": "C"})
    check_stdin("cmd_l_fold_tab", ["-n", "l"], (b"a" * 58) + b"\tb\n", env={"LC_ALL": "C"})
    check_stdin("cmd_l_fold_cols80", ["-n", "l"], (b"x" * 90) + b"\n", env={"LC_ALL": "C", "COLUMNS": "80"})

    # =====================================================================
    # 6. Hold space: h, H, g, G, x (10 tests)
    # =====================================================================
    check_stdin("hold_h_g", ["1h; 3g"], abc)
    check_stdin("hold_H_x", ["H; $!d; x; s/^\\n//"], abc)
    check_stdin("hold_G_doublespace", ["G"], abc)
    check_stdin("hold_x_empty", ["x"], abc)
    check_stdin("hold_x_prev_line", ["x; 1d"], abcd)
    check_stdin("hold_save_first_append_last", ["1h; $G"], abcd)
    check_stdin("hold_swap_pairs", ["h; n; p; g"], abcd)
    check_stdin("hold_tac", ["1!G; h; $!d"], nums)
    check_stdin("hold_copy_range", ["2,3H; $g"], nums)
    check_stdin("hold_clear_pat", ["g"], abc)

    # =====================================================================
    # 7. Labels, branching (`:`, `b`, `t`), grouping `{ }`, comments (18 tests)
    # =====================================================================
    check_stdin("br_b_end", ["2b\ns/^/>/"], abc)
    check_stdin("br_b_label", ["s/a/A/\nb done\ns/b/B/\n:done"], b"a\nb\n")
    check_stdin("br_t_taken", ["s/a/A/\nt done\ns/b/B/\n:done"], b"ab\nbc\n")
    check_stdin("br_t_end", ["s/a/A/\nt\ns/b/B/"], b"ab\nbc\n")
    check_stdin("br_t_resets_flag", ["s/a/A/\nt next\n:next\nt skip\ns/A/X/\n:skip"], b"a\n")
    check_stdin("br_t_loop_multi_e", ["-e", ":top", "-e", "s/aa/a/", "-e", "t top"], b"aaaaa\n")
    check_stdin("br_b_loop", [":loop\ns/a/b/\n/a/b loop"], b"aaaa\n")
    check_stdin("grp_basic", ["2{s/b/B/; p;}"], abc)
    check_stdin("grp_range", ["2,3{s/^/[/; s/$/]/;}"], abcd)
    check_stdin("grp_nested", ["1,3{ /b/{ s/b/B/; p; }; }"], abcd)
    check_stdin("grp_nested_3", ["1,4{ 2,4{ /c/{ s/c/CCC/; }; }; }"], abcd)
    check_stdin("grp_neg", ["2!{s/^/>/;}"], abc)
    check_stdin("grp_neg_range", ["2,3!{s/^/OUT:/;}"], abcd)
    check_stdin("grp_with_t", ["{s/a/A/\nt\n}\ns/b/B/"], b"ab\nbc\n")
    check_stdin("cmt_hash_n", ["#n\n2p"], abc)
    check_stdin("cmt_hash_line2_not_quiet", ["1p\n#n\n2p"], abc)
    check_stdin("cmt_basic", ["# skip line 2\n2d\n# done"], abc)
    check_stdin("cmt_after_cmd", ["s/a/A/; # replace a\ns/b/B/"], abc)

    # =====================================================================
    # 8. Text commands: `a\`, `i\`, `c\` (20 tests)
    # =====================================================================
    check_stdin("text_a_single", ["2a\\\nAFTER"], abc)
    check_stdin("text_a_multi", ["2a\\\nL1\\\nL2"], abc)
    check_stdin("text_a_quiet", ["-n", "2a\\\nAFTER"], abc)
    check_stdin("text_a_then_d", ["2{a\\\nAFTER\nd\n}"], abc)
    check_stdin("text_a_then_q", ["2{a\\\nAFTER\nq\n}"], abc)
    check_stdin("text_a_then_i", ["2{a\\\nAFTER\ni\\\nBEFORE\n}"], abc)
    check_stdin("text_a_with_N_eof", ["a\\\nAPP\nN"], b"only\n")
    check_stdin("text_a_with_N_mid", ["1a\\\nAPP\nN"], b"one\ntwo\n")
    check_stdin("text_a_escapes", ["2a\\\n  indented\\\\end\\nlit"], abc)
    check_stdin("text_a_leading_sp", ["2a\\\n\\   sp"], abc)
    check_stdin("text_i_single", ["2i\\\nBEFORE"], abc)
    check_stdin("text_i_multi", ["2i\\\nL1\\\nL2"], abc)
    check_stdin("text_i_quiet", ["-n", "2i\\\nBEFORE"], abc)
    check_stdin("text_c_0addr", ["c\\\nR"], b"1\n2\n")
    check_stdin("text_c_1addr", ["2c\\\nREPL"], abc)
    check_stdin("text_c_multi", ["2c\\\nL1\\\nL2"], abc)
    check_stdin("text_c_range", ["2,3c\\\nREPL"], abcd)
    check_stdin("text_c_range_dollar", ["2,$c\\\nREPL"], abcd)
    check_stdin("text_c_range_open_eof", ["/b/,/z/c\\\nREPL"], abcd)
    check_stdin("text_c_range_nomatch", ["5,6c\\\nREPL"], abc)
    check_stdin("text_c_neg_1addr", ["2!c\\\nR"], abc)
    check_stdin("text_c_neg_range", ["2,3!c\\\nR"], nums)
    check_stdin("text_c_neg_range_eof", ["2,5!c\\\nR"], nums)
    check_stdin("text_c_quiet", ["-n", "2c\\\nREPL"], abc)

    # =====================================================================
    # 9. File I/O: `r`, `w`, `s///w`, `-a` (8 tests)
    # =====================================================================
    tmp_r = tempfile.mkdtemp(prefix="ultrased_r_")
    try:
        rf = os.path.join(tmp_r, "ins.txt")
        open(rf, "wb").write(b"INSERTED_1\nINSERTED_2\n")
        check_stdin("cmd_r_basic", [f"2r {rf}"], abc)
        check_stdin("cmd_r_quiet", ["-n", f"2r {rf}"], abc)
        check_stdin("cmd_r_missing", ["1r /nonexistent_ultrased_missing_xyz"], abc)
    finally:
        shutil.rmtree(tmp_r, ignore_errors=True)

    check_wfile("cmd_w_match", ["2w {W}"], [], abc)
    check_wfile("cmd_w_trunc_nomatch", ["99w {W}"], ["-n"], abc)
    check_wfile("cmd_w_delay_a", ["99w {W}"], ["-a", "-n"], abc)
    check_wfile("cmd_w_s_flag_match", ["s/foo/FOO/w {W}"], [], sample)
    check_wfile("cmd_w_s_flag_nomatch", ["s/zzz/ZZZ/w {W}"], [], sample)
    check_wfile("cmd_w_s_flag_delay_a", ["s/zzz/ZZZ/w {W}"], ["-a"], sample)
    check_wfile("cmd_w_same_twice", ["-e", "1w {W}", "-e", "3w {W}"], ["-n"], abc)
    check_wfile("cmd_w_no_nl", ["2w {W}"], [], b"a\nb")

    # =====================================================================
    # 10. Classic sed one-liners (12 tests)
    # =====================================================================
    check_stdin("classic_tac", ["1!G; h; $!d"], b"first\nsecond\nthird\nfourth\n")
    check_stdin("classic_uniq", [r"$!N; /^\(.*\)\n\1$/!P; D"], b"a\na\nb\nc\nc\nc\nd\na\n")
    check_stdin("classic_commify", [":a\n" + r"s/\(.*[0-9]\)\([0-9]\{3\}\)/\1,\2/" + "\nta"], b"1234567890\n12345\n999\n1000\n")
    check_stdin("classic_double_space", ["G"], b"one\ntwo\nthree\n")
    check_stdin("classic_strip_blank", ["/^$/d"], b"a\n\nb\n\n\nc\n")
    check_stdin("classic_strip_ws_blank", ["/^[ \t]*$/d"], b"a\n   \n\t\nb\n")
    check_stdin("classic_join_cont", [":a\n/\\\\$/N; s/\\\\\\n//; ta"], b"foo \\\nbar \\\nbaz\nok\n")
    check_stdin("classic_trim_ws", ["s/^[ \t]*//; s/[ \t]*$//"], b"  hello world  \n\tfoo\t\n")
    check_stdin("classic_strip_html", ["s/<[^>]*>//g"], b"<p>Hello <b>world</b>!</p>\n")
    check_stdin("classic_collapse_blanks", ["/^$/{N; /^\\n$/D;}"], b"a\n\n\n\nb\n\nc\n")
    check_stdin("classic_rev_chars", [r"/\n/!G; s/\(.\)\(.*\n\)/&\2\1/; //D; s/.//"], b"hello\nabcd\nx\n")
    check_stdin("classic_odd_lines", ["-n", "p; n"], nums)

    # =====================================================================
    # 11. Trailing newline, empty input, CLI flags, -f, multi-file, -i/-I (35 tests)
    # =====================================================================
    check_stdin("edge_empty_input", ["s/a/b/g"], b"")
    check_stdin("edge_single_nl", ["s/^/X/"], b"\n")
    check_stdin("edge_no_nl_sub_lit_g", ["s/foo/bar/g"], b"foo 1\nfoo 2")
    check_stdin("edge_no_nl_sub_lit_1", ["s/foo/bar/"], b"foo foo\nfoo 2")
    check_stdin("edge_no_nl_sub_re_g", ["-E", "s/[0-9]+/N/g"], b"a1\nb2")
    check_stdin("edge_no_nl_y", ["y/ab/AB/"], b"a\nb")
    check_stdin("edge_no_nl_range_del", ["1,1d"], b"a\nb")
    check_stdin("edge_no_nl_range_del_last", ["2,2d"], b"a\nb")
    check_stdin("edge_no_nl_range_print", ["-n", "2,2p"], b"a\nb")
    check_stdin("edge_no_nl_pat_del", ["/a/d"], b"a\nb")
    check_stdin("edge_no_nl_pat_print", ["-n", "/b/p"], b"a\nb")
    check_stdin("edge_no_nl_p", ["-n", "$p"], b"a\nb")
    check_stdin("edge_no_nl_P", ["-n", "P"], b"a\nb")
    check_stdin("edge_no_nl_P_multi", ["-n", "N; P"], b"a\nb")
    check_stdin("edge_no_nl_eq", ["="], b"a\nb")
    check_stdin("edge_no_nl_append", ["$a\\\nTAIL"], b"a\nb")
    check_stdin("edge_no_nl_s_p", ["-n", "s/b/B/p"], b"a\nb")
    check_stdin("edge_no_nl_sub_nl", [r"s/b/B\nC/"], b"a\nb")
    check_stdin("edge_empty_script", [""], abc)
    check_stdin("edge_no_args", [], abc)
    check_stdin("edge_only_n", ["-n"], abc)
    check_stdin("cli_combined_nE", ["-nE", "/a|c/p"], abc)
    check_stdin("cli_combined_ne", ["-ne", "2p"], abc)
    check_stdin("cli_attached_e", ["-e2p", "-n"], abc)
    check_stdin("cli_l_u_flags", ["-l", "-u", "s/a/A/"], abc)
    check_stdin("cli_double_dash", ["--", "s/a/A/"], abc)

    # -f script file & interleaved -e/-f order
    tmp_f = tempfile.mkdtemp(prefix="ultrased_sf_")
    try:
        sf = os.path.join(tmp_f, "script.sed")
        open(sf, "wb").write(b"# script file\ns/a/A/\n2d\n")
        check_stdin("cli_f_file", ["-f", sf], abc)
        sf2 = os.path.join(tmp_f, "s2.sed")
        open(sf2, "wb").write(b"s/a/A/\n")
        check_stdin("cli_e_then_f", ["-e", "s/A/X/", "-f", sf2], b"a\n")
        check_stdin("cli_f_then_e", ["-f", sf2, "-e", "s/A/X/"], b"a\n")
        check_stdin("cli_f_attached", [f"-f{sf}"], abc)
        # -f - reading script from stdin while processing input file!
        in_f = os.path.join(tmp_f, "in.txt")
        open(in_f, "wb").write(b"alpha\nbeta\ngamma\n")
        check_stdin("cli_f_stdin_script", ["-f", "-", in_f], b"s/a/A/g\n2d\n")
    finally:
        shutil.rmtree(tmp_f, ignore_errors=True)

    # Multi-file continuous line numbering, $, trailing \n, missing file
    check_files("mf_eq", ["-n", "="], [b"a1\na2\n", b"b1\nb2\n"])
    check_files("mf_dollar", ["-n", "$p"], [b"a1\na2\n", b"b1\nb2\n"])
    check_files("mf_dollar_empty_last", ["-n", "$p"], [b"a1\na2\n", b""])
    check_files("mf_no_nl_first", ["s/^/>/"], [b"a1\na2", b"b1\nb2\n"])
    check_files("mf_no_nl_both", ["s/^/>/"], [b"a1\na2", b"b1\nb2"])
    check_files("mf_no_nl_empty_last", ["s/^/>/"], [b"a1\na2", b""])
    check_files("mf_range_spans", ["-n", "2,4p"], [b"1\n2\n", b"3\n4\n5\n"])
    check_files("mf_missing_then_ok", ["s/o/O/"], [None, b"ok\n"])

    # In-place -i and -I
    check_inplace("ip_empty_ext", ["-i", "", "s/foo/BAR/g"], [b"one foo\ntwo foo\n"], "")
    check_inplace("ip_bak_ext", ["-i", ".bak", "s/foo/BAR/g"], [b"one foo\ntwo foo\n"], ".bak")
    check_inplace("ip_attached_bak", ["-i.bak", "s/foo/BAR/g"], [b"one foo\ntwo foo\n"], ".bak")
    check_inplace("ip_multi_reset", ["-i", "", "1s/^/ONE:/; $s/$/:END/"], [b"a1\na2\n", b"b1\nb2\n"], "")
    check_inplace("ip_capI_empty", ["-I", "", "1s/^/ONE:/; $s/$/:END/"], [b"a1\na2\n", b"b1\nb2\n"], "")
    check_inplace("ip_capI_bak", ["-I", ".bak", "s/a/A/g"], [b"a1\na2\n", b"b1\na3\n"], ".bak")

    # =====================================================================
    # 12. Error exit codes (22 tests)
    # =====================================================================
    check_err("err_bad_flag", ["-Z", "p"])
    check_err("err_missing_e_arg", ["-e"])
    check_err("err_missing_f_arg", ["-f"])
    check_err("err_missing_i_arg", ["-i"])
    check_err("err_missing_f_file", ["-f", "/nonexistent_ultrased_script_xyz"])
    check_err("err_unterm_s_pat", ["s/abc"])
    check_err("err_unterm_s_repl", ["s/abc/def"])
    check_err("err_s_bs_delim", [r"s\a\b\\"])
    check_err("err_s_2g", ["s/a/b/2g"])
    check_err("err_s_g2", ["s/a/b/g2"])
    check_err("err_s_bad_flag", ["s/a/b/z"])
    check_err("err_s_undef_backref", [r"s/b/\1/"])
    check_err("err_s_reuse_undef_backref", [r"/foo/s//\1/"], b"foo\n")
    check_err("err_s_empty_no_prev", ["s//X/"])
    check_err("err_dash_missing_file", ["s/a/A/", "-"])
    check_err("err_y_len_mismatch", ["y/ab/x/"])
    check_err("err_y_unterm", ["y/ab/cd"])
    check_err("err_undef_label", ["b nope"])
    check_err("err_unclosed_brace", ["1{p"])
    check_err("err_extra_brace", ["p}"])
    check_err("err_q_2addr", ["1,2q"])
    check_err("err_eq_2addr", ["1,2="])
    check_err("err_a_no_bs", ["2a hello"])
    check_err("err_a_same_line", [r"2a\hello"])
    check_err("err_bad_cmd", ["Q"])

    total = passed + failed
    print(f"\nDIFFERENTIAL TESTS: {passed}/{total} PASSED (byte-for-byte vs macOS /usr/bin/sed)")
    if failed:
        print(f"FAILED COUNT: {failed}")
        sys.exit(1)

    # =====================================================================
    # 13. Benchmarks (5-run median) on 50k & 200k line workloads!
    # =====================================================================
    tmp_b = tempfile.mkdtemp(prefix="ultrased_bench_")
    try:
        bf50 = os.path.join(tmp_b, "big50k.txt")
        with open(bf50, "wb") as f:
            for i in range(50000):
                f.write(f"row_{i:05d} user=alice status=ok amount={i * 7} tag=foo\n".encode())

        bf200 = os.path.join(tmp_b, "big200k.txt")
        chunk = open(bf50, "rb").read()
        with open(bf200, "wb") as f:
            for _ in range(4):
                f.write(chunk)

        def bench(cmd, reps=5):
            # Warmup 1 run
            subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        print("\n--- BENCHMARK (5-run median) vs macOS /usr/bin/sed ---")
        workloads = [
            ("50k  lit s///g  ", ["s/alice/bob/g", bf50]),
            ("50k  lit s///   ", ["s/alice/bob/", bf50]),
            ("50k  ere s///g  ", ["-E", "s/[0-9]+/NUM/g", bf50]),
            ("50k  y///       ", ["y/abcdefghijklmnopqrstuvwxyz/ABCDEFGHIJKLMNOPQRSTUVWXYZ/", bf50]),
            ("50k  /pat/d     ", ["/row_123/d", bf50]),
            ("50k  -n /pat/p  ", ["-n", "/row_123/p", bf50]),
            ("50k  100,50000p ", ["-n", "100,50000p", bf50]),
            ("50k  10k,40kd   ", ["10000,40000d", bf50]),
            ("200k lit s///g  ", ["s/alice/bob/g", bf200]),
            ("200k ere s///g  ", ["-E", "s/[0-9]+/NUM/g", bf200]),
            ("200k y///       ", ["y/abcdefghijklmnopqrstuvwxyz/ABCDEFGHIJKLMNOPQRSTUVWXYZ/", bf200]),
            ("200k /pat/d     ", ["/row_123/d", bf200]),
            ("200k 100,50000p ", ["-n", "100,50000p", bf200]),
        ]
        for label, args in workloads:
            ts = bench([SED] + args)
            tu = bench([EXE] + args)
            print(f"  {label} | sed={ts:7.2f} ms | ultrased={tu:6.2f} ms | {ts/tu:5.2f}x")
    finally:
        shutil.rmtree(tmp_b, ignore_errors=True)


if __name__ == "__main__":
    main()
