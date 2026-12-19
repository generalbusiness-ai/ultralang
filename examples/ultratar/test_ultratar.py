#!/usr/bin/env python3
"""Comprehensive 190+ bidirectional drop-in interoperability, security, edge-case torture suite
and 1,000-file nested-tree benchmark (uncompressed & gzip) for examples/ultratar vs macOS /usr/bin/tar."""
import gzip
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
                    prefix: bytes = b"", linkname: bytes = b"", mtime: int = 0,
                    uname: bytes = b"", gname: bytes = b"", base256_size: bool = False) -> bytearray:
    hdr = bytearray(512)
    nm = name[:100]
    hdr[0:len(nm)] = nm
    hdr[100:108] = f"{mode:07o}\x00".encode()
    hdr[108:116] = b"0000000\x00"
    hdr[116:124] = b"0000000\x00"
    if base256_size:
        b256 = bytearray(12)
        b256[0] = 0x80
        v = size
        for i in range(11, 0, -1):
            b256[i] = v & 0xFF
            v >>= 8
        hdr[124:136] = b256
    else:
        hdr[124:136] = f"{size:011o}\x00".encode()
    hdr[136:148] = f"{mtime:011o}\x00".encode()
    hdr[148:156] = b"        "
    hdr[156:157] = typeflag
    ln = linkname[:100]
    hdr[157:157 + len(ln)] = ln
    hdr[257:257 + len(magic)] = magic
    hdr[263:263 + len(version)] = version
    if uname:
        hdr[265:265 + len(uname[:32])] = uname[:32]
    if gname:
        hdr[297:297 + len(gname[:32])] = gname[:32]
    pr = prefix[:155]
    hdr[345:345 + len(pr)] = pr
    csum = sum(hdr)
    hdr[148:156] = f"{csum:06o}\x00 ".encode()
    return hdr


def pax_record(key: bytes, val: bytes) -> bytes:
    body = b" " + key + b"=" + val + b"\n"
    n = len(body) + 1
    while len(str(n)) + len(body) != n:
        n = len(str(n)) + len(body)
    return str(n).encode() + body


def pad512(data: bytes) -> bytes:
    rem = len(data) % 512
    return data if rem == 0 else data + b"\x00" * (512 - rem)


def make_tar_bytes(entries) -> bytes:
    out = bytearray()
    for hdr, payload in entries:
        out.extend(hdr)
        out.extend(pad512(payload))
    out.extend(b"\x00" * 1024)
    return bytes(out)


def collect_tree(root: str):
    """Return (files_dict, dirs_set, symlinks_dict) relative to root."""
    files = {}
    dirs = set()
    syms = {}
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        rel_d = os.path.relpath(dirpath, root)
        if rel_d != ".":
            dirs.add(rel_d)
        for dn in list(dirnames):
            full = os.path.join(dirpath, dn)
            if os.path.islink(full):
                rel = os.path.relpath(full, root)
                syms[rel] = os.readlink(full)
                dirnames.remove(dn)
        for fn in filenames:
            full = os.path.join(dirpath, fn)
            rel = os.path.relpath(full, root)
            if os.path.islink(full):
                syms[rel] = os.readlink(full)
            else:
                with open(full, "rb") as f:
                    files[rel] = f.read()
    return files, dirs, syms


def main():
    global passed, failed
    tmp = tempfile.mkdtemp(prefix="ultratar_test_")
    env_clean = dict(os.environ, COPYFILE_DISABLE="1")
    try:
        # ==================================================================
        # 1. Single file & USTAR wire-format + macOS bsdtar format parity
        # ==================================================================
        s1 = os.path.join(tmp, "s1")
        os.makedirs(s1)
        open(os.path.join(s1, "hello.txt"), "wb").write(b"Hello from ultratar!\n")
        a1 = os.path.join(tmp, "a1.tar")
        rc, out, err = run_cmd([EXE, "-C", s1, "-cf", a1, "hello.txt"])
        ok("1a_create_single", rc == 0 and err == b"", f"rc={rc} err={err!r}")

        rc_t, out_t, _ = run_cmd([TAR, "-tf", a1])
        ok("1b_bsdtar_list_single", rc_t == 0 and out_t == b"hello.txt\n", f"rc={rc_t} out={out_t!r}")

        x1 = os.path.join(tmp, "x1")
        os.makedirs(x1)
        rc_x, _, err_x = run_cmd([TAR, "-C", x1, "-xf", a1])
        ok("1c_bsdtar_extract_single",
           rc_x == 0 and open(os.path.join(x1, "hello.txt"), "rb").read() == b"Hello from ultratar!\n",
           f"rc={rc_x} err={err_x!r}")

        raw1 = open(a1, "rb").read()
        expected_csum = sum(raw1[:148]) + 8 * 32 + sum(raw1[156:512])
        stored_csum = int(raw1[148:154].decode(), 8)
        ok("1d_ustar_wire_format",
           len(raw1) == 512 + 512 + 1024
           and raw1[257:263] == b"ustar\x00"
           and raw1[263:265] == b"00"
           and raw1[156:157] == b"0"
           and stored_csum == expected_csum
           and raw1[-1024:] == b"\x00" * 1024,
           f"len={len(raw1)} magic={raw1[257:263]!r} ver={raw1[263:265]!r}")

        for label, extra, use_env in [
            ("1e_default_bsdtar", [], None),
            ("1f_clean_bsdtar", [], env_clean),
            ("1g_ustar_bsdtar", ["--format", "ustar"], env_clean),
            ("1h_pax_bsdtar", ["--format", "pax"], env_clean),
            ("1i_gnutar_bsdtar", ["--format", "gnutar"], env_clean),
        ]:
            arc = os.path.join(tmp, f"{label}.tar")
            subprocess.run([TAR] + extra + ["-C", s1, "-cf", arc, "hello.txt"], check=True, env=use_env)
            rc_b, out_b, _ = run_cmd([TAR, "-tf", arc])
            rc_u, out_u, err_u = run_cmd([EXE, "-tf", arc])
            ok(f"{label}_list_parity", rc_u == 0 and out_u == out_b, f"u={out_u!r} b={out_b!r} err={err_u!r}")
            xd = os.path.join(tmp, f"x_{label}")
            os.makedirs(xd)
            rc_ux, _, err_ux = run_cmd([EXE, "-C", xd, "-xf", arc])
            ok(f"{label}_extract_parity",
               rc_ux == 0 and open(os.path.join(xd, "hello.txt"), "rb").read() == b"Hello from ultratar!\n"
               and os.listdir(xd) == ["hello.txt"],
               f"rc={rc_ux} files={os.listdir(xd)} err={err_ux!r}")

        # ==================================================================
        # 2. Boundary file sizes & binary 0..255 (uncompressed & gzip)
        # ==================================================================
        sb = os.path.join(tmp, "sbound")
        os.makedirs(sb)
        rng = random.Random(42)
        boundary_files = {
            "empty.bin": b"",
            "one.bin": b"X",
            "b511.bin": bytes(rng.getrandbits(8) for _ in range(511)),
            "b512.bin": bytes(rng.getrandbits(8) for _ in range(512)),
            "b513.bin": bytes(rng.getrandbits(8) for _ in range(513)),
            "b1023.bin": bytes(rng.getrandbits(8) for _ in range(1023)),
            "b1024.bin": bytes(rng.getrandbits(8) for _ in range(1024)),
            "b1025.bin": bytes(rng.getrandbits(8) for _ in range(1025)),
            "all256.bin": bytes(range(256)) * 17,
            "big100k.bin": bytes(rng.getrandbits(8) for _ in range(102400)),
        }
        names_b = sorted(boundary_files.keys())
        for fn, data in boundary_files.items():
            open(os.path.join(sb, fn), "wb").write(data)

        ab_u = os.path.join(tmp, "bound_u.tar")
        rc, _, err = run_cmd([EXE, "-C", sb, "-cf", ab_u] + names_b)
        ok("2a_boundary_u_create", rc == 0, f"rc={rc} err={err!r}")
        rc_lt, out_lt, _ = run_cmd([TAR, "-tf", ab_u])
        ok("2b_boundary_bsdtar_list", rc_lt == 0 and out_lt.decode().splitlines() == names_b, f"out={out_lt!r}")
        xb1 = os.path.join(tmp, "xb1"); os.makedirs(xb1)
        rc_xt, _, _ = run_cmd([TAR, "-C", xb1, "-xf", ab_u])
        ok("2c_boundary_bsdtar_extract", rc_xt == 0 and collect_tree(xb1)[0] == boundary_files)

        ab_t = os.path.join(tmp, "bound_t.tar")
        subprocess.run([TAR, "-C", sb, "-cf", ab_t] + names_b, check=True, env=env_clean)
        rc_b, out_b, _ = run_cmd([TAR, "-tf", ab_t])
        rc_u, out_u, _ = run_cmd([EXE, "-tf", ab_t])
        ok("2d_boundary_u_list_parity", rc_u == 0 and out_u == out_b)
        xb2 = os.path.join(tmp, "xb2"); os.makedirs(xb2)
        rc_ux, _, _ = run_cmd([EXE, "-C", xb2, "-xf", ab_t])
        ok("2e_boundary_u_extract", rc_ux == 0 and collect_tree(xb2)[0] == boundary_files)

        # Same boundary set with -z gzip bidirectional!
        ab_ugz = os.path.join(tmp, "bound_u.tar.gz")
        rc, _, err = run_cmd([EXE, "-C", sb, "-czf", ab_ugz] + names_b)
        ok("2f_boundary_u_czf", rc == 0 and open(ab_ugz, "rb").read(2) == b"\x1f\x8b", f"rc={rc} err={err!r}")
        rc_gt, _, err_gt = run_cmd(["/usr/bin/gzip", "-t", ab_ugz])
        ok("2g_boundary_gzip_t_valid", rc_gt == 0, f"rc={rc_gt} err={err_gt!r}")
        xb3 = os.path.join(tmp, "xb3"); os.makedirs(xb3)
        rc_xt3, _, _ = run_cmd([TAR, "-C", xb3, "-xzf", ab_ugz])
        ok("2h_boundary_u_czf_bsdtar_xzf", rc_xt3 == 0 and collect_tree(xb3)[0] == boundary_files)

        ab_tgz = os.path.join(tmp, "bound_t.tar.gz")
        subprocess.run([TAR, "-C", sb, "-czf", ab_tgz] + names_b, check=True, env=env_clean)
        rc_u_tz, out_u_tz, _ = run_cmd([EXE, "-tzf", ab_tgz])
        rc_u_tauto, out_u_tauto, _ = run_cmd([EXE, "-tf", ab_tgz])
        ok("2i_boundary_bsdtar_czf_u_tzf", rc_u_tz == 0 and out_u_tz == out_b)
        ok("2j_boundary_bsdtar_czf_u_autodetect_tf", rc_u_tauto == 0 and out_u_tauto == out_b)
        xb4 = os.path.join(tmp, "xb4"); os.makedirs(xb4)
        rc_ux4, _, _ = run_cmd([EXE, "-C", xb4, "-xf", ab_tgz])  # auto-detect without -z!
        ok("2k_boundary_bsdtar_czf_u_autodetect_xf", rc_ux4 == 0 and collect_tree(xb4)[0] == boundary_files)

        # ==================================================================
        # 3. Nested trees, empty dirs, implicit parents, spaces & special chars
        # ==================================================================
        stree = os.path.join(tmp, "stree")
        nested_files = {
            "root/a.txt": b"alpha\n",
            "root/d1/b.txt": b"beta\n" * 100,
            "root/d1/d2/c.bin": bytes(range(256)),
            "root/d1/d2/d3/d4/deep.txt": b"very deep file",
            "root/empty_dir_holder/e.txt": b"",
            "root/dir with spaces/file with spaces.txt": b"spaced content",
            "root/dir with spaces/it's $100 (ok).txt": b"quoted & dollar!",
        }
        os.makedirs(os.path.join(stree, "root/emptydir/sub_empty"))
        for rel, data in nested_files.items():
            full = os.path.join(stree, rel)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            open(full, "wb").write(data)

        at_u = os.path.join(tmp, "tree_u.tar")
        rc, _, err = run_cmd([EXE, "-C", stree, "-cf", at_u, "root"])
        ok("3a_nested_u_create", rc == 0, f"rc={rc} err={err!r}")
        xt1 = os.path.join(tmp, "xt1"); os.makedirs(xt1)
        rc_xt, _, _ = run_cmd([TAR, "-C", xt1, "-xf", at_u])
        exp_f, exp_d, _ = collect_tree(stree)
        got_f1, got_d1, _ = collect_tree(xt1)
        ok("3b_nested_u_to_bsdtar", rc_xt == 0 and got_f1 == exp_f and got_d1 == exp_d)

        at_t = os.path.join(tmp, "tree_t.tar")
        subprocess.run([TAR, "-C", stree, "-cf", at_t, "root"], check=True, env=env_clean)
        rc_b, out_b, _ = run_cmd([TAR, "-tf", at_t])
        rc_u, out_u, _ = run_cmd([EXE, "-tf", at_t])
        ok("3c_nested_list_parity", rc_u == 0 and out_u == out_b)
        xt2 = os.path.join(tmp, "xt2"); os.makedirs(xt2)
        rc_ux2, _, _ = run_cmd([EXE, "-C", xt2, "-xf", at_t])
        got_f2, got_d2, _ = collect_tree(xt2)
        ok("3d_nested_bsdtar_to_u", rc_ux2 == 0 and got_f2 == exp_f and got_d2 == exp_d)
        xt3 = os.path.join(tmp, "xt3"); os.makedirs(xt3)
        rc_ux3, _, _ = run_cmd([EXE, "-C", xt3, "-xf", at_u])
        got_f3, got_d3, _ = collect_tree(xt3)
        ok("3e_nested_u_to_u", rc_ux3 == 0 and got_f3 == exp_f and got_d3 == exp_d)
        ok("3f_empty_dirs_preserved",
           os.path.isdir(os.path.join(xt3, "root/emptydir/sub_empty"))
           and os.listdir(os.path.join(xt3, "root/emptydir/sub_empty")) == [])

        # Implicit parent dirs (no explicit '5' entries) + V7 typeflag '\0'
        impl_arc = os.path.join(tmp, "implicit.tar")
        open(impl_arc, "wb").write(make_tar_bytes([
            (make_raw_header(b"impl/a/b/c/file1.txt", 11, typeflag=b"0"), b"hello impl!"),
            (make_raw_header(b"other/x/y/v7.bin", 4, typeflag=b"\x00", magic=b"\x00" * 6, version=b"\x00\x00"), b"\x00\x01\x02\xff"),
        ]))
        xt_im = os.path.join(tmp, "xt_im"); os.makedirs(xt_im)
        rc_im, _, _ = run_cmd([EXE, "-C", xt_im, "-xf", impl_arc])
        gf_im, gd_im, _ = collect_tree(xt_im)
        ok("3g_implicit_parents_and_v7",
           rc_im == 0 and gf_im == {"impl/a/b/c/file1.txt": b"hello impl!", "other/x/y/v7.bin": b"\x00\x01\x02\xff"}
           and {"impl", "impl/a", "impl/a/b", "impl/a/b/c", "other", "other/x", "other/x/y"}.issubset(gd_im))

        # File blocking directory creation -> error
        xt_blk = os.path.join(tmp, "xt_blk")
        os.makedirs(os.path.join(xt_blk, "root"))
        open(os.path.join(xt_blk, "root/d1"), "wb").write(b"blocker")
        rc_blk, _, err_blk = run_cmd([EXE, "-C", xt_blk, "-xf", at_t])
        ok("3h_blocked_dir_errors", rc_blk != 0 and b"cannot create" in err_blk)

        # ==================================================================
        # 4. USTAR prefix (>100B), PAX 'x' (>255B, >300B, long linkpath), PAX 'g'
        # ==================================================================
        slong = os.path.join(tmp, "slong")
        os.makedirs(slong)

        # 4a: 165B splittable -> USTAR prefix+name
        long_165 = "/".join(["seg_" + "a" * 20] * 6) + "/target_file.txt"
        assert 100 < len(long_165) <= 255
        os.makedirs(os.path.dirname(os.path.join(slong, long_165)), exist_ok=True)
        open(os.path.join(slong, long_165), "wb").write(b"ustar-165")
        al_165 = os.path.join(tmp, "l165.tar")
        rc, _, _ = run_cmd([EXE, "-C", slong, "-cf", al_165, long_165])
        raw_165 = open(al_165, "rb").read()
        ok("4a_ustar_prefix_used", rc == 0 and raw_165[156:157] == b"0" and raw_165[345:349] == b"seg_")
        rc_t, ot, _ = run_cmd([TAR, "-tf", al_165])
        rc_u, ou, _ = run_cmd([EXE, "-tf", al_165])
        ok("4b_ustar_prefix_list", rc_t == 0 and rc_u == 0 and ot == (long_165 + "\n").encode() and ou == ot)
        xl1 = os.path.join(tmp, "xl1"); os.makedirs(xl1)
        xl1u = os.path.join(tmp, "xl1u"); os.makedirs(xl1u)
        ok("4c_ustar_prefix_bsdtar_x",
           run_cmd([TAR, "-C", xl1, "-xf", al_165])[0] == 0
           and open(os.path.join(xl1, long_165), "rb").read() == b"ustar-165")
        ok("4d_ustar_prefix_u_x",
           run_cmd([EXE, "-C", xl1u, "-xf", al_165])[0] == 0
           and open(os.path.join(xl1u, long_165), "rb").read() == b"ustar-165")

        # 4e: 120B unsplittable single component -> PAX 'x'
        long_120 = "f" * 120 + ".txt"
        open(os.path.join(slong, long_120), "wb").write(b"pax-120")
        al_120 = os.path.join(tmp, "l120.tar")
        ok("4e_pax_120_create", run_cmd([EXE, "-C", slong, "-cf", al_120, long_120])[0] == 0)
        ok("4f_pax_120_bsdtar_list", run_cmd([TAR, "-tf", al_120])[1] == (long_120 + "\n").encode())
        ok("4g_pax_120_u_list", run_cmd([EXE, "-tf", al_120])[1] == (long_120 + "\n").encode())
        xl2 = os.path.join(tmp, "xl2"); os.makedirs(xl2)
        xl2b = os.path.join(tmp, "xl2b"); os.makedirs(xl2b)
        ok("4h_pax_120_bsdtar_x",
           run_cmd([TAR, "-C", xl2b, "-xf", al_120])[0] == 0
           and open(os.path.join(xl2b, long_120), "rb").read() == b"pax-120")
        ok("4i_pax_120_u_x",
           run_cmd([EXE, "-C", xl2, "-xf", al_120])[0] == 0
           and open(os.path.join(xl2, long_120), "rb").read() == b"pax-120")

        # 4j: >300B deep nested path -> PAX 'x' bidirectional!
        long_310 = "/".join([f"dir_{i:02d}_" + "x" * 24 for i in range(10)]) + "/very_deep_pax_file.dat"
        assert len(long_310) > 300
        os.makedirs(os.path.dirname(os.path.join(slong, long_310)), exist_ok=True)
        open(os.path.join(slong, long_310), "wb").write(b"pax-310-bytes-path!")
        al_310_u = os.path.join(tmp, "l310_u.tar")
        al_310_t = os.path.join(tmp, "l310_t.tar")
        ok("4j_pax_310_u_create", run_cmd([EXE, "-C", slong, "-cf", al_310_u, long_310])[0] == 0)
        ok("4k_pax_310_u_to_bsdtar_list", run_cmd([TAR, "-tf", al_310_u])[1] == (long_310 + "\n").encode())
        xl3b = os.path.join(tmp, "xl3b"); os.makedirs(xl3b)
        ok("4l_pax_310_u_to_bsdtar_x",
           run_cmd([TAR, "-C", xl3b, "-xf", al_310_u])[0] == 0
           and open(os.path.join(xl3b, long_310), "rb").read() == b"pax-310-bytes-path!")
        subprocess.run([TAR, "-C", slong, "-cf", al_310_t, long_310], check=True, env=env_clean)
        ok("4m_pax_310_bsdtar_to_u_list", run_cmd([EXE, "-tf", al_310_t])[1] == (long_310 + "\n").encode())
        xl3u = os.path.join(tmp, "xl3u"); os.makedirs(xl3u)
        ok("4n_pax_310_bsdtar_to_u_x",
           run_cmd([EXE, "-C", xl3u, "-xf", al_310_t])[0] == 0
           and open(os.path.join(xl3u, long_310), "rb").read() == b"pax-310-bytes-path!")

        # 4o: >100B symlink target (135B) -> PAX 'x' linkpath= bidirectional!
        long_target = "/".join(["tseg_" + "y" * 20] * 5) + "/real_target.txt"
        assert len(long_target) > 120
        os.symlink(long_target, os.path.join(slong, "longlink.sym"))
        al_sym_u = os.path.join(tmp, "lsym_u.tar")
        al_sym_t = os.path.join(tmp, "lsym_t.tar")
        ok("4o_pax_longlink_u_create", run_cmd([EXE, "-C", slong, "-cf", al_sym_u, "longlink.sym"])[0] == 0)
        xls1 = os.path.join(tmp, "xls1"); os.makedirs(xls1)
        ok("4p_pax_longlink_u_to_bsdtar_x",
           run_cmd([TAR, "-C", xls1, "-xf", al_sym_u])[0] == 0
           and os.readlink(os.path.join(xls1, "longlink.sym")) == long_target)
        subprocess.run([TAR, "-C", slong, "-cf", al_sym_t, "longlink.sym"], check=True, env=env_clean)
        xls2 = os.path.join(tmp, "xls2"); os.makedirs(xls2)
        ok("4q_pax_longlink_bsdtar_to_u_x",
           run_cmd([EXE, "-C", xls2, "-xf", al_sym_t])[0] == 0
           and os.readlink(os.path.join(xls2, "longlink.sym")) == long_target)
        ok("4r_pax_longlink_u_tvf",
           f"longlink.sym -> {long_target}".encode() in run_cmd([EXE, "-tvf", al_sym_t])[1])

        # 4s: Combined >255B path AND >100B linkpath in one PAX 'x' entry!
        long_sym_path = "/".join([f"sdir_{i:02d}_" + "q" * 22 for i in range(9)]) + "/combo_sym"
        assert len(long_sym_path) > 255
        os.makedirs(os.path.dirname(os.path.join(slong, long_sym_path)), exist_ok=True)
        os.symlink(long_target, os.path.join(slong, long_sym_path))
        al_combo = os.path.join(tmp, "lcombo.tar")
        ok("4s_pax_combo_create", run_cmd([EXE, "-C", slong, "-cf", al_combo, long_sym_path])[0] == 0)
        xlc1 = os.path.join(tmp, "xlc1"); os.makedirs(xlc1)
        xlc2 = os.path.join(tmp, "xlc2"); os.makedirs(xlc2)
        ok("4t_pax_combo_bsdtar_x",
           run_cmd([TAR, "-C", xlc1, "-xf", al_combo])[0] == 0
           and os.readlink(os.path.join(xlc1, long_sym_path)) == long_target)
        ok("4u_pax_combo_u_x",
           run_cmd([EXE, "-C", xlc2, "-xf", al_combo])[0] == 0
           and os.readlink(os.path.join(xlc2, long_sym_path)) == long_target)

        # 4v: PAX 'g' global header (mtime & comment) + PAX 'x' fractional mtime & size override
        pax_g_rec = pax_record(b"comment", b"global_pax") + pax_record(b"mtime", b"1700000000.500")
        pax_x_rec = pax_record(b"size", b"5") + pax_record(b"mtime", b"1704067200.999")
        pg_arc = os.path.join(tmp, "pax_g_x.tar")
        open(pg_arc, "wb").write(make_tar_bytes([
            (make_raw_header(b"pax_global_header", len(pax_g_rec), typeflag=b"g"), pax_g_rec),
            (make_raw_header(b"from_g.txt", 4, typeflag=b"0", mtime=0), b"abcd"),
            (make_raw_header(b"PaxHeader/from_x.txt", len(pax_x_rec), typeflag=b"x"), pax_x_rec),
            (make_raw_header(b"from_x.txt", 0, typeflag=b"0", mtime=0), b"12345"),
        ]))
        rc_pgt, out_pgt, _ = run_cmd([EXE, "-tvf", pg_arc])
        # 1700000000 UTC = Nov 14 22:13; 1704067200 UTC = Jan  1 00:00
        ok("4v_pax_g_x_mtime_tvf",
           rc_pgt == 0 and b"Nov 14 22:13 from_g.txt" in out_pgt and b"Jan  1 00:00 from_x.txt" in out_pgt,
           f"out={out_pgt!r}")
        xpg = os.path.join(tmp, "xpg"); os.makedirs(xpg)
        ok("4w_pax_size_override_x",
           run_cmd([EXE, "-C", xpg, "-xf", pg_arc])[0] == 0
           and open(os.path.join(xpg, "from_x.txt"), "rb").read() == b"12345"
           and open(os.path.join(xpg, "from_g.txt"), "rb").read() == b"abcd")

        # ==================================================================
        # 5. GNU tar 'L' (LongName), 'K' (LongLink), old GNU magic & base-256
        # ==================================================================
        gnu_name = "gnu_dir/" + "g" * 130 + ".dat"
        gnu_link = "gnu_target/" + "k" * 125 + ".tgt"
        gnu_arc = os.path.join(tmp, "gnu_lk.tar")
        open(gnu_arc, "wb").write(make_tar_bytes([
            (make_raw_header(b"././@LongLink", len(gnu_name) + 1, typeflag=b"L", magic=b"ustar ", version=b" \x00"),
             gnu_name.encode() + b"\x00"),
            (make_raw_header(gnu_name[:100].encode(), 7, typeflag=b"0", magic=b"ustar ", version=b" \x00"), b"gnudata"),
            (make_raw_header(b"././@LongLink", len(gnu_name + ".sym") + 1, typeflag=b"L"),
             (gnu_name + ".sym").encode() + b"\x00"),
            (make_raw_header(b"././@LongLink", len(gnu_link) + 1, typeflag=b"K"),
             gnu_link.encode() + b"\x00"),
            (make_raw_header(b"trunc_sym", 0, typeflag=b"2", linkname=b"trunc_tgt"), b""),
            (make_raw_header(b"base256.bin", 9, typeflag=b"0", base256_size=True), b"123456789"),
        ]))
        rc_gt, out_gt, _ = run_cmd([EXE, "-tf", gnu_arc])
        ok("5a_gnu_LK_list",
           rc_gt == 0 and out_gt.decode().splitlines() == [gnu_name, gnu_name + ".sym", "base256.bin"],
           f"out={out_gt!r}")
        rc_gtv, out_gtv, _ = run_cmd([EXE, "-tvf", gnu_arc])
        ok("5b_gnu_LK_tvf", rc_gtv == 0 and f"{gnu_name}.sym -> {gnu_link}".encode() in out_gtv)
        xgnu = os.path.join(tmp, "xgnu"); os.makedirs(xgnu)
        ok("5c_gnu_LK_extract",
           run_cmd([EXE, "-C", xgnu, "-xf", gnu_arc])[0] == 0
           and open(os.path.join(xgnu, gnu_name), "rb").read() == b"gnudata"
           and os.readlink(os.path.join(xgnu, gnu_name + ".sym")) == gnu_link
           and open(os.path.join(xgnu, "base256.bin"), "rb").read() == b"123456789")

        # ==================================================================
        # 6. Gzip compression (-z/--gzip/--gunzip), auto-detect, concat, errors
        # ==================================================================
        agz_long = os.path.join(tmp, "long_flag.tgz")
        ok("6a_long_gzip_create",
           run_cmd([EXE, "--create", "--gzip", f"--file={agz_long}", "--directory", s1, "hello.txt"])[0] == 0)
        ok("6b_long_gzip_bsdtar_list", run_cmd([TAR, "-tzf", agz_long])[1] == b"hello.txt\n")
        ok("6c_long_gunzip_u_list", run_cmd([EXE, "--list", "--gunzip", "--file", agz_long])[1] == b"hello.txt\n")

        # Stdin/stdout gzip pipe both ways
        rc_p1, gz_stream, err_p1 = run_cmd([EXE, "-C", stree, "-czf", "-", "root"])
        ok("6d_u_czf_stdout", rc_p1 == 0 and gz_stream[:2] == b"\x1f\x8b" and err_p1 == b"")
        xpgz1 = os.path.join(tmp, "xpgz1"); os.makedirs(xpgz1)
        ok("6e_u_czf_pipe_to_bsdtar_xzf",
           run_cmd([TAR, "-C", xpgz1, "-xzf", "-"], inp=gz_stream)[0] == 0
           and collect_tree(xpgz1)[:2] == (exp_f, exp_d))

        rc_p2, bsdtar_gz, _ = run_cmd([TAR, "-C", stree, "-czf", "-", "root"], env=env_clean)
        ok("6f_bsdtar_czf_pipe_to_u_tf_autodetect",
           run_cmd([EXE, "-tf", "-"], inp=bsdtar_gz)[1] == run_cmd([TAR, "-tzf", "-"], inp=bsdtar_gz)[1])
        xpgz2 = os.path.join(tmp, "xpgz2"); os.makedirs(xpgz2)
        ok("6g_bsdtar_czf_pipe_to_u_xf_autodetect",
           run_cmd([EXE, "-C", xpgz2, "-xf", "-"], inp=bsdtar_gz)[0] == 0
           and collect_tree(xpgz2)[:2] == (exp_f, exp_d))

        # Gzip with FNAME/FCOMMENT/FEXTRA & concatenated multi-member gzip
        part1 = make_raw_header(b"c1.txt", 3) + pad512(b"ONE")
        part2 = make_raw_header(b"c2.txt", 3) + pad512(b"TWO") + b"\x00" * 1024
        concat_gz = os.path.join(tmp, "concat.tar.gz")
        open(concat_gz, "wb").write(gzip.compress(part1) + gzip.compress(part2))
        ok("6h_concat_gzip_list", run_cmd([EXE, "-tf", concat_gz])[1] == b"c1.txt\nc2.txt\n")
        xcgz = os.path.join(tmp, "xcgz"); os.makedirs(xcgz)
        ok("6i_concat_gzip_extract",
           run_cmd([EXE, "-C", xcgz, "-xf", concat_gz])[0] == 0
           and open(os.path.join(xcgz, "c1.txt"), "rb").read() == b"ONE"
           and open(os.path.join(xcgz, "c2.txt"), "rb").read() == b"TWO")

        # Corrupt & truncated gzip rejected; empty & plain tar accepted under -tzf (bsdtar parity)
        bad_gz1 = os.path.join(tmp, "bad1.tar.gz")
        bad_gz2 = os.path.join(tmp, "bad2.tar.gz")
        open(bad_gz1, "wb").write(b"\x1f\x8b\x08\x00" + b"\xff" * 40)
        open(bad_gz2, "wb").write(open(ab_ugz, "rb").read()[:25])
        ok("6j_corrupt_gzip_rejected", run_cmd([EXE, "-tzf", bad_gz1])[0] != 0)
        ok("6k_truncated_gzip_rejected", run_cmd([EXE, "-tf", bad_gz2])[0] != 0)
        emp_f = os.path.join(tmp, "emp_gz.tar")
        open(emp_f, "wb").write(b"")
        ok("6l_tzf_empty_parity", run_cmd([EXE, "-tzf", emp_f])[:2] == (0, b""))
        ok("6m_tzf_plain_autodetect", run_cmd([EXE, "-tzf", a1])[:2] == (0, b"hello.txt\n"))

        # ==================================================================
        # 7. Symlinks ('2') & Hard links ('1') bidirectional
        # ==================================================================
        slink = os.path.join(tmp, "slink")
        os.makedirs(os.path.join(slink, "sub"))
        open(os.path.join(slink, "real.txt"), "wb").write(b"real content")
        open(os.path.join(slink, "sub/inner.txt"), "wb").write(b"inner content")
        os.symlink("real.txt", os.path.join(slink, "sym_rel.txt"))
        os.symlink("../real.txt", os.path.join(slink, "sub/sym_up.txt"))
        os.symlink("does_not_exist.txt", os.path.join(slink, "sym_dangling.txt"))
        os.symlink("file with 'quotes' $1.txt", os.path.join(slink, "sym special.txt"))
        os.link(os.path.join(slink, "real.txt"), os.path.join(slink, "hard_copy.txt"))

        # ultratar -cf symlinks -> bsdtar -xf & ultratar -xf
        al_su = os.path.join(tmp, "sym_u.tar")
        ok("7a_symlink_u_create",
           run_cmd([EXE, "-C", slink, "-cf", al_su, "real.txt", "sub", "sym_rel.txt", "sym_dangling.txt", "sym special.txt"])[0] == 0)
        xs1 = os.path.join(tmp, "xs1"); os.makedirs(xs1)
        xs2 = os.path.join(tmp, "xs2"); os.makedirs(xs2)
        ok("7b_symlink_u_to_bsdtar_x",
           run_cmd([TAR, "-C", xs1, "-xf", al_su])[0] == 0
           and os.readlink(os.path.join(xs1, "sym_rel.txt")) == "real.txt"
           and os.readlink(os.path.join(xs1, "sub/sym_up.txt")) == "../real.txt"
           and os.readlink(os.path.join(xs1, "sym_dangling.txt")) == "does_not_exist.txt"
           and os.readlink(os.path.join(xs1, "sym special.txt")) == "file with 'quotes' $1.txt")
        ok("7c_symlink_u_to_u_x",
           run_cmd([EXE, "-C", xs2, "-xf", al_su])[0] == 0
           and os.readlink(os.path.join(xs2, "sym_rel.txt")) == "real.txt"
           and os.readlink(os.path.join(xs2, "sub/sym_up.txt")) == "../real.txt"
           and os.readlink(os.path.join(xs2, "sym_dangling.txt")) == "does_not_exist.txt"
           and os.readlink(os.path.join(xs2, "sym special.txt")) == "file with 'quotes' $1.txt")

        # bsdtar -cf symlinks + hardlinks -> ultratar -tf, -tvf, -xf
        al_st = os.path.join(tmp, "sym_hard_t.tar")
        subprocess.run([TAR, "-C", slink, "-cf", al_st, "real.txt", "sub", "sym_rel.txt", "sym_dangling.txt", "hard_copy.txt"],
                       check=True, env=env_clean)
        rc_b, out_b, _ = run_cmd([TAR, "-tf", al_st])
        rc_u, out_u, _ = run_cmd([EXE, "-tf", al_st])
        ok("7d_sym_hard_list_parity", rc_u == 0 and out_u == out_b)
        rc_tv, out_tv, _ = run_cmd([EXE, "-tvf", al_st])
        ok("7e_sym_tvf_arrow", rc_tv == 0 and b"sym_rel.txt -> real.txt" in out_tv and b"lrwx" in out_tv)
        ok("7f_hard_tvf_link_to", rc_tv == 0 and b"hard_copy.txt link to real.txt" in out_tv and b"hrw-" in out_tv)
        xs3 = os.path.join(tmp, "xs3"); os.makedirs(xs3)
        rc_xs3, _, err_xs3 = run_cmd([EXE, "-C", xs3, "-xf", al_st])
        st_real = os.lstat(os.path.join(xs3, "real.txt"))
        st_hard = os.lstat(os.path.join(xs3, "hard_copy.txt"))
        ok("7g_bsdtar_sym_and_hard_to_u_x",
           rc_xs3 == 0
           and os.path.islink(os.path.join(xs3, "sym_rel.txt"))
           and os.readlink(os.path.join(xs3, "sym_rel.txt")) == "real.txt"
           and os.path.islink(os.path.join(xs3, "sym_dangling.txt"))
           and st_real.st_ino == st_hard.st_ino and st_real.st_nlink == 2
           and open(os.path.join(xs3, "hard_copy.txt"), "rb").read() == b"real content",
           f"rc={rc_xs3} err={err_xs3!r} ino={st_real.st_ino}/{st_hard.st_ino}")

        # Overwrite existing file/symlink without -k
        open(os.path.join(xs3, "real.txt"), "wb").write(b"stale")
        ok("7h_overwrite_existing_without_k",
           run_cmd([EXE, "-C", xs3, "-xf", al_st])[0] == 0
           and open(os.path.join(xs3, "real.txt"), "rb").read() == b"real content")

        # ==================================================================
        # 8. Append (-r / --append) & Update (-u / --update)
        # ==================================================================
        sd1 = os.path.join(tmp, "sd1"); os.makedirs(sd1)
        sd2 = os.path.join(tmp, "sd2"); os.makedirs(sd2)
        open(os.path.join(sd1, "f1.txt"), "wb").write(b"v1")
        open(os.path.join(sd1, "f2.txt"), "wb").write(b"two")
        open(os.path.join(sd2, "f3.txt"), "wb").write(b"three")

        # -r on ultratar archive
        ar1 = os.path.join(tmp, "app1.tar")
        run_cmd([EXE, "-cf", ar1, "-C", sd1, "f1.txt"])
        ok("8a_append_u_archive", run_cmd([EXE, "-rf", ar1, "-C", sd2, "f3.txt"])[0] == 0)
        ok("8b_append_bsdtar_list", run_cmd([TAR, "-tf", ar1])[1] == b"f1.txt\nf3.txt\n")
        xr1 = os.path.join(tmp, "xr1"); os.makedirs(xr1)
        ok("8c_append_bsdtar_extract",
           run_cmd([TAR, "-C", xr1, "-xf", ar1])[0] == 0
           and open(os.path.join(xr1, "f1.txt"), "rb").read() == b"v1"
           and open(os.path.join(xr1, "f3.txt"), "rb").read() == b"three")

        # --append on bsdtar-created archive
        ar2 = os.path.join(tmp, "app2.tar")
        subprocess.run([TAR, "-cf", ar2, "-C", sd1, "f1.txt"], check=True, env=env_clean)
        ok("8d_append_bsdtar_archive", run_cmd([EXE, "--append", f"--file={ar2}", "-C", sd1, "f2.txt"])[0] == 0)
        ok("8e_append_bsdtar_archive_list", run_cmd([TAR, "-tf", ar2])[1] == b"f1.txt\nf2.txt\n")

        # -r on non-existent file creates it
        ar_new = os.path.join(tmp, "app_new.tar")
        ok("8f_append_creates_new",
           run_cmd([EXE, "-rf", ar_new, "-C", sd1, "f1.txt"])[0] == 0
           and run_cmd([TAR, "-tf", ar_new])[1] == b"f1.txt\n")

        # -r on gzipped archive or with -z rejected
        ok("8g_append_gzip_flag_rejected", run_cmd([EXE, "-rzf", ar1, "-C", sd1, "f2.txt"])[0] != 0)
        ok("8h_append_gzip_file_rejected", run_cmd([EXE, "-rf", ab_ugz, "-C", sd1, "f2.txt"])[0] != 0)

        # -u update: skips unchanged, adds new, updates modified newer file!
        au = os.path.join(tmp, "upd.tar")
        subprocess.run([TAR, "-cf", au, "-C", sd1, "f1.txt"], check=True, env=env_clean)
        ok("8i_update_skips_unchanged",
           run_cmd([EXE, "-uf", au, "-C", sd1, "f1.txt"])[0] == 0
           and run_cmd([TAR, "-tf", au])[1] == b"f1.txt\n")
        ok("8j_update_adds_new",
           run_cmd([EXE, "--update", "-f", au, "-C", sd1, "f1.txt", "f2.txt"])[0] == 0
           and run_cmd([TAR, "-tf", au])[1] == b"f1.txt\nf2.txt\n")
        # Modify f1.txt with newer mtime (+20s)
        f1p = os.path.join(sd1, "f1.txt")
        st1 = os.stat(f1p)
        open(f1p, "wb").write(b"v2_updated")
        os.utime(f1p, (st1.st_atime, st1.st_mtime + 20))
        ok("8k_update_appends_newer",
           run_cmd([EXE, "-uf", au, "-C", sd1, "f1.txt"])[0] == 0
           and run_cmd([TAR, "-tf", au])[1] == b"f1.txt\nf2.txt\nf1.txt\n")
        # Second -u skips it now that archive has the newer mtime!
        ok("8l_update_second_run_skips",
           run_cmd([EXE, "-uf", au, "-C", sd1, "f1.txt"])[0] == 0
           and run_cmd([TAR, "-tf", au])[1] == b"f1.txt\nf2.txt\nf1.txt\n")
        xu1 = os.path.join(tmp, "xu1"); os.makedirs(xu1)
        ok("8m_update_extract_latest",
           run_cmd([EXE, "-C", xu1, "-xf", au])[0] == 0
           and open(os.path.join(xu1, "f1.txt"), "rb").read() == b"v2_updated")

        # ==================================================================
        # 9. Multi -C, --strip-components, -O (--to-stdout), -k (--keep-old-files)
        # ==================================================================
        amc_u = os.path.join(tmp, "multic_u.tar")
        amc_t = os.path.join(tmp, "multic_t.tar")
        ok("9a_multi_C_create",
           run_cmd([EXE, "-cf", amc_u, "-C", sd1, "f1.txt", "-C", sd2, "f3.txt", "--directory", s1, "hello.txt"])[0] == 0)
        subprocess.run([TAR, "-cf", amc_t, "-C", sd1, "f1.txt", "-C", sd2, "f3.txt", "-C", s1, "hello.txt"],
                       check=True, env=env_clean)
        ok("9b_multi_C_list_parity", run_cmd([EXE, "-tf", amc_u])[1] == run_cmd([TAR, "-tf", amc_t])[1])
        xmc = os.path.join(tmp, "xmc"); os.makedirs(xmc)
        ok("9c_multi_C_extract",
           run_cmd([TAR, "--directory=" + xmc, "-xf", amc_u])[0] == 0
           and open(os.path.join(xmc, "f1.txt"), "rb").read() == b"v2_updated"
           and open(os.path.join(xmc, "f3.txt"), "rb").read() == b"three"
           and open(os.path.join(xmc, "hello.txt"), "rb").read() == b"Hello from ultratar!\n")

        # -C nonexistent on -x fails cleanly
        ok("9d_C_nonexistent_x_errors", run_cmd([EXE, "-xf", amc_u, "-C", os.path.join(tmp, "no_such_dir")])[0] != 0)

        # --strip-components=1, 2, 3 (and parity vs bsdtar!)
        for nstrip in (1, 2, 3):
            xsu = os.path.join(tmp, f"xstrip_u_{nstrip}"); os.makedirs(xsu)
            xsb = os.path.join(tmp, f"xstrip_b_{nstrip}"); os.makedirs(xsb)
            flag = [f"--strip-components={nstrip}"] if nstrip % 2 == 1 else ["--strip-components", str(nstrip)]
            rc_u, _, err_u = run_cmd([EXE, "-xf", at_t, "-C", xsu] + flag)
            rc_b, _, _ = run_cmd([TAR, "-xf", at_t, "-C", xsb] + flag)
            ok(f"9e_strip_{nstrip}_parity",
               rc_u == 0 and rc_b == 0 and collect_tree(xsu) == collect_tree(xsb),
               f"rc={rc_u}/{rc_b} err={err_u!r} diff={set(collect_tree(xsu)[0]) ^ set(collect_tree(xsb)[0])}")

        # --strip-components on symlink & hardlink
        s_sh = os.path.join(tmp, "s_sh"); os.makedirs(os.path.join(s_sh, "top/sub"))
        open(os.path.join(s_sh, "top/sub/orig.txt"), "wb").write(b"orig!")
        os.symlink("orig.txt", os.path.join(s_sh, "top/sub/s.txt"))
        os.link(os.path.join(s_sh, "top/sub/orig.txt"), os.path.join(s_sh, "top/sub/h.txt"))
        ash = os.path.join(tmp, "sh.tar")
        subprocess.run([TAR, "-cf", ash, "-C", s_sh, "top"], check=True, env=env_clean)
        xsh = os.path.join(tmp, "xsh"); os.makedirs(xsh)
        ok("9f_strip_sym_and_hardlink",
           run_cmd([EXE, "-xf", ash, "-C", xsh, "--strip-components=2"])[0] == 0
           and os.readlink(os.path.join(xsh, "s.txt")) == "orig.txt"
           and os.lstat(os.path.join(xsh, "orig.txt")).st_ino == os.lstat(os.path.join(xsh, "h.txt")).st_ino)
        ok("9g_strip_invalid_rejected", run_cmd([EXE, "-xf", ash, "--strip-components=-1"])[0] != 0)
        ok("9h_strip_nonnum_rejected", run_cmd([EXE, "-xf", ash, "--strip-components=abc"])[0] != 0)

        # -O / --to-stdout
        rc_o1, out_o1, err_o1 = run_cmd([EXE, "-xOf", amc_u, "f1.txt", "hello.txt"])
        rc_ob, out_ob, _ = run_cmd([TAR, "-xOf", amc_u, "f1.txt", "hello.txt"])
        ok("9i_to_stdout_parity", rc_o1 == 0 and out_o1 == out_ob and err_o1 == b"")
        rc_o2, out_o2, err_o2 = run_cmd([EXE, "-x", "--to-stdout", "-v", "-f", amc_u, "f3.txt"])
        ok("9j_to_stdout_verbose_stderr", rc_o2 == 0 and out_o2 == b"three" and b"x f3.txt" in err_o2)
        rc_o3, out_o3, _ = run_cmd([EXE, "-xOz", "-f", ab_ugz, "one.bin"])
        ok("9k_to_stdout_gzip", rc_o3 == 0 and out_o3 == b"X")

        # -k / --keep-old-files
        xk = os.path.join(tmp, "xk"); os.makedirs(xk)
        open(os.path.join(xk, "f1.txt"), "wb").write(b"DO_NOT_OVERWRITE")
        rc_k1, _, _ = run_cmd([EXE, "-xkf", amc_u, "-C", xk])
        ok("9l_keep_old_preserves_existing_and_extracts_new",
           rc_k1 == 0
           and open(os.path.join(xk, "f1.txt"), "rb").read() == b"DO_NOT_OVERWRITE"
           and open(os.path.join(xk, "f3.txt"), "rb").read() == b"three"
           and open(os.path.join(xk, "hello.txt"), "rb").read() == b"Hello from ultratar!\n")
        os.symlink("keep_me", os.path.join(xk, "sym_rel.txt"))
        ok("9m_keep_old_preserves_symlink",
           run_cmd([EXE, "--extract", "--keep-old-files", "-f", al_st, "-C", xk, "sym_rel.txt"])[0] == 0
           and os.readlink(os.path.join(xk, "sym_rel.txt")) == "keep_me")

        # ==================================================================
        # 10. --exclude (std/glob), -T/--files-from, -n/--no-recursion, -P/--absolute-names
        # ==================================================================
        # --exclude on -c, -t, -x (comparing set of paths against /usr/bin/tar!)
        for label, pats in [
            ("10a_excl_ext", ["*.bin"]),
            ("10b_excl_dir", ["d2"]),
            ("10c_excl_multi", ["*.bin", "emptydir", "*spaces*"]),
            ("10d_excl_subpath", ["d1/b.txt"]),
            ("10e_excl_qmark", ["?.txt"]),
        ]:
            ex_args = []
            for p in pats:
                ex_args += ["--exclude", p]
            a_eu = os.path.join(tmp, f"{label}_u.tar")
            a_et = os.path.join(tmp, f"{label}_t.tar")
            rc_eu, _, err_eu = run_cmd([EXE, "-cf", a_eu] + ex_args + ["-C", stree, "root"])
            subprocess.run([TAR, "-cf", a_et] + ex_args + ["-C", stree, "root"], check=True, env=env_clean)
            set_u = set(run_cmd([TAR, "-tf", a_eu])[1].decode().splitlines())
            set_t = set(run_cmd([TAR, "-tf", a_et])[1].decode().splitlines())
            ok(f"{label}_create_parity", rc_eu == 0 and set_u == set_t, f"diff={set_u ^ set_t} err={err_eu!r}")

            # Also check --exclude on -t
            lt_u = run_cmd([EXE, "-tf", at_t] + ex_args)[1]
            lt_b = run_cmd([TAR, "-tf", at_t] + ex_args)[1]
            ok(f"{label}_list_parity", lt_u == lt_b, f"u={lt_u!r} b={lt_b!r}")

        # --exclude=PAT on -x
        xex = os.path.join(tmp, "xex"); os.makedirs(xex)
        ok("10f_exclude_on_extract",
           run_cmd([EXE, "-xf", at_t, "-C", xex, "--exclude=*.bin", "--exclude=d2"])[0] == 0
           and os.path.exists(os.path.join(xex, "root/a.txt"))
           and not os.path.exists(os.path.join(xex, "root/d1/d2")))

        # -T / --files-from (file, stdin, CRLF, blank lines, filter on -t/-x, missing file)
        tlist = os.path.join(tmp, "tlist.txt")
        open(tlist, "wb").write(b"root/a.txt\r\n\nroot/d1/b.txt\n")
        a_tf = os.path.join(tmp, "from_t.tar")
        ok("10g_T_file_create",
           run_cmd([EXE, "-cf", a_tf, "-C", stree, "-T", tlist])[0] == 0
           and run_cmd([TAR, "-tf", a_tf])[1] == b"root/a.txt\nroot/d1/b.txt\n")
        a_ts = os.path.join(tmp, "from_t_stdin.tar")
        ok("10h_T_stdin_create",
           run_cmd([EXE, "-cf", a_ts, "-C", stree, "--files-from=-"], inp=b"root/a.txt\n")[0] == 0
           and run_cmd([TAR, "-tf", a_ts])[1] == b"root/a.txt\n")
        ok("10i_T_on_list_filter",
           run_cmd([EXE, "-tf", at_t, f"--files-from={tlist}"])[1] == b"root/a.txt\nroot/d1/b.txt\n")
        ok("10j_T_missing_errors", run_cmd([EXE, "-cf", a_ts, "-T", os.path.join(tmp, "nope.txt")])[0] != 0)

        # -n / --no-recursion
        a_nr_u = os.path.join(tmp, "nr_u.tar")
        a_nr_t = os.path.join(tmp, "nr_t.tar")
        ok("10k_no_recursion_short",
           run_cmd([EXE, "-cnf", a_nr_u, "-C", stree, "root"])[0] == 0
           and run_cmd([TAR, "-cnf", a_nr_t, "-C", stree, "root"], env=env_clean)[0] == 0
           and run_cmd([TAR, "-tf", a_nr_u])[1] == run_cmd([TAR, "-tf", a_nr_t])[1] == b"root/\n")
        a_nr_l = os.path.join(tmp, "nr_l.tar")
        ok("10l_no_recursion_long",
           run_cmd([EXE, "-cf", a_nr_l, "--no-recursion", "-C", stree, "root"])[0] == 0
           and run_cmd([TAR, "-tf", a_nr_l])[1] == b"root/\n")

        # -P / --absolute-names (create & extract, vs stripping leading '/' without -P)
        abs_src = os.path.join(s1, "hello.txt")
        a_nop = os.path.join(tmp, "nop.tar")
        a_yesp = os.path.join(tmp, "yesp.tar")
        rc_np, _, err_np = run_cmd([EXE, "-cf", a_nop, abs_src])
        ok("10m_create_abs_no_P_strips",
           rc_np == 0 and b"Removing leading '/'" in err_np
           and run_cmd([TAR, "-tf", a_nop])[1] == (abs_src.lstrip("/") + "\n").encode())
        rc_yp, _, err_yp = run_cmd([EXE, "-cPf", a_yesp, abs_src])
        ok("10n_create_abs_with_P_keeps",
           rc_yp == 0 and err_yp == b""
           and run_cmd([TAR, "-tf", a_yesp])[1] == (abs_src + "\n").encode())

        # Extract archive with leading '/' WITHOUT -P -> strips safely into target dir!
        abs_probe = os.path.join(tmp, "abs_dest_probe.txt")
        a_abs_x = os.path.join(tmp, "abs_x.tar")
        open(a_abs_x, "wb").write(make_tar_bytes([
            (make_raw_header(abs_probe.encode(), 4), b"SAFE"),
        ]))
        x_nop = os.path.join(tmp, "x_nop"); os.makedirs(x_nop)
        rc_xnp, _, err_xnp = run_cmd([EXE, "-xf", a_abs_x, "-C", x_nop])
        ok("10o_extract_abs_no_P_strips_safely",
           rc_xnp == 0 and not os.path.exists(abs_probe)
           and b"Removing leading '/'" in err_xnp
           and open(os.path.join(x_nop, abs_probe.lstrip("/")), "rb").read() == b"SAFE")
        # Extract WITH -P -> writes directly to abs_probe!
        rc_xyp, _, _ = run_cmd([EXE, "-xPf", a_abs_x])
        ok("10p_extract_abs_with_P_writes_abs",
           rc_xyp == 0 and open(abs_probe, "rb").read() == b"SAFE")

        # ==================================================================
        # 11. Selective list/extract, missing-member errors, BSD old flags, stdio, verbose
        # ==================================================================
        # Selective hit
        ok("11a_selective_list_files", run_cmd([EXE, "-tf", ab_t, "one.bin", "b512.bin"])[:2] == (0, b"b512.bin\none.bin\n"))
        rc_sel_d, out_sel_d, _ = run_cmd([EXE, "-tf", at_t, "root/d1/d2"])
        lines_sd = set(out_sel_d.decode().splitlines())
        ok("11b_selective_list_dir",
           rc_sel_d == 0 and "root/d1/d2/" in lines_sd and "root/d1/d2/c.bin" in lines_sd
           and "root/d1/d2/d3/d4/deep.txt" in lines_sd and "root/a.txt" not in lines_sd)
        ok("11c_selective_list_glob",
           set(run_cmd([EXE, "-tf", ab_t, "b51?.bin"])[1].decode().splitlines()) == {"b511.bin", "b512.bin", "b513.bin"})
        xsel = os.path.join(tmp, "xsel"); os.makedirs(xsel)
        rc_sx, _, err_sx = run_cmd([EXE, f"-C{xsel}", "-xvf", ab_t, "one.bin", "all256.bin"])
        ok("11d_selective_extract",
           rc_sx == 0 and sorted(os.listdir(xsel)) == ["all256.bin", "one.bin"]
           and b"x all256.bin" in err_sx)

        # Missing member error (exit 1, still outputs/extracts found members!)
        rc_m1, out_m1, err_m1 = run_cmd([EXE, "-tf", ab_t, "one.bin", "MISSING_FILE"])
        ok("11e_missing_member_list_exits_1",
           rc_m1 == 1 and out_m1 == b"one.bin\n" and b"Not found in archive" in err_m1,
           f"rc={rc_m1} out={out_m1!r} err={err_m1!r}")
        xm2 = os.path.join(tmp, "xm2"); os.makedirs(xm2)
        rc_m2, _, err_m2 = run_cmd([EXE, "-xf", ab_t, "-C", xm2, "one.bin", "MISSING_FILE"])
        ok("11f_missing_member_extract_exits_1",
           rc_m2 == 1 and os.listdir(xm2) == ["one.bin"] and b"Not found in archive" in err_m2)

        # Classic BSD old-style non-hyphen first argument!
        a_bsd = os.path.join(tmp, "bsd.tar")
        a_bsd_gz = os.path.join(tmp, "bsd.tgz")
        ok("11g_bsd_cf", run_cmd([EXE, "cf", a_bsd, "-C", s1, "hello.txt"])[0] == 0)
        ok("11h_bsd_tf", run_cmd([EXE, "tf", a_bsd])[:2] == (0, b"hello.txt\n"))
        rc_btv, out_btv, _ = run_cmd([EXE, "tvf", a_bsd])
        ok("11i_bsd_tvf", rc_btv == 0 and b"-rw-r--r--" in out_btv and b"hello.txt" in out_btv and b"Jan  1 00:00" in out_btv)
        xbsd = os.path.join(tmp, "xbsd"); os.makedirs(xbsd)
        ok("11j_bsd_xvfC",
           run_cmd([EXE, "xvfC", a_bsd, xbsd])[0] == 0
           and open(os.path.join(xbsd, "hello.txt"), "rb").read() == b"Hello from ultratar!\n")
        ok("11k_bsd_czfC", run_cmd([EXE, "czfC", a_bsd_gz, s1, "hello.txt"])[0] == 0)
        xbsd2 = os.path.join(tmp, "xbsd2"); os.makedirs(xbsd2)
        ok("11l_bsd_xzf",
           run_cmd([EXE, "xzf", a_bsd_gz, "-C", xbsd2])[0] == 0
           and open(os.path.join(xbsd2, "hello.txt"), "rb").read() == b"Hello from ultratar!\n")
        ok("11m_bsd_rf",
           run_cmd([EXE, "rf", a_bsd, "-C", sd2, "f3.txt"])[0] == 0
           and run_cmd([EXE, "tf", a_bsd])[1] == b"hello.txt\nf3.txt\n")
        ok("11n_bsd_xOf", run_cmd([EXE, "xOf", a_bsd, "f3.txt"])[:2] == (0, b"three"))

        # Stdio pipelines (-f - and omitted -f) & -cvf - stderr isolation
        rc_cv, cv_stream, cv_err = run_cmd([EXE, "-C", s1, "-cvf", "-", "hello.txt"])
        ok("11o_cvf_stdout_clean_stderr_verbose",
           rc_cv == 0 and run_cmd([TAR, "-tf", "-"], inp=cv_stream)[1] == b"hello.txt\n"
           and b"a hello.txt\n" == cv_err)
        ok("11p_default_stdio_no_f",
           run_cmd([EXE, "-t"], inp=cv_stream)[:2] == (0, b"hello.txt\n"))
        adot = os.path.join(tmp, "dot.tar")
        xdot = os.path.join(tmp, "xdot"); os.makedirs(xdot)
        ok("11q_chdir_dot_roundtrip",
           run_cmd([EXE, "-C", sb, "-cf", adot, "."])[0] == 0
           and run_cmd([EXE, "-C", xdot, "-xf", adot])[0] == 0
           and collect_tree(xdot)[0] == boundary_files)

        # Compatibility flags: --version, --help, -p, -m, -o, --no-same-owner, --
        ok("11r_version_and_help",
           run_cmd([EXE, "--version"])[0] == 0 and b"ultratar" in run_cmd([EXE, "--version"])[1]
           and run_cmd([EXE, "--help"])[0] == 0)
        xpm = os.path.join(tmp, "xpm"); os.makedirs(xpm)
        ok("11s_compat_flags_pm_nosameowner",
           run_cmd([EXE, "-xzpmof", ab_ugz, "--no-same-owner", "-C", xpm])[0] == 0
           and collect_tree(xpm)[0] == boundary_files)

        # ==================================================================
        # 12. Security (Zip-slip, Symlink-traversal, Hardlink-escape) & Errors
        # ==================================================================
        evil_base = os.path.join(tmp, "sandbox")
        evil_in = os.path.join(evil_base, "inner")
        os.makedirs(evil_in)
        for label, bad_path, tflag, payload, check_path in [
            ("12a_zipslip_dotdot", b"../evil_escape.txt", b"0", b"EVIL", os.path.join(evil_base, "evil_escape.txt")),
            ("12b_zipslip_nested_dotdot", b"a/../../evil_escape2.txt", b"0", b"EVIL", os.path.join(evil_base, "evil_escape2.txt")),
            ("12c_zipslip_abs_dotdot", b"/../evil_escape3.txt", b"0", b"EVIL", os.path.join(evil_base, "evil_escape3.txt")),
            ("12d_zipslip_dir_dotdot", b"../evil_dir/", b"5", b"", os.path.join(evil_base, "evil_dir")),
        ]:
            tp = os.path.join(tmp, f"{label}.tar")
            open(tp, "wb").write(make_tar_bytes([(make_raw_header(bad_path, len(payload), typeflag=tflag), payload)]))
            rc_ev, _, err_ev = run_cmd([EXE, "-C", evil_in, "-xf", tp])
            ok(label, rc_ev != 0 and not os.path.exists(check_path) and b"unsafe" in err_ev,
               f"rc={rc_ev} exists={os.path.exists(check_path)} err={err_ev!r}")

        # Symlink-directory-traversal attack: symlink `escape -> evil_base`, then `escape/pwned.txt`
        sym_esc_tar = os.path.join(tmp, "sym_esc.tar")
        open(sym_esc_tar, "wb").write(make_tar_bytes([
            (make_raw_header(b"escape", 0, typeflag=b"2", linkname=evil_base.encode()), b""),
            (make_raw_header(b"escape/pwned.txt", 3, typeflag=b"0"), b"PWN"),
        ]))
        rc_se, _, err_se = run_cmd([EXE, "-C", evil_in, "-xf", sym_esc_tar])
        ok("12e_symlink_dir_traversal_blocked",
           rc_se != 0 and not os.path.exists(os.path.join(evil_base, "pwned.txt")) and b"symlink" in err_se,
           f"rc={rc_se} err={err_se!r}")

        # Hardlink target with `..` blocked
        hl_esc_tar = os.path.join(tmp, "hl_esc.tar")
        open(hl_esc_tar, "wb").write(make_tar_bytes([
            (make_raw_header(b"hl_evil", 0, typeflag=b"1", linkname=b"../secret.txt"), b""),
        ]))
        rc_hl, _, err_hl = run_cmd([EXE, "-C", evil_in, "-xf", hl_esc_tar])
        ok("12f_hardlink_dotdot_blocked", rc_hl != 0 and b"unsafe" in err_hl)

        # Empty archives, corrupt checksum, garbage, truncations, CLI errors
        empz = os.path.join(tmp, "empz.tar")
        open(empz, "wb").write(b"\x00" * 1024)
        ok("12g_empty_zero_archives",
           run_cmd([EXE, "-tf", emp_f])[:2] == (0, b"") and run_cmd([EXE, "-tf", empz])[:2] == (0, b""))

        bad_csum = os.path.join(tmp, "bad_csum.tar")
        corrupt = bytearray(raw1); corrupt[0] ^= 0x01
        open(bad_csum, "wb").write(corrupt)
        xbc = os.path.join(tmp, "xbc"); os.makedirs(xbc)
        ok("12h_corrupt_checksum",
           run_cmd([EXE, "-tf", bad_csum])[0] != 0
           and run_cmd([EXE, "-C", xbc, "-xf", bad_csum])[0] != 0
           and os.listdir(xbc) == [])

        garb = os.path.join(tmp, "garb.tar")
        open(garb, "wb").write(b"not a tar archive at all!" * 40)
        ok("12i_garbage_rejected", run_cmd([EXE, "-tf", garb])[0] != 0)

        t1 = os.path.join(tmp, "t1.tar"); open(t1, "wb").write(raw1[:200])
        t2 = os.path.join(tmp, "t2.tar"); open(t2, "wb").write(raw1[:515])
        ok("12j_truncated_header_and_payload",
           run_cmd([EXE, "-tf", t1])[0] != 0 and run_cmd([EXE, "-tf", t2])[0] != 0)

        for idx, (lbl, bad_args) in enumerate([
            ("12k_cli_no_args", []),
            ("12l_cli_conflict_cx", ["-cx", "-f", a1]),
            ("12m_cli_conflict_ru", ["-ru", "-f", a1]),
            ("12n_cli_missing_f", ["-cf"]),
            ("12o_cli_missing_C", ["-xf", a1, "-C"]),
            ("12p_cli_unknown_short", ["-Z", "-f", a1]),
            ("12q_cli_unknown_long", ["--bogus-flag", "-tf", a1]),
            ("12r_io_missing_input", ["-cf", os.path.join(tmp, "m.tar"), os.path.join(tmp, "no_such_file")]),
            ("12s_io_missing_archive", ["-tf", os.path.join(tmp, "no_such_arc.tar")]),
            ("12t_create_no_operands", ["-cf", os.path.join(tmp, "empty_op.tar")]),
        ]):
            ok(lbl, run_cmd([EXE] + bad_args)[0] != 0)

        # Extra differential sweep across 40 randomized files (names, sizes, subdirs) both plain & gzip!
        srand = os.path.join(tmp, "srand")
        os.makedirs(srand)
        rand_files = {}
        for i in range(40):
            sub = f"g{i % 5}/d{i % 7}"
            fn = f"{sub}/item_{i:02d}.bin"
            full = os.path.join(srand, fn)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            data = bytes(rng.getrandbits(8) for _ in range((i * 197) % 2300))
            open(full, "wb").write(data)
            rand_files[fn] = data
        arand_u = os.path.join(tmp, "rand_u.tar.gz")
        arand_t = os.path.join(tmp, "rand_t.tar.gz")
        ok("13a_rand40_u_czf", run_cmd([EXE, "-C", srand, "-czf", arand_u, "."])[0] == 0)
        subprocess.run([TAR, "-C", srand, "-czf", arand_t, "."], check=True, env=env_clean)
        xru = os.path.join(tmp, "xru"); os.makedirs(xru)
        xrt = os.path.join(tmp, "xrt"); os.makedirs(xrt)
        ok("13b_rand40_u_to_bsdtar", run_cmd([TAR, "-C", xrt, "-xzf", arand_u])[0] == 0 and collect_tree(xrt)[0] == rand_files)
        ok("13c_rand40_bsdtar_to_u", run_cmd([EXE, "-C", xru, "-xf", arand_t])[0] == 0 and collect_tree(xru)[0] == rand_files)
        # Verify every single one of the 40 files via -xOf selective extraction!
        for i in range(40):
            sub = f"g{i % 5}/d{i % 7}"
            fn = f"./{sub}/item_{i:02d}.bin"
            rc_f, out_f, _ = run_cmd([EXE, "-xOf", arand_t, fn])
            ok(f"13d_rand_select_{i:02d}", rc_f == 0 and out_f == rand_files[f"{sub}/item_{i:02d}.bin"])

        print(f"Tests: {passed} passed, {failed} failed (total {passed + failed})")
        if failed > 0:
            sys.exit(1)

        # ==================================================================
        # 14. Head-to-head Benchmark: 1,000-file nested tree (plain & gzip, 5-run median)
        # ==================================================================
        bsrc = os.path.join(tmp, "bench_nested")
        os.makedirs(bsrc)
        nfiles = 1000
        chunk = (b"UltraLang POSIX USTAR+PAX+GZIP benchmark line 0123456789ABCDEF!\n" * 100)
        total_bytes = 0
        for i in range(nfiles):
            dpath = os.path.join(bsrc, f"pkg_{i // 100:02d}", f"mod_{(i // 20) % 5:02d}")
            os.makedirs(dpath, exist_ok=True)
            sz = 4600 + ((i * 137) % 1024)
            open(os.path.join(dpath, f"file_{i:04d}.dat"), "wb").write(chunk[:sz])
            total_bytes += sz

        barc_u = os.path.join(tmp, "bench_u.tar")
        barc_t = os.path.join(tmp, "bench_t.tar")
        barc_ugz = os.path.join(tmp, "bench_u.tar.gz")
        barc_tgz = os.path.join(tmp, "bench_t.tar.gz")

        subprocess.run([EXE, "-C", bsrc, "-cf", barc_u, "."], check=True)
        subprocess.run([TAR, "-C", bsrc, "-cf", barc_t, "."], check=True, env=env_clean)
        subprocess.run([EXE, "-C", bsrc, "-czf", barc_ugz, "."], check=True)
        subprocess.run([TAR, "-C", bsrc, "-czf", barc_tgz, "."], check=True, env=env_clean)

        # Verify 100% parity on the 1,000-file nested corpus (plain & gzip)!
        assert run_cmd([EXE, "-tf", barc_t])[1] == run_cmd([TAR, "-tf", barc_t])[1], "plain list parity failed"
        assert run_cmd([EXE, "-tzf", barc_tgz])[1] == run_cmd([TAR, "-tzf", barc_tgz])[1], "gzip list parity failed"
        orig_f, orig_d, _ = collect_tree(bsrc)
        for lbl, cmd in [
            ("u_plain_to_bsdtar", [TAR, "-xf", barc_u]),
            ("bsdtar_plain_to_u", [EXE, "-xf", barc_t]),
            ("u_gz_to_bsdtar", [TAR, "-xzf", barc_ugz]),
            ("bsdtar_gz_to_u", [EXE, "-xzf", barc_tgz]),
        ]:
            bd = os.path.join(tmp, f"bv_{lbl}"); os.makedirs(bd)
            subprocess.run(cmd + ["-C", bd], check=True)
            gf, gd, _ = collect_tree(bd)
            assert gf == orig_f and gd == orig_d, f"bench parity failed: {lbl}"
            shutil.rmtree(bd)

        def bench_runs(fn, trials=5):
            fn()
            times = []
            for _ in range(trials):
                t0 = time.perf_counter()
                fn()
                times.append((time.perf_counter() - t0) * 1000.0)
            return statistics.median(times)

        def bench_extract(cmd_fn, trials=5):
            d = os.path.join(tmp, "bx_warm"); os.makedirs(d, exist_ok=True)
            cmd_fn(d); shutil.rmtree(d)
            times = []
            for k in range(trials):
                d = os.path.join(tmp, f"bx_run_{k}"); os.makedirs(d)
                t0 = time.perf_counter()
                cmd_fn(d)
                times.append((time.perf_counter() - t0) * 1000.0)
                shutil.rmtree(d)
            return statistics.median(times)

        t_cu = bench_runs(lambda: subprocess.run([EXE, "-C", bsrc, "-cf", barc_u, "."], check=True))
        t_ct = bench_runs(lambda: subprocess.run([TAR, "-C", bsrc, "-cf", barc_t, "."], check=True, env=env_clean))
        t_lu = bench_runs(lambda: subprocess.run([EXE, "-tf", barc_u], check=True, stdout=subprocess.DEVNULL))
        t_lt = bench_runs(lambda: subprocess.run([TAR, "-tf", barc_u], check=True, stdout=subprocess.DEVNULL))
        t_xu = bench_extract(lambda d: subprocess.run([EXE, "-C", d, "-xf", barc_u], check=True))
        t_xt = bench_extract(lambda d: subprocess.run([TAR, "-C", d, "-xf", barc_u], check=True))

        t_czu = bench_runs(lambda: subprocess.run([EXE, "-C", bsrc, "-czf", barc_ugz, "."], check=True))
        t_czt = bench_runs(lambda: subprocess.run([TAR, "-C", bsrc, "-czf", barc_tgz, "."], check=True, env=env_clean))
        t_tzu = bench_runs(lambda: subprocess.run([EXE, "-tzf", barc_ugz], check=True, stdout=subprocess.DEVNULL))
        t_tzt = bench_runs(lambda: subprocess.run([TAR, "-tzf", barc_ugz], check=True, stdout=subprocess.DEVNULL))
        t_xzu = bench_extract(lambda d: subprocess.run([EXE, "-C", d, "-xzf", barc_ugz], check=True))
        t_xzt = bench_extract(lambda d: subprocess.run([TAR, "-C", d, "-xzf", barc_ugz], check=True))

        mb = total_bytes / (1024 * 1024)
        print(f"\n=== Benchmark: {nfiles}-file nested tree ({mb:.2f} MB), median of 5 runs (100% parity verified) ===")
        print(f"{'Operation':<16} {'ultratar (ms)':>14} {'/usr/bin/tar (ms)':>18} {'Speedup':>10}")
        print("-" * 62)
        for op, tu, tt in [
            ("create (-cf)", t_cu, t_ct),
            ("list (-tf)", t_lu, t_lt),
            ("extract (-xf)", t_xu, t_xt),
            ("create (-czf)", t_czu, t_czt),
            ("list (-tzf)", t_tzu, t_tzt),
            ("extract (-xzf)", t_xzu, t_xzt),
        ]:
            print(f"{op:<16} {tu:>14.2f} {tt:>18.2f} {tt / tu:>9.2f}x")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
