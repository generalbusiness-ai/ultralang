#!/usr/bin/env python3
"""End-to-end test suite (>=40 tests) & 1,000-file benchmark vs git for `examples/ultragit`."""

import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import time


def run(cmd, cwd, check=False, text=True):
    return subprocess.run(
        cmd,
        cwd=cwd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=text,
        check=check,
    )


def git_blob_sha256(data: bytes) -> str:
    hdr = f"blob {len(data)}\0".encode("ascii")
    return hashlib.sha256(hdr + data).hexdigest()


class UltraGitTester:
    def __init__(self, bin_path: str):
        self.bin = os.path.abspath(bin_path)
        self.passed = 0
        self.failed = 0

    def ug(self, cwd, *args, text=True):
        return run([self.bin, *args], cwd=cwd, text=text)

    def run_test(self, name, fn):
        td = tempfile.mkdtemp(prefix=f"ultragit_{name}_")
        try:
            fn(td)
            self.passed += 1
            print(f"  PASS  {name}")
        except Exception as e:
            self.failed += 1
            print(f"  FAIL  {name}: {e}")
            raise
        finally:
            shutil.rmtree(td, ignore_errors=True)

    # ---- Tests ----

    def test_01_init_default_and_idempotent(self, td):
        r = self.ug(td, "init")
        assert r.returncode == 0, r.stderr
        assert "Initialized empty ultragit repository" in r.stdout
        assert os.path.isdir(os.path.join(td, ".ultragit", "objects"))
        assert os.path.isdir(os.path.join(td, ".ultragit", "refs", "heads"))
        assert os.path.isdir(os.path.join(td, ".ultragit", "refs", "tags"))
        with open(os.path.join(td, ".ultragit", "HEAD"), "r") as f:
            assert f.read() == "ref: refs/heads/main\n"
        # Idempotent re-init preserves HEAD & existing content
        r2 = self.ug(td, "init")
        assert r2.returncode == 0, r2.stderr
        assert "Reinitialized existing ultragit repository" in r2.stdout
        with open(os.path.join(td, ".ultragit", "HEAD"), "r") as f:
            assert f.read() == "ref: refs/heads/main\n"

    def test_02_init_custom_dir(self, td):
        sub = os.path.join(td, "nested", "myrepo")
        r = self.ug(td, "init", "nested/myrepo")
        assert r.returncode == 0, r.stderr
        assert os.path.isfile(os.path.join(sub, ".ultragit", "HEAD"))
        r2 = self.ug(sub, "status")
        assert r2.returncode == 0, r2.stderr
        assert "On branch main" in r2.stdout

    def test_03_outside_repo_errors(self, td):
        for cmd in [("status",), ("log",), ("branch",), ("fsck",), ("rev-parse", "HEAD")]:
            r = self.ug(td, *cmd)
            assert r.returncode != 0, f"{cmd} should fail outside repo"
            assert "not an ultragit repository" in r.stderr

    def test_04_hash_object_exact_sha256_no_write(self, td):
        for fname, data in [
            ("empty.bin", b""),
            ("hello.txt", b"hello ultragit\n"),
            ("bin.dat", bytes(range(256)) + b"\x00\xff\x00"),
        ]:
            p = os.path.join(td, fname)
            with open(p, "wb") as f:
                f.write(data)
            r = self.ug(td, "hash-object", fname)
            assert r.returncode == 0, r.stderr
            got = r.stdout.strip()
            exp = git_blob_sha256(data)
            assert got == exp, f"{fname}: got {got}, exp {exp}"
        assert not os.path.exists(os.path.join(td, ".ultragit"))

    def test_05_hash_object_write_and_dedup(self, td):
        assert self.ug(td, "init").returncode == 0
        data = b"deduplicated content\n"
        with open(os.path.join(td, "a.txt"), "wb") as f:
            f.write(data)
        with open(os.path.join(td, "b.txt"), "wb") as f:
            f.write(data)
        r1 = self.ug(td, "hash-object", "-w", "a.txt")
        assert r1.returncode == 0, r1.stderr
        oid = r1.stdout.strip()
        assert oid == git_blob_sha256(data)
        obj_path = os.path.join(td, ".ultragit", "objects", oid[:2], oid[2:])
        assert os.path.isfile(obj_path)
        with open(obj_path, "rb") as f:
            raw = f.read()
        assert raw == f"blob {len(data)}\0".encode("ascii") + data
        mtime1 = os.stat(obj_path).st_mtime_ns
        r2 = self.ug(td, "hash-object", "-w", "b.txt")
        assert r2.returncode == 0 and r2.stdout.strip() == oid
        assert os.stat(obj_path).st_mtime_ns == mtime1

    def test_06_cat_file_t_s_p_full_and_prefix(self, td):
        assert self.ug(td, "init").returncode == 0
        data = b"line one\nline two\n"
        with open(os.path.join(td, "f.txt"), "wb") as f:
            f.write(data)
        oid = self.ug(td, "hash-object", "-w", "f.txt").stdout.strip()
        for ref in [oid, oid[:8], oid[:12].upper()]:
            rt = self.ug(td, "cat-file", "-t", ref)
            assert rt.returncode == 0 and rt.stdout.strip() == "blob"
            rs = self.ug(td, "cat-file", "-s", ref)
            assert rs.returncode == 0 and rs.stdout.strip() == str(len(data))
            rp = self.ug(td, "cat-file", "-p", ref, text=False)
            assert rp.returncode == 0 and rp.stdout == data

    def test_07_cat_file_binary_roundtrip(self, td):
        assert self.ug(td, "init").returncode == 0
        payload = bytes([i % 256 for i in range(4096)]) + b"\x00\x00\xfe\xff"
        with open(os.path.join(td, "raw.bin"), "wb") as f:
            f.write(payload)
        oid = self.ug(td, "hash-object", "-w", "raw.bin").stdout.strip()
        rp = self.ug(td, "cat-file", "-p", oid, text=False)
        assert rp.returncode == 0 and rp.stdout == payload

    def test_08_cat_file_invalid_errors(self, td):
        assert self.ug(td, "init").returncode == 0
        for bad in ["00000000", "abc", "zzzzzzzz", "0" * 64]:
            r = self.ug(td, "cat-file", "-t", bad)
            assert r.returncode != 0, f"expected failure for {bad}"

    def test_09_add_single_and_index_format(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "z.txt"), "wb") as f:
            f.write(b"zeta\n")
        with open(os.path.join(td, "a.txt"), "wb") as f:
            f.write(b"alpha\n")
        assert self.ug(td, "add", "z.txt", "a.txt").returncode == 0
        with open(os.path.join(td, ".ultragit", "index"), "r") as f:
            lines = f.read().splitlines()
        assert len(lines) == 2
        assert lines[0] == f"{git_blob_sha256(b'alpha\n')} a.txt"
        assert lines[1] == f"{git_blob_sha256(b'zeta\n')} z.txt"

    def test_10_add_nested_dirs_dot_and_dedup(self, td):
        assert self.ug(td, "init").returncode == 0
        os.makedirs(os.path.join(td, "src", "core"), exist_ok=True)
        os.makedirs(os.path.join(td, "docs"), exist_ok=True)
        same = b"shared header\n"
        with open(os.path.join(td, "src", "core", "a.txt"), "wb") as f:
            f.write(same)
        with open(os.path.join(td, "docs", "copy.txt"), "wb") as f:
            f.write(same)
        with open(os.path.join(td, "README.md"), "wb") as f:
            f.write(b"# hi\n")
        r = self.ug(td, "add", ".")
        assert r.returncode == 0, r.stderr
        with open(os.path.join(td, ".ultragit", "index"), "r") as f:
            lines = f.read().splitlines()
        paths = [ln.split(" ", 1)[1] for ln in lines]
        assert paths == ["README.md", "docs/copy.txt", "src/core/a.txt"]
        assert all(".ultragit" not in p for p in paths)
        # Count object files: should be only 2 unique blobs!
        objs = []
        for root, _, files in os.walk(os.path.join(td, ".ultragit", "objects")):
            objs.extend(files)
        assert len(objs) == 2, f"expected 2 deduplicated blobs, got {len(objs)}"

    def test_11_add_binary_files(self, td):
        assert self.ug(td, "init").returncode == 0
        data = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR" + bytes(range(128))
        with open(os.path.join(td, "img.png"), "wb") as f:
            f.write(data)
        assert self.ug(td, "add", "img.png").returncode == 0
        oid = git_blob_sha256(data)
        rp = self.ug(td, "cat-file", "-p", oid, text=False)
        assert rp.returncode == 0 and rp.stdout == data

    def test_12_add_nonexistent_fails(self, td):
        assert self.ug(td, "init").returncode == 0
        r = self.ug(td, "add", "missing.txt")
        assert r.returncode != 0
        assert "did not match" in r.stderr

    def test_13_add_stages_deletion(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("one\n")
        with open(os.path.join(td, "b.txt"), "w") as f:
            f.write("two\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "init").returncode == 0
        os.remove(os.path.join(td, "b.txt"))
        st1 = self.ug(td, "status").stdout
        assert "Changes not staged for commit:" in st1
        assert "deleted:    b.txt" in st1
        assert self.ug(td, "add", "b.txt").returncode == 0
        st2 = self.ug(td, "status").stdout
        assert "Changes to be committed:" in st2
        assert "deleted:    b.txt" in st2
        assert "Changes not staged for commit:" not in st2

    def test_14_status_all_categories(self, td):
        assert self.ug(td, "init").returncode == 0
        for name, txt in [("keep.txt", "k\n"), ("mod_staged.txt", "v1\n"), ("mod_wt.txt", "w1\n"), ("del_staged.txt", "d1\n"), ("del_wt.txt", "d2\n")]:
            with open(os.path.join(td, name), "w") as f:
                f.write(txt)
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "base").returncode == 0
        assert "nothing to commit, working tree clean" in self.ug(td, "status").stdout

        # Stage new, modified, deleted
        with open(os.path.join(td, "new_staged.txt"), "w") as f:
            f.write("new\n")
        with open(os.path.join(td, "mod_staged.txt"), "w") as f:
            f.write("v2\n")
        os.remove(os.path.join(td, "del_staged.txt"))
        assert self.ug(td, "add", "new_staged.txt", "mod_staged.txt", "del_staged.txt").returncode == 0

        # Unstaged modified, unstaged deleted, untracked
        with open(os.path.join(td, "mod_wt.txt"), "w") as f:
            f.write("w2\n")
        os.remove(os.path.join(td, "del_wt.txt"))
        with open(os.path.join(td, "untracked.txt"), "w") as f:
            f.write("u\n")

        st = self.ug(td, "status").stdout
        assert "On branch main" in st
        assert "new file:   new_staged.txt" in st
        assert "modified:   mod_staged.txt" in st
        assert "deleted:    del_staged.txt" in st
        assert "modified:   mod_wt.txt" in st
        assert "deleted:    del_wt.txt" in st
        assert "Untracked files:\n\tuntracked.txt\n" in st

    def test_15_commit_initial_and_empty_rejected(self, td):
        assert self.ug(td, "init").returncode == 0
        # Reject empty unborn commit
        r0 = self.ug(td, "commit", "-m", "empty")
        assert r0.returncode != 0
        with open(os.path.join(td, "hello.txt"), "w") as f:
            f.write("hello\n")
        assert self.ug(td, "add", "hello.txt").returncode == 0
        r1 = self.ug(td, "commit", "-m", "initial commit")
        assert r1.returncode == 0, r1.stderr
        assert r1.stdout.startswith("[main ")
        assert "] initial commit\n" in r1.stdout

    def test_16_commit_empty_when_unchanged_rejected(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("abc\n")
        assert self.ug(td, "add", "a.txt").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        r2 = self.ug(td, "commit", "-m", "c2 empty")
        assert r2.returncode != 0
        assert "nothing to commit" in r2.stderr

    def test_17_commit_author_and_multi_commit_chain(self, td):
        assert self.ug(td, "init").returncode == 0
        oids = []
        for idx in range(1, 4):
            with open(os.path.join(td, "f.txt"), "w") as f:
                f.write(f"version {idx}\n")
            assert self.ug(td, "add", "f.txt").returncode == 0
            r = self.ug(td, "commit", "-m", f"commit {idx}", "--author", f"User{idx} <u{idx}@dev>")
            assert r.returncode == 0, r.stderr
            oids.append(self.ug(td, "rev-parse", "HEAD").stdout.strip())
        assert len(set(oids)) == 3
        c3 = self.ug(td, "cat-file", "-p", oids[2]).stdout
        assert f"parent {oids[1]}" in c3
        assert "author User3 <u3@dev>" in c3
        c1 = self.ug(td, "cat-file", "-p", oids[0]).stdout
        assert "parent " not in c1

    def test_18_cat_file_tree_and_commit_types(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "x.txt"), "w") as f:
            f.write("xyz\n")
        assert self.ug(td, "add", "x.txt").returncode == 0
        assert self.ug(td, "commit", "-m", "first").returncode == 0
        coid = self.ug(td, "rev-parse", "HEAD").stdout.strip()
        assert self.ug(td, "cat-file", "-t", coid).stdout.strip() == "commit"
        cbody = self.ug(td, "cat-file", "-p", coid).stdout
        toid = [ln.split()[1] for ln in cbody.splitlines() if ln.startswith("tree ")][0]
        assert self.ug(td, "cat-file", "-t", toid).stdout.strip() == "tree"
        tbody = self.ug(td, "cat-file", "-p", toid).stdout
        assert f"100644 blob {git_blob_sha256(b'xyz\n')}\tx.txt" in tbody

    def test_19_commit_missing_message_fails(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("a\n")
        assert self.ug(td, "add", "a.txt").returncode == 0
        assert self.ug(td, "commit").returncode != 0
        assert self.ug(td, "commit", "-m").returncode != 0

    def test_20_log_full_parent_chain(self, td):
        assert self.ug(td, "init").returncode == 0
        for i in range(1, 4):
            with open(os.path.join(td, "v.txt"), "w") as f:
                f.write(f"v{i}\n")
            assert self.ug(td, "add", "v.txt").returncode == 0
            assert self.ug(td, "commit", "-m", f"msg-{i}", "--author", "Leo <leo@dev>").returncode == 0
        out = self.ug(td, "log").stdout
        assert out.count("commit ") == 3
        assert out.index("msg-3") < out.index("msg-2") < out.index("msg-1")
        assert "Author: Leo <leo@dev>" in out
        assert "Date:   " in out

    def test_21_log_oneline_and_limit_n(self, td):
        assert self.ug(td, "init").returncode == 0
        for i in range(1, 5):
            with open(os.path.join(td, "n.txt"), "w") as f:
                f.write(f"{i}\n")
            assert self.ug(td, "add", "n.txt").returncode == 0
            assert self.ug(td, "commit", "-m", f"step {i}").returncode == 0
        r = self.ug(td, "log", "--oneline")
        lines = r.stdout.strip().splitlines()
        assert len(lines) == 4
        assert lines[0].endswith(" step 4")
        assert lines[3].endswith(" step 1")
        r2 = self.ug(td, "log", "-n", "2", "--oneline")
        l2 = r2.stdout.strip().splitlines()
        assert len(l2) == 2 and l2[0].endswith(" step 4") and l2[1].endswith(" step 3")
        r3 = self.ug(td, "log", "-n1", "--oneline")
        assert len(r3.stdout.strip().splitlines()) == 1

    def test_22_log_unborn_fails(self, td):
        assert self.ug(td, "init").returncode == 0
        assert self.ug(td, "log").returncode != 0

    def test_23_diff_working_tree_vs_index(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "code.txt"), "w") as f:
            f.write("line1\nline2\nline3\nline4\n")
        assert self.ug(td, "add", "code.txt").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        assert self.ug(td, "diff").stdout == ""

        with open(os.path.join(td, "code.txt"), "w") as f:
            f.write("line1\nLINE_TWO\nline3\nline4\nline5\n")
        d = self.ug(td, "diff").stdout
        assert "diff --ultragit a/code.txt b/code.txt" in d
        assert "--- a/code.txt" in d
        assert "+++ b/code.txt" in d
        assert "-line2" in d
        assert "+LINE_TWO" in d
        assert "+line5" in d

    def test_24_diff_staged_vs_head(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("old1\nkeep\n")
        with open(os.path.join(td, "del.txt"), "w") as f:
            f.write("bye\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "base").returncode == 0

        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("new1\nkeep\n")
        with open(os.path.join(td, "added.txt"), "w") as f:
            f.write("hello\n")
        os.remove(os.path.join(td, "del.txt"))
        assert self.ug(td, "add", ".").returncode == 0

        d = self.ug(td, "diff", "--staged").stdout
        assert "--- a/a.txt" in d and "-old1" in d and "+new1" in d
        assert "--- /dev/null" in d and "+++ b/added.txt" in d and "+hello" in d
        assert "--- a/del.txt" in d and "+++ /dev/null" in d and "-bye" in d
        # Working tree matches index so plain `diff` is empty
        assert self.ug(td, "diff").stdout == ""

    def test_25_diff_binary_file(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "b.bin"), "wb") as f:
            f.write(b"\x00\x01\x02\x03")
        assert self.ug(td, "add", "b.bin").returncode == 0
        with open(os.path.join(td, "b.bin"), "wb") as f:
            f.write(b"\x00\x01\x02\x04")
        d = self.ug(td, "diff").stdout
        assert "Binary files a/b.bin and b/b.bin differ" in d

    def test_26_branch_list_create_delete(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("a\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        assert self.ug(td, "branch").stdout == "* main\n"
        assert self.ug(td, "branch", "alpha").returncode == 0
        assert self.ug(td, "branch", "feature/ui").returncode == 0
        assert self.ug(td, "branch").stdout == "  alpha\n  feature/ui\n* main\n"
        rdel = self.ug(td, "branch", "-d", "alpha")
        assert rdel.returncode == 0 and "Deleted branch alpha" in rdel.stdout
        assert self.ug(td, "branch").stdout == "  feature/ui\n* main\n"

    def test_27_branch_error_cases(self, td):
        assert self.ug(td, "init").returncode == 0
        # Unborn HEAD cannot branch
        assert self.ug(td, "branch", "x").returncode != 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("a\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        # Cannot delete checked-out branch
        assert self.ug(td, "branch", "-d", "main").returncode != 0
        # Duplicate branch rejected
        assert self.ug(td, "branch", "dev").returncode == 0
        assert self.ug(td, "branch", "dev").returncode != 0
        # Deleting nonexistent branch fails
        assert self.ug(td, "branch", "-d", "nope").returncode != 0

    def test_28_checkout_switches_branches_restores_nested_and_removes_obsolete(self, td):
        assert self.ug(td, "init").returncode == 0
        os.makedirs(os.path.join(td, "pkg", "v1"), exist_ok=True)
        with open(os.path.join(td, "common.txt"), "w") as f:
            f.write("from main\n")
        with open(os.path.join(td, "pkg", "v1", "main_only.txt"), "w") as f:
            f.write("only on main\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "main commit").returncode == 0

        assert self.ug(td, "checkout", "-b", "feature").returncode == 0
        os.remove(os.path.join(td, "pkg", "v1", "main_only.txt"))
        os.makedirs(os.path.join(td, "deep", "sub", "dir"), exist_ok=True)
        with open(os.path.join(td, "deep", "sub", "dir", "feat.txt"), "w") as f:
            f.write("feature file\n")
        with open(os.path.join(td, "common.txt"), "w") as f:
            f.write("from feature\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "feature commit").returncode == 0

        # Switch back to main
        r = self.ug(td, "checkout", "main")
        assert r.returncode == 0, r.stderr
        assert "Switched to branch 'main'" in r.stdout
        assert os.path.isfile(os.path.join(td, "pkg", "v1", "main_only.txt"))
        assert not os.path.exists(os.path.join(td, "deep", "sub", "dir", "feat.txt"))
        assert not os.path.exists(os.path.join(td, "deep"))  # empty dirs pruned!
        with open(os.path.join(td, "common.txt")) as f:
            assert f.read() == "from main\n"
        assert "nothing to commit, working tree clean" in self.ug(td, "status").stdout

        # Switch back to feature
        assert self.ug(td, "checkout", "feature").returncode == 0
        assert not os.path.exists(os.path.join(td, "pkg", "v1", "main_only.txt"))
        assert os.path.isfile(os.path.join(td, "deep", "sub", "dir", "feat.txt"))
        with open(os.path.join(td, "common.txt")) as f:
            assert f.read() == "from feature\n"
        assert "nothing to commit, working tree clean" in self.ug(td, "status").stdout

    def test_29_checkout_dash_b_from_older_commit(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "f.txt"), "w") as f:
            f.write("v1\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "v1").returncode == 0
        c1 = self.ug(td, "rev-parse", "HEAD").stdout.strip()

        with open(os.path.join(td, "f.txt"), "w") as f:
            f.write("v2\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "v2").returncode == 0

        r = self.ug(td, "checkout", "-b", "hotfix", c1[:10])
        assert r.returncode == 0, r.stderr
        assert "Switched to a new branch 'hotfix'" in r.stdout
        with open(os.path.join(td, "f.txt")) as f:
            assert f.read() == "v1\n"
        assert self.ug(td, "rev-parse", "hotfix").stdout.strip() == c1

    def test_30_checkout_dirty_unstaged_refused(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("v1\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "v1").returncode == 0
        assert self.ug(td, "branch", "other").returncode == 0

        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("DIRTY UNCOMMITTED\n")
        r = self.ug(td, "checkout", "other")
        assert r.returncode != 0, "checkout must refuse dirty unstaged tree"
        with open(os.path.join(td, "a.txt")) as f:
            assert f.read() == "DIRTY UNCOMMITTED\n"
        assert "* main" in self.ug(td, "branch").stdout

    def test_31_checkout_dirty_staged_refused(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("v1\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "v1").returncode == 0
        assert self.ug(td, "branch", "other").returncode == 0

        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("STAGED\n")
        assert self.ug(td, "add", "a.txt").returncode == 0
        r = self.ug(td, "checkout", "other")
        assert r.returncode != 0, "checkout must refuse staged uncommitted changes"
        assert "* main" in self.ug(td, "branch").stdout

    def test_32_checkout_untracked_collision_refused(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("a\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        assert self.ug(td, "checkout", "-b", "feat").returncode == 0
        with open(os.path.join(td, "collide.txt"), "w") as f:
            f.write("from feat\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "add collide").returncode == 0
        assert self.ug(td, "checkout", "main").returncode == 0

        with open(os.path.join(td, "collide.txt"), "w") as f:
            f.write("precious untracked\n")
        r = self.ug(td, "checkout", "feat")
        assert r.returncode != 0, "checkout must refuse clobbering untracked file"
        with open(os.path.join(td, "collide.txt")) as f:
            assert f.read() == "precious untracked\n"

    def test_33_checkout_detached_head_oid_and_tag(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "f.txt"), "w") as f:
            f.write("one\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        c1 = self.ug(td, "rev-parse", "HEAD").stdout.strip()
        assert self.ug(td, "tag", "v1").returncode == 0

        with open(os.path.join(td, "f.txt"), "w") as f:
            f.write("two\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c2").returncode == 0

        r = self.ug(td, "checkout", "v1")
        assert r.returncode == 0 and f"HEAD is now at {c1[:12]}" in r.stdout
        assert "HEAD detached at" in self.ug(td, "status").stdout
        with open(os.path.join(td, "f.txt")) as f:
            assert f.read() == "one\n"

        # Commit on detached HEAD, then return to main
        with open(os.path.join(td, "f.txt"), "w") as f:
            f.write("detached edit\n")
        assert self.ug(td, "add", ".").returncode == 0
        rd = self.ug(td, "commit", "-m", "detached commit")
        assert rd.returncode == 0 and "[detached HEAD " in rd.stdout
        assert self.ug(td, "checkout", "main").returncode == 0
        with open(os.path.join(td, "f.txt")) as f:
            assert f.read() == "two\n"

    def test_34_tag_create_list_at_oid_and_delete(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("1\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        c1 = self.ug(td, "rev-parse", "HEAD").stdout.strip()

        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("2\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c2").returncode == 0
        c2 = self.ug(td, "rev-parse", "HEAD").stdout.strip()

        assert self.ug(td, "tag", "v2.0").returncode == 0
        assert self.ug(td, "tag", "v1.0", c1[:10]).returncode == 0
        assert self.ug(td, "tag").stdout == "v1.0\nv2.0\n"
        assert self.ug(td, "rev-parse", "v1.0").stdout.strip() == c1
        assert self.ug(td, "rev-parse", "v2.0").stdout.strip() == c2
        assert self.ug(td, "tag", "v1.0").returncode != 0
        assert self.ug(td, "tag", "-d", "v1.0").returncode == 0
        assert self.ug(td, "tag").stdout == "v2.0\n"

    def test_35_rev_parse_all_forms(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("hello\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        c1 = self.ug(td, "rev-parse", "HEAD").stdout.strip()
        assert len(c1) == 64
        assert self.ug(td, "tag", "rel1").returncode == 0
        for q in ["HEAD", "main", "refs/heads/main", "rel1", "refs/tags/rel1", c1, c1[:8]]:
            r = self.ug(td, "rev-parse", q)
            assert r.returncode == 0 and r.stdout.strip() == c1, f"rev-parse {q}: {r.stdout} {r.stderr}"
        assert self.ug(td, "rev-parse", "nonexistent_ref").returncode != 0

    def test_36_fsck_clean_repo(self, td):
        assert self.ug(td, "init").returncode == 0
        for i in range(5):
            with open(os.path.join(td, f"f{i}.txt"), "w") as f:
                f.write(f"file {i}\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "five files").returncode == 0
        r = self.ug(td, "fsck")
        assert r.returncode == 0, r.stderr
        # 5 blobs + 1 tree + 1 commit = 7 objects
        assert "fsck ok (7 objects verified)" in r.stdout

    def test_37_fsck_detects_1byte_bitflip_blob(self, td):
        assert self.ug(td, "init").returncode == 0
        data = b"integrity critical payload 1234567890\n"
        with open(os.path.join(td, "secret.txt"), "wb") as f:
            f.write(data)
        assert self.ug(td, "add", "secret.txt").returncode == 0
        assert self.ug(td, "commit", "-m", "add secret").returncode == 0
        blob_oid = git_blob_sha256(data)
        obj_path = os.path.join(td, ".ultragit", "objects", blob_oid[:2], blob_oid[2:])
        # Flip 1 single bit in the last byte of the blob object!
        with open(obj_path, "rb") as f:
            raw = bytearray(f.read())
        raw[-2] ^= 0x01
        with open(obj_path, "wb") as f:
            f.write(raw)
        r = self.ug(td, "fsck")
        assert r.returncode != 0, "fsck MUST fail on 1-bit flip in blob"
        assert "sha256 mismatch" in r.stderr
        assert blob_oid in r.stderr

    def test_38_fsck_detects_1byte_bitflip_commit(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("data\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "good commit").returncode == 0
        coid = self.ug(td, "rev-parse", "HEAD").stdout.strip()
        obj_path = os.path.join(td, ".ultragit", "objects", coid[:2], coid[2:])
        with open(obj_path, "rb") as f:
            raw = bytearray(f.read())
        raw[-3] ^= 0x04
        with open(obj_path, "wb") as f:
            f.write(raw)
        r = self.ug(td, "fsck")
        assert r.returncode != 0, "fsck MUST fail on 1-bit flip in commit"
        assert "sha256 mismatch" in r.stderr

    def test_39_fsck_detects_truncated_object(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("some content here\n")
        assert self.ug(td, "add", ".").returncode == 0
        oid = git_blob_sha256(b"some content here\n")
        obj_path = os.path.join(td, ".ultragit", "objects", oid[:2], oid[2:])
        with open(obj_path, "wb") as f:
            f.write(b"blob 999\x00short")
        r = self.ug(td, "fsck")
        assert r.returncode != 0, "fsck MUST fail on truncated object"

    def test_40_atomic_writes_leave_no_tmp_files(self, td):
        assert self.ug(td, "init").returncode == 0
        with open(os.path.join(td, "a.txt"), "w") as f:
            f.write("one\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "c1").returncode == 0
        assert self.ug(td, "branch", "b1").returncode == 0
        assert self.ug(td, "tag", "t1").returncode == 0
        assert self.ug(td, "checkout", "b1").returncode == 0
        for root, _, files in os.walk(os.path.join(td, ".ultragit")):
            for fn in files:
                assert ".tmp." not in fn, f"leftover temp file: {os.path.join(root, fn)}"

    def test_41_filenames_with_spaces(self, td):
        assert self.ug(td, "init").returncode == 0
        os.makedirs(os.path.join(td, "my dir"), exist_ok=True)
        fp = os.path.join(td, "my dir", "hello world.txt")
        with open(fp, "w") as f:
            f.write("line a\n")
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "space file").returncode == 0
        assert self.ug(td, "checkout", "-b", "alt").returncode == 0
        with open(fp, "w") as f:
            f.write("line b\n")
        assert "+line b" in self.ug(td, "diff").stdout
        assert self.ug(td, "add", ".").returncode == 0
        assert self.ug(td, "commit", "-m", "edit space file").returncode == 0
        assert self.ug(td, "checkout", "main").returncode == 0
        with open(fp) as f:
            assert f.read() == "line a\n"
        assert self.ug(td, "fsck").returncode == 0

    def test_42_ambiguous_prefix_detected(self, td):
        assert self.ug(td, "init").returncode == 0
        # Create two synthetic object filenames sharing an 8-hex prefix in .ultragit/objects/aa/
        d = os.path.join(td, ".ultragit", "objects", "aa")
        os.makedirs(d, exist_ok=True)
        for suffix in ["bbbbbb" + "0" * 56, "bbbbbb" + "1" * 56]:
            with open(os.path.join(d, suffix), "wb") as f:
                f.write(b"blob 0\x00")
        r = self.ug(td, "rev-parse", "aabbbbbb")
        assert r.returncode != 0
        assert "ambiguous" in r.stderr
        r2 = self.ug(td, "cat-file", "-t", "aabbbbbb")
        assert r2.returncode != 0
        assert "ambiguous" in r2.stderr

    def run_all_tests(self):
        tests = [
            (name, getattr(self, name))
            for name in sorted(dir(self))
            if name.startswith("test_")
        ]
        print(f"Running {len(tests)} end-to-end tests against {self.bin} ...")
        for name, fn in tests:
            self.run_test(name, fn)
        print(f"\nALL {self.passed}/{len(tests)} tests PASSED!\n")

    def run_benchmark_1000_files(self):
        """Head-to-head 1,000-file (~5 MB) repo benchmark: ultragit vs /usr/bin/git."""
        git_bin = "/usr/bin/git" if os.path.exists("/usr/bin/git") else (shutil.which("git") or "git")
        n_files = 1000
        file_size = 5120  # 5 KB each -> 5.0 MB total

        print(f"=== Head-to-Head 1,000-file (~5 MB) Repo Benchmark: ultragit vs {git_bin} ===")

        def populate(root):
            for d in range(20):
                os.makedirs(os.path.join(root, f"dir_{d:02d}"), exist_ok=True)
            base = b"0123456789abcdef" * (file_size // 16)
            for i in range(n_files):
                p = os.path.join(root, f"dir_{i // 50:02d}", f"file_{i:04d}.txt")
                hdr = f"file-{i:04d}\n".encode("ascii")
                with open(p, "wb") as f:
                    f.write(hdr + base[len(hdr):])

        def mutate_100(root):
            for i in range(0, n_files, 10):
                p = os.path.join(root, f"dir_{i // 50:02d}", f"file_{i:04d}.txt")
                with open(p, "ab") as f:
                    f.write(b"\nmodified-on-branch-b\n")

        def bench_one(label, tool_cmd, is_git):
            td = tempfile.mkdtemp(prefix=f"bench_{label}_")
            try:
                populate(td)
                timings = {}

                t0 = time.perf_counter()
                r = run([*tool_cmd, "init"], cwd=td)
                assert r.returncode == 0, r.stderr
                timings["init"] = (time.perf_counter() - t0) * 1000.0

                if is_git:
                    run([*tool_cmd, "config", "user.name", "Bench"], cwd=td, check=True)
                    run([*tool_cmd, "config", "user.email", "bench@local"], cwd=td, check=True)

                t0 = time.perf_counter()
                r = run([*tool_cmd, "add", "."], cwd=td)
                assert r.returncode == 0, r.stderr
                timings["add ."] = (time.perf_counter() - t0) * 1000.0

                t0 = time.perf_counter()
                r = run([*tool_cmd, "commit", "-m", "initial 1000 files"], cwd=td)
                assert r.returncode == 0, r.stderr
                timings["commit"] = (time.perf_counter() - t0) * 1000.0

                t0 = time.perf_counter()
                r = run([*tool_cmd, "status"], cwd=td)
                assert r.returncode == 0, r.stderr
                timings["status"] = (time.perf_counter() - t0) * 1000.0

                # Prepare second branch with 100 modified files to benchmark real checkout
                base_br = run(
                    [*tool_cmd, "branch"], cwd=td, check=True
                ).stdout
                main_br = "main"
                for ln in base_br.splitlines():
                    if ln.startswith("* "):
                        main_br = ln[2:].strip()
                        break

                run([*tool_cmd, "checkout", "-b", "branch-b"], cwd=td, check=True)
                mutate_100(td)
                run([*tool_cmd, "add", "."], cwd=td, check=True)
                run([*tool_cmd, "commit", "-m", "mutate 100 files"], cwd=td, check=True)

                t0 = time.perf_counter()
                r = run([*tool_cmd, "checkout", main_br], cwd=td)
                assert r.returncode == 0, r.stderr
                r = run([*tool_cmd, "checkout", "branch-b"], cwd=td)
                assert r.returncode == 0, r.stderr
                timings["checkout (2x)"] = (time.perf_counter() - t0) * 1000.0

                timings["TOTAL"] = sum(timings.values())
                return timings
            finally:
                shutil.rmtree(td, ignore_errors=True)

        ug_t = bench_one("ultragit", [self.bin], is_git=False)
        git_t = bench_one("git", [git_bin], is_git=True)

        print(f"  {'Operation':<16} {'ultragit (ms)':>14} {'git (ms)':>14} {'Speedup':>10}")
        print(f"  {'-' * 56}")
        for k in ["init", "add .", "commit", "status", "checkout (2x)", "TOTAL"]:
            u = ug_t[k]
            g = git_t[k]
            sp = g / u if u > 0 else 0.0
            print(f"  {k:<16} {u:>14.2f} {g:>14.2f} {sp:>9.2f}x")


def main():
    if len(sys.argv) != 2:
        print(f"Usage: {sys.argv[0]} <path-to-ultragit-binary>", file=sys.stderr)
        sys.exit(2)
    tester = UltraGitTester(sys.argv[1])
    tester.run_all_tests()
    tester.run_benchmark_1000_files()


if __name__ == "__main__":
    main()
