#!/usr/bin/env python3
"""Bidirectional POSIX USTAR interoperability, safety, differential tests & 2,000-file benchmark
for examples/ultratar vs /usr/bin/tar."""
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

EXE = sys.argv[1]
TAR = "/usr/bin/tar"
passed = 0
failed = 0


def run_cmd(cmd, inp=None, cwd=None, env=None):
    r = subprocess.run(cmd, input=inp, capture_output=True, cwd=cwd, env=env)
    return r.returncode, r.stdout, r.stderr


def ok(name, cond, detail=""):
    global passed, failed
    if cond:
        passed += 1
    else:
        failed += 1
        print(f"FAIL [{name}]: {detail}")


def make_raw_header(name: bytes, size: int, typeflag: bytes = b"0", mode: int = 0o644,
                    magic: bytes = b"ustar\x00", version: bytes = b"00",
                    prefix: bytes = b"", linkname: bytes = b"") -> bytearray:
    hdr = bytearray(512)
    nm = name[:100]
    hdr[0:len(nm)] = nm
    hdr[100:108] = f"{mode:07o}\x00".encode()
    hdr[108:116] = b"0000000\x00"
    hdr[116:124] = b"0000000\x00"
    hdr[124:136] = f"{size:011o}\x00".encode()
    hdr[136:148] = b"00000000000\x00"
    hdr[148:156] = b"        "
    hdr[156:157] = typeflag
    ln = linkname[:100]
    hdr[157:157 + len(ln)] = ln
    hdr[257:257 + len(magic)] = magic
    hdr[263:263 + len(version)] = version
    pr = prefix[:155]
    hdr[345:345 + len(pr)] = pr
    csum = sum(hdr)
    hdr[148:156] = f"{csum:06o}\x00 ".encode()
    return hdr


def pad512(data: bytes) -> bytes:
    rem = len(data) % 512
    return data if rem == 0 else data + b"\x00" * (512 - rem)


def make_tar_bytes(entries) -> bytes:
    """Build a raw tar archive from a list of (header_bytes, payload_bytes) tuples."""
    out = bytearray()
    for hdr, payload in entries:
        out.extend(hdr)
        out.extend(pad512(payload))
    out.extend(b"\x00" * 1024)
    return bytes(out)


def collect_tree(root: str):
    """Return dict of relpath -> bytes (files) and set of relpath (dirs)."""
    files = {}
    dirs = set()
    for dirpath, dirnames, filenames in os.walk(root):
        rel_d = os.path.relpath(dirpath, root)
        if rel_d != ".":
            dirs.add(rel_d)
        for fn in filenames:
            full = os.path.join(dirpath, fn)
            rel = os.path.relpath(full, root)
            with open(full, "rb") as f:
                files[rel] = f.read()
    return files, dirs


def main():
    global passed, failed
    tmp = tempfile.mkdtemp(prefix="ultratar_test_")
    env_clean = dict(os.environ, COPYFILE_DISABLE="1")
    try:
        # ------------------------------------------------------------------
        # 1. Single file round-trip: ultratar -cf -> /usr/bin/tar -tf & -xf
        # ------------------------------------------------------------------
        s1 = os.path.join(tmp, "s1")
        os.makedirs(s1)
        open(os.path.join(s1, "hello.txt"), "wb").write(b"Hello from ultratar!\n")
        a1 = os.path.join(tmp, "a1.tar")
        rc, out, err = run_cmd([EXE, "-C", s1, "-cf", a1, "hello.txt"])
        ok("1a_create_single", rc == 0 and err == b"", f"rc={rc} err={err!r}")

        rc_t, out_t, err_t = run_cmd([TAR, "-tf", a1])
        ok("1b_bsdtar_list_single", rc_t == 0 and out_t == b"hello.txt\n", f"rc={rc_t} out={out_t!r}")

        x1 = os.path.join(tmp, "x1")
        os.makedirs(x1)
        rc_x, _, err_x = run_cmd([TAR, "-C", x1, "-xf", a1])
        ok("1c_bsdtar_extract_single",
           rc_x == 0 and open(os.path.join(x1, "hello.txt"), "rb").read() == b"Hello from ultratar!\n",
           f"rc={rc_x} err={err_x!r}")

        # ------------------------------------------------------------------
        # 2. Wire-format POSIX.1-1988 USTAR verification
        # ------------------------------------------------------------------
        raw1 = open(a1, "rb").read()
        expected_csum = sum(raw1[:148]) + 8 * 32 + sum(raw1[156:512])
        stored_csum = int(raw1[148:154].decode(), 8)
        ok("2_ustar_wire_format",
           len(raw1) == 512 + 512 + 1024
           and raw1[257:263] == b"ustar\x00"
           and raw1[263:265] == b"00"
           and raw1[156:157] == b"0"
           and stored_csum == expected_csum
           and raw1[-1024:] == b"\x00" * 1024,
           f"len={len(raw1)} magic={raw1[257:263]!r} ver={raw1[263:265]!r} csum={stored_csum}/{expected_csum}")

        # ------------------------------------------------------------------
        # 3. Reverse: /usr/bin/tar -cf (both default macOS & COPYFILE_DISABLE=1) -> ultratar -tf & -xf
        # ------------------------------------------------------------------
        a3_def = os.path.join(tmp, "a3_def.tar")
        a3_clean = os.path.join(tmp, "a3_clean.tar")
        a3_ustar = os.path.join(tmp, "a3_ustar.tar")
        subprocess.run([TAR, "-C", s1, "-cf", a3_def, "hello.txt"], check=True)
        subprocess.run([TAR, "-C", s1, "-cf", a3_clean, "hello.txt"], check=True, env=env_clean)
        subprocess.run([TAR, "--format", "ustar", "-C", s1, "-cf", a3_ustar, "hello.txt"], check=True, env=env_clean)
        for label, arc in [("3a_default_bsdtar", a3_def), ("3b_clean_bsdtar", a3_clean), ("3c_ustar_bsdtar", a3_ustar)]:
            rc_b, out_b, _ = run_cmd([TAR, "-tf", arc])
            rc_u, out_u, err_u = run_cmd([EXE, "-tf", arc])
            ok(f"{label}_list_parity", rc_u == 0 and out_u == out_b,
               f"rc={rc_u} u={out_u!r} b={out_b!r} err={err_u!r}")
            xd = os.path.join(tmp, f"x_{label}")
            os.makedirs(xd)
            rc_ux, _, err_ux = run_cmd([EXE, "-C", xd, "-xf", arc])
            ok(f"{label}_extract_parity",
               rc_ux == 0 and open(os.path.join(xd, "hello.txt"), "rb").read() == b"Hello from ultratar!\n"
               and os.listdir(xd) == ["hello.txt"],
               f"rc={rc_ux} files={os.listdir(xd)} err={err_ux!r}")

        # ------------------------------------------------------------------
        # 4. Boundary file sizes & binary data (0B, 1B, 511B, 512B, 513B, 1024B, all-256B, 100KB)
        # ------------------------------------------------------------------
        sb = os.path.join(tmp, "sbound")
        os.makedirs(sb)
        rng = random.Random(42)
        boundary_files = {
            "empty.bin": b"",
            "one.bin": b"X",
            "b511.bin": bytes(rng.getrandbits(8) for _ in range(511)),
            "b512.bin": bytes(rng.getrandbits(8) for _ in range(512)),
            "b513.bin": bytes(rng.getrandbits(8) for _ in range(513)),
            "b1024.bin": bytes(rng.getrandbits(8) for _ in range(1024)),
            "all256.bin": bytes(range(256)) * 17,
            "big100k.bin": bytes(rng.getrandbits(8) for _ in range(102400)),
        }
        names_b = sorted(boundary_files.keys())
        for fn, data in boundary_files.items():
            open(os.path.join(sb, fn), "wb").write(data)

        # ultratar -cf -> bsdtar -tf & -xf
        ab_u = os.path.join(tmp, "bound_u.tar")
        rc, _, err = run_cmd([EXE, "-C", sb, "-cf", ab_u] + names_b)
        ok("4a_boundary_ultratar_create", rc == 0, f"rc={rc} err={err!r}")
        rc_lt, out_lt, _ = run_cmd([TAR, "-tf", ab_u])
        ok("4b_boundary_bsdtar_list", rc_lt == 0 and out_lt.decode().splitlines() == names_b,
           f"rc={rc_lt} out={out_lt!r}")
        xb1 = os.path.join(tmp, "xb1")
        os.makedirs(xb1)
        rc_xt, _, err_xt = run_cmd([TAR, "-C", xb1, "-xf", ab_u])
        files_xb1, _ = collect_tree(xb1)
        ok("4c_boundary_bsdtar_extract_exact", rc_xt == 0 and files_xb1 == boundary_files,
           f"rc={rc_xt} mismatch={set(files_xb1) ^ set(boundary_files)}")

        # bsdtar -cf -> ultratar -tf & -xf
        ab_t = os.path.join(tmp, "bound_t.tar")
        subprocess.run([TAR, "-C", sb, "-cf", ab_t] + names_b, check=True, env=env_clean)
        rc_b, out_b, _ = run_cmd([TAR, "-tf", ab_t])
        rc_u, out_u, err_u = run_cmd([EXE, "-tf", ab_t])
        ok("4d_boundary_ultratar_list_parity", rc_u == 0 and out_u == out_b, f"u={out_u!r} b={out_b!r}")
        xb2 = os.path.join(tmp, "xb2")
        os.makedirs(xb2)
        rc_ux, _, err_ux = run_cmd([EXE, "-C", xb2, "-xf", ab_t])
        files_xb2, _ = collect_tree(xb2)
        ok("4e_boundary_ultratar_extract_exact", rc_ux == 0 and files_xb2 == boundary_files,
           f"rc={rc_ux} err={err_ux!r}")

        # ------------------------------------------------------------------
        # 5. Deep nested directory tree: create, list parity, and extract
        # ------------------------------------------------------------------
        stree = os.path.join(tmp, "stree")
        nested_files = {
            "root/a.txt": b"alpha\n",
            "root/d1/b.txt": b"beta\n" * 100,
            "root/d1/d2/c.bin": bytes(range(256)),
            "root/d1/d2/d3/d4/deep.txt": b"very deep file",
            "root/empty_dir_holder/e.txt": b"",
        }
        os.makedirs(os.path.join(stree, "root/emptydir/sub_empty"))
        for rel, data in nested_files.items():
            full = os.path.join(stree, rel)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            open(full, "wb").write(data)

        at_u = os.path.join(tmp, "tree_u.tar")
        rc, _, err = run_cmd([EXE, "-C", stree, "-cf", at_u, "root"])
        ok("5a_nested_ultratar_create", rc == 0, f"rc={rc} err={err!r}")

        # Extract ultratar's nested archive with /usr/bin/tar and compare full tree!
        xt1 = os.path.join(tmp, "xt1")
        os.makedirs(xt1)
        rc_xt, _, err_xt = run_cmd([TAR, "-C", xt1, "-xf", at_u])
        got_files, got_dirs = collect_tree(xt1)
        exp_files, exp_dirs = collect_tree(stree)
        ok("5b_nested_bsdtar_extract_full_tree",
           rc_xt == 0 and got_files == exp_files and got_dirs == exp_dirs,
           f"rc={rc_xt} files_eq={got_files == exp_files} dirs_diff={got_dirs ^ exp_dirs}")

        # /usr/bin/tar -cf nested tree -> ultratar -tf exact byte-for-byte parity
        at_t = os.path.join(tmp, "tree_t.tar")
        subprocess.run([TAR, "-C", stree, "-cf", at_t, "root"], check=True, env=env_clean)
        rc_b, out_b, _ = run_cmd([TAR, "-tf", at_t])
        rc_u, out_u, err_u = run_cmd([EXE, "-tf", at_t])
        ok("5c_nested_ultratar_list_parity", rc_u == 0 and out_u == out_b,
           f"rc={rc_u} u={out_u!r} b={out_b!r}")

        # /usr/bin/tar -cf deep_tree -> ultratar -xf into fresh empty dir (full tree + empty dirs!)
        xt2 = os.path.join(tmp, "xt2")
        os.makedirs(xt2)
        rc_ux2, _, err_ux2 = run_cmd([EXE, "-C", xt2, "-xf", at_t])
        got_files2, got_dirs2 = collect_tree(xt2)
        ok("5d_nested_bsdtar_to_ultratar_fresh_dir",
           rc_ux2 == 0 and got_files2 == exp_files and got_dirs2 == exp_dirs,
           f"rc={rc_ux2} files_eq={got_files2 == exp_files} dirs_diff={got_dirs2 ^ exp_dirs} err={err_ux2!r}")

        # ultratar -cf deep_tree -> ultratar -xf into fresh empty dir (full tree + empty dirs!)
        xt3 = os.path.join(tmp, "xt3")
        os.makedirs(xt3)
        rc_ux3, _, err_ux3 = run_cmd([EXE, "-C", xt3, "-xf", at_u])
        got_files3, got_dirs3 = collect_tree(xt3)
        ok("5e_nested_ultratar_to_ultratar_fresh_dir",
           rc_ux3 == 0 and got_files3 == exp_files and got_dirs3 == exp_dirs,
           f"rc={rc_ux3} files_eq={got_files3 == exp_files} dirs_diff={got_dirs3 ^ exp_dirs} err={err_ux3!r}")

        # Empty directories preserved on ultratar -xf (both leaf and nested empty dirs)
        emp_sub = os.path.join(xt3, "root", "emptydir", "sub_empty")
        ok("5f_nested_empty_dirs_preserved",
           os.path.isdir(emp_sub) and os.listdir(emp_sub) == []
           and os.listdir(os.path.join(xt3, "root", "emptydir")) == ["sub_empty"],
           f"isdir={os.path.isdir(emp_sub)}")

        # Implicit nested file paths (NO explicit '5' directory entries) -> auto-creates parents!
        impl_arc = os.path.join(tmp, "implicit_nested.tar")
        impl_bytes = make_tar_bytes([
            (make_raw_header(b"impl/a/b/c/file1.txt", 11, typeflag=b"0"), b"hello impl!"),
            (make_raw_header(b"other/x/y/v7.bin", 4, typeflag=b"\x00", magic=b"\x00" * 6, version=b"\x00\x00"), b"\x00\x01\x02\xff"),
        ])
        open(impl_arc, "wb").write(impl_bytes)
        xt_impl = os.path.join(tmp, "xt_impl")
        os.makedirs(xt_impl)
        rc_im, _, err_im = run_cmd([EXE, "-C", xt_impl, "-xf", impl_arc])
        got_impl_f, got_impl_d = collect_tree(xt_impl)
        ok("5g_implicit_nested_parents_auto_created",
           rc_im == 0
           and got_impl_f == {"impl/a/b/c/file1.txt": b"hello impl!", "other/x/y/v7.bin": b"\x00\x01\x02\xff"}
           and {"impl", "impl/a", "impl/a/b", "impl/a/b/c", "other", "other/x", "other/x/y"}.issubset(got_impl_d),
           f"rc={rc_im} files={got_impl_f} dirs={got_impl_d} err={err_im!r}")

        # Regular file blocking directory creation -> non-zero + clear diagnostic
        xt_blk = os.path.join(tmp, "xt_blk")
        os.makedirs(os.path.join(xt_blk, "root"))
        open(os.path.join(xt_blk, "root", "d1"), "wb").write(b"blocking regular file")
        rc_blk, _, err_blk = run_cmd([EXE, "-C", xt_blk, "-xf", at_t])
        ok("5h_nested_dir_blocked_by_file_reports_error",
           rc_blk != 0 and b"cannot create" in err_blk,
           f"rc={rc_blk} err={err_blk!r}")

        # ------------------------------------------------------------------
        # 6. USTAR prefix splitting (>100B path) & PAX >255B / unsplittable path
        # ------------------------------------------------------------------
        slong = os.path.join(tmp, "slong")
        long_rel = "/".join(["seg_" + "a" * 20] * 6) + "/target_file.txt"  # 165 bytes -> USTAR prefix+name!
        assert 100 < len(long_rel) <= 255
        full_long = os.path.join(slong, long_rel)
        os.makedirs(os.path.dirname(full_long), exist_ok=True)
        open(full_long, "wb").write(b"long ustar prefix payload")

        al_u = os.path.join(tmp, "long_u.tar")
        rc, _, err = run_cmd([EXE, "-C", slong, "-cf", al_u, long_rel])
        ok("6a_ustar_prefix_create", rc == 0, f"rc={rc} err={err!r}")
        # Verify pure USTAR prefix field (no PAX header needed for 165-byte splittable path!)
        raw_l = open(al_u, "rb").read()
        ok("6b_ustar_prefix_field_used",
           raw_l[156:157] == b"0" and raw_l[345:349] == b"seg_",
           f"type={raw_l[156:157]!r} prefix={raw_l[345:365]!r}")
        rc_lt, out_lt, _ = run_cmd([TAR, "-tf", al_u])
        rc_lu, out_lu, _ = run_cmd([EXE, "-tf", al_u])
        ok("6c_ustar_prefix_list_parity",
           rc_lt == 0 and rc_lu == 0 and out_lt == (long_rel + "\n").encode() and out_lu == out_lt,
           f"t={out_lt!r} u={out_lu!r}")
        xl1 = os.path.join(tmp, "xl1")
        os.makedirs(xl1)
        rc_xt, _, _ = run_cmd([TAR, "-C", xl1, "-xf", al_u])
        ok("6d_ustar_prefix_bsdtar_extract",
           rc_xt == 0 and open(os.path.join(xl1, long_rel), "rb").read() == b"long ustar prefix payload",
           f"rc={rc_xt}")
        xl1u = os.path.join(tmp, "xl1u")
        os.makedirs(xl1u)
        rc_xu, _, err_xu = run_cmd([EXE, "-C", xl1u, "-xf", al_u])
        ok("6d2_ustar_prefix_ultratar_extract_fresh",
           rc_xu == 0 and open(os.path.join(xl1u, long_rel), "rb").read() == b"long ustar prefix payload",
           f"rc={rc_xu} err={err_xu!r}")

        # Unsplittable >100B single filename -> PAX 'x' header round-trip!
        long_single = "f" * 120 + ".txt"
        open(os.path.join(slong, long_single), "wb").write(b"pax single long name")
        al_pax = os.path.join(tmp, "long_pax.tar")
        rc, _, err = run_cmd([EXE, "-C", slong, "-cf", al_pax, long_single])
        ok("6e_pax_long_create", rc == 0, f"rc={rc} err={err!r}")
        rc_lt, out_lt, _ = run_cmd([TAR, "-tf", al_pax])
        rc_lu, out_lu, _ = run_cmd([EXE, "-tf", al_pax])
        ok("6f_pax_long_list_parity",
           rc_lt == 0 and rc_lu == 0 and out_lt == (long_single + "\n").encode() and out_lu == out_lt,
           f"t={out_lt!r} u={out_lu!r}")
        xl2 = os.path.join(tmp, "xl2")
        os.makedirs(xl2)
        rc_ux, _, err_ux = run_cmd([EXE, "-C", xl2, "-xf", al_pax])
        ok("6g_pax_long_ultratar_extract",
           rc_ux == 0 and open(os.path.join(xl2, long_single), "rb").read() == b"pax single long name",
           f"rc={rc_ux} err={err_ux!r}")

        # ------------------------------------------------------------------
        # 7. GNU 'L' long-name, PAX 'g' global header, V7 '\0' typeflag, symlink '2'
        # ------------------------------------------------------------------
        gnu_long_name = "gnu_" + "z" * 115 + ".dat"
        gnu_arc = os.path.join(tmp, "gnu_long.tar")
        gnu_payload = gnu_long_name.encode() + b"\x00"
        gnu_bytes = make_tar_bytes([
            (make_raw_header(b"././@LongLink", len(gnu_payload), typeflag=b"L"), gnu_payload),
            (make_raw_header(gnu_long_name[:100].encode(), 7, typeflag=b"0"), b"gnudata"),
        ])
        open(gnu_arc, "wb").write(gnu_bytes)
        rc_lu, out_lu, err_lu = run_cmd([EXE, "-tf", gnu_arc])
        ok("7a_gnu_L_list", rc_lu == 0 and out_lu == (gnu_long_name + "\n").encode(),
           f"rc={rc_lu} out={out_lu!r} err={err_lu!r}")
        xg = os.path.join(tmp, "xg")
        os.makedirs(xg)
        rc_xg, _, err_xg = run_cmd([EXE, "-C", xg, "-xf", gnu_arc])
        ok("7b_gnu_L_extract",
           rc_xg == 0 and open(os.path.join(xg, gnu_long_name), "rb").read() == b"gnudata",
           f"rc={rc_xg} err={err_xg!r}")

        # PAX 'g' global header + V7 '\0' regular file
        v7_arc = os.path.join(tmp, "paxg_v7.tar")
        pax_g_rec = b"19 comment=hello_pax\n"
        v7_bytes = make_tar_bytes([
            (make_raw_header(b"pax_global_header", len(pax_g_rec), typeflag=b"g"), pax_g_rec),
            (make_raw_header(b"oldv7.txt", 4, typeflag=b"\x00", magic=b"\x00" * 6, version=b"\x00\x00"), b"1234"),
        ])
        open(v7_arc, "wb").write(v7_bytes)
        rc_v7, out_v7, _ = run_cmd([EXE, "-tf", v7_arc])
        xv7 = os.path.join(tmp, "xv7")
        os.makedirs(xv7)
        rc_v7x, _, _ = run_cmd([EXE, "-C", xv7, "-xf", v7_arc])
        ok("7c_pax_g_and_v7_typeflag",
           rc_v7 == 0 and out_v7 == b"oldv7.txt\n"
           and rc_v7x == 0 and open(os.path.join(xv7, "oldv7.txt"), "rb").read() == b"1234",
           f"rc_t={rc_v7} out={out_v7!r} rc_x={rc_v7x}")

        # Symlink entry listed properly in -tf and -tvf
        ssym = os.path.join(tmp, "ssym")
        os.makedirs(ssym)
        open(os.path.join(ssym, "real.txt"), "wb").write(b"real")
        os.symlink("real.txt", os.path.join(ssym, "link.txt"))
        asym = os.path.join(tmp, "sym.tar")
        subprocess.run([TAR, "-C", ssym, "-cf", asym, "real.txt", "link.txt"], check=True, env=env_clean)
        rc_st, out_st, _ = run_cmd([EXE, "-tf", asym])
        rc_stv, out_stv, _ = run_cmd([EXE, "-tvf", asym])
        ok("7d_symlink_list_and_verbose",
           rc_st == 0 and out_st == b"real.txt\nlink.txt\n"
           and rc_stv == 0 and b"l" in out_stv and b"link.txt -> real.txt" in out_stv,
           f"out={out_st!r} v={out_stv!r}")

        # ------------------------------------------------------------------
        # 8. Stdin/stdout piping (`-f -`) & `-C .`
        # ------------------------------------------------------------------
        rc_p1, tar_stream, err_p1 = run_cmd([EXE, "-C", sb, "-cf", "-"] + names_b)
        ok("8a_stdout_create", rc_p1 == 0 and len(tar_stream) > 100000 and err_p1 == b"",
           f"rc={rc_p1} len={len(tar_stream)} err={err_p1!r}")
        rc_p2, out_p2, _ = run_cmd([TAR, "-tf", "-"], inp=tar_stream)
        ok("8b_stdout_to_bsdtar_stdin", rc_p2 == 0 and out_p2.decode().splitlines() == names_b,
           f"rc={rc_p2}")
        rc_p3, out_p3, _ = run_cmd([EXE, "-tf", "-"], inp=tar_stream)
        ok("8c_stdin_list", rc_p3 == 0 and out_p3 == out_p2, f"rc={rc_p3}")
        xp = os.path.join(tmp, "xp")
        os.makedirs(xp)
        rc_p4, _, err_p4 = run_cmd([EXE, "-C", xp, "-xf", "-"], inp=tar_stream)
        files_xp, _ = collect_tree(xp)
        ok("8d_stdin_extract", rc_p4 == 0 and files_xp == boundary_files, f"rc={rc_p4} err={err_p4!r}")

        # -cvf - must send verbose output to stderr so stdout archive stays valid!
        rc_cv, cv_stream, cv_err = run_cmd([EXE, "-C", s1, "-cvf", "-", "hello.txt"])
        rc_cv_chk, cv_list, _ = run_cmd([TAR, "-tf", "-"], inp=cv_stream)
        ok("8e_cvf_stdout_clean_stderr_verbose",
           rc_cv == 0 and rc_cv_chk == 0 and cv_list == b"hello.txt\n" and b"hello.txt" in cv_err,
           f"rc={rc_cv}/{rc_cv_chk} err={cv_err!r}")

        # -C dir . round-trip (archive with ./ prefix)
        adot = os.path.join(tmp, "dot.tar")
        rc_dot, _, _ = run_cmd([EXE, "-C", sb, "-cf", adot, "."])
        xdot = os.path.join(tmp, "xdot")
        os.makedirs(xdot)
        rc_dotx, _, err_dotx = run_cmd([EXE, "-C", xdot, "-xf", adot])
        files_xdot, _ = collect_tree(xdot)
        ok("8f_chdir_dot_roundtrip", rc_dot == 0 and rc_dotx == 0 and files_xdot == boundary_files,
           f"rc={rc_dot}/{rc_dotx} err={err_dotx!r}")

        # ------------------------------------------------------------------
        # 9. Separate flags, attached flag args, verbose -tvf & -xvf, member filtering
        # ------------------------------------------------------------------
        a9 = os.path.join(tmp, "a9.tar")
        rc_s1, _, _ = run_cmd([EXE, "-c", "-f", a9, "-C", sb, "empty.bin", "one.bin", "b512.bin"])
        rc_s2, out_s2, _ = run_cmd([EXE, "-t", "-v", f"-f{a9}"])
        ok("9a_separate_and_attached_flags",
           rc_s1 == 0 and rc_s2 == 0 and b"512 b512.bin" in out_s2 and b"-rw-r--r--" in out_s2,
           f"rc={rc_s1}/{rc_s2} out={out_s2!r}")

        # Member filter on -t (exact files)
        rc_mf1, out_mf1, _ = run_cmd([EXE, "-tf", ab_t, "one.bin", "b512.bin"])
        ok("9b_filter_list_files", rc_mf1 == 0 and out_mf1 == b"b512.bin\none.bin\n",
           f"rc={rc_mf1} out={out_mf1!r}")

        # Member filter on -t (directory prefix filter)
        rc_mf2, out_mf2, _ = run_cmd([EXE, "-tf", at_t, "root/d1/d2"])
        lines_mf2 = set(out_mf2.decode().splitlines())
        ok("9c_filter_list_dir_prefix",
           rc_mf2 == 0 and "root/d1/d2/" in lines_mf2 and "root/d1/d2/c.bin" in lines_mf2
           and "root/d1/d2/d3/d4/deep.txt" in lines_mf2 and "root/a.txt" not in lines_mf2,
           f"rc={rc_mf2} lines={lines_mf2}")

        # Member filter on -x (only selected files extracted)
        xf1 = os.path.join(tmp, "xf1")
        os.makedirs(xf1)
        rc_xf, _, err_xf = run_cmd([EXE, f"-C{xf1}", "-xvf", ab_t, "one.bin", "all256.bin"])
        ok("9d_filter_extract",
           rc_xf == 0 and sorted(os.listdir(xf1)) == ["all256.bin", "one.bin"]
           and open(os.path.join(xf1, "all256.bin"), "rb").read() == boundary_files["all256.bin"]
           and b"all256.bin" in err_xf,
           f"rc={rc_xf} files={os.listdir(xf1)} err={err_xf!r}")

        # ------------------------------------------------------------------
        # 10. Empty archives, corruption, truncation, path-traversal & CLI errors
        # ------------------------------------------------------------------
        emp0 = os.path.join(tmp, "emp0.tar")
        empz = os.path.join(tmp, "empz.tar")
        open(emp0, "wb").write(b"")
        open(empz, "wb").write(b"\x00" * 1024)
        rc_e0, out_e0, _ = run_cmd([EXE, "-tf", emp0])
        rc_ez, out_ez, _ = run_cmd([EXE, "-tf", empz])
        ok("10a_empty_archives", rc_e0 == 0 and out_e0 == b"" and rc_ez == 0 and out_ez == b"",
           f"rc={rc_e0}/{rc_ez}")

        # Corrupted checksum (1-bit flip in header)
        bad_csum = os.path.join(tmp, "bad_csum.tar")
        corrupt = bytearray(raw1)
        corrupt[0] ^= 0x01
        open(bad_csum, "wb").write(corrupt)
        rc_bc1, _, err_bc1 = run_cmd([EXE, "-tf", bad_csum])
        xbc = os.path.join(tmp, "xbc")
        os.makedirs(xbc)
        rc_bc2, _, err_bc2 = run_cmd([EXE, "-C", xbc, "-xf", bad_csum])
        ok("10b_corrupt_checksum_rejected",
           rc_bc1 != 0 and rc_bc2 != 0 and b"checksum" in err_bc1 and os.listdir(xbc) == [],
           f"rc={rc_bc1}/{rc_bc2} err={err_bc1!r}")

        # Garbage file
        garb = os.path.join(tmp, "garbage.tar")
        open(garb, "wb").write(b"not a valid tar archive at all!" * 40)
        rc_gb, _, _ = run_cmd([EXE, "-tf", garb])
        ok("10c_garbage_rejected", rc_gb != 0, f"rc={rc_gb}")

        # Truncated mid-header & mid-payload
        trunc1 = os.path.join(tmp, "trunc_hdr.tar")
        trunc2 = os.path.join(tmp, "trunc_pay.tar")
        open(trunc1, "wb").write(raw1[:200])
        open(trunc2, "wb").write(raw1[:515])
        rc_tr1, _, _ = run_cmd([EXE, "-tf", trunc1])
        rc_tr2, _, _ = run_cmd([EXE, "-tf", trunc2])
        ok("10d_truncated_rejected", rc_tr1 != 0 and rc_tr2 != 0, f"rc={rc_tr1}/{rc_tr2}")

        # Path traversal attacks: ../evil.txt, sub/../../evil.txt, /tmp/evil_abs.txt
        evil_base = os.path.join(tmp, "sandbox")
        evil_in = os.path.join(evil_base, "inner")
        os.makedirs(evil_in)
        abs_target = f"/tmp/ultratar_evil_abs_{os.getpid()}.txt"

        abs_dir_target = f"/tmp/ultratar_evil_dir_{os.getpid()}"
        for label, bad_path, tflag, payload, check_not_exists in [
            ("10e_traversal_dotdot", b"../evil_escape.txt", b"0", b"EVIL", os.path.join(evil_base, "evil_escape.txt")),
            ("10f_traversal_nested_dotdot", b"a/../../evil_escape2.txt", b"0", b"EVIL", os.path.join(evil_base, "evil_escape2.txt")),
            ("10g_traversal_absolute", abs_target.encode(), b"0", b"EVIL", abs_target),
            ("10g2_traversal_dir_dotdot", b"../evil_dir/", b"5", b"", os.path.join(evil_base, "evil_dir")),
            ("10g3_traversal_dir_absolute", (abs_dir_target + "/").encode(), b"5", b"", abs_dir_target),
        ]:
            tpath = os.path.join(tmp, f"{label}.tar")
            open(tpath, "wb").write(make_tar_bytes([
                (make_raw_header(bad_path, len(payload), typeflag=tflag), payload),
            ]))
            rc_ev, _, err_ev = run_cmd([EXE, "-C", evil_in, "-xf", tpath])
            ok(label,
               rc_ev != 0 and not os.path.exists(check_not_exists) and b"unsafe" in err_ev,
               f"rc={rc_ev} exists={os.path.exists(check_not_exists)} err={err_ev!r}")

        # CLI errors: no args, conflicting modes, missing file
        rc_c1, _, _ = run_cmd([EXE])
        rc_c2, _, _ = run_cmd([EXE, "-cx", "-f", a1])
        rc_c3, _, _ = run_cmd([EXE, "-cf", os.path.join(tmp, "m.tar"), os.path.join(tmp, "nonexistent_file")])
        rc_c4, _, _ = run_cmd([EXE, "-tf", os.path.join(tmp, "nonexistent_archive.tar")])
        ok("10h_cli_and_io_errors",
           rc_c1 != 0 and rc_c2 != 0 and rc_c3 != 0 and rc_c4 != 0,
           f"rcs={rc_c1},{rc_c2},{rc_c3},{rc_c4}")

        print(f"Tests: {passed} passed, {failed} failed (total {passed + failed})")
        if failed > 0:
            sys.exit(1)

        # ------------------------------------------------------------------
        # 11. Head-to-head Benchmark: 2,000 files (~10 MB) — create, list, extract
        # ------------------------------------------------------------------
        bsrc = os.path.join(tmp, "bench_src")
        os.makedirs(bsrc)
        nfiles = 2000
        # ~5 KB per file => ~10 MB total
        chunk = (b"UltraLang POSIX USTAR benchmark payload line 0123456789ABCDEF!\n" * 82)  # ~5166 B
        total_bytes = 0
        bench_names = []
        for i in range(nfiles):
            fn = f"file_{i:04d}.dat"
            bench_names.append(fn)
            # Vary sizes slightly across 512B boundaries (4.5 KB .. 5.5 KB)
            sz = 4600 + ((i * 137) % 1024)
            data = chunk[:sz]
            open(os.path.join(bsrc, fn), "wb").write(data)
            total_bytes += sz

        # Verify parity on the 2,000-file corpus first!
        barc_u = os.path.join(tmp, "bench_u.tar")
        barc_t = os.path.join(tmp, "bench_t.tar")
        subprocess.run([EXE, "-C", bsrc, "-cf", barc_u, "."], check=True)
        subprocess.run([TAR, "-C", bsrc, "-cf", barc_t, "."], check=True, env=env_clean)

        # Parity: ultratar -tf vs /usr/bin/tar -tf on bsdtar archive
        rc_bt, out_bt, _ = run_cmd([TAR, "-tf", barc_t])
        rc_ut, out_ut, _ = run_cmd([EXE, "-tf", barc_t])
        assert rc_bt == 0 and rc_ut == 0 and out_ut == out_bt, "2000-file list parity failed!"

        # Parity: extract ultratar's 2000-file archive with /usr/bin/tar AND extract bsdtar's with ultratar
        bx_t = os.path.join(tmp, "bx_t")
        bx_u = os.path.join(tmp, "bx_u")
        os.makedirs(bx_t)
        os.makedirs(bx_u)
        subprocess.run([TAR, "-C", bx_t, "-xf", barc_u], check=True)
        subprocess.run([EXE, "-C", bx_u, "-xf", barc_t], check=True)
        orig_files, _ = collect_tree(bsrc)
        got_bt, _ = collect_tree(bx_t)
        got_bu, _ = collect_tree(bx_u)
        assert got_bt == orig_files, "2000-file ultratar->bsdtar extract parity failed!"
        assert got_bu == orig_files, "2000-file bsdtar->ultratar extract parity failed!"

        def bench_runs(fn, trials=5):
            # 1 warmup
            fn()
            times = []
            for _ in range(trials):
                t0 = time.perf_counter()
                fn()
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        # Create benchmark (-cf)
        def run_create_u():
            subprocess.run([EXE, "-C", bsrc, "-cf", barc_u, "."], check=True)

        def run_create_t():
            subprocess.run([TAR, "-C", bsrc, "-cf", barc_t, "."], check=True, env=env_clean)

        t_cu = bench_runs(run_create_u)
        t_ct = bench_runs(run_create_t)

        # List benchmark (-tf) on same 2,000-file archive
        def run_list_u():
            subprocess.run([EXE, "-tf", barc_u], check=True, stdout=subprocess.DEVNULL)

        def run_list_t():
            subprocess.run([TAR, "-tf", barc_u], check=True, stdout=subprocess.DEVNULL)

        t_lu = bench_runs(run_list_u)
        t_lt = bench_runs(run_list_t)

        # Extract benchmark (-xf) into fresh directory per run (exclude mkdir/rmtree from timer)
        def bench_extract(cmd_fn, trials=5):
            d = os.path.join(tmp, "bx_warm")
            os.makedirs(d, exist_ok=True)
            cmd_fn(d)
            shutil.rmtree(d)
            times = []
            for k in range(trials):
                d = os.path.join(tmp, f"bx_run_{k}")
                os.makedirs(d)
                t0 = time.perf_counter()
                cmd_fn(d)
                times.append((time.perf_counter() - t0) * 1000.0)
                shutil.rmtree(d)
            return statistics.median(times)

        t_xu = bench_extract(lambda d: subprocess.run([EXE, "-C", d, "-xf", barc_u], check=True))
        t_xt = bench_extract(lambda d: subprocess.run([TAR, "-C", d, "-xf", barc_u], check=True))

        mb = total_bytes / (1024 * 1024)
        print(f"\n=== Benchmark: {nfiles} files ({mb:.2f} MB), median of 5 runs (100% parity verified) ===")
        print(f"{'Operation':<16} {'ultratar (ms)':>14} {'/usr/bin/tar (ms)':>18} {'Speedup':>10}")
        print("-" * 62)
        print(f"{'create (-cf)':<16} {t_cu:>14.2f} {t_ct:>18.2f} {t_ct / t_cu:>9.2f}x")
        print(f"{'list (-tf)':<16} {t_lu:>14.2f} {t_lt:>18.2f} {t_lt / t_lu:>9.2f}x")
        print(f"{'extract (-xf)':<16} {t_xu:>14.2f} {t_xt:>18.2f} {t_xt / t_xu:>9.2f}x")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
