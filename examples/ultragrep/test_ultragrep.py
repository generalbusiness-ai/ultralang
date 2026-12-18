#!/usr/bin/env python3
"""Differential test suite + 20 MB & recursive-tree benchmarks for examples/ultragrep vs /usr/bin/grep (and rg)."""
from __future__ import annotations

import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

GREP = "/usr/bin/grep"


def run_cmd(cmd: list[str], *, input_bytes: bytes | None = None):
    return subprocess.run(
        cmd,
        input=input_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


def main() -> int:
    if len(sys.argv) < 2:
        print(f"usage: {sys.argv[0]} <ultragrep-binary>", file=sys.stderr)
        return 2
    exe = sys.argv[1]
    if not os.path.exists(exe):
        print(f"error: binary not found: {exe}", file=sys.stderr)
        return 2

    passed = 0
    failed = 0

    with tempfile.TemporaryDirectory(prefix="ultragrep_test_") as tmp_s:
        tmp = Path(tmp_s)

        # Fixtures
        f_alpha = tmp / "alpha.txt"
        f_beta = tmp / "beta.txt"
        f_none = tmp / "none.txt"
        f_long = tmp / "long.txt"
        f_no_nl = tmp / "no_nl.txt"
        f_no_nl_hit = tmp / "no_nl_hit.txt"
        f_dash = tmp / "dash.txt"
        f_empty = tmp / "empty.txt"
        f_crlf = tmp / "crlf.txt"
        f_space = tmp / "file with spaces.txt"
        f_dashname = tmp / "-dashfile.txt"
        f_special = tmp / "special.txt"
        f_bin = tmp / "binary.dat"
        f_pats = tmp / "pats.txt"
        f_pats_empty = tmp / "pats_empty.txt"

        f_alpha.write_bytes(b"foo\nbar\nFOO\nfood\n")
        f_beta.write_bytes(b"foo\nqux\n")
        f_none.write_bytes(b"one\ntwo\nthree\n")
        f_long.write_bytes(b"foo\nbar\nbaz\nfoo\nfoo\n")
        f_no_nl.write_bytes(b"no newline at end")
        f_no_nl_hit.write_bytes(b"line1\nno newline foo")
        f_dash.write_bytes(b"-foo\nbar\n-foo\n")
        f_empty.write_bytes(b"")
        f_crlf.write_bytes(b"foo\r\nbar\r\nFOO\r\n")
        f_space.write_bytes(b"foo\nbar\n")
        f_dashname.write_bytes(b"foo\nbar\n")
        f_special.write_bytes(b"a.c\naXc\n.*[]\nfoo_bar\nfoo-bar\n")
        f_bin.write_bytes(b"abc\x00def\nNEEDLE\x00tail\nNEEDLE line\n")
        f_pats.write_bytes(b"foo\nqux\n")
        f_pats_empty.write_bytes(b"")

        # Recursive tree fixture
        rec_dir = tmp / "tree"
        (rec_dir / "sub" / "deep").mkdir(parents=True)
        (rec_dir / "top.txt").write_bytes(b"needle\n")
        (rec_dir / "sub" / "nested.txt").write_bytes(b"hay\nneedle\n")
        (rec_dir / "sub" / "other.txt").write_bytes(b"nothing\n")
        (rec_dir / "sub" / "deep" / "leaf.txt").write_bytes(b"deep needle line\n")

        # Large >256 KB lines + many lines for SIMD fast-path & -n accuracy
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

        # (name, args, stdin_bytes_or_None, sort_lines_for_recursive)
        cases: list[tuple[str, list[str], bytes | None, bool]] = [
            # Core modes: BRE, -E, -F, -G
            ("basic_bre", ["foo"], b"foo\nbar\nfood\n", False),
            ("ere_plus_group", ["-E", "f(o+)d"], b"foo\nfood\nfod\n", False),
            ("ere_alt", ["-E", "foo|bar"], b"foo\nbar\nbaz\n", False),
            ("ere_grouped_alt", ["-E", "(foo|bar)baz"], b"foobaz\nbarbaz\nbaz\n", False),
            ("ere_interval", ["-E", "a{2,3}"], b"a\naa\naaa\naaaa\n", False),
            ("ere_optional", ["-E", "colou?r"], b"color\ncolour\ncolouur\n", False),
            ("ere_class_plus", ["-E", "[0-9]+"], b"abc\n123\nx45y\n", False),
            ("ere_prefix_prefilter", ["-E", "ERROR worker-[0-9]+ timeout"], b"ERROR worker- timeout\nERROR worker-12 timeout\nINFO ok\nERROR worker-7 timeout\n", False),
            ("ere_bol_prefilter", ["-E", "^ERROR [0-9]+"], b"x ERROR 12\nERROR 99\nERROR xx\n", False),
            ("bre_anchor_bol", ["^foo"], b"foo\nbarfoo\nfoo bar\n", False),
            ("bre_anchor_eol", ["bar$"], b"bar\nbarx\nxbar\n", False),
            ("bre_empty_line", ["^$"], b"a\n\nb\n", False),
            ("bre_dot_star", ["ab*c"], b"ac\nabc\nabbbc\naxc\n", False),
            ("bre_bracket_class", ["[a-c]"], b"a\nb\nc\nd\n", False),
            ("bre_neg_class", ["[^a-c]"], b"a\nb\nd\nz\n", False),
            ("bre_group", ["\\(foo\\)"], b"foo\nfoobar\nbar\n", False),
            ("fixed_dot", ["-F", "f.o"], b"f.o\nfoo\n", False),
            ("fixed_metachars", ["-F", ".*[]"], b".*[]\n.*\n[]\n", False),
            # Matching modifiers: -i, -v, -w, -x
            ("icase_lit", ["-i", "foo"], b"foo\nFOO\nFoO\nbar\n", False),
            ("icase_fixed_punct", ["-Fi", "a.c"], b"A.C\na.c\naXc\n", False),
            ("icase_ere", ["-Ei", "err(or|no)"], b"ERROR\nErrno\nok\n", False),
            ("invert_lit", ["-v", "foo"], b"foo\nbar\nfood\n", False),
            ("invert_ere", ["-Ev", "^[0-9]+$"], b"123\nabc\n456\n", False),
            ("word_lit", ["-w", "foo"], b"foo\nfoobar\nbar foo baz\nfoo_bar\nbar-foo\n", False),
            ("word_icase", ["-iw", "foo"], b"FOO\nfoobar\nbar foo\n", False),
            ("word_ere", ["-Ew", "f[o]+"], b"foo\nfood\nbar fo!\n", False),
            ("line_x_lit", ["-x", "foo"], b"foo\nfoo bar\nbar foo\n", False),
            ("line_x_icase", ["-ix", "foo"], b"FOO\nfoo bar\nfoo\n", False),
            ("line_x_fixed", ["-Fx", "a.c", str(f_special)], None, False),
            ("line_x_ere", ["-Ex", "a|ab"], b"ab\na\nb\n", False),
            ("line_x_invert", ["-vx", "foo"], b"foo\nfoobar\n", False),
            # Output control: -c, -n, -l, -L, -q, -o, -h, -H, -m
            ("count_basic", ["-c", "foo"], b"foo\nbar\nfoo\n", False),
            ("count_icase", ["-ic", "foo", str(f_alpha)], None, False),
            ("count_invert", ["-cv", "foo"], b"foo\nbar\nFOO\n", False),
            ("count_multi", ["-c", "foo", str(f_alpha), str(f_beta)], None, False),
            ("line_num_lit", ["-n", "foo"], b"foo\nbar\nfoo\n", False),
            ("line_num_icase", ["-in", "foo"], b"foo\nbar\nFOO\n", False),
            ("line_num_invert", ["-nv", "foo"], b"foo\nbar\nFOO\n", False),
            ("files_with_l", ["-l", "foo", str(f_alpha), str(f_none), str(f_beta)], None, False),
            ("files_without_L", ["-L", "foo", str(f_alpha), str(f_none), str(f_beta)], None, False),
            ("files_without_L_all_miss", ["-L", "zzz", str(f_alpha), str(f_none)], None, False),
            ("files_without_L_invert", ["-Lv", "foo", str(f_alpha), str(f_none)], None, False),
            ("stdin_l", ["-l", "foo"], b"foo\n", False),
            ("stdin_L", ["-L", "foo"], b"bar\n", False),
            ("stdin_H", ["-H", "foo"], b"foo\n", False),
            ("stdin_dash", ["foo", "-"], b"foo\nbar\n", False),
            ("stdin_dash_multi", ["foo", str(f_alpha), "-"], b"foo\n", False),
            ("with_filename_H", ["-H", "foo", str(f_alpha)], None, False),
            ("no_filename_h", ["-h", "foo", str(f_alpha), str(f_beta)], None, False),
            ("H_then_h_suppresses", ["-H", "-h", "foo", str(f_alpha), str(f_beta)], None, False),
            ("quiet_hit", ["-q", "foo", str(f_alpha)], None, False),
            ("quiet_miss", ["-q", "zzz", str(f_alpha)], None, False),
            ("only_matching_lit", ["-o", "o", str(f_alpha)], None, False),
            ("only_matching_num", ["-on", "o", str(f_alpha)], None, False),
            ("only_matching_ere", ["-oE", "[0-9]+"], b"a12b345c6\n", False),
            ("only_matching_icase", ["-oi", "foo"], b"FOO foo FoO\n", False),
            ("only_matching_word", ["-ow", "foo"], b"foo bar-foo\n", False),
            ("only_matching_fixed", ["-oF", "a.c"], b"a.c aXc a.c\n", False),
            ("only_matching_line_x", ["-ox", "foo"], b"foo\nfoo bar\n", False),
            ("only_matching_invert", ["-vo", "a"], b"a\nb\nc\n", False),
            ("only_matching_empty_pat", ["-o", ""], b"abc\n", False),
            ("max_count_2", ["-m", "2", "foo", str(f_long)], None, False),
            ("max_count_attached", ["-m2", "foo", str(f_long)], None, False),
            ("max_count_with_c", ["-c", "-m", "2", "foo", str(f_long)], None, False),
            ("max_count_invert", ["-m", "1", "-v", "foo"], b"foo\nbar\nbaz\n", False),
            ("max_count_multi_file", ["-m", "1", "foo", str(f_long), str(f_alpha)], None, False),
            # Combined short flags & -e / -f / --
            ("combined_ivc", ["-ivc", "foo", str(f_alpha), str(f_beta)], None, False),
            ("combined_Fvc", ["-Fvc", "foo", str(f_alpha), str(f_beta)], None, False),
            ("combined_cH", ["-cH", "foo", str(f_alpha)], None, False),
            ("combined_e_attached", ["-nefoo", str(f_alpha)], None, False),
            ("multi_e", ["-e", "foo", "-e", "qux", str(f_alpha), str(f_beta)], None, False),
            ("multi_e_fixed", ["-F", "-e", "a.c", "-e", "foo_bar", str(f_special)], None, False),
            ("multi_e_only_overlap", ["-o", "-e", "ab", "-e", "bc"], b"abcabc\n", False),
            ("multi_e_newline", ["-e", "foo\nbar"], b"foo\nbar\nbaz\n", False),
            ("pat_file_f", ["-f", str(f_pats), str(f_alpha), str(f_beta)], None, False),
            ("pat_file_f_attached", [f"-f{f_pats}", str(f_alpha)], None, False),
            ("pat_file_empty", ["-f", str(f_pats_empty), str(f_alpha)], None, False),
            ("pat_file_empty_invert", ["-v", "-f", str(f_pats_empty), str(f_alpha)], None, False),
            ("dashdash_pat", ["--", "-foo", str(f_dash)], None, False),
            ("dashdash_file", ["--", "foo", str(f_dashname)], None, False),
            # Long options
            ("long_opts_combo", ["--fixed-strings", "--ignore-case", "--line-number", "foo", str(f_alpha)], None, False),
            ("long_max_count_eq", ["--max-count=2", "foo", str(f_long)], None, False),
            # Recursive -r / -R
            ("recursive_r", ["-r", "needle", str(rec_dir)], None, True),
            ("recursive_rn", ["-rn", "needle", str(rec_dir)], None, True),
            ("recursive_rl", ["-rl", "needle", str(rec_dir)], None, True),
            ("recursive_rL", ["-rL", "needle", str(rec_dir)], None, True),
            ("recursive_rc", ["-rc", "needle", str(rec_dir)], None, True),
            ("recursive_rh", ["-rh", "needle", str(rec_dir)], None, True),
            ("recursive_R", ["-R", "needle", str(rec_dir)], None, True),
            ("recursive_single_file", ["-r", "foo", str(f_alpha)], None, False),
            # Edge cases: empty file, empty pattern, no trailing newline, CRLF, spaces, large lines, binary
            ("empty_file_basic", ["x", str(f_empty)], None, False),
            ("empty_file_c", ["-c", "x", str(f_empty)], None, False),
            ("empty_file_L", ["-L", "x", str(f_empty)], None, False),
            ("empty_file_v", ["-v", "x", str(f_empty)], None, False),
            ("empty_pat_bre", [""], b"a\nb\n\n", False),
            ("empty_pat_fixed", ["-F", ""], b"a\nb\n", False),
            ("empty_pat_invert", ["-v", ""], b"a\nb\n", False),
            ("empty_pat_word", ["-w", ""], b"foo\n\n", False),
            ("no_trailing_nl_miss", ["foo", str(f_no_nl)], None, False),
            ("no_trailing_nl_hit", ["foo", str(f_no_nl_hit)], None, False),
            ("crlf_match", ["foo", str(f_crlf)], None, False),
            ("crlf_line_x", ["-x", "foo", str(f_crlf)], None, False),
            ("space_filename", ["foo", str(f_space)], None, False),
            ("large_line_cs_c", ["-F", "-c", "NEEDLE", str(f_large)], None, False),
            ("large_line_ci_c", ["-F", "-i", "-c", "needle", str(f_large)], None, False),
            ("large_line_cs_n", ["-n", "NEEDLE", str(f_large)], None, False),
            ("large_line_ci_n", ["-in", "needle", str(f_large)], None, False),
            ("many_lines_n_lit", ["-n", "target", str(f_many)], None, False),
            ("many_lines_n_ci", ["-in", "TARGET", str(f_many)], None, False),
            ("many_lines_n_re", ["-En", "target [a-z]+", str(f_many)], None, False),
            ("binary_c_lit", ["-F", "-c", "NEEDLE", str(f_bin)], None, False),
            ("binary_c_ci", ["-Fi", "-c", "needle", str(f_bin)], None, False),
            ("binary_l", ["-l", "NEEDLE", str(f_bin)], None, False),
            # Error exit codes (exit 2)
            ("err_missing_file", ["foo", str(tmp / "does_not_exist.txt")], None, False),
            ("err_missing_continues", ["foo", str(tmp / "does_not_exist.txt"), str(f_alpha)], None, False),
            ("err_missing_silent", ["-s", "foo", str(tmp / "does_not_exist.txt")], None, False),
            ("err_quiet_missing_then_hit", ["-q", "foo", str(tmp / "does_not_exist.txt"), str(f_alpha)], None, False),
            ("err_quiet_missing_then_miss", ["-q", "zzz", str(tmp / "does_not_exist.txt"), str(f_none)], None, False),
            ("err_dir_without_r", ["foo", str(rec_dir)], None, False),
            ("err_bad_bre", ["[", str(f_alpha)], None, False),
            ("err_bad_ere", ["-E", "(", str(f_alpha)], None, False),
            ("err_bad_short_flag", ["-Q", "foo"], b"foo\n", False),
            ("err_bad_long_flag", ["--not-a-flag", "foo"], b"foo\n", False),
            ("err_missing_e_arg", ["-e"], None, False),
            ("err_missing_m_arg", ["-m"], None, False),
        ]

        for name, args, inp, sort_out in cases:
            g = run_cmd([GREP, *args], input_bytes=inp)
            u = run_cmd([exe, *args], input_bytes=inp)
            g_out = b"\n".join(sorted(g.stdout.splitlines())) if sort_out else g.stdout
            u_out = b"\n".join(sorted(u.stdout.splitlines())) if sort_out else u.stdout
            ok = (g.returncode == u.returncode) and (g_out == u_out) and (bool(g.stderr) == bool(u.stderr))
            if ok:
                passed += 1
            else:
                failed += 1
                print(f"FAIL [{name}]: args={args}", file=sys.stderr)
                print(f"  grep      rc={g.returncode} out={g.stdout[:160]!r} err={g.stderr[:120]!r}", file=sys.stderr)
                print(f"  ultragrep rc={u.returncode} out={u.stdout[:160]!r} err={u.stderr[:120]!r}", file=sys.stderr)

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte stdout & exit code vs /usr/bin/grep)")
        if failed:
            return 1

        # -------------------------------------------------------------------
        # Benchmarks: ~20 MB generated log corpus + 2,000-file recursive tree
        # -------------------------------------------------------------------
        corpus = tmp / "corpus_20mb.log"
        # ~20 MB (~250,000 lines of ~82 bytes each)
        filler = (
            b"2026-04-12T12:00:00Z INFO  worker-042 request_id=9f8e7d6c5b4a latency_ms=14 status=200\n"
            b"2026-04-12T12:00:01Z DEBUG worker-017 cache_hit=true region=us-east-1 bytes=4096 ok\n"
            b"2026-04-12T12:00:02Z INFO  worker-003 queue_depth=12 throughput=98210 req_per_sec\n"
            b"2026-04-12T12:00:03Z WARN  worker-088 retry=1 upstream=db-primary-02 elapsed_ms=89\n"
        )
        hit_line = b"2026-04-12T12:00:04Z ERROR worker-409 timeout_exceeded code=504 critical_alert\n"
        # 1 hit every 200 lines -> ~1,250 hits in ~20 MB
        block = filler * 50 + hit_line  # 201 lines (~16.8 KB)
        with open(corpus, "wb") as f:
            for _ in range(1220):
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
                    fp.write_bytes(tree_chunk + hit_line)
                else:
                    fp.write_bytes(tree_chunk)

        rg_path = shutil.which("rg")

        def bench(cmd: list[str], reps: int = 7) -> float:
            # Warmup
            subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        def verify_bench_parity(label: str, g_args: list[str], sort_lines: bool = False) -> None:
            g = run_cmd([GREP, *g_args])
            u = run_cmd([exe, *g_args])
            g_out = b"\n".join(sorted(g.stdout.splitlines())) if sort_lines else g.stdout
            u_out = b"\n".join(sorted(u.stdout.splitlines())) if sort_lines else u.stdout
            if g.returncode != u.returncode or g_out != u_out:
                raise RuntimeError(
                    f"Benchmark parity mismatch on {label}: grep rc={g.returncode} len={len(g_out)} vs ultra rc={u.returncode} len={len(u_out)}"
                )

        print(f"\n--- BENCHMARKS ({corpus_mb:.1f} MB corpus + 200-file/10 MB -r tree, parity verified on every case) ---")
        header = f"{'workload':<22} {'grep (ms)':>10} {'ultragrep':>10} {'vs grep':>9}"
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
            ("re_alt_lines (-E)", ["-E", "critical_alert|504_rare", str(corpus)], ["--no-ignore", "critical_alert|504_rare", str(corpus)], False),
            ("recursive (-r)", ["-r", "critical_alert", str(tree_bench)], ["--no-ignore", "critical_alert", str(tree_bench)], True),
            ("recursive (-rl)", ["-rl", "critical_alert", str(tree_bench)], ["-l", "--no-ignore", "critical_alert", str(tree_bench)], True),
        ]

        for label, g_args, rg_args, sort_lines in workloads:
            verify_bench_parity(label, g_args, sort_lines=sort_lines)
            tg = bench([GREP, *g_args])
            tu = bench([exe, *g_args])
            row = f"{label:<22} {tg:10.2f} {tu:10.2f} {tg / tu:8.2f}x"
            if rg_path:
                trg = bench([rg_path, *rg_args])
                row += f" {trg:10.2f} {trg / tu:7.2f}x"
            print(row)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
