#!/usr/bin/env python3
"""Comprehensive 170+ byte-for-byte differential torture test suite + 10,000-file benchmark
for examples/ultrafind vs macOS /usr/bin/find."""
import os
import shutil
import socket
import stat
import statistics
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1]
FIND = "/usr/bin/find"
passed = 0
failed = 0


def run_raw(cmd, cwd=None):
    r = subprocess.run(cmd, capture_output=True, cwd=cwd)
    return r.returncode, r.stdout, r.stderr


def check_diff_set(name, args, cwd=None):
    """Compare return code and sorted lines byte-for-byte vs /usr/bin/find."""
    global passed, failed
    rc_f, out_f, err_f = run_raw([FIND] + args, cwd=cwd)
    rc_u, out_u, err_u = run_raw([EXE] + args, cwd=cwd)
    lines_f = sorted(out_f.splitlines())
    lines_u = sorted(out_u.splitlines())
    if rc_f == rc_u and lines_f == lines_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [set:{name}]: args={args}")
        print(f"  find     rc={rc_f} n={len(lines_f)} sample={lines_f[:6]} err={err_f[:120]!r}")
        print(f"  ultrafind rc={rc_u} n={len(lines_u)} sample={lines_u[:6]} err={err_u[:120]!r}")
        if lines_f != lines_u:
            only_f = [x for x in lines_f if x not in set(lines_u)][:5]
            only_u = [x for x in lines_u if x not in set(lines_f)][:5]
            print(f"  only_find={only_f}")
            print(f"  only_uf  ={only_u}")


def check_diff_exact(name, args, cwd=None):
    """Compare return code and EXACT raw stdout bytes (order preserved!) vs /usr/bin/find."""
    global passed, failed
    rc_f, out_f, err_f = run_raw([FIND] + args, cwd=cwd)
    rc_u, out_u, err_u = run_raw([EXE] + args, cwd=cwd)
    if rc_f == rc_u and out_f == out_u:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [exact:{name}]: args={args}")
        print(f"  find     rc={rc_f} out={out_f[:200]!r} err={err_f[:120]!r}")
        print(f"  ultrafind rc={rc_u} out={out_u[:200]!r} err={err_u[:120]!r}")


def check_diff_nul(name, args, cwd=None):
    """Compare return code and sorted NUL-delimited records vs /usr/bin/find."""
    global passed, failed
    rc_f, out_f, _ = run_raw([FIND] + args, cwd=cwd)
    rc_u, out_u, err_u = run_raw([EXE] + args, cwd=cwd)
    recs_f = sorted(out_f.split(b"\x00"))
    recs_u = sorted(out_u.split(b"\x00"))
    if rc_f == rc_u and recs_f == recs_u and out_f.endswith(b"\x00") == out_u.endswith(b"\x00"):
        passed += 1
    else:
        failed += 1
        print(f"FAIL [nul:{name}]: args={args}")
        print(f"  find     rc={rc_f} len={len(out_f)}")
        print(f"  ultrafind rc={rc_u} len={len(out_u)} err={err_u[:120]!r}")


def check_rc_nonzero(name, args, cwd=None):
    """Verify both /usr/bin/find and ultrafind exit non-zero and emit stderr diagnostic."""
    global passed, failed
    rc_f, _, _ = run_raw([FIND] + args, cwd=cwd)
    rc_u, _, err_u = run_raw([EXE] + args, cwd=cwd)
    if rc_f != 0 and rc_u == rc_f and len(err_u) > 0:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [err:{name}]: args={args} find_rc={rc_f} uf_rc={rc_u} uf_err={err_u!r}")


def check_uf_only(name, args, expect_rc, expect_out=None, check_fn=None, cwd=None):
    """Verify ultrafind-specific behavior (e.g. GNU extensions , / -perm /MODE / -size Nb / -count / -du)."""
    global passed, failed
    rc_u, out_u, err_u = run_raw([EXE] + args, cwd=cwd)
    ok = (rc_u == expect_rc)
    if expect_out is not None:
        ok = ok and (out_u == expect_out)
    if check_fn is not None:
        ok = ok and check_fn(out_u, err_u)
    if ok:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [uf:{name}]: args={args} rc={rc_u} (exp {expect_rc}) out={out_u[:200]!r} err={err_u[:120]!r}")


def main():
    global passed, failed
    tmp = tempfile.mkdtemp(prefix="ultrafind_torture_")
    unreadable_dir = None
    try:
        # =====================================================================
        # Build rich torture filesystem tree
        # =====================================================================
        tree = os.path.join(tmp, "tree")
        os.makedirs(os.path.join(tree, "a/b/c"))
        os.makedirs(os.path.join(tree, "empty_dir"))
        os.makedirs(os.path.join(tree, "docs/API"))
        os.makedirs(os.path.join(tree, "Z_dir"))
        os.makedirs(os.path.join(tree, "0_dir"))
        os.makedirs(os.path.join(tree, "-dashdir"))

        def mkfile(rel, data=b"x", mode=0o644, mtime=None):
            p = os.path.join(tree, rel)
            with open(p, "wb") as f:
                f.write(data)
            os.chmod(p, mode)
            if mtime is not None:
                os.utime(p, (mtime, mtime))
            return p

        mkfile("README.md", b"x" * 2048, 0o644)
        mkfile("empty.txt", b"", 0o644)
        mkfile("a/foo.ultra", b"a" * 100, 0o644)
        mkfile("a/b/BAR.ULTRA", b"b" * 5000, 0o755)
        mkfile("a/b/c/leaf_1.rs", b"c" * 12, 0o600)
        mkfile("a/b/c/leaf_9.rs", b"d" * 12, 0o640)
        mkfile("a/b/c/leaf_a.rs", b"e" * 12, 0o750)
        mkfile("docs/API/spec.md", b"e" * 300, 0o644)
        mkfile("docs/a*b.txt", b"star", 0o644)
        mkfile("docs/a?b.txt", b"qmark", 0o644)
        mkfile("docs/a[1].txt", b"brack", 0o644)
        mkfile("docs/axb.txt", b"plain", 0o644)
        mkfile("Z_dir/aa.c", b"int main(){}", 0o644)
        mkfile("Z_dir/ab.h", b"// header", 0o644)
        mkfile("0_dir/exec.sh", b"#!/bin/sh\n", 0o755)
        mkfile("-dashdir/inside.txt", b"dash", 0o644)

        # Symlinks (file, dir, empty file, empty dir, sibling, ancestor loop, broken)
        os.symlink(os.path.join(tree, "docs/API"), os.path.join(tree, "sym_dir"))
        os.symlink(os.path.join(tree, "README.md"), os.path.join(tree, "sym_file"))
        os.symlink(os.path.join(tree, "empty.txt"), os.path.join(tree, "sym_empty_f"))
        os.symlink(os.path.join(tree, "empty_dir"), os.path.join(tree, "sym_empty_d"))
        os.symlink(os.path.join(tree, "nonexistent_target"), os.path.join(tree, "sym_broken"))
        os.symlink(tree, os.path.join(tree, "a/loop_to_root"))

        # Special files: FIFO and UNIX socket
        spec_dir = os.path.join(tmp, "specials")
        os.makedirs(spec_dir)
        os.mkfifo(os.path.join(spec_dir, "my.fifo"))
        sock_path = os.path.join(spec_dir, "my.sock")
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(sock_path)
        open(os.path.join(spec_dir, "reg.txt"), "wb").write(b"hi")

        # Exact size test directory
        sz_dir = os.path.join(tmp, "sizes")
        os.makedirs(sz_dir)
        for sz in [0, 1, 511, 512, 513, 1023, 1024, 1025, 2048, 4096]:
            with open(os.path.join(sz_dir, f"sz_{sz:04d}"), "wb") as f:
                f.write(b"a" * sz)
        os.makedirs(os.path.join(sz_dir, "subdir"))
        os.symlink(os.path.join(sz_dir, "sz_0001"), os.path.join(sz_dir, "symlink"))

        # Exact time test directory (-mmin, -mtime, -newer)
        tm_dir = os.path.join(tmp, "times")
        os.makedirs(tm_dir)
        now = int(time.time())
        time_specs = [
            ("t_fut_2d", -172800),
            ("t_fut_1h", -3600),
            ("t_now", 0),
            ("t_30s", 30),
            ("t_90s", 90),
            ("t_150s", 150),
            ("t_45m", 2700),
            ("t_90m", 5400),
            ("t_5h", 18000),
            ("t_25h", 25 * 3600),
            ("t_50h", 50 * 3600),
            ("t_5d", 5 * 86400),
        ]
        for nm, off in time_specs:
            p = os.path.join(tm_dir, nm)
            open(p, "wb").write(b"t")
            os.utime(p, (now - off, now - off))
        # Sub-second newer test
        ns_a = os.path.join(tm_dir, "ns_a")
        ns_b = os.path.join(tm_dir, "ns_b")
        open(ns_a, "wb").write(b"a")
        open(ns_b, "wb").write(b"b")
        base_ns = (now - 500) * 1_000_000_000
        os.utime(ns_a, ns=(base_ns + 100_000_000, base_ns + 100_000_000))
        os.utime(ns_b, ns=(base_ns + 900_000_000, base_ns + 900_000_000))

        # Exact permission test directory
        pm_dir = os.path.join(tmp, "perms")
        os.makedirs(pm_dir)
        for nm, mode in [
            ("p000", 0o000),
            ("p400", 0o400),
            ("p600", 0o600),
            ("p640", 0o640),
            ("p644", 0o644),
            ("p700", 0o700),
            ("p755", 0o755),
            ("p777", 0o777),
        ]:
            p = os.path.join(pm_dir, nm)
            open(p, "wb").write(b"p")
            os.chmod(p, mode)

        # Weird filename directory (spaces, quotes, dollar, double quotes)
        weird_dir = os.path.join(tmp, "weird")
        os.makedirs(weird_dir)
        open(os.path.join(weird_dir, "hello world.txt"), "wb").write(b"w1")
        open(os.path.join(weird_dir, "it's $HOME \"ok\".txt"), "wb").write(b"w2")
        open(os.path.join(weird_dir, "normal.txt"), "wb").write(b"w3")

        # =====================================================================
        # 1. Basic traversal & path joining (12 tests)
        # =====================================================================
        check_diff_set("basic_all", [tree])
        check_diff_set("basic_multi_root", [os.path.join(tree, "a"), os.path.join(tree, "docs")])
        check_diff_set("basic_dup_root", [os.path.join(tree, "docs"), os.path.join(tree, "docs")])
        check_diff_set("basic_single_file", [os.path.join(tree, "README.md")])
        check_diff_set("basic_single_symlink", [os.path.join(tree, "sym_dir")])
        check_diff_set("basic_trailing_slash", [os.path.join(tree, "docs") + "/"])
        check_diff_set("basic_double_slash", [os.path.join(tree, "docs") + "//"])
        check_diff_set("basic_rel_dot", ["."], cwd=os.path.join(tree, "docs"))
        check_diff_set("basic_rel_dotslash", ["./"], cwd=os.path.join(tree, "docs"))
        check_diff_set("basic_opt_f", ["-f", os.path.join(tree, "docs")])
        check_diff_set("basic_opt_f_dash", ["-f", "-dashdir"], cwd=tree)
        check_diff_set("basic_double_dash", ["--", os.path.join(tree, "docs")])

        # =====================================================================
        # 2. Pre-path options (-P, -H, -L, -s, -d, -x, -X, combined) (20 tests)
        # =====================================================================
        check_diff_set("opt_P_symdir", ["-P", os.path.join(tree, "sym_dir")])
        check_diff_set("opt_H_symdir", ["-H", os.path.join(tree, "sym_dir")])
        check_diff_set("opt_H_symfile_typef", ["-H", os.path.join(tree, "sym_file"), "-type", "f"])
        check_diff_set("opt_H_broken_typel", ["-H", os.path.join(tree, "sym_broken"), "-type", "l"])
        check_diff_set("opt_H_nested_not_followed", ["-H", tree, "-type", "l"])
        check_diff_set("opt_L_full_with_loop", ["-L", tree])
        check_diff_set("opt_L_type_f", ["-L", tree, "-type", "f"])
        check_diff_set("opt_L_type_d", ["-L", tree, "-type", "d"])
        check_diff_set("opt_L_type_l_broken_only", ["-L", tree, "-type", "l"])
        check_diff_set("opt_L_loop_is_dir", ["-L", tree, "-name", "loop_to_root", "-type", "d"])
        check_diff_set("opt_L_maxdepth_2", ["-L", tree, "-maxdepth", "2"])
        check_diff_exact("opt_s_exact_order", ["-s", tree])
        check_diff_exact("opt_d_s_exact_postorder", ["-d", "-s", tree])
        check_diff_exact("opt_ds_combined", ["-ds", tree, "-type", "d"])
        check_diff_exact("opt_s_multi_root", ["-s", os.path.join(tree, "docs"), os.path.join(tree, "a")])
        check_diff_set("opt_x_same_fs", ["-x", tree])
        check_diff_set("opt_X_clean_tree", ["-X", sz_dir])
        check_diff_set("opt_X_weird_tree", ["-X", weird_dir])
        check_diff_set("opt_HP_last_wins", ["-HP", os.path.join(tree, "sym_dir")])
        check_diff_set("opt_PL_last_wins", ["-PL", os.path.join(tree, "sym_dir")])

        # =====================================================================
        # 3. Glob predicates (-name, -iname, -path, -wholename, -ipath, -iwholename) (22 tests)
        # =====================================================================
        check_diff_set("name_exact", [tree, "-name", "README.md"])
        check_diff_set("name_star", [tree, "-name", "*.ultra"])
        check_diff_set("name_qmark", [tree, "-name", "leaf_?.rs"])
        check_diff_set("name_class_range", [tree, "-name", "leaf_[1-5].rs"])
        check_diff_set("name_neg_bang", [tree, "-name", "leaf_[!1-5].rs"])
        check_diff_set("name_neg_caret", [tree, "-name", "leaf_[^1-5].rs"])
        check_diff_set("name_class_alpha", [tree, "-name", "leaf_[a-z].rs"])
        check_diff_set("name_escape_star", [tree, "-name", r"a\*b.txt"])
        check_diff_set("name_escape_qmark", [tree, "-name", r"a\?b.txt"])
        check_diff_set("name_escape_brack", [tree, "-name", r"a\[1].txt"])
        check_diff_set("name_unclosed_brack", [tree, "-name", "a[1"])
        check_diff_set("name_empty_pat", [tree, "-name", ""])
        check_diff_set("name_root_trailing_slash", [os.path.join(tree, "docs") + "/", "-maxdepth", "0", "-name", "docs"])
        check_diff_set("iname_star", [tree, "-iname", "*.ultra"])
        check_diff_set("iname_upper", [tree, "-iname", "readme.MD"])
        check_diff_set("iname_class", [tree, "-iname", "leaf_[A-Z].rs"])
        check_diff_set("iname_neg_class", [tree, "-iname", "leaf_[!A-Z].rs"])
        check_diff_set("path_sub", [tree, "-path", "*/a/b/*"])
        check_diff_set("path_api", [tree, "-path", "*docs/API*"])
        check_diff_set("wholename_rs", [tree, "-wholename", "*/c/*.rs"])
        check_diff_set("ipath_api", [tree, "-ipath", "*DOCS/api/*"])
        check_diff_set("iwholename_ultra", [tree, "-iwholename", "*/a/*.ULTRA"])

        # =====================================================================
        # 4. Regex predicates (-regex, -iregex, -E BRE vs ERE) (12 tests)
        # =====================================================================
        check_diff_set("regex_bre_rs", [tree, "-regex", r".*\.rs"])
        check_diff_set("regex_bre_partial_no_match", [tree, "-regex", r"README\.md"])
        check_diff_set("regex_bre_quant", [tree, "-regex", r".*/leaf_[0-9]\{1,2\}\.rs"])
        check_diff_set("regex_bre_backref", [tree, "-regex", r".*/\(a\)\1\.c"])
        check_diff_set("iregex_bre", [tree, "-iregex", r".*\.ultra"])
        check_diff_set("regex_ere_alt", ["-E", tree, "-regex", r".*\.(rs|md)"])
        check_diff_set("regex_ere_plus", ["-E", tree, "-regex", r".*/leaf_[0-9a-z]+\.rs"])
        check_diff_set("regex_ere_brace", ["-E", tree, "-regex", r".*/[a-z]{2}\.[ch]"])
        check_diff_set("regex_ere_top_alt", ["-E", tree, "-regex", f"{tree}/README\\.md|{tree}/empty\\.txt"])
        check_diff_set("iregex_ere", ["-E", tree, "-iregex", r".*/(bar|foo)\.ultra"])
        check_diff_set("regex_ere_anchored", ["-E", tree, "-regex", r"leaf_1\.rs"])
        check_diff_set("regex_combined_Es", ["-Es", tree, "-regex", r".*\.(c|h)"])

        # =====================================================================
        # 5. Type predicates (f, d, l, p, s, b, c) (10 tests)
        # =====================================================================
        check_diff_set("type_f", [tree, "-type", "f"])
        check_diff_set("type_d", [tree, "-type", "d"])
        check_diff_set("type_l", [tree, "-type", "l"])
        check_diff_set("type_p_fifo", [spec_dir, "-type", "p"])
        check_diff_set("type_s_sock", [spec_dir, "-type", "s"])
        check_diff_set("type_f_in_spec", [spec_dir, "-type", "f"])
        check_diff_set("type_b_none", [spec_dir, "-type", "b"])
        check_diff_set("type_c_none", [spec_dir, "-type", "c"])
        check_diff_set("type_contradict", [tree, "-type", "f", "-type", "d"])
        check_diff_set("type_or", [tree, "-type", "f", "-o", "-type", "l"])

        # =====================================================================
        # 6. Depth predicates & bounds (14 tests)
        # =====================================================================
        check_diff_set("maxdepth_0", [tree, "-maxdepth", "0"])
        check_diff_set("maxdepth_1", [tree, "-maxdepth", "1"])
        check_diff_set("maxdepth_2", [tree, "-maxdepth", "2"])
        check_diff_set("maxdepth_3", [tree, "-maxdepth", "3"])
        check_diff_set("maxdepth_99", [tree, "-maxdepth", "99"])
        check_diff_set("mindepth_0", [tree, "-mindepth", "0"])
        check_diff_set("mindepth_1", [tree, "-mindepth", "1"])
        check_diff_set("mindepth_2", [tree, "-mindepth", "2"])
        check_diff_set("mindepth_3", [tree, "-mindepth", "3"])
        check_diff_set("depth_band", [tree, "-mindepth", "1", "-maxdepth", "2", "-type", "f"])
        check_diff_set("depth_empty_band", [tree, "-mindepth", "3", "-maxdepth", "1"])
        check_diff_set("maxdepth_global_in_or", [tree, "-false", "-o", "-maxdepth", "0"])
        check_diff_exact("depth_primary_postorder", ["-s", tree, "-depth"])
        check_diff_set("depth_num_exact", [tree, "-depth", "2"])
        check_diff_set("depth_num_plus", [tree, "-depth", "+2"])
        check_diff_set("depth_num_minus", [tree, "-depth", "-2"])

        # =====================================================================
        # 7. Size predicates (all units & rounding & dirs/symlinks) (20 tests)
        # =====================================================================
        check_diff_set("size_blk_0", [sz_dir, "-type", "f", "-size", "0"])
        check_diff_set("size_blk_1", [sz_dir, "-type", "f", "-size", "1"])
        check_diff_set("size_blk_2", [sz_dir, "-type", "f", "-size", "2"])
        check_diff_set("size_blk_p0", [sz_dir, "-type", "f", "-size", "+0"])
        check_diff_set("size_blk_p1", [sz_dir, "-type", "f", "-size", "+1"])
        check_diff_set("size_blk_m1", [sz_dir, "-type", "f", "-size", "-1"])
        check_diff_set("size_blk_m2", [sz_dir, "-type", "f", "-size", "-2"])
        check_diff_set("size_c_0", [sz_dir, "-type", "f", "-size", "0c"])
        check_diff_set("size_c_512", [sz_dir, "-type", "f", "-size", "512c"])
        check_diff_set("size_c_p512", [sz_dir, "-type", "f", "-size", "+512c"])
        check_diff_set("size_c_m512", [sz_dir, "-type", "f", "-size", "-512c"])
        check_diff_set("size_k_1", [sz_dir, "-type", "f", "-size", "1k"])
        check_diff_set("size_k_2", [sz_dir, "-type", "f", "-size", "2k"])
        check_diff_set("size_k_p1", [sz_dir, "-type", "f", "-size", "+1k"])
        check_diff_set("size_k_m1", [sz_dir, "-type", "f", "-size", "-1k"])
        check_diff_set("size_k_m2", [sz_dir, "-type", "f", "-size", "-2k"])
        check_diff_set("size_M_m1", [sz_dir, "-type", "f", "-size", "-1M"])
        check_diff_set("size_G_m1", [sz_dir, "-type", "f", "-size", "-1G"])
        check_diff_set("size_with_dirs_and_links", [sz_dir, "-size", "+0c"])
        check_diff_set("size_dir_p1k", [sz_dir, "-size", "+1k"])
        # GNU `b` suffix unit test
        rc_b, out_b, _ = run_raw([FIND, sz_dir, "-type", "f", "-size", "1"])
        check_uf_only("size_gnu_b_suffix", [sz_dir, "-type", "f", "-size", "1b"], 0,
                      check_fn=lambda o, _: sorted(o.splitlines()) == sorted(out_b.splitlines()))

        # =====================================================================
        # 8. Empty predicate (6 tests)
        # =====================================================================
        check_diff_set("empty_all", [tree, "-empty"])
        check_diff_set("empty_f", [tree, "-type", "f", "-empty"])
        check_diff_set("empty_d", [tree, "-type", "d", "-empty"])
        check_diff_set("empty_not", [tree, "!", "-empty"])
        check_diff_set("empty_L", ["-L", tree, "-empty"])
        check_diff_set("empty_maxdepth_0", [os.path.join(tree, "empty_dir"), "-maxdepth", "0", "-empty"])

        # =====================================================================
        # 9. Time predicates (-mmin, -mtime, -newer) (20 tests)
        # =====================================================================
        check_diff_set("mmin_0", [tm_dir, "-type", "f", "-mmin", "0"])
        check_diff_set("mmin_p0", [tm_dir, "-type", "f", "-mmin", "+0"])
        check_diff_set("mmin_m0", [tm_dir, "-type", "f", "-mmin", "-0"])
        check_diff_set("mmin_1", [tm_dir, "-type", "f", "-mmin", "1"])
        check_diff_set("mmin_p1", [tm_dir, "-type", "f", "-mmin", "+1"])
        check_diff_set("mmin_m1", [tm_dir, "-type", "f", "-mmin", "-1"])
        check_diff_set("mmin_2", [tm_dir, "-type", "f", "-mmin", "2"])
        check_diff_set("mmin_p2", [tm_dir, "-type", "f", "-mmin", "+2"])
        check_diff_set("mmin_m2", [tm_dir, "-type", "f", "-mmin", "-2"])
        check_diff_set("mtime_0", [tm_dir, "-type", "f", "-mtime", "0"])
        check_diff_set("mtime_p0", [tm_dir, "-type", "f", "-mtime", "+0"])
        check_diff_set("mtime_m0", [tm_dir, "-type", "f", "-mtime", "-0"])
        check_diff_set("mtime_1", [tm_dir, "-type", "f", "-mtime", "1"])
        check_diff_set("mtime_p1", [tm_dir, "-type", "f", "-mtime", "+1"])
        check_diff_set("mtime_m1", [tm_dir, "-type", "f", "-mtime", "-1"])
        check_diff_set("mtime_2", [tm_dir, "-type", "f", "-mtime", "2"])
        check_diff_set("mtime_unit_m2h", [tm_dir, "-type", "f", "-mtime", "-2h"])
        check_diff_set("mtime_unit_p1h30m", [tm_dir, "-type", "f", "-mtime", "+1h30m"])
        check_diff_set("newer_45m", [tm_dir, "-type", "f", "-newer", os.path.join(tm_dir, "t_45m")])
        check_diff_set("newer_subsec", [tm_dir, "-type", "f", "-name", "ns_*", "-newer", ns_a])
        check_diff_set("mnewer_not", [tm_dir, "-type", "f", "!", "-mnewer", os.path.join(tm_dir, "t_5h")])

        # =====================================================================
        # 10. Permission predicates (-perm exact, -, +, symbolic, GNU /) (13 tests)
        # =====================================================================
        check_diff_set("perm_exact_644", [pm_dir, "-type", "f", "-perm", "644"])
        check_diff_set("perm_exact_0755", [pm_dir, "-type", "f", "-perm", "0755"])
        check_diff_set("perm_exact_000", [pm_dir, "-type", "f", "-perm", "000"])
        check_diff_set("perm_all_644", [pm_dir, "-type", "f", "-perm", "-644"])
        check_diff_set("perm_all_111", [pm_dir, "-type", "f", "-perm", "-111"])
        check_diff_set("perm_all_000", [pm_dir, "-type", "f", "-perm", "-000"])
        check_diff_set("perm_any_111", [pm_dir, "-type", "f", "-perm", "+111"])
        check_diff_set("perm_any_044", [pm_dir, "-type", "f", "-perm", "+044"])
        check_diff_set("perm_any_000", [pm_dir, "-type", "f", "-perm", "+000"])
        check_diff_set("perm_sym_exact", [pm_dir, "-type", "f", "-perm", "u=rw,go=r"])
        check_diff_set("perm_sym_all", [pm_dir, "-type", "f", "-perm", "-u+x"])
        check_diff_set("perm_sym_any", [pm_dir, "-type", "f", "-perm", "+a+x"])
        # GNU `/MODE` alias for `+MODE`
        _, out_p111, _ = run_raw([FIND, pm_dir, "-type", "f", "-perm", "+111"])
        check_uf_only("perm_gnu_slash", [pm_dir, "-type", "f", "-perm", "/111"], 0,
                      check_fn=lambda o, _: sorted(o.splitlines()) == sorted(out_p111.splitlines()))

        # =====================================================================
        # 11. Boolean AST, precedence, short-circuiting, `,` comma (19 tests)
        # =====================================================================
        check_diff_set("bool_true", [tree, "-true"])
        check_diff_set("bool_false", [tree, "-false"])
        check_diff_set("bool_not_bang", [tree, "!", "-type", "f"])
        check_diff_set("bool_not_word", [tree, "-not", "-type", "d"])
        check_diff_set("bool_double_not", [tree, "!", "!", "-type", "f"])
        check_diff_set("bool_explicit_a", [tree, "-type", "f", "-a", "-name", "*.rs"])
        check_diff_set("bool_explicit_and", [tree, "-type", "f", "-and", "-name", "*.md"])
        check_diff_set("bool_or_o", [tree, "-name", "*.c", "-o", "-name", "*.h"])
        check_diff_set("bool_or_word", [tree, "-name", "*.c", "-or", "-name", "*.h"])
        check_diff_set("bool_prec_o_vs_print", [tree, "-name", "*.c", "-o", "-name", "*.h", "-print"])
        check_diff_set("bool_prec_parens_print", [tree, "(", "-name", "*.c", "-o", "-name", "*.h", ")", "-print"])
        check_diff_set("bool_prec_implicit_print", [tree, "-name", "*.c", "-o", "-name", "*.h"])
        check_diff_set("bool_deep_nested", [
            tree, "(", "(", "-type", "f", "-a", "(", "-name", "*.rs", "-o", "-name", "*.md", ")", ")",
            "-o", "(", "-type", "d", "-a", "-empty", ")", ")", "-a", "!", "-name", "README.md"
        ])
        check_diff_set("bool_demorgan", [tree, "!", "(", "-type", "f", "-o", "-type", "d", ")"])
        check_diff_set("bool_short_and", [tree, "-false", "-a", "-print"])
        check_diff_set("bool_short_or", [tree, "-true", "-o", "-print"])
        check_diff_set("bool_or_fallback_print", [tree, "-type", "d", "-o", "-print"])
        # GNU `,` comma operator unit tests
        check_uf_only("bool_comma_two_prints", [
            "-s", os.path.join(tree, "Z_dir"),
            "-name", "aa.c", "-print", ",", "-name", "ab.h", "-print"
        ], 0, (os.path.join(tree, "Z_dir/aa.c") + "\n" + os.path.join(tree, "Z_dir/ab.h") + "\n").encode())
        check_uf_only("bool_comma_return_right", [
            os.path.join(tree, "Z_dir"), "-maxdepth", "0", "(", "-true", ",", "-false", ")"
        ], 0, b"")

        # =====================================================================
        # 12. Actions (-print, -print0, -prune, -quit, -delete, -exec, -execdir, -ls, -count, -du) (25 tests)
        # =====================================================================
        check_diff_exact("act_double_print", ["-s", os.path.join(tree, "Z_dir"), "-type", "f", "-print", "-print"])
        check_diff_nul("act_print0", [tree, "-type", "f", "-print0"])
        check_diff_exact("act_print0_sorted", ["-s", os.path.join(tree, "Z_dir"), "-print0"])
        check_diff_set("act_prune_o_print", [tree, "-name", "a", "-prune", "-o", "-print"])
        check_diff_set("act_prune_implicit_print", [tree, "-name", "a", "-prune"])
        check_diff_set("act_prune_multi", [tree, "(", "-name", "a", "-o", "-name", "docs", ")", "-prune", "-o", "-type", "f", "-print"])
        check_diff_set("act_prune_ignored_under_depth", [tree, "-depth", "-name", "a", "-prune", "-o", "-print"])
        check_diff_exact("act_quit_first", ["-s", tree, "-print", "-quit"])
        check_diff_exact("act_quit_no_implicit_print", [tree, "-quit"])
        check_diff_exact("act_quit_on_match", ["-s", tree, "-print", "-name", "README.md", "-quit"])

        # -exec ;
        check_diff_exact("act_exec_semi_basic", ["-s", os.path.join(tree, "Z_dir"), "-type", "f", "-exec", "echo", "{}", ";"])
        check_diff_exact("act_exec_semi_presuf", ["-s", os.path.join(tree, "Z_dir"), "-type", "f", "-exec", "echo", "PRE{}SUF", ";"])
        check_diff_exact("act_exec_semi_multi_braces", ["-s", os.path.join(tree, "Z_dir"), "-name", "aa.c", "-exec", "echo", "{}:{}", ";"])
        check_diff_exact("act_exec_semi_weird_chars", ["-s", weird_dir, "-type", "f", "-exec", "printf", "[%s]\n", "{}", ";"])
        check_diff_set("act_exec_semi_filter_true", [tree, "-type", "f", "-exec", "test", "-s", "{}", ";", "-print"])
        check_diff_set("act_exec_semi_false", [tree, "-maxdepth", "1", "-exec", "false", ";", "-print"])

        # -exec +
        check_diff_exact("act_exec_plus_batch", ["-s", os.path.join(tree, "Z_dir"), "-type", "f", "-exec", "echo", "BATCH:", "{}", "+"])
        check_diff_exact("act_exec_plus_weird", ["-s", weird_dir, "-type", "f", "-exec", "printf", "<%s>\n", "{}", "+"])
        check_diff_exact("act_exec_plus_empty", [tree, "-name", "DOES_NOT_EXIST", "-exec", "false", "{}", "+"])
        check_diff_exact("act_exec_plus_nonzero", [os.path.join(tree, "Z_dir"), "-name", "aa.c", "-exec", "false", "{}", "+"])
        check_diff_exact("act_exec_plus_with_print", ["-s", os.path.join(tree, "Z_dir"), "-name", "aa.c", "-exec", "echo", "X", "{}", "+", "-print"])

        # -execdir ;
        check_diff_exact("act_execdir_semi", ["-s", os.path.join(tree, "Z_dir"), "-type", "f", "-execdir", "echo", "{}", ";"])

        # -delete (on dedicated throwaway copies comparing exact remaining tree vs /usr/bin/find!)
        for label, del_args in [
            ("act_delete_files", ["-name", "*.tmp", "-delete"]),
            ("act_delete_all", ["-delete"]),
            ("act_delete_nonempty_dir", ["-type", "d", "-delete"]),
        ]:
            d_f = os.path.join(tmp, f"del_f_{label}")
            d_u = os.path.join(tmp, f"del_u_{label}")
            for d in (d_f, d_u):
                os.makedirs(os.path.join(d, "sub/deep"))
                open(os.path.join(d, "keep.txt"), "w").close()
                open(os.path.join(d, "drop.tmp"), "w").close()
                open(os.path.join(d, "sub/deep/drop2.tmp"), "w").close()
            rc_f, out_f, _ = run_raw([FIND, d_f] + del_args)
            rc_u, out_u, err_u = run_raw([EXE, d_u] + del_args)
            rem_f = sorted(os.path.relpath(os.path.join(r, n), d_f) for r, ds, fs in os.walk(d_f) for n in ds + fs) if os.path.exists(d_f) else ["<ROOT_DELETED>"]
            rem_u = sorted(os.path.relpath(os.path.join(r, n), d_u) for r, ds, fs in os.walk(d_u) for n in ds + fs) if os.path.exists(d_u) else ["<ROOT_DELETED>"]
            if rc_f == rc_u and out_f == out_u and rem_f == rem_u:
                passed += 1
            else:
                failed += 1
                print(f"FAIL [{label}]: rc=({rc_f},{rc_u}) out=({out_f!r},{out_u!r}) rem=({rem_f},{rem_u}) err={err_u!r}")

        # -delete on "." must NOT delete "."!
        dot_del = os.path.join(tmp, "dot_del")
        os.makedirs(os.path.join(dot_del, "child"))
        open(os.path.join(dot_del, "child/x"), "w").close()
        rc_u, out_u, err_u = run_raw([EXE, ".", "-delete"], cwd=dot_del)
        if rc_u == 0 and out_u == b"" and os.path.isdir(dot_del) and os.listdir(dot_del) == []:
            passed += 1
        else:
            failed += 1
            print(f"FAIL [act_delete_dot]: rc={rc_u} exists={os.path.isdir(dot_del)} err={err_u!r}")

        # Extensions: -count, -du
        check_uf_only("ext_count", [tree, "-iname", "*.ultra", "-count"], 0, b"2\n")
        check_uf_only("ext_du", [os.path.join(tree, "Z_dir"), "-type", "f", "-du"], 0,
                      f"{len(b'int main(){}') + len(b'// header')}\t2\n".encode())

        # =====================================================================
        # 13. Error handling & exit codes (17 tests)
        # =====================================================================
        check_rc_nonzero("err_no_args", [])
        check_rc_nonzero("err_no_path_only_flag", ["-s"])
        check_rc_nonzero("err_missing_root", [os.path.join(tmp, "does_not_exist")])
        check_diff_set("err_missing_plus_valid", [os.path.join(tmp, "nope"), os.path.join(tree, "Z_dir")])
        check_rc_nonzero("err_bad_pre_opt", ["-Z", tree])
        check_rc_nonzero("err_unknown_primary", [tree, "-bogus"])
        check_rc_nonzero("err_unmatched_lparen", [tree, "(", "-type", "f"])
        check_rc_nonzero("err_stray_rparen", [tree, "-type", "f", ")"])
        check_rc_nonzero("err_empty_parens", [tree, "(", ")"])
        check_rc_nonzero("err_trailing_or", [tree, "-type", "f", "-o"])
        check_diff_set("bool_trailing_a_bsd", [tree, "-type", "f", "-a"])
        check_diff_set("bool_leading_a_bsd", [tree, "-a", "-type", "f"])
        check_rc_nonzero("err_leading_or", [tree, "-o", "-type", "f"])
        check_rc_nonzero("err_trailing_not", [tree, "!"])
        check_rc_nonzero("err_missing_name_arg", [tree, "-name"])
        check_rc_nonzero("err_invalid_size", [tree, "-size", "1z"])
        check_rc_nonzero("err_invalid_type", [tree, "-type", "q"])
        check_rc_nonzero("err_exec_no_term", [tree, "-exec", "echo", "{}"])
        check_rc_nonzero("err_newer_missing", [tree, "-newer", os.path.join(tmp, "no_ref")])
        check_rc_nonzero("err_L_with_delete", ["-L", tree, "-delete"])

        # Unreadable directory (chmod 000): rc 1 while still traversing sibling!
        perm_test = os.path.join(tmp, "perm_walk")
        unreadable_dir = os.path.join(perm_test, "secret")
        os.makedirs(unreadable_dir)
        os.makedirs(os.path.join(perm_test, "public"))
        open(os.path.join(perm_test, "public/ok.txt"), "w").close()
        os.chmod(unreadable_dir, 0o000)
        check_diff_set("err_unreadable_dir", [perm_test])
        os.chmod(unreadable_dir, 0o755)
        unreadable_dir = None

        # Real repo directory differential checks
        repo_ex = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        check_diff_set("repo_examples_ultra", [repo_ex, "-type", "f", "-name", "*.ultra"])
        check_diff_exact("repo_examples_sorted", ["-s", repo_ex, "-maxdepth", "2"])

        # =====================================================================
        # 14. Large 10,000-file tree parity + 5-run median benchmark!
        # =====================================================================
        bench_dir = os.path.join(tmp, "bench10k")
        for d in range(100):
            dp = os.path.join(bench_dir, f"dir_{d:02d}")
            os.makedirs(dp)
            for f in range(100):
                ext = "rs" if f % 5 == 0 else ("md" if f % 7 == 0 else "txt")
                sz = 2048 if f % 4 == 0 else (f * 8)
                with open(os.path.join(dp, f"file_{f:03d}.{ext}"), "wb") as fp:
                    fp.write(b"x" * sz)

        check_diff_set("10k_full_walk", [bench_dir])
        check_diff_set("10k_name_rs", [bench_dir, "-name", "*.rs"])
        check_diff_set("10k_type_f", [bench_dir, "-type", "f"])
        check_diff_set("10k_type_d", [bench_dir, "-type", "d"])
        check_diff_set("10k_maxdepth_2", [bench_dir, "-maxdepth", "2"])
        check_diff_set("10k_typef_size_1k", [bench_dir, "-type", "f", "-size", "+1k"])
        check_diff_set("10k_size_1k_all", [bench_dir, "-size", "+1k"])
        check_diff_set("10k_prune", [bench_dir, "-name", "dir_0*", "-prune", "-o", "-print"])
        check_diff_exact("10k_sorted", ["-s", bench_dir])

        print(f"DIFFERENTIAL TORTURE TESTS: {passed}/{passed + failed} PASSED (byte-for-byte vs /usr/bin/find)")
        if failed:
            sys.exit(1)

        def bench(cmd, reps=5):
            # Warmup once
            subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
            times = []
            for _ in range(reps):
                t0 = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        print("\n--- BENCHMARK (10,000 files across 100 dirs, 5-run median) vs macOS /usr/bin/find ---")
        print(f"{'Workload':<26} | {'find (ms)':>10} | {'ultrafind (ms)':>14} | {'Speedup':>8}")
        print("-" * 68)
        for label, args in [
            ("full walk", [bench_dir]),
            ("-name '*.rs'", [bench_dir, "-name", "*.rs"]),
            ("-type f", [bench_dir, "-type", "f"]),
            ("-type d", [bench_dir, "-type", "d"]),
            ("-maxdepth 2", [bench_dir, "-maxdepth", "2"]),
            ("-type f -size +1k", [bench_dir, "-type", "f", "-size", "+1k"]),
            ("-size +1k (all)", [bench_dir, "-size", "+1k"]),
            ("-prune (dir_0*)", [bench_dir, "-name", "dir_0*", "-prune", "-o", "-print"]),
        ]:
            tf = bench([FIND] + args)
            tu = bench([EXE] + args)
            print(f"{label:<26} | {tf:10.2f} | {tu:14.2f} | {tf/tu:7.2f}x")
    finally:
        if unreadable_dir and os.path.exists(unreadable_dir):
            os.chmod(unreadable_dir, 0o755)
        try:
            srv.close()
        except Exception:
            pass
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
