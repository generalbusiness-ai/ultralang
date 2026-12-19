#!/usr/bin/env python3
"""Comprehensive differential torture test suite (200+ tests) + 100k-line benchmark
for examples/ultraawk vs macOS /usr/bin/awk."""
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1]
AWK = "/usr/bin/awk"
passed = 0
failed = 0


def norm_lines(b, sort_out):
    if not sort_out:
        return b
    lines = b.splitlines(keepends=True)
    lines.sort()
    return b"".join(lines)


def check_stdin(name, args, stdin_data, sort_out=False, env=None):
    global passed, failed
    r_a = subprocess.run([AWK] + args, input=stdin_data, capture_output=True, env=env)
    r_u = subprocess.run([EXE] + args, input=stdin_data, capture_output=True, env=env)
    out_a = norm_lines(r_a.stdout, sort_out)
    out_u = norm_lines(r_u.stdout, sort_out)
    if r_a.returncode == r_u.returncode and out_a == out_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  awk      rc={r_a.returncode} out={r_a.stdout[:240]!r} err={r_a.stderr[:120]!r}")
        print(f"  ultraawk rc={r_u.returncode} out={r_u.stdout[:240]!r} err={r_u.stderr[:120]!r}")


def check_files(name, args, file_list, stdin_data=b"", sort_out=False, env=None):
    global passed, failed
    r_a = subprocess.run([AWK] + args + file_list, input=stdin_data, capture_output=True, env=env)
    r_u = subprocess.run([EXE] + args + file_list, input=stdin_data, capture_output=True, env=env)
    out_a = norm_lines(r_a.stdout, sort_out)
    out_u = norm_lines(r_u.stdout, sort_out)
    if r_a.returncode == r_u.returncode and out_a == out_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args} files={file_list}")
        print(f"  awk      rc={r_a.returncode} out={r_a.stdout[:240]!r} err={r_a.stderr[:120]!r}")
        print(f"  ultraawk rc={r_u.returncode} out={r_u.stdout[:240]!r} err={r_u.stderr[:120]!r}")


def check_rc_only(name, args, stdin_data=b""):
    global passed, failed
    r_a = subprocess.run([AWK] + args, input=stdin_data, capture_output=True)
    r_u = subprocess.run([EXE] + args, input=stdin_data, capture_output=True)
    if r_a.returncode == r_u.returncode and r_a.stdout == r_u.stdout:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  awk      rc={r_a.returncode} out={r_a.stdout[:200]!r} err={r_a.stderr[:120]!r}")
        print(f"  ultraawk rc={r_u.returncode} out={r_u.stdout[:200]!r} err={r_u.stderr[:120]!r}")


def check_custom(name, fn):
    global passed, failed
    ok, msg = fn()
    if ok:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: {msg}")


def main():
    global passed, failed
    csv_sample = (
        b"alpha,eng,100,foo\n"
        b"beta,ops,250,bar\n"
        b"gamma,eng,300,foo bar\n"
        b"delta,sales,50,baz\n"
        b"epsilon,ops,150,FOO\n"
    )
    ws_sample = (
        b"  alpha   10   foo  \n"
        b"\tbeta\t\t2\tbar\n"
        b"gamma 010 baz\n"
        b"   \n"
        b"delta 0 qux\n"
    )
    float_csv = (
        b"eng,1.5,10\n"
        b"ops,2.25,20\n"
        b"eng,0.75,30\n"
        b"sales,-1.25,5\n"
        b"ops,3.5,15\n"
    )

    # =========================================================================
    # 1. Field splitting (FS)
    # =========================================================================
    check_stdin("fs_ws_default", ['{ print NR, NF, "<" $1 ">", "<" $2 ">", "<" $3 ">" }'], ws_sample)
    check_stdin("fs_attached_comma", ["-F,", "{ print $3, $1, NF }"], csv_sample)
    check_stdin("fs_separate_comma", ["-F", ",", "{ print $1, $4 }"], csv_sample)
    check_stdin("fs_multichar_lit", ["-F::", "{ print NF, $1, $2, $3 }"], b"a::b::c\nx::y\n\n")
    check_stdin("fs_multichar_regex", ["-F", "-+", "{ print NF, $1, $2, $3 }"], b"a--b---c\nx-y\n")
    check_stdin("fs_regex_class", ["-F", "[,;:]+", "{ print NF, $1, $2, $3, $4 }"], b"a,b;;c:d\n")
    check_stdin("fs_tab_escape", ["-F", "\\t", "{ print NF, $2, $1 }"], b"one\ttwo\tthree\n")
    check_stdin("fs_tab_leading_empty", ["-F", "\\t", '{ print NF, "<"$1">", "<"$2">" }'], b"\ta\tb\n")
    check_stdin("fs_octal_escape", ["-F", "\\054", "{ print NF, $1, $2 }"], b"x,y,z\n")
    check_stdin("fs_empty_fields", ["-F,", '{ print NF, "<"$1">", "<"$2">", "<"$3">", "<"$4">" }'], b"a,,b,\n\n")
    check_stdin("fs_empty_chars", ['BEGIN { FS = "" } { print NF, $1, $2, $3, $4 }'], b"abcd\n")
    check_stdin("fs_changed_in_begin", ['BEGIN { FS = ","; OFS = "|"; ORS = ";\\n" } { print $1, $3 }'], csv_sample)
    check_stdin("fs_changed_mid_run", ['NR == 1 { print $1, $2; FS = "," } NR > 1 { print $1, $2 }'], b"a b\nc,d\ne,f\n")
    check_stdin("fs_whitespace_only_line", ["{ print NR, NF }"], b"   \t  \nhello\n\n")

    # =========================================================================
    # 2. Record separators (RS, ORS, paragraph mode)
    # =========================================================================
    check_stdin("rs_colon_trailing", ['BEGIN { RS = ":" } { print NR, "<" $0 ">" }'], b"a:b:c:")
    check_stdin("rs_colon_no_trailing", ['BEGIN { RS = ":" } { print NR, "<" $0 ">" }'], b"a:b:c")
    check_stdin("rs_semicolon_with_fs", ['BEGIN { RS = ";"; FS = "=" } { print NR, $1, $2 }'], b"k1=v1;k2=v2;k3=v3;")
    check_stdin("rs_empty_para_ws", ['BEGIN { RS = "" } { print NR, NF, "<"$1">", "<"$2">", "<"$3">", "<"$4">" }'], b"\n\na b\nc d\n\n\ne\nf\n\n")
    check_stdin("rs_empty_para_comma", ['BEGIN { RS = ""; FS = "," } { print NR, NF, "<"$1">", "<"$2">", "<"$3">", "<"$4">" }'], b"a,b\nc,d\n\ne,f\n")
    check_stdin("rs_empty_para_colon", ['BEGIN { RS = ""; FS = ":" } { print NR, NF, $1, $2, $3 }'], b"x:y\nz\n\n1:2:3\n")
    check_stdin("rs_empty_para_single", ['BEGIN { RS = "" } { print NR, "<" $0 ">" }'], b"hello\nworld\n")
    check_stdin("rs_empty_para_leading_blanks", ['BEGIN { RS = "" } { print NR, "<" $0 ">" }'], b"\n\n\nfoo\nbar\n\n\n\nbaz\n\n")
    check_stdin("rs_empty_para_all_blanks", ['BEGIN { RS = "" } { print NR } END { print "END", NR }'], b"\n\n\n")
    check_stdin("ors_empty", ['BEGIN { ORS = "" } { print $1 }'], b"a\nb\nc\n")
    check_stdin("ors_custom_str", ['BEGIN { ORS = " | " } { print $1 } END { printf "\\n" }'], b"a\nb\nc\n")
    check_stdin("no_trailing_nl", ["-F,", "{ print NR, $1, $2 }"], b"a,1\nb,2")

    # =========================================================================
    # 3. Program structure, patterns & syntax
    # =========================================================================
    check_stdin("begin_only", ['BEGIN { print "hello", 42 }'], b"")
    check_stdin("end_only", ['END { print "lines:", NR }'], csv_sample)
    check_stdin("empty_input_end", ["END { print NR }"], b"")
    check_stdin("empty_prog_stdin", [""], b"a\nb\n")
    check_stdin("begin_main_end", ['BEGIN { s = 0; print "start" } -1 < 0 { s += $3 } END { print "sum=" s }'], csv_sample)
    check_stdin("multi_begin_end", ["BEGIN { x = 1 } BEGIN { x += 2 } END { print x } END { print x * 10 }"], b"a\n")
    check_stdin("pattern_only_regex", ["/eng/"], csv_sample)
    check_stdin("pattern_only_expr", ["-F,", "$3 >= 150"], csv_sample)
    check_stdin("pattern_only_nr", ["NR % 2 == 1"], csv_sample)
    check_stdin("range_pattern", ["-F,", "/beta/, /delta/ { print NR, $1 }"], csv_sample)
    check_stdin("range_same_line", ["/a/, /a/ { print NR, $0 }"], b"x\na\nb\na\ny\n")
    check_stdin("range_multi_occ", ["/start/, /stop/ { print NR, $0 }"], b"0\nstart\n1\nstop\n2\nstart\n3\nstop\n4\n")
    check_stdin("range_unclosed_eof", ["/start/, /never/ { print NR, $0 }"], b"a\nstart\nb\nc\n")
    check_stdin("multiline_continuation", ["BEGIN { x = 1 + \\\n 2 * 3; y = 1 &&\n 2; print x, y }"], b"")
    check_stdin("comments_everywhere", ["# top\nBEGIN { # mid\n x = 7 # inline\n print x }\n# end"], b"")
    check_stdin("multi_rules_same_line", ["-F,", "$3 >= 100 { print \"A:\" $1 } $2 == \"ops\" { print \"B:\" $1 }"], csv_sample)

    # =========================================================================
    # 4. Dynamic fields, $0/$i/NF mutation, special variables
    # =========================================================================
    check_stdin("dynamic_fields", ["-F,", "{ print $NF, $(NF - 1), $10 }"], csv_sample)
    check_stdin("field_expr_idx", ["-F,", "{ i = 2; print $(i), $(i + 1), $(0) }"], csv_sample)
    check_stdin("mutate_field_rebuild", ["-F,", 'BEGIN { OFS = ":" } { $2 = "X"; print $0; print NF }'], b"a,b,c\n")
    check_stdin("extend_field", ["-F,", '{ $5 = "END"; print $0, NF }'], b"a,b\n")
    check_stdin("mutate_line0_resplit", ["-F,", '{ $0 = "10,20,30"; print NF, $2 + $3 }'], b"x\n")
    check_stdin("mutate_field_assign_op", ["-F,", '{ $3 += 50; print $0 }'], b"a,b,100\n")
    check_stdin("mutate_field_incdec", ["-F,", '{ print $2++, ++$2, $0 }'], b"a,5,c\n")
    check_stdin("nf_shrink", ["-F,", 'BEGIN { OFS = ":" } { NF = 2; print NF, "<"$0">", "<"$3">" }'], b"a,b,c,d\n")
    check_stdin("nf_grow", ["-F,", 'BEGIN { OFS = ":" } { NF = 5; print NF, "<"$0">" }'], b"a,b\n")
    check_stdin("nf_zero", ["-F,", '{ NF = 0; print NF, "<"$0">" }'], b"a,b,c\n")
    check_stdin("nf_decrement", ["-F,", 'BEGIN { OFS = "," } { NF--; print NF, $0 }'], b"a,b,c\n")
    check_stdin("ofmt_convfmt", ['BEGIN { x = 1/3; print x, "" x; OFMT = "%.2f"; print x; CONVFMT = "%.3f"; print "" x }'], b"")
    check_stdin("ofmt_ignores_ints", ['BEGIN { OFMT = "%.2f"; print 5, 5.0, 5.5, 1000000, -0.0 }'], b"")
    check_stdin("subsep_custom", ['BEGIN { SUBSEP = "::"; a[1, 2, 3] = "ok"; for (k in a) print k, a[k] }'], b"")
    check_stdin("subsep_default", ['BEGIN { a[1, 2] = "v"; for (k in a) print length(k), index(k, "\\034") }'], b"")
    check_stdin("environ_path", ['BEGIN { print ("PATH" in ENVIRON) }'], b"")
    check_stdin(
        "environ_custom",
        ['BEGIN { print ENVIRON["ULTRAAWK_E1"], ("ULTRAAWK_E1" in ENVIRON), ("ULTRAAWK_MISSING_999" in ENVIRON) }'],
        b"",
        env={**os.environ, "ULTRAAWK_E1": "val_42"},
    )
    check_stdin("argc_begin_only", ["BEGIN { print ARGC }"], b"")

    # =========================================================================
    # 5. Integer & IEEE-754 floating-point arithmetic
    # =========================================================================
    check_stdin(
        "arith_int_and_incdec",
        [
            "BEGIN {"
            " a = 10; b = 3;"
            " print a + b * 2, (a + b) * 2, a - b, a / 2, a % b, -a;"
            " x = 5; print x++, ++x, x--, --x, x;"
            " x += 10; x -= 3; x *= 2; x /= 4; x %= 5; print x;"
            "}"
        ],
        b"",
    )
    check_stdin("arith_floats_basic", ["BEGIN { print 1/3, 10/2, 1/2, 2^10, 2^-2, 1000000, 10000000, 0.0001, 0.00001, 1.2345678 }"], b"")
    check_stdin("arith_pow_prec", ["BEGIN { print -2^2, 2^3^2, 2^-3, 2**-3, (-2)^2, 5.0^0, 0^0, 2^0.5, 9^0.5, (-2)^3 }"], b"")
    check_stdin("arith_pow_assign", ["BEGIN { x = 2; x ^= 10; print x; x **= 0.5; print x }"], b"")
    check_stdin("arith_fmod_signed", ["BEGIN { print 5.5 % 2, -5.5 % 2, 10 % 3, -10 % 3, 10 % -3, -10 % -3 }"], b"")
    check_stdin("arith_float_div_assign", ["BEGIN { x = 7; x /= 2; print x; x *= 3; print x; x %= 4; print x }"], b"")
    check_stdin("arith_float_incdec", ['BEGIN { x = 1.5; print x++, ++x, x--, --x, x; a["k"] = 2.25; print a["k"]++, ++a["k"], a["k"] }'], b"")
    check_stdin("arith_float_lits", ['BEGIN { print .5, 0.5, 1.5e2, 2.5e-2, 1E+3, 1e6, 1e15, 1e20, -1e15 }'], b"")
    check_stdin("arith_neg_zero", ["BEGIN { print -0.0, (-1) * 0, -0.0 + 0.0 }"], b"")
    check_stdin("arith_unary_plus_str", ['BEGIN { print (+"10" < +"2"), +"3.5", +"-2.5e1", +"abc" }'], b"")
    check_stdin("arith_float_col_sum", ["-F,", '{ s += $2; c[$1] += $2 } END { print s, c["eng"], c["ops"], c["sales"] }'], float_csv)
    check_stdin("arith_mixed_int_float_arr", ['BEGIN { a["x"] = 10; a["x"] += 0.5; a["x"] += 2; print a["x"] }'], b"")
    check_stdin("arith_sci_fields", ["{ print $1 + $2, $1 * $2 }"], b"1.5e2 2.5e-1\n-3e1 0.5\n")
    check_stdin("arith_int_overflow_to_float", ["BEGIN { x = 10000000000; print x * x }"], b"")
    check_stdin("arith_incdec_str_var", ['BEGIN { s = "10abc"; print s++, ++s, s--, --s }'], b"")
    check_stdin("arith_incdec_float_str", ['BEGIN { s = "1.5xyz"; print s++, ++s }'], b"")

    # =========================================================================
    # 6. Comparisons, logic, ternary, truthiness & strings
    # =========================================================================
    check_stdin(
        "logic_and_ternary",
        [
            "BEGIN {"
            " a = 0; b = 0;"
            " r1 = (0 && ++a); r2 = (1 || ++b);"
            ' print r1, a, r2, b, !0, !5, !"", !"hi";'
            ' for (i = 0; i < 4; i++) print (i == 0 ? "zero" : i == 1 ? "one" : "many");'
            "}"
        ],
        b"",
    )
    check_stdin(
        "cmp_posix_rules",
        [
            "BEGIN {"
            ' print ("10" < "2"), (10 < 2), (10 == "10"), ("010" == "10"), (10 < "2");'
            ' print ("" == 0), (u == 0), (u == ""), ("" < "a");'
            ' print "a\\tb\\nc\\\\d\\"e";'
            "}"
        ],
        b"",
    )
    check_stdin(
        "cmp_fields_numstr",
        ['{ print ($1 < $2), ($1 == $2), ($1 == "10"), ($1 ? "T" : "F") }'],
        b"10 2\n010 10\n0 0\nabc 5\n",
    )
    check_stdin("cmp_float_numstr", ["{ print ($1 == 100), ($1 < $2), ($1 == $2), ($1 > $2) }"], b"1e2 200\n01.50 1.5\n-2.5 1.5\n")
    check_stdin("cmp_float_lits_vs_strs", ['BEGIN { print "1.5e2" + 0, ".5" + 0, "1e-3" + 0, ("1.5" < "2"), ("1e2" == 100), ("01.50" == 1.5) }'], b"")
    check_stdin("truthy_floats_and_strs", ['BEGIN { print (0.0 ? 1 : 0), (0.5 ? 1 : 0), ("0.0" ? 1 : 0), ("0" ? 1 : 0), (-0.0 ? 1 : 0) }'], b"")
    check_stdin("truthy_float_fields", ['{ print ($1 ? "T" : "F") }'], b"0\n0.0\n-0.0\n0.5\nhello\n\n")
    check_stdin("str_escapes_all", ['BEGIN { printf "%s\\n", "a\\ab\\bc\\fd\\re\\tf\\vg\\041" }'], b"")
    check_stdin("str_concat_exprs", ['BEGIN { a = 2; b = 3; print a + b "!" (a * b) "-" "end" }'], b"")
    check_stdin("chained_assign", ["BEGIN { a = b = c = 5; print a, b, c }"], b"")

    # =========================================================================
    # 7. Regex matching (~, !~, /re/, dynamic)
    # =========================================================================
    check_stdin("regex_ops", ["-F,", "{ print ($1 ~ /^(alpha|delta)$/), ($4 !~ /foo/), ($1 ~ pat) }"], csv_sample)
    check_stdin("regex_dyn_var", ["-F,", "-v", "pat=^[ab]", '{ if ($1 ~ pat) print $1; if ($4 !~ "bar") print "nobar:" $1 }'], csv_sample)
    check_stdin("regex_negated_pat", ["-F,", "!/eng/ { print $1 }"], csv_sample)
    check_stdin("regex_escaped_slash", ["{ print ($0 ~ /a\\/b/), ($0 ~ /a[\\/]b/) }"], b"a/b\naxb\n")
    check_stdin("regex_anchors", ["/^[a-z]+$/ { print $0 }"], b"abc\n123\nab1\nxyz\n")
    check_stdin("regex_quantifiers", ["/^a+b*c?$/ { print NR, $0 }"], b"a\nabbc\nabc\nbb\naaa\n")
    check_stdin("regex_empty_pat", ["// { print NR }"], b"a\nb\n")
    check_stdin("regex_dyn_expr", ['{ p = "^" $1; print ($2 ~ p) }'], b"foo foobar\nfoo barfoo\n")

    # =========================================================================
    # 8. Associative arrays
    # =========================================================================
    check_stdin("assoc_group_by", ["-F,", "{ c[$2] += $3; n[$2]++ } END { for (k in c) print k, c[k], n[k] }"], csv_sample, sort_out=True)
    check_stdin(
        "assoc_in_delete_multidim",
        [
            "BEGIN {"
            ' a["x"] = "hello"; a["y"] = 42; a["z"]++;'
            ' print ("x" in a), ("w" in a), a["x"], a["y"], a["z"];'
            ' delete a["y"];'
            ' print ("y" in a);'
            ' m[1, 2] = "cell"; print ((1, 2) in m), m[1, 2];'
            " for (k in a) print k, a[k];"
            "}"
        ],
        b"",
        sort_out=True,
    )
    check_stdin("assoc_read_inserts_del_all", ['BEGIN { x = a["z"]; r1 = ("z" in a); print r1, (x == ""); delete a; print ("z" in a) }'], b"")
    check_stdin("assoc_float_keys_convfmt", ['BEGIN { a[1.5] = "yes"; print (1.5 in a), a["1.5"]; CONVFMT="%.2f"; a[1/3] = "third"; print ("0.33" in a), a["0.33"] }'], b"")
    check_stdin("assoc_for_in_delete_during", ["BEGIN { a[1]=10; a[2]=20; a[3]=30; for (k in a) { s += a[k]; delete a[k] } print s, length(a) }"], b"")
    check_stdin("assoc_length_arr", ["BEGIN { a[1]=1; a[2]=2; a[3]=3; print length(a); delete a[2]; print length(a); delete a; print length(a) }"], b"")
    check_stdin("assoc_multidim_3d", ['BEGIN { m[1, 2, 3] = 77; print ((1, 2, 3) in m), ((1, 2, 4) in m), m[1, 2, 3] }'], b"")
    check_stdin("assoc_numeric_string_val", ['-F,', '{ a[$1] = $3 } END { print (a["alpha"] < a["beta"]), a["alpha"] + a["delta"] }'], csv_sample)
    check_stdin("assoc_empty_key", ['BEGIN { a[""] = "empty"; print ("" in a), a[""], length(a) }'], b"")

    # =========================================================================
    # 9. Control flow (if/else, loops, break/continue, next/nextfile/exit)
    # =========================================================================
    check_stdin(
        "loops_break_continue",
        [
            "BEGIN {"
            " s = 0; i = 0;"
            " while (i < 10) { i++; if (i % 2 == 0) continue; if (i > 7) break; s += i }"
            " print s;"
            " t = 0; for (j = 1; j <= 5; j++) t += j * j; print t;"
            " k = 0; do { k++ } while (k < 3); print k;"
            "}"
        ],
        b"",
    )
    check_stdin("nested_loops_break_cont", ["BEGIN { s = 0; for (i=1; i<=4; i++) { for (j=1; j<=4; j++) { if (j == 2) continue; if (j == 4) break; s += i*10 + j } } print s }"], b"")
    check_stdin("do_while_once_false", ["BEGIN { x = 0; do { x++ } while (0); print x }"], b"")
    check_stdin("for_omitted_parts", ["BEGIN { i = 0; for (;;) { i++; if (i == 5) break } print i }"], b"")
    check_stdin("if_no_braces_and_dangling_else", ["BEGIN { a = 1; b = 0; if (a) if (b) x = 1; else x = 2; print x }"], b"")
    check_stdin("empty_stmt_semicolons", ["BEGIN { ;;; for (i = 0; i < 3; i++); print i }"], b"")
    check_stdin("assign_in_cond", ['-F,', '{ if ((n = split($0, a, ",")) > 2) print n, a[2] }'], b"a,b\nx,y,z\n")
    check_stdin("next_stmt", ["-F,", '$2 == "eng" { next } { print $1 }'], csv_sample)
    check_stdin("nextfile_stdin", ["FNR == 2 { nextfile } { print NR, FNR, $0 }"], b"a\nb\nc\n")
    check_stdin("exit_code_in_begin", ['BEGIN { print "B"; exit 7 } END { print "E" }'], b"ignored\n")
    check_stdin("exit_in_main_runs_end", ["-F,", 'NR == 2 { print $1; exit 3 } END { print "end", NR }'], csv_sample)
    check_stdin("exit_noarg_preserves_code_in_end", ['BEGIN { exit 7 } END { print "E"; exit }'], b"")
    check_stdin("exit_override_in_end", ['BEGIN { exit 5 } END { print "E"; exit 2 }'], b"")

    # =========================================================================
    # 10. printf & sprintf
    # =========================================================================
    check_stdin(
        "printf_int_str_hex",
        [
            "BEGIN {"
            ' printf "|%5d|%-5s|%05d|%.3s|%%|%x|%X|\\n", 42, "hi", -7, "abcdef", 255, 255;'
            ' printf("%s=%d\\n", "val", 99);'
            " print(1, 2, 3);"
            "}"
        ],
        b"",
    )
    check_stdin("printf_floats_all", ['BEGIN { printf "%f|%.2f|%e|%E|%g|%G|%o|%#x|%#X|%#o|\\n", 1.5, 1.5, 1234.5, 1234.5, 1234.5, 0.00001234, 64, 255, 255, 64 }'], b"")
    check_stdin("printf_g_edges", ['BEGIN { printf "%g|%g|%g|%g|%g|%g|\\n", 0.0, 1.0, 1.5, 123456.0, 1234567.0, 0.00001 }'], b"")
    check_stdin("printf_g_prec", ['BEGIN { printf "%.4g|%.4g|%.4g|%.4g|\\n", 1234.0, 12345.0, 0.0001, 0.00009 }'], b"")
    check_stdin(
        "printf_float_flags_star",
        [
            "BEGIN {"
            ' printf "|%+8.2f|% 8.2f|%08.2f|%-8.2f|%#.0f|%#.4g|\\n", 3.5, 3.5, -3.5, 3.5, 5, 1.5;'
            ' printf "|%*.*f|%*s|\\n", 8, 3, 1.23456, -6, "hi";'
            ' printf "|%.0d|%.0d|%.4d|\\n", 0, 5, 42;'
            "}"
        ],
        b"",
    )
    check_stdin(
        "printf_rounding",
        [
            "BEGIN {"
            ' printf "%.2f %.2f %.2f %.2f %.1f %.0f\\n", 9.999, 0.999, 1.005, 0.004, 0.05, 0.6;'
            ' printf "%.3g %.3g %.3g %.3g\\n", 9.999, 0.00009999, 0.0001, 1000;'
            "}"
        ],
        b"",
    )
    check_stdin("printf_extreme_exp", ['BEGIN { printf "%g|%g|%g|%g|%e|%E\\n", 1e-20, 1e-100, 1e20, 1e100, 1e-100, 1e100 }'], b"")
    check_stdin("printf_s_float_convfmt", ['BEGIN { printf "%s|%s\\n", 1/3, 5.0; CONVFMT = "%.2f"; printf "%s\\n", 1/3 }'], b"")
    check_stdin("printf_d_trunc_float", ['BEGIN { printf "%d %d %d\\n", 3.9, -3.9, 1e12 }'], b"")
    check_stdin("printf_c_num_and_str", ['BEGIN { printf "%c%c%c|%3c|%-3c|\\n", 65, 66, "hello", 67, 68 }'], b"")
    check_stdin("printf_dyn_fmt_var", ['BEGIN { f = "[%04d:%.2f]"; printf f "\\n", 7, 1.5 }'], b"")
    check_stdin("print_parens_gt_expr", ['BEGIN { print (1 > 2), (3 > 2), (1 + 2) * 3, (1 > 2) ? "y" : "n" }'], b"")

    # =========================================================================
    # 11. All POSIX built-in functions
    # =========================================================================
    check_stdin(
        "builtins_string",
        [
            "BEGIN {"
            ' s = "Hello, World!";'
            " print length(s), substr(s, 8, 5), substr(s, 0, 5), substr(s, 8), substr(s, 50, 3);"
            ' print index(s, "World"), index(s, "xyz"), index(s, ""), index("", "");'
            " print tolower(s);"
            " print toupper(s);"
            ' print sprintf("[%04d:%-4s:%.2f]", 7, "ok", 1/3);'
            ' print int("  -42abc"), int(-3.9), int(3.9), match("abc123def", /[0-9]+/), RSTART, RLENGTH;'
            "}"
        ],
        b"",
    )
    check_stdin("builtin_length_line", ["{ print length, length(), length($0) }"], b"abc\n\nhello!\n")
    check_stdin("builtin_length_num", ["BEGIN { print length(12345), length(1/2), length(0) }"], b"")
    check_stdin("builtin_match_miss", ['BEGIN { print match("abcdef", /[0-9]+/), RSTART, RLENGTH }'], b"")
    check_stdin("builtin_match_dyn", ['BEGIN { p = "[0-9]+"; print match("x99y", p), RSTART, RLENGTH }'], b"")
    check_stdin(
        "builtin_split_all",
        [
            "BEGIN {"
            ' n = split("a,b,,d", x, ",");'
            ' print n, x[1], "<" x[3] ">", x[4];'
            ' m = split("  10   2  ", y);'
            " print m, (y[1] < y[2]), (y[1] == 10), y[1] + y[2];"
            ' k = split("x--y---z", z, /-+/);'
            " print k, z[1], z[2], z[3];"
            ' c = split("abc", ch, "");'
            " print c, ch[1], ch[2], ch[3];"
            "}"
        ],
        b"",
    )
    check_stdin("builtin_split_empty_str", ['BEGIN { a[1] = "old"; n = split("", a, ","); print n, (1 in a) }'], b"")
    check_stdin("builtin_split_float_numstr", ['BEGIN { n = split("1.5 2.5", a); print n, a[1] + a[2], (a[1] < a[2]) }'], b"")
    check_stdin("builtin_sub_default_line", ['{ n = sub(/foo/, "[&]"); print n, $0 }'], b"foo bar foo\nbaz\n")
    check_stdin(
        "builtin_gsub_var_field",
        [
            "-F,",
            'BEGIN { s = "a1b22c3"; print gsub(/[0-9]+/, "<&>", s), s;'
            ' t = "foo"; print sub(/o/, "a\\\\&b", t), t }'
            '{ n = gsub(/o/, "O", $4); print n, $0 }',
        ],
        csv_sample,
    )
    check_stdin("builtin_sub_backslash_amp", ['BEGIN { s = "abc"; sub(/b/, "\\\\&", s); print s; t = "abc"; sub(/b/, "\\\\\\\\&", t); print t }'], b"")
    check_stdin("builtin_sub_arr_elem", ['BEGIN { a["k"] = "foo bar foo"; n = gsub(/foo/, "Z", a["k"]); print n, a["k"] }'], b"")
    check_stdin("builtin_sub_anchors", ['{ sub(/^/, ">> "); sub(/$/, "!"); print }'], b"one\ntwo\n")
    check_stdin("builtin_sub_no_match_no_rebuild", ["-F,", 'BEGIN { OFS = ":" } { n = sub(/zzz/, "X", $2); print n, $0 }'], b"a,b,c\n")
    check_stdin("builtin_math_core", ["BEGIN { print sin(0), cos(0), atan2(0, -1), exp(1), log(exp(1)), sqrt(2), sqrt(0), sqrt(144) }"], b"")
    check_stdin("builtin_math_trig", ["BEGIN { pi = atan2(0, -1); print sin(pi/6), cos(pi/3), atan2(1, 1), exp(0), log(1) }"], b"")
    check_stdin("builtin_math_quadrants", ["BEGIN { print atan2(0, 0), atan2(1, 0), atan2(-1, 0), atan2(0, -1), sin(-1), cos(-1), sin(100), cos(100), exp(-5), log(10) }"], b"")
    check_stdin("builtin_system_rc", ['BEGIN { rc0 = system("true"); rc3 = system("exit 3"); print rc0, rc3 }'], b"")
    check_stdin("builtin_system_order", ['BEGIN { print "before"; system("echo during"); print "after" }'], b"")

    def test_rand_srand():
        prog = (
            "BEGIN {"
            " s0 = srand(42); a1 = rand(); a2 = rand();"
            " s1 = srand(42); b1 = rand(); b2 = rand();"
            " s2 = srand(99); c1 = rand();"
            " print s0, s1, (a1 == b1), (a2 == b2), (a1 != a2), (a1 >= 0 && a1 < 1), (c1 >= 0 && c1 < 1), (a1 != c1)"
            "}"
        )
        r = subprocess.run([EXE, prog], capture_output=True)
        expected = b"1 42 1 1 1 1 1 1\n"
        if r.returncode == 0 and r.stdout == expected:
            return True, ""
        return False, f"rc={r.returncode} out={r.stdout!r} expected={expected!r}"

    check_custom("builtin_rand_srand_posix", test_rand_srand)

    # =========================================================================
    # 12. User-defined functions
    # =========================================================================
    check_stdin("fn_recursive_fact", ["function fact(n) { if (n <= 1) return 1; return n * fact(n - 1) } BEGIN { print fact(0), fact(1), fact(6), fact(10) }"], b"")
    check_stdin("fn_forward_ref_fib", ["BEGIN { print fib(0), fib(1), fib(7), fib(10) } function fib(n) { return n <= 1 ? n : fib(n - 1) + fib(n - 2) }"], b"")
    check_stdin("fn_mutual_recursion", ["function even(n) { return n == 0 ? 1 : odd(n - 1) } function odd(n) { return n == 0 ? 0 : even(n - 1) } BEGIN { print even(6), odd(6), even(7), odd(7) }"], b"")
    check_stdin("fn_gcd", ["function gcd(a, b) { return b == 0 ? a : gcd(b, a % b) } BEGIN { print gcd(48, 18), gcd(1071, 462) }"], b"")
    check_stdin("fn_local_scalar_iso", ["function f(a, b,   loc) { loc = a + b; return loc * 2 } BEGIN { loc = 99; print f(3, 4), loc }"], b"")
    check_stdin("fn_local_arr_rec", ["function f(n,   loc) { if (n <= 0) return 0; loc[1] = n; r = f(n - 1); return loc[1] + r } BEGIN { loc[1] = 999; print f(5), loc[1] }"], b"")
    check_stdin("fn_arr_pass_by_ref", ["function fill(a, n,   i) { for (i = 1; i <= n; i++) a[i] = i * i } BEGIN { fill(x, 4); print x[1], x[2], x[3], x[4] }"], b"")
    check_stdin(
        "fn_arr_nested_pass_by_ref",
        [
            "function set_val(b, k, v) { b[k] = v }"
            "function outer(a) { set_val(a, 1, 10); set_val(a, 2, 20) }"
            "BEGIN { outer(arr); print arr[1], arr[2], length(arr) }"
        ],
        b"",
    )
    check_stdin(
        "fn_quicksort_rec_ref",
        [
            "function qsort(a, lo, hi,   i, j, p, t) {"
            " if (lo >= hi) return;"
            " p = a[hi]; i = lo;"
            " for (j = lo; j < hi; j++) { if (a[j] <= p) { t = a[i]; a[i] = a[j]; a[j] = t; i++ } }"
            " t = a[i]; a[i] = a[hi]; a[hi] = t;"
            " qsort(a, lo, i - 1); qsort(a, i + 1, hi)"
            "}"
            'BEGIN { n = split("5 2 9 1 7 3 8 4 6", x); qsort(x, 1, n); for (i = 1; i <= n; i++) printf "%s%s", x[i], (i < n ? " " : "\\n") }'
        ],
        b"",
    )
    check_stdin("fn_return_str_and_float", ['function join(a, b, sep) { return a sep b } function half(x) { return x / 2 } BEGIN { print join("foo", "bar", "::"), half(7) }'], b"")
    check_stdin("fn_empty_return_falloff", ['function g(x) { if (x) return } BEGIN { print "<" g(1) ">", "<" g(0) ">" }'], b"")
    check_stdin("fn_extra_args_side_effect", ["function f(a) { return a * 2 } BEGIN { x = 1; print f(5, ++x), x }"], b"")
    check_stdin("fn_len_arr_param", ["function sz(a) { return length(a) } BEGIN { m[1]=10; m[2]=20; m[3]=30; print sz(m) }"], b"")
    check_stdin("fn_exit_inside", ['function die(c) { print "dying"; exit c } BEGIN { die(4) } END { print "cleanup" }'], b"")

    # =========================================================================
    # 13. getline, redirections (>, >>, |), close, CLI flags, ARGV, errors
    # =========================================================================
    check_stdin("getline_current", ['{ print "R1:", $0; r = getline; print "R2:", r, NR, FNR, $0 }'], b"first\nsecond\nthird\n")
    check_stdin("getline_var", ['{ print "R1:", $0; r = getline v; print "R2:", r, NR, FNR, v, $0 }'], b"first\nsecond\n")
    check_stdin("getline_in_begin", ['BEGIN { r = getline; print r, NR, $0 } { print "M:", NR, $0 }'], b"first\nsecond\nthird\n")
    check_stdin("getline_while_noparen", ["BEGIN { s = 0; while (getline > 0) s += $1; print s }"], b"10\n20\n30\n")
    check_stdin("getline_pipe", ['BEGIN { c = "printf \'a\\nb\\n\'"; print (c | getline l), l; print (c | getline l), l; print (c | getline l), l; close(c) }'], b"")
    check_stdin("getline_pipe_reopen", ['BEGIN { c = "echo hello"; c | getline a; close(c); c | getline b; close(c); print a, b }'], b"")
    check_stdin("getline_missing_file", ['BEGIN { r = (getline line < "/nonexistent_ultraawk_xyz_999"); print r }'], b"")
    check_stdin("pipe_print_tr", ['BEGIN { print "hello world" | "tr a-z A-Z"; close("tr a-z A-Z") }'], b"")
    check_stdin("pipe_print_sort_close", ['BEGIN { print "c" | "sort"; print "a" | "sort"; print "b" | "sort"; close("sort") }'], b"")
    check_stdin("pipe_print_sort_autoflush", ['BEGIN { print "c" | "sort"; print "a" | "sort"; print "b" | "sort" }'], b"")
    check_stdin("v_builtin_fs_ofs", ["-v", "FS=,", "-v", "OFS=:", "{ print $1, $3 }"], csv_sample)
    check_stdin("v_builtin_all", ["-v", "RS=:", "-v", "FS=,", "-v", "OFS=|", "-v", "ORS=;", "-v", "OFMT=%.2f", "{ print $1, $2/3 }"], b"a,1:b,2:")
    check_stdin("cli_var_only_reads_stdin", ["{ print x, $0 }", "x=hello"], b"line1\nline2\n")
    check_stdin("cli_var_not_in_begin", ['BEGIN { print "B:" x } { print "M:" x, $0 }', "x=hello"], b"line1\n")
    check_stdin("cli_var_escape", ["{ print x }", "x=a\\tb"], b"1\n")

    # Error exit codes (rc=2 parity vs macOS /usr/bin/awk)
    check_rc_only("err_div_zero_int", ["BEGIN { print 1 / 0 }"])
    check_rc_only("err_div_zero_flt", ["BEGIN { print 1.5 / 0 }"])
    check_rc_only("err_mod_zero_int", ["BEGIN { print 5 % 0 }"])
    check_rc_only("err_mod_zero_flt", ["BEGIN { print 5.5 % 0 }"])
    check_rc_only("err_div_assign_zero", ["BEGIN { x = 1; x /= 0 }"])
    check_rc_only("err_syntax", ["BEGIN { if ( }"])
    check_rc_only("err_undef_fn", ["BEGIN { print no_such_func(1) }"])
    check_rc_only("err_printf_few_args", ['BEGIN { printf "%d %s\\n", 1 }'])
    check_rc_only("err_sprintf_few_args", ['BEGIN { s = sprintf("%d %s", 1) }'])
    check_rc_only("err_printf_star_few_args", ['BEGIN { printf "%*d\\n", 5 }'])
    check_rc_only("err_missing_file", ["{ print }", "/nonexistent_ultraawk_file_xyz_999"])
    check_rc_only("err_missing_prog_file", ["-f", "/nonexistent_ultraawk_prog_xyz_999"])
    check_rc_only("err_no_args", [])

    # File-based tests: -f, multiple files, interleaved var=val, ARGV, >, >>, getline < file, nextfile
    tmp = tempfile.mkdtemp(prefix="ultraawk_t_")
    try:
        f1 = os.path.join(tmp, "f1.txt")
        f2 = os.path.join(tmp, "f2.txt")
        f3 = os.path.join(tmp, "f3.txt")
        pf = os.path.join(tmp, "prog.awk")
        pf2 = os.path.join(tmp, "prog2.awk")
        with open(f1, "wb") as f:
            f.write(b"a,10\nb,20\n")
        with open(f2, "wb") as f:
            f.write(b"c,30\nd,40\ne,50\n")
        with open(f3, "wb") as f:
            f.write(b"10\n20\n30\n")
        with open(pf, "wb") as f:
            f.write(b'BEGIN { tot = base }\n# comment line\n{ tot += $2; print FILENAME, NR, FNR, $1 }\nEND { print "TOT", tot }\n')
        with open(pf2, "wb") as f:
            f.write(b'END { print "DONE", NR }\n')

        check_files("cli_v_f_multifile", ["-F,", "-vbase=100", "-f", pf], [f1, f2])
        check_files("cli_multi_f", ["-F,", "-vbase=10", "-f", pf, "-f", pf2], [f1])
        check_files("cli_dashdash", ["-F,", "-v", "tag=hi\\tthere", "--", "{ print tag, $1, $2 }"], [f1])
        check_files("cli_interleaved_var", ["-F,", "{ print tag, FILENAME, NR, FNR, $1 }"], ["tag=ONE", f1, "tag=TWO", f2])
        check_files("cli_argv_inspect", ["BEGIN { print ARGC, ARGV[1], ARGV[2] }"], [f1, f2])
        check_files("cli_argv_skip", ['BEGIN { ARGV[1] = "" } { print NR, FNR, $0 }'], [f1, f2])
        check_files("cli_argv_append", [f'BEGIN {{ ARGV[ARGC++] = "{f2}" }} {{ print NR, FNR, $0 }}'], [f1])
        check_files("cli_nextfile_multi", ["FNR == 2 { nextfile } { print NR, FNR, $0 }"], [f1, f2])
        check_files("cli_stdin_dash_between", ["{ print NR, FNR, $0 }"], [f1, "-", f2], stdin_data=b"stdin_row\n")
        check_files("getline_file_and_close", [f'BEGIN {{ f = "{f3}"; while ((getline x < f) > 0) s += x; close(f); getline y < f; close(f); print s, y }}'], [])
        check_files("getline_file_default_rec", [f'BEGIN {{ f = "{f1}"; FS = ","; while ((getline < f) > 0) print $1, $2; close(f) }}'], [])

        # Output redirection tests (> truncate once, >> append, close re-truncates, printf >)
        def test_redirections():
            out_a = os.path.join(tmp, "out_awk.txt")
            out_u = os.path.join(tmp, "out_ultra.txt")
            out_a2 = os.path.join(tmp, "out_awk2.txt")
            out_u2 = os.path.join(tmp, "out_ultra2.txt")
            for exe, o1, o2 in [(AWK, out_a, out_a2), (EXE, out_u, out_u2)]:
                prog = (
                    f'BEGIN {{'
                    f' print "line1" > "{o1}"; print "line2" > "{o1}"; close("{o1}");'
                    f' print "appended" >> "{o1}"; close("{o1}");'
                    f' print "first" > "{o2}"; close("{o2}");'
                    f' printf "over:%03d:%.1f\\n", 7, 2.5 > "{o2}"; close("{o2}");'
                    f'}}'
                )
                r = subprocess.run([exe, prog], capture_output=True)
                if r.returncode != 0:
                    return False, f"{exe} failed rc={r.returncode} err={r.stderr!r}"
            d_a1, d_u1 = open(out_a, "rb").read(), open(out_u, "rb").read()
            d_a2, d_u2 = open(out_a2, "rb").read(), open(out_u2, "rb").read()
            if d_a1 == d_u1 and d_a2 == d_u2:
                return True, ""
            return False, f"o1: {d_a1!r} vs {d_u1!r}; o2: {d_a2!r} vs {d_u2!r}"

        check_custom("redir_gt_append_close_printf", test_redirections)

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs /usr/bin/awk)")
        if failed:
            sys.exit(1)

        # =====================================================================
        # 14. 100,000-line (~5 MB) head-to-head benchmarks vs /usr/bin/awk (5-run median)!
        # =====================================================================
        bf = os.path.join(tmp, "bench_100k.csv")
        depts = ["eng", "ops", "sales", "hr", "fin", "sec", "ml", "infra", "data", "qa"]
        with open(bf, "wb") as f:
            for i in range(100000):
                d = depts[i % 10]
                f.write(f"row_{i:06d},{d},{(i * 7) % 1000},user_{i % 200:03d},status_active,region_{i % 12:02d}\n".encode())
        sz_mb = os.path.getsize(bf) / (1024 * 1024)

        benches = [
            ("field_proj", ["-F,", "{ print $3, $1 }", bf], False),
            ("sum_col   ", ["-F,", "{ s += $3 } END { print s }", bf], False),
            ("group_by  ", ["-F,", "{ c[$2] += $3 } END { for (k in c) print k, c[k] }", bf], True),
            ("regex_filt", ["/row_123/ { print NR, $1 }", bf], False),
            ("printf_fmt", ["-F,", '{ printf "%s=%d\\n", $1, $3 }', bf], False),
        ]

        # Verify byte-for-byte parity on all 5 100k-line benchmarks first!
        for label, args, sort_out in benches:
            r_a = subprocess.run([AWK] + args, capture_output=True, check=True)
            r_u = subprocess.run([EXE] + args, capture_output=True, check=True)
            if norm_lines(r_a.stdout, sort_out) != norm_lines(r_u.stdout, sort_out):
                print(f"BENCH PARITY FAIL [{label.strip()}]!")
                sys.exit(1)

        def bench(cmd, reps=5):
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        print(f"\n--- BENCHMARK (100,000 lines, {sz_mb:.2f} MB, 5-run median) vs /usr/bin/awk (all 5 parity-verified) ---")
        for label, args, _ in benches:
            ta = bench([AWK] + args)
            tu = bench([EXE] + args)
            print(f"  {label}: awk={ta:6.2f} ms | ultraawk={tu:6.2f} ms | {ta / tu:5.2f}x")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
