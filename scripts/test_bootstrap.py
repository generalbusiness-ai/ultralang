#!/usr/bin/env python3
"""Executable bootstrap contracts. Run unit tests here; --integration adds real builds."""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import bootstrap as boot


class BootstrapContracts(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(prefix="ultra bootstrap tests ")
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)

    def test_pin_is_explicit_and_records_dirty_source_provenance(self):
        seed = boot.read_seed(boot.MANIFEST, "macos-arm64")
        self.assertEqual(seed.size_bytes, 3052354)
        self.assertNotIn("latest", seed.url)
        raw = json.loads(boot.MANIFEST.read_text())
        self.assertTrue(raw["provenance"]["release_manifest_git_dirty"])
        with self.assertRaisesRegex(RuntimeError, "unsupported"):
            boot.read_seed(boot.MANIFEST, "unknown")

    def test_bad_manifest_rejected_before_effects(self):
        for mutate in (lambda r: r.update(release="latest"),
                       lambda r: r["artifacts"][0].update(filename="../../cc"),
                       lambda r: r["artifacts"][0].update(sha256="wrong"),
                       lambda r: r["artifacts"].append(r["artifacts"][0])):
            raw = json.loads(boot.MANIFEST.read_text())
            mutate(raw)
            path = self.root / "seed.json"
            path.write_text(json.dumps(raw))
            with self.assertRaises(RuntimeError):
                boot.read_seed(path, "macos-arm64")

    def test_absent_or_mismatched_seed_never_executed(self):
        seed = boot.read_seed(boot.MANIFEST, "macos-arm64")
        path = self.root / "seed"
        with self.assertRaisesRegex(RuntimeError, "missing"):
            boot.verify_seed(path, seed)
        path.write_bytes(b"not the seed")
        path.chmod(0o755)
        with self.assertRaisesRegex(RuntimeError, "integrity mismatch"):
            boot.verify_seed(path, seed)

    def test_seed_fetch_rejects_corrupt_download_without_publishing(self):
        spec = boot.importlib.util.spec_from_file_location("seed_fetch", boot.ROOT / "scripts/fetch-ultrac-seed.py")
        module = boot.importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        raw = json.loads(boot.MANIFEST.read_text())
        raw["artifacts"][0]["size_bytes"] = 4
        raw["artifacts"][0]["sha256"] = boot.hashlib.sha256(b"seed").hexdigest()
        manifest = self.root / "manifest.json"
        manifest.write_text(json.dumps(raw))
        for payload in (b"bad!", b"oversized"):
            response = io.BytesIO(payload)
            response.url = raw["artifacts"][0]["url"]
            destination = self.root / "seed"
            with patch.object(module.urllib.request, "urlopen", return_value=response):
                with self.assertRaisesRegex(RuntimeError, "mismatch"):
                    module.fetch(manifest, "macos-arm64", destination)
            self.assertFalse(destination.exists())
        response = io.BytesIO(b"seed")
        response.url = raw["artifacts"][0]["url"]
        with patch.object(module.urllib.request, "urlopen", return_value=response):
            self.assertEqual(module.fetch(manifest, "macos-arm64", destination), destination.resolve())
        with patch.object(module.urllib.request, "urlopen", side_effect=AssertionError("cache must be offline")):
            self.assertEqual(module.fetch(manifest, "macos-arm64", destination), destination.resolve())

    def test_missing_seed_cli_has_error_status_and_no_output_effects(self):
        out = self.root / "candidate"
        result = subprocess.run([sys.executable, "-B", str(boot.ROOT / "scripts/bootstrap.py"), "build",
                                 "--seed", str(self.root / "missing"), "--out", str(out)], capture_output=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn(b"seed missing", result.stderr)
        self.assertFalse(out.exists())

    def test_unsupported_isolation_fails_closed(self):
        with patch.object(boot.platform, "system", return_value="Linux"):
            with self.assertRaisesRegex(RuntimeError, "no PATH-only fallback"):
                boot.Sandbox(self.root / "policy")

    def test_all_bootstrap_invocations_cross_runner_and_allow_changed_source(self):
        helpers = boot.release_helpers()
        source = self.root / "current source"
        source.mkdir()
        (source / "main.ultra").write_bytes(b"CURRENT compiler source changed since seed")
        seed = self.root / "old pinned seed"
        seed.write_bytes(b"OLD compiler source")
        calls = []

        def fake_runner(argv, **kwargs):
            calls.append((argv, kwargs))
            self.assertTrue(Path(argv[0]).is_file(), "rebuilt stages must be produced before execution")
            Path(argv[argv.index("-o") + 1]).write_bytes((source / "main.ultra").read_bytes())
            return subprocess.CompletedProcess(argv, 0, b"", b""), 0.0

        with patch.object(helpers, "host_native_ultrac_flags", return_value=["--os", "macos", "--arch", "arm64"]):
            with contextlib.redirect_stdout(io.StringIO()):
                compiler, proof, artifacts = helpers.bootstrap_and_verify_cross_seeds(
                    ultra_bin=None, ultrac_seed_bin=seed, ultrac_dir=source,
                    std_dir=self.root, out_dir=self.root / "output", include_wasm=True, runner=fake_runner)
        self.assertNotEqual(boot.digest(seed), boot.digest(compiler))
        self.assertTrue(proof["host_s2_eq_s3"])
        self.assertEqual(len(calls), 2 + 2 * len(helpers.CROSS_SEED_TARGETS) + 2)
        self.assertEqual(len(artifacts), len(helpers.CROSS_SEED_TARGETS) + 1)
        self.assertEqual({Path(cmd[0]).name for cmd, _ in calls}, {seed.name, "ultrac_s2", "ultrac_s3"})
        self.assertTrue(all(str(source) in cmd for cmd, _ in calls[:-2]))
        self.assertEqual(calls[0][1]["label"], "stage2-native")
        self.assertEqual(calls[1][1]["label"], "stage3-native")

    def test_bootstrap_runner_failure_is_not_recovered_or_retried(self):
        helpers = boot.release_helpers()
        calls = []

        def failed(argv, **kwargs):
            calls.append(argv)
            raise RuntimeError("runner exit 73")

        with patch.object(helpers, "host_native_ultrac_flags", return_value=["--os", "macos", "--arch", "arm64"]):
            with contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(RuntimeError, "runner exit 73"):
                helpers.bootstrap_and_verify_cross_seeds(ultra_bin=None, ultrac_seed_bin=self.root / "seed",
                    ultrac_dir=self.root, std_dir=self.root, out_dir=self.root / "output", include_wasm=True,
                    runner=failed)
        self.assertEqual(len(calls), 1)

    def test_rust_stage_one_branch_also_uses_injected_runner(self):
        helpers = boot.release_helpers()
        seen = []
        ultra = self.root / "reference ultra"
        ultra.write_bytes(b"fake")

        def runner(argv, **kwargs):
            seen.append(kwargs["label"])
            Path(argv[argv.index("-o") + 1]).write_bytes(b"unchanging fake output")
            return subprocess.CompletedProcess(argv, 0, b"", b""), 0.0

        with patch.object(helpers, "host_native_ultrac_flags", return_value=["--os", "macos", "--arch", "arm64"]):
            with contextlib.redirect_stdout(io.StringIO()):
                helpers.bootstrap_and_verify_cross_seeds(ultra_bin=ultra, ultrac_seed_bin=None,
                    ultrac_dir=self.root, std_dir=self.root, out_dir=self.root / "output", include_wasm=False,
                    runner=runner)
        self.assertEqual(seen[0], "stage1-ultra-build-ultrac")
        self.assertEqual(len(seen), 3 + 2 * len(helpers.CROSS_SEED_TARGETS))

    def test_cold_transition_has_exactly_one_bridge_and_preserves_drift(self):
        self.exercise_cold_transition(corrupt=False)

    def test_corrupt_current_stage_fails_without_stabilization_retry(self):
        self.exercise_cold_transition(corrupt=True)

    def exercise_cold_transition(self, *, corrupt):
        helpers = boot.release_helpers()
        source = self.root / "current"
        (source / "examples/ultrac").mkdir(parents=True)
        (source / "lib").mkdir()
        (source / "examples/ultrac/main.ultra").write_text("changed compiler optimizer")
        seed = self.root / "S0"
        seed.write_bytes(b"historical compiler")
        out = self.root / "candidate"
        out.mkdir()
        calls = []

        class FakeSandbox:
            def run(self, argv, **kwargs):
                label = kwargs["label"]
                calls.append(label)
                payload = b"old generator current source" if label == "declared-cold-bridge" else b"new generator current source"
                if corrupt and label == "stage3-native":
                    payload = b"CORRUPTED current stage"
                Path(argv[argv.index("-o") + 1]).write_bytes(payload)
                return subprocess.CompletedProcess(argv, 0, b"", b""), 0.0

        with patch.object(helpers, "host_native_ultrac_flags", return_value=["--os", "macos", "--arch", "arm64"]):
            with contextlib.redirect_stdout(io.StringIO()):
                if corrupt:
                    with self.assertRaisesRegex(RuntimeError, "FIXED-POINT FAILURE"):
                        boot.bootstrap_current(helpers, FakeSandbox(), seed, source, out, boot.source_inventory(source))
                else:
                    _, proof, _ = boot.bootstrap_current(helpers, FakeSandbox(), seed, source, out, boot.source_inventory(source))
                    self.assertEqual(proof["declared_bridge_count"], 1)
                    self.assertFalse(proof["bridge_equals_current_generator"])
                    stages = proof["stage_roles"]
                    self.assertNotEqual(stages["S1"]["sha256"], stages["S2"]["sha256"])
                    self.assertEqual(stages["S2"]["sha256"], stages["S3"]["sha256"])
        self.assertEqual(calls.count("declared-cold-bridge"), 1)
        self.assertEqual(calls.count("stage2-native"), 1)
        self.assertEqual(calls.count("stage3-native"), 1)
        if corrupt:
            self.assertEqual(len(calls), 3)
            self.assertNotEqual(boot.digest(out / "bootstrap-stages/S2"), boot.digest(out / "bootstrap-stages/S3"))

    def test_policy_does_not_allow_toolchain_paths_or_capabilities(self):
        path = self.root / "policy.sb"
        boot.write_policy(path, self.root / "seed", self.root / "out", self.root / "stages")
        policy = path.read_text()
        self.assertIn("(deny process-exec)", policy)
        self.assertIn("(deny network*)", policy)
        allow = next(line for line in policy.splitlines() if line.startswith("(allow process-exec"))
        for program in (*boot.FORBIDDEN, *boot.ABSENT_CAPABILITIES):
            self.assertNotIn(f'(literal {json.dumps(program)})', allow)
        for capability in boot.ABSENT_CAPABILITIES:
            self.assertIn(f'(literal {json.dumps(capability)})', policy)
        self.assertNotIn('(subpath "/usr/bin")', policy)
        self.assertNotIn('(subpath "/tmp")', policy)

    def test_archive_install_integrity_and_traversal_are_checked_before_writes(self):
        archive = self.root / "candidate.tar.gz"
        with tarfile.open(archive, "w:gz") as tf:
            item = tarfile.TarInfo("ultralang-candidate/../../escape")
            item.size = 1
            tf.addfile(item, io.BytesIO(b"x"))
        prefix = self.root / "installed"
        with self.assertRaisesRegex(RuntimeError, "integrity"):
            boot.install_archive(archive, "0" * 64, prefix)
        with self.assertRaisesRegex(RuntimeError, "unsafe"):
            boot.install_archive(archive, boot.digest(archive), prefix)
        self.assertFalse(prefix.exists())
        self.assertFalse((self.root / "escape").exists())

    def test_archive_links_and_noncanonical_names_are_rejected(self):
        for name, kind in (("ultralang-candidate/bin/link", tarfile.SYMTYPE),
                           ("ultralang-candidate/bin/./ultrac", tarfile.REGTYPE)):
            archive = self.root / "unsafe.tar.gz"
            with tarfile.open(archive, "w:gz") as tf:
                item = tarfile.TarInfo(name)
                item.type = kind
                item.linkname = "/usr/bin/cc"
                item.size = 0
                tf.addfile(item)
            with self.assertRaisesRegex(RuntimeError, "unsafe"):
                boot.install_archive(archive, boot.digest(archive), self.root / "installed")

    def test_local_archive_install_retains_libraries_without_ultra_alias(self):
        helpers = boot.release_helpers()
        binary = self.root / "ultrac"
        library = self.root / "math.ultra"
        binary.write_bytes(b"candidate native compiler")
        library.write_bytes(b"library sources")
        archive = self.root / "candidate.tar.gz"
        helpers.make_reproducible_tar_gz(archive, "ultralang-candidate",
            [(binary, "bin/ultrac", True), (library, "lib/std/math.ultra", False)])
        installed = boot.install_archive(archive, boot.digest(archive), self.root / "installed")
        self.assertTrue(os.access(installed, os.X_OK))
        self.assertEqual((installed.parent.parent / "lib/std/math.ultra").read_bytes(), library.read_bytes())
        self.assertFalse((installed.parent / "ultra").exists())
        with self.assertRaisesRegex(RuntimeError, "must not exist"):
            boot.install_archive(archive, boot.digest(archive), installed.parent.parent)

    def test_candidate_archives_are_reproducible_across_output_paths_and_mtimes(self):
        source = self.root / "source"
        (source / "lib/std").mkdir(parents=True)
        library = source / "lib/std/math.ultra"
        library.write_text("fn identity (x:i64) -> i64\n  x\n")
        compiler = self.root / "compiler"
        compiler.write_bytes(b"test candidate compiler")
        fixture = self.root / "smoke.ultra"
        fixture.write_text(boot.FIXTURE)
        hashes = []
        for name, timestamp in (("first output", 100), ("second output", 200)):
            out = self.root / name
            out.mkdir()
            os.utime(library, (timestamp, timestamp))
            archive, manifest = boot.package_candidate(boot.release_helpers(), compiler, fixture, source, out,
                                                       "macos-arm64", "a" * 64, [])
            self.assertEqual(manifest["commands"], ["ultrac"])
            self.assertIn("candidate-manifest.json", manifest["contents"])
            hashes.append(boot.digest(archive))
        self.assertEqual(hashes[0], hashes[1])

    @unittest.skipUnless(boot.platform.system() == "Darwin", "requires macOS inherited execution sandbox")
    def test_runner_forwards_both_failure_streams_and_exit_status_byte_faithfully(self):
        policy = self.root / "policy with spaces.sb"
        boot.write_policy(policy, self.root / "unused seed", self.root, self.root)
        argument = "sp ace 'quote $() ; Unicode λ"
        script = r'''printf 'stdout\000\377:%s\n' "$1"; printf 'stderr\000\376:%s\n' "$1" >&2; exit 7'''
        result = subprocess.run([sys.executable, "-B", str(boot.ROOT / "scripts/bootstrap.py"),
                                 "/bin/sh", "-c", script, "fixture", argument],
                                env=dict(os.environ, ULTRA_BOOTSTRAP_POLICY=str(policy)),
                                capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 7)
        self.assertEqual(result.stdout, b"stdout\x00\xff:" + argument.encode() + b"\n")
        self.assertEqual(result.stderr, b"stderr\x00\xfe:" + argument.encode() + b"\n")

    @unittest.skipUnless(boot.platform.system() == "Darwin" and Path("/usr/bin/cc").is_file(),
                         "requires installed absolute-path tool to calibrate denial")
    def test_failing_runner_keeps_descendant_tool_denial_and_unmodified_streams(self):
        policy = self.root / "denial policy.sb"
        boot.write_policy(policy, self.root / "unused seed", self.root, self.root)
        script = ('/usr/bin/cc --version >/dev/null 2>&1; r=$?; '
                  'if [ "$r" != 126 ] && [ "$r" != 127 ]; then exit 99; fi; '
                  'printf "tool denied:%s\\n" "$1"; printf "checker failure\\n" >&2; exit 7')
        result = subprocess.run([sys.executable, "-B", str(boot.ROOT / "scripts/bootstrap.py"),
                                 "/bin/sh", "-c", script, "fixture", "argument with spaces"],
                                env=dict(os.environ, ULTRA_BOOTSTRAP_POLICY=str(policy)),
                                capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 7)
        self.assertEqual(result.stdout, b"tool denied:argument with spaces\n")
        self.assertEqual(result.stderr, b"checker failure\n")

    def test_selfhost_runner_forwarding_spaces_next_stage_and_failure(self):
        # This fake compiler exercises routing, not compiler correctness. Real proof is
        # --integration. Gate 4 MUST execute its emitted compiler through the runner.
        seed = self.root / "seed with spaces"
        seed.write_text(f'''#!{sys.executable}
import pathlib,shutil,sys
args=sys.argv[1:]
if args[0]=='spec':
 print('# ultralang v0.83 Agent Spec\\n## 1. Grammar\\n## 4. Commands\\n'+'x'*1200)
elif args[0]=='check':
 states={{'examples/ultrac':36,'examples/ultragzip':31,'examples/ultratar':37,'examples/ultragrep':9,'examples/ultrawc':0,'examples/redis':64,'examples/chat_server':8320}}[args[1]]
 print('OK hash:abc states:%s exhaustive:%s'%(states,'false' if 'redis' in args[1] or 'chat_server' in args[1] else 'true'))
elif args[0]=='build':
 dst=pathlib.Path(args[args.index('-o')+1]);shutil.copyfile(sys.argv[0],dst);dst.chmod(0o755)\n if 'windows-x86_64' in args: dst.write_bytes(b'MZ'+bytes(100))
else: sys.exit(1)
''')
        seed.chmod(0o755)
        log = self.root / "runner.jsonl"
        runner = self.root / "runner with spaces"
        runner.write_text(f'''#!{sys.executable}
import json,pathlib,subprocess,sys
with pathlib.Path({str(log)!r}).open('a') as f: f.write(json.dumps(sys.argv[1:])+'\\n')
if pathlib.Path(sys.argv[1]).name=='ultrac_snext':
 print('INTENTIONAL NEXT STAGE RUNNER DENIAL',file=sys.stderr);sys.exit(73)
sys.exit(subprocess.call(sys.argv[1:]))
''')
        runner.chmod(0o755)
        result = subprocess.run(["/bin/sh", str(boot.ROOT / "scripts/selfhost-verify.sh"),
                                 "--skip-native-test", "--runner", str(runner), str(seed)],
                                cwd=boot.ROOT, capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 1)
        self.assertIn(b"INTENTIONAL NEXT STAGE RUNNER DENIAL", result.stdout)
        calls = [json.loads(line) for line in log.read_text().splitlines()]
        self.assertEqual(calls[0], [str(seed), "spec"])
        self.assertTrue(any(Path(c[0]).name == "ultrac_snext" and c[1:] == ["spec"] for c in calls))
        self.assertTrue(all(Path(c[0]).is_absolute() for c in calls))


def integration(seed: Path, out: Path):
    # Real source mutation, not an old-seed==new-compiler assertion. Keep all outputs
    # and raw JSON; the changed checkout is disposable, while original source is untouched.
    source = out / "changed-source"
    source.mkdir(parents=True)
    for directory in ("lib", "examples"):
        shutil.copytree(boot.ROOT / directory, source / directory)
    for name in ("README.md", "LICENSE"):
        if (boot.ROOT / name).is_file():
            shutil.copyfile(boot.ROOT / name, source / name)
    main = source / "examples/ultrac/main.ultra"
    text = main.read_text()
    old = 'io main ()\n'
    if text.count(old) != 1:
        raise RuntimeError("compiler fixture entrypoint changed; update integration mutation")
    # Changes reachable compiler bytes/behavior while preserving the CLI contract.
    text = text.replace(old, 'io bootstrap_candidate_marker ()\n  return 12012\nend\n\n' + old)
    main.write_text(text)
    baseline_args = argparse.Namespace(manifest=boot.MANIFEST, seed=seed, source_root=boot.ROOT, out=out / "baseline")
    boot.build(baseline_args)
    args = argparse.Namespace(manifest=boot.MANIFEST, seed=seed, source_root=source, out=out / "candidate")
    boot.build(args)
    report = json.loads((args.out / "report.json").read_text())
    baseline = json.loads((baseline_args.out / "report.json").read_text())
    if not report["success"] or report["seed_equals_current"]:
        raise RuntimeError("changed-source bootstrap must pass without equality to historical seed")
    if report["bootstrap"]["host_s3_sha256"] == baseline["bootstrap"]["host_s3_sha256"]:
        raise RuntimeError("changed-source regression did not change the rebuilt artifact")
    # Exercise the actual public candidate installer entrypoint, including spaces,
    # not only its internal extraction function used by the build gate.
    archive = baseline_args.out / baseline["archive"]["filename"]
    prefix = out / "standalone prefix with spaces"
    argv = [sys.executable, "-B", str(boot.ROOT / "scripts/bootstrap.py"), "install",
            "--archive", str(archive), "--sha256", baseline["archive"]["sha256"], "--prefix", str(prefix)]
    installed = subprocess.run(argv, capture_output=True, check=True)
    policy = out / "standalone-install.sb"
    boot.write_policy(policy, seed, out, out)
    sandbox = boot.Sandbox(policy)
    boot.check_fixture(sandbox, prefix / "bin/ultrac", prefix / "share/smoke.ultra", prefix / "lib",
                       out / "standalone compiled program with spaces", prefix)
    (out / "standalone-install.json").write_text(json.dumps({"success": True, "argv": argv,
        "returncode": installed.returncode, "stdout": installed.stdout.decode(), "stderr": installed.stderr.decode(),
        "policy": policy.read_text(), "calls": sandbox.calls}, indent=2) + "\n")
    (out / "changed-source-regression.json").write_text(json.dumps({
        "success": True, "baseline_sha256": baseline["bootstrap"]["host_s3_sha256"],
        "changed_sha256": report["bootstrap"]["host_s3_sha256"],
        "baseline_source_sha256": baseline["source_tree_sha256"],
        "changed_source_sha256": report["source_tree_sha256"], "both_s2_equal_s3": True}, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--integration", type=Path, metavar="SEED")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--json-output", type=Path)
    args = parser.parse_args()
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(BootstrapContracts)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    if args.json_output:
        args.json_output.write_text(json.dumps({"tests_run": result.testsRun, "failures": len(result.failures),
                                               "errors": len(result.errors), "success": result.wasSuccessful()}) + "\n")
    if not result.wasSuccessful():
        raise SystemExit(1)
    if args.integration:
        if args.out is None:
            parser.error("--integration requires --out (new directory)")
        integration(args.integration.resolve(), args.out.resolve())
