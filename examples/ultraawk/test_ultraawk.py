#!/usr/bin/env python3
"""Differential test suite + 100k-line benchmark for examples/ultraawk vs /usr/bin/awk."""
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


def check_stdin(name, args, stdin_data, sort_out=False):
    global passed, failed
    r_a = subprocess.run([AWK] + args, input=stdin_data, capture_output=True)
    r_u = subprocess.run([EXE] + args, input=stdin_data, capture_output=True)
    out_a = norm_lines(r_a.stdout, sort_out)
    out_u = norm_lines(r_u.stdout, sort_out)
    if r_a.returncode == r_u.returncode and out_a == out_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  awk      rc={r_a.returncode} out={r_a.stdout[:200]!r} err={r_a.stderr[:120]!r}")
        print(f"  ultraawk rc={r_u.returncode} out={r_u.stdout[:200]!r} err={r_u.stderr[:120]!r}")


def check_files(name, args, file_list, sort_out=False):
    global passed, failed
    r_a = subprocess.run([AWK] + args + file_list, capture_output=True)
    r_u = subprocess.run([EXE] + args + file_list, capture_output=True)
    out_a = norm_lines(r_a.stdout, sort_out)
    out_u = norm_lines(r_u.stdout, sort_out)
    if r_a.returncode == r_u.returncode and out_a == out_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  awk      rc={r_a.returncode} out={r_a.stdout[:200]!r} err={r_a.stderr[:120]!r}")
        print(f"  ultraawk rc={r_u.returncode} out={r_u.stdout[:200]!r} err={r_u.stderr[:120]!r}")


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

    # 1. Field splitting: default WS, -F, (attached & separate), multi-char FS, regex FS, \t
    check_stdin("ws_default_split", ["{ print NR, NF, \"<\" $1 \">\", \"<\" $2 \">\", \"<\" $3 \">\" }"], ws_sample)
    check_stdin("fs_attached_comma", ["-F,", "{ print $3, $1, NF }"], csv_sample)
    check_stdin("fs_separate_comma", ["-F", ",", "{ print $1, $4 }"], csv_sample)
    check_stdin("fs_multichar_lit", ["-F::", "{ print NF, $1, $2, $3 }"], b"a::b::c\nx::y\n\n")
    check_stdin("fs_multichar_regex", ["-F", "-+", "{ print NF, $1, $2, $3 }"], b"a--b---c\nx-y\n")
    check_stdin("fs_tab_escape", ["-F", "\\t", "{ print NF, $2, $1 }"], b"one\ttwo\tthree\n")
    check_stdin("fs_empty_fields", ["-F,", "{ print NF, \"<\"$1\">\", \"<\"$2\">\", \"<\"$3\">\", \"<\"$4\">\" }"], b"a,,b,\n\n")
    check_stdin("fs_changed_in_begin", ["BEGIN { FS = \",\"; OFS = \"|\"; ORS = \";\\n\" } { print $1, $3 }"], csv_sample)

    # 2. Program structure: BEGIN-only, BEGIN/EXEC/END, pattern-only, action-only, range pattern
    check_stdin("begin_only", ["BEGIN { print \"hello\", 42 }"], b"")
    check_stdin("begin_main_end", ["BEGIN { s = 0; print \"start\" } -1 < 0 { s += $3 } END { print \"sum=\" s }"], csv_sample)
    check_stdin("pattern_only_regex", ["/eng/"], csv_sample)
    check_stdin("pattern_only_expr", ["-F,", "$3 >= 150"], csv_sample)
    check_stdin("range_pattern", ["-F,", "/beta/, /delta/ { print NR, $1 }"], csv_sample)
    check_stdin("multi_begin_end", ["BEGIN { x = 1 } BEGIN { x += 2 } END { print x } END { print x * 10 }"], b"a\n")

    # 3. Dynamic fields, $0/$i mutation, NF mutation
    check_stdin("dynamic_fields", ["-F,", "{ print $NF, $(NF - 1), $10 }"], csv_sample)
    check_stdin("mutate_field_rebuild", ["-F,", "BEGIN { OFS = \":\" } { $2 = \"X\"; print $0; print NF }"], b"a,b,c\n")
    check_stdin("extend_field", ["-F,", "{ $5 = \"END\"; print $0, NF }"], b"a,b\n")
    check_stdin("mutate_line0_resplit", ["-F,", "{ $0 = \"10,20,30\"; print NF, $2 + $3 }"], b"x\n")

    # 4. Arithmetic, precedence, unary, inc/dec, ternary, short-circuit logic
    check_stdin(
        "arith_and_incdec",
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
    check_stdin(
        "logic_and_ternary",
        [
            "BEGIN {"
            " a = 0; b = 0;"
            " r1 = (0 && ++a); r2 = (1 || ++b);"
            " print r1, a, r2, b, !0, !5, !\"\", !\"hi\";"
            " for (i = 0; i < 4; i++) print (i == 0 ? \"zero\" : i == 1 ? \"one\" : \"many\");"
            "}"
        ],
        b"",
    )

    # 5. Comparisons: exact POSIX numeric vs lexicographic & string literals/escapes/concat
    check_stdin(
        "cmp_posix_rules",
        [
            "BEGIN {"
            " print (\"10\" < \"2\"), (10 < 2), (10 == \"10\"), (\"010\" == \"10\"), (10 < \"2\");"
            " print (\"\" == 0), (u == 0), (u == \"\"), (\"\" < \"a\");"
            " print \"a\\tb\\nc\\\\d\\\"e\";"
            "}"
        ],
        b"",
    )
    check_stdin(
        "cmp_fields_numstr",
        ["{ print ($1 < $2), ($1 == $2), ($1 == \"10\"), ($1 ? \"T\" : \"F\") }"],
        b"10 2\n010 10\n0 0\nabc 5\n",
    )

    # 6. Regex ~ / !~ / standalone /re/ and dynamic regex
    check_stdin(
        "regex_ops",
        ["-F,", "{ print ($1 ~ /^(alpha|delta)$/), ($4 !~ /foo/), ($1 ~ pat) }"],
        csv_sample,
    )
    check_stdin(
        "regex_dyn_var",
        ["-F,", "-v", "pat=^[ab]", "{ if ($1 ~ pat) print $1; if ($4 !~ \"bar\") print \"nobar:\" $1 }"],
        csv_sample,
    )

    # 7. Associative arrays: set, +=, ++, in, delete, for (k in arr), multi-dim
    check_stdin(
        "assoc_group_by",
        ["-F,", "{ c[$2] += $3; n[$2]++ } END { for (k in c) print k, c[k], n[k] }"],
        csv_sample,
        sort_out=True,
    )
    check_stdin(
        "assoc_in_delete_multidim",
        [
            "BEGIN {"
            " a[\"x\"] = \"hello\"; a[\"y\"] = 42; a[\"z\"]++;"
            " print (\"x\" in a), (\"w\" in a), a[\"x\"], a[\"y\"], a[\"z\"];"
            " delete a[\"y\"];"
            " print (\"y\" in a);"
            " m[1, 2] = \"cell\"; print ((1, 2) in m), m[1, 2];"
            " for (k in a) print k, a[k];"
            "}"
        ],
        b"",
        sort_out=True,
    )

    # 8. Control flow: if/else, while, do-while, for, break, continue, next, exit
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
    check_stdin("next_stmt", ["-F,", "$2 == \"eng\" { next } { print $1 }"], csv_sample)
    check_stdin("exit_code_in_begin", ["BEGIN { print \"B\"; exit 7 } END { print \"E\" }"], b"ignored\n")
    check_stdin("exit_in_main_runs_end", ["-F,", "NR == 2 { print $1; exit 3 } END { print \"end\", NR }"], csv_sample)
    check_stdin("exit_override_in_end", ["BEGIN { exit 5 } END { print \"E\"; exit 2 }"], b"")

    # 9. Printf formatting + print(a, b)
    check_stdin(
        "printf_formats",
        [
            "BEGIN {"
            " printf \"|%5d|%-5s|%05d|%.3s|%%|%x|%X|\\n\", 42, \"hi\", -7, \"abcdef\", 255, 255;"
            " printf(\"%s=%d\\n\", \"val\", 99);"
            " print(1, 2, 3);"
            "}"
        ],
        b"",
    )

    # 10. Built-in functions: length, substr, index, tolower, toupper, split, sub, gsub, sprintf, match, int
    check_stdin(
        "builtins_string",
        [
            "BEGIN {"
            " s = \"Hello, World!\";"
            " print length(s), substr(s, 8, 5), substr(s, 0, 5), substr(s, 8), substr(s, 50, 3);"
            " print index(s, \"World\"), index(s, \"xyz\"), index(s, \"\"), index(\"\", \"\");"
            " print tolower(s);"
            " print toupper(s);"
            " print sprintf(\"[%04d:%-4s]\", 7, \"ok\");"
            " print int(\"  -42abc\"), match(\"abc123def\", /[0-9]+/), RSTART, RLENGTH;"
            "}"
        ],
        b"",
    )
    check_stdin("builtin_length_line", ["{ print length, length(), length($0) }"], b"abc\n\nhello!\n")
    check_stdin(
        "builtin_split",
        [
            "BEGIN {"
            " n = split(\"a,b,,d\", x, \",\");"
            " print n, x[1], \"<\" x[3] \">\", x[4];"
            " m = split(\"  10   2  \", y);"
            " print m, (y[1] < y[2]), (y[1] == 10), y[1] + y[2];"
            " k = split(\"x--y---z\", z, /-+/) ;"
            " print k, z[1], z[2], z[3];"
            "}"
        ],
        b"",
    )
    check_stdin(
        "builtin_sub_gsub",
        [
            "{ n = sub(/foo/, \"[&]\"); print n, $0 }"
        ],
        b"foo bar foo\nbaz\n",
    )
    check_stdin(
        "builtin_gsub_var_and_field",
        [
            "-F,",
            "BEGIN { s = \"a1b22c3\"; print gsub(/[0-9]+/, \"<&>\", s), s;"
            " t = \"foo\"; print sub(/o/, \"a\\\\&b\", t), t }"
            "{ n = gsub(/o/, \"O\", $4); print n, $0 }",
        ],
        csv_sample,
    )

    # 10b. Extra POSIX edge cases
    check_stdin("incdec_on_str_var", ["BEGIN { s = \"10abc\"; print s++, ++s, s--, --s }"], b"")
    check_stdin("negated_regex_pat", ["-F,", "!/eng/ { print $1 }"], csv_sample)
    check_stdin("v_builtin_fs_ofs", ["-v", "FS=,", "-v", "OFS=:", "{ print $1, $3 }"], csv_sample)
    check_stdin("sub_on_array_elem", ["BEGIN { a[\"k\"] = \"foo bar foo\"; n = gsub(/foo/, \"Z\", a[\"k\"]); print n, a[\"k\"] }"], b"")
    check_stdin("sub_anchors", ["{ sub(/^/, \">> \"); sub(/$/, \"!\"); print }"], b"one\ntwo\n")
    check_stdin("arr_read_inserts_and_del_all", ["BEGIN { x = a[\"z\"]; r1 = (\"z\" in a); print r1, (x == \"\"); delete a; print (\"z\" in a) }"], b"")
    check_stdin("split_empty_str", ["BEGIN { a[1] = \"old\"; n = split(\"\", a, \",\"); print n, (1 in a) }"], b"")
    check_stdin("chained_assign_and_if_no_braces", ["BEGIN { a = b = 5; if (a == 5) b += 2; else b -= 1; print a, b }"], b"")
    check_stdin("empty_input_end", ["END { print NR }"], b"")
    check_stdin("no_trailing_nl", ["-F,", "{ print NR, $1, $2 }"], b"a,1\nb,2")

    # 11. CLI: -v (attached & separate), -f progfile (single & multi), --, multiple input files (FNR, NR, FILENAME)
    tmp = tempfile.mkdtemp(prefix="ultraawk_t_")
    try:
        f1 = os.path.join(tmp, "f1.txt")
        f2 = os.path.join(tmp, "f2.txt")
        pf = os.path.join(tmp, "prog.awk")
        pf2 = os.path.join(tmp, "prog2.awk")
        with open(f1, "wb") as f:
            f.write(b"a,10\nb,20\n")
        with open(f2, "wb") as f:
            f.write(b"c,30\nd,40\ne,50\n")
        with open(pf, "wb") as f:
            f.write(b"BEGIN { tot = base }\n# comment line\n{ tot += $2; print FILENAME, NR, FNR, $1 }\nEND { print \"TOT\", tot }\n")
        with open(pf2, "wb") as f:
            f.write(b"END { print \"DONE\", NR }\n")

        check_files("cli_v_f_multifile", ["-F,", "-vbase=100", "-f", pf], [f1, f2])
        check_files("cli_multi_f", ["-F,", "-vbase=10", "-f", pf, "-f", pf2], [f1])
        check_files("cli_dashdash", ["-F,", "-v", "tag=hi\\tthere", "--", "{ print tag, $1, $2 }"], [f1])

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs /usr/bin/awk)")
        if failed:
            sys.exit(1)

        # 12. 100,000-line (~5 MB) head-to-head benchmarks vs /usr/bin/awk!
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
        ]

        # Verify byte-for-byte parity on all 4 100k-line benchmarks first!
        for label, args, sort_out in benches:
            r_a = subprocess.run([AWK] + args, capture_output=True, check=True)
            r_u = subprocess.run([EXE] + args, capture_output=True, check=True)
            if norm_lines(r_a.stdout, sort_out) != norm_lines(r_u.stdout, sort_out):
                print(f"BENCH PARITY FAIL [{label.strip()}]!")
                sys.exit(1)

        def bench(cmd, reps=7):
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        print(f"\n--- BENCHMARK (100,000 lines, {sz_mb:.2f} MB) vs /usr/bin/awk (all 4 parity-verified) ---")
        for label, args, _ in benches:
            ta = bench([AWK] + args)
            tu = bench([EXE] + args)
            print(f"  {label}: awk={ta:6.2f} ms | ultraawk={tu:6.2f} ms | {ta / tu:5.2f}x")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
