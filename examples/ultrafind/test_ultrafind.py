#!/usr/bin/env python3
"""Differential test suite + benchmark for examples/ultrafind vs /usr/bin/find."""
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1]
FIND = "/usr/bin/find"
passed = 0
failed = 0


def run_sorted(cmd):
    r = subprocess.run(cmd, capture_output=True, text=True)
    lines = sorted(l for l in r.stdout.splitlines() if l)
    return r.returncode, lines, r.stderr


def check_diff(name, args):
    global passed, failed
    rc_f, out_f, _ = run_sorted([FIND] + args)
    rc_u, out_u, err_u = run_sorted([EXE] + args)
    if rc_f == rc_u and out_f == out_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: args={args}")
        print(f"  find     rc={rc_f} n={len(out_f)} sample={out_f[:5]}")
        print(f"  ultrafind rc={rc_u} n={len(out_u)} sample={out_u[:5]} err={err_u!r}")


def check_eq(name, args, expect_rc, expect_out):
    global passed, failed
    r = subprocess.run([EXE] + args, capture_output=True, text=True)
    if r.returncode == expect_rc and r.stdout.strip() == expect_out:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: rc={r.returncode} (exp {expect_rc}) out={r.stdout!r} (exp {expect_out!r}) err={r.stderr!r}")


def main():
    global passed, failed
    tmp = tempfile.mkdtemp(prefix="ultrafind_test_")
    try:
        # Build rich test tree: files, nested dirs, empty dirs/files, mixed case, symlinks
        os.makedirs(os.path.join(tmp, "a/b/c"))
        os.makedirs(os.path.join(tmp, "empty_dir"))
        os.makedirs(os.path.join(tmp, "docs/API"))
        with open(os.path.join(tmp, "README.md"), "wb") as f:
            f.write(b"x" * 2048)
        with open(os.path.join(tmp, "empty.txt"), "wb") as f:
            pass
        with open(os.path.join(tmp, "a/foo.ultra"), "wb") as f:
            f.write(b"a" * 100)
        with open(os.path.join(tmp, "a/b/BAR.ULTRA"), "wb") as f:
            f.write(b"b" * 5000)
        with open(os.path.join(tmp, "a/b/c/leaf_1.rs"), "wb") as f:
            f.write(b"c" * 12)
        with open(os.path.join(tmp, "a/b/c/leaf_9.rs"), "wb") as f:
            f.write(b"d" * 12)
        with open(os.path.join(tmp, "docs/API/spec.md"), "wb") as f:
            f.write(b"e" * 300)
        # Symlink to parent dir (must NOT cause infinite loop!)
        os.symlink(tmp, os.path.join(tmp, "a/loop_link"))

        # Differential checks vs /usr/bin/find (set-equal output, exact exit code!)
        check_diff("all", [tmp])
        check_diff("type_f", [tmp, "-type", "f"])
        check_diff("type_d", [tmp, "-type", "d"])
        check_diff("type_l", [tmp, "-type", "l"])
        check_diff("name_star", [tmp, "-name", "*.ultra"])
        check_diff("iname_star", [tmp, "-iname", "*.ultra"])
        check_diff("name_qmark", [tmp, "-name", "leaf_?.rs"])
        check_diff("name_class", [tmp, "-name", "leaf_[1-5].rs"])
        check_diff("name_neg_class", [tmp, "-name", "leaf_[!1-5].rs"])
        check_diff("maxdepth_0", [tmp, "-maxdepth", "0"])
        check_diff("maxdepth_1", [tmp, "-maxdepth", "1"])
        check_diff("maxdepth_2", [tmp, "-maxdepth", "2"])
        check_diff("mindepth_2", [tmp, "-mindepth", "2"])
        check_diff("depth_band", [tmp, "-mindepth", "1", "-maxdepth", "2", "-type", "f"])
        check_diff("size_gt_1k", [tmp, "-type", "f", "-size", "+1024c"])
        check_diff("size_lt_50", [tmp, "-type", "f", "-size", "-50c"])
        check_diff("size_eq_12", [tmp, "-type", "f", "-size", "12c"])
        check_diff("empty_all", [tmp, "-empty"])
        check_diff("empty_f", [tmp, "-type", "f", "-empty"])
        check_diff("empty_d", [tmp, "-type", "d", "-empty"])
        check_diff("multi_root", [os.path.join(tmp, "a"), os.path.join(tmp, "docs"), "-type", "f"])
        check_diff("combo", [tmp, "-type", "f", "-iname", "*.md", "-size", "+100c"])

        # Real repo directory differential check!
        repo_ex = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        check_diff("repo_examples_ultra", [repo_ex, "-type", "f", "-name", "*.ultra"])
        check_diff("repo_examples_dirs", [repo_ex, "-type", "d", "-maxdepth", "2"])

        # Extensions: -count, -du, missing root rc=1
        check_eq("count_ultra", [tmp, "-iname", "*.ultra", "-count"], 0, "2")
        check_eq("du_files", [tmp, "-type", "f", "-du"], 0, f"{2048+0+100+5000+12+12+300}\t7")
        r_miss = subprocess.run([EXE, os.path.join(tmp, "nope_missing")], capture_output=True, text=True)
        if r_miss.returncode == 1:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [missing_root]: rc={r_miss.returncode}")

        print(f"DIFFERENTIAL TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs /usr/bin/find)")
        if failed:
            sys.exit(1)

        # Benchmark on a 5,000-file synthetic tree!
        bench_dir = os.path.join(tmp, "bench")
        for d in range(50):
            dp = os.path.join(bench_dir, f"dir_{d:02d}")
            os.makedirs(dp)
            for f in range(100):
                ext = "ultra" if f % 5 == 0 else "txt"
                with open(os.path.join(dp, f"file_{f:03d}.{ext}"), "wb") as fp:
                    fp.write(b"x" * (f * 10))

        def bench(cmd, reps=7):
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        print("\n--- BENCHMARK (5,000 files across 50 dirs) vs /usr/bin/find ---")
        for label, args in [
            ("all_entries", [bench_dir]),
            ("name_ultra ", [bench_dir, "-type", "f", "-name", "*.ultra"]),
            ("size_gt_500", [bench_dir, "-type", "f", "-size", "+500c"]),
        ]:
            tf = bench([FIND] + args)
            tu = bench([EXE] + args)
            print(f"  {label}: find={tf:6.2f} ms | ultrafind={tu:6.2f} ms | {tf/tu:5.2f}x")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
