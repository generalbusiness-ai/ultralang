#!/usr/bin/env python3
"""Executable bootstrap contracts. Run unit tests here; --integration adds real builds."""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
import random
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from unittest.mock import patch

import bootstrap as boot
import bootstrap_targets as target_formats


def fixture_macho(machine: int) -> bytes:
    """Structurally complete fixture, not a runnable/signed-valid program claim."""
    subtype = 0 if machine == 0x0100000C else 3
    base, textoff, sigoff = 0x100000000, 512, 1024
    directory = bytearray(122)
    struct.pack_into(">9I", directory, 0, 0xFADE0C02, 122, 0x20400, 2, 90, 88, 0, 1, sigoff)
    struct.pack_into("4B", directory, 36, 32, 2, 0, 12)
    directory[88:90] = b"u\0"
    signature = struct.pack(">5I", 0xFADE0CC0, 20 + len(directory), 1, 0, 20) + directory
    segment = struct.pack("<II16s4Q4I", 0x19, 152, b"__TEXT", base, 4096, 0, sigoff, 5, 5, 1, 0)
    section = struct.pack("<16s16sQQ8I", b"__text", b"__TEXT", base + textoff, 4,
                          textoff, 2, 0, 0, 0x80000400, 0, 0, 0)
    linkedit = struct.pack("<II16s4Q4I", 0x19, 72, b"__LINKEDIT", base + 4096, 4096,
                          sigoff, len(signature), 1, 1, 0, 0)
    commands = (segment + section + linkedit + struct.pack("<IIQQ", 0x80000028, 24, textoff, 0)
                + struct.pack("<6I", 0x32, 24, 1, 0, 0, 0)
                + struct.pack("<6I", 2, 24, 520, 1, 536, 8)
                + struct.pack("<4I", 0x1D, 16, sigoff, len(signature)))
    out = bytearray(sigoff + len(signature))
    struct.pack_into("<8I", out, 0, 0xFEEDFACF, machine, subtype, 2, 6, len(commands), 0, 0)
    out[32:32 + len(commands)] = commands
    out[textoff:textoff + 4] = b"code"
    struct.pack_into("<IBBHQ", out, 520, 1, 0xF, 1, 0, base + textoff)
    out[536:544] = b"\0main\0\0\0"
    out[sigoff:] = signature
    return bytes(out)


def macho_entry_regressions() -> list[dict]:
    expected = next(t for t in target_formats.EXPECTED_TARGETS if t.filename == "ultrac-macos-arm64")
    original = fixture_macho(0x0100000C)
    cases = []
    for zero_fill_type in (1, 0xC, 0x12):
        for offset in (512, len(original) + 4096):
            payload = bytearray(original)
            struct.pack_into("<I", payload, 104 + 64, 0x80000400 | zero_fill_type)
            struct.pack_into("<I", payload, 104 + 48, offset)
            struct.pack_into("<Q", payload, 256 + 8, offset)
            try:
                target_formats.parse_target(bytes(payload), expected)
            except target_formats.TargetFormatError as error:
                cases.append({"kind": "reject-zero-fill-entry", "zero_fill_type": zero_fill_type,
                              "entry_offset": offset, "file_bytes": len(payload), "diagnostic": str(error)})
            else:
                raise AssertionError(f"zero-fill __text qualified as executable entry: {zero_fill_type}/{offset}")
        # Preserve an ordinary file-backed entry while adding a non-entry zero-fill
        # section in a disjoint RW data segment. Zero-fill is not globally forbidden.
        payload = bytearray(original)
        base = 0x100000000 + 8192
        command = (struct.pack("<II16s4Q4I", 0x19, 152, b"__DATA", base, 4096, 0, 0, 3, 3, 1, 0)
                   + struct.pack("<16s16sQQ8I", b"__bss", b"__DATA", base, 16,
                                 0, 4, 0, 0, zero_fill_type, 0, 0, 0))
        payload[344:496] = command
        struct.pack_into("<II", payload, 16, 7, 464)
        target_formats.parse_target(bytes(payload), expected)
        cases.append({"kind": "accept-nonentry-zero-fill", "zero_fill_type": zero_fill_type,
                      "entry_offset": 512, "file_bytes": len(payload)})
    return cases


def fixture_fat() -> bytes:
    x64, arm = fixture_macho(0x01000007), fixture_macho(0x0100000C)
    first = 64
    second = (first + len(x64) + 15) & ~15
    out = bytearray(second + len(arm))
    struct.pack_into(">II", out, 0, 0xCAFEBABE, 2)
    struct.pack_into(">5I", out, 8, 0x01000007, 3, first, len(x64), 4)
    struct.pack_into(">5I", out, 28, 0x0100000C, 0, second, len(arm), 4)
    out[first:first + len(x64)], out[second:] = x64, arm
    return bytes(out)


def fixture_elf(machine: int) -> bytes:
    note = struct.pack("<III", 4, 0, 1) + b"GNU\0"
    names = b"\0.note\0.shstrtab\0"
    noteoff, stroff = 132, 132 + len(note)
    shoff = (stroff + len(names) + 7) & ~7
    out = bytearray(shoff + 3 * 64)
    out[:16] = b"\x7fELF\x02\x01\x01\0" + bytes(8)
    struct.pack_into("<HHIQQQIHHHHHH", out, 16, 2, machine, 1, 0x400080, 64, shoff,
                     4 if machine == 243 else 0, 64, 56, 1, 64, 3, 2)
    struct.pack_into("<II6Q", out, 64, 1, 5, 0, 0x400000, 0x400000, 132, 132, 4096)
    out[128:132], out[noteoff:stroff], out[stroff:stroff + len(names)] = b"code", note, names
    struct.pack_into("<II4QII2Q", out, shoff + 64, 1, 7, 0, 0, noteoff, len(note), 0, 0, 4, 0)
    struct.pack_into("<II4QII2Q", out, shoff + 128, 7, 3, 0, 0, stroff, len(names), 0, 0, 1, 0)
    return bytes(out)


def fixture_pe(machine: int) -> bytes:
    out = bytearray(1536)
    out[:2] = b"MZ"
    struct.pack_into("<I", out, 60, 128)
    out[128:132] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", out, 132, machine, 2, 0, 0, 0, 240, 0x22)
    optional = 152
    struct.pack_into("<H", out, optional, 0x20B)
    struct.pack_into("<I", out, optional + 16, 0x1000)
    struct.pack_into("<II", out, optional + 32, 4096, 512)
    struct.pack_into("<II", out, optional + 56, 0x3000, 512)
    struct.pack_into("<H", out, optional + 68, 3)
    struct.pack_into("<I", out, optional + 108, 16)
    struct.pack_into("<II", out, optional + 112 + 8, 0x2000, 40)
    struct.pack_into("<II", out, optional + 112 + 12 * 8, 0x2040, 16)
    struct.pack_into("<8s6I2HI", out, 392, b".text", 4, 0x1000, 512, 512, 0, 0, 0, 0, 0x60000020)
    struct.pack_into("<8s6I2HI", out, 432, b".rdata", 128, 0x2000, 512, 1024, 0, 0, 0, 0, 0x40000040)
    out[512:516] = b"code"
    struct.pack_into("<5I", out, 1024, 0x2030, 0, 0, 0x2050, 0x2040)
    struct.pack_into("<QQ", out, 1024 + 0x30, 0x2060, 0)
    struct.pack_into("<QQ", out, 1024 + 0x40, 0x2060, 0)
    out[1104:1117] = b"kernel32.dll\0"
    out[1120:1134] = b"\0\0ExitProcess\0"
    return bytes(out)


def fixture_uleb(value: int) -> bytes:
    result = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        result.append(byte | (0x80 if value else 0))
        if not value:
            return bytes(result)


def fixture_wasm(*, wasi: bool) -> bytes:
    def name(value: str):
        raw = value.encode()
        return fixture_uleb(len(raw)) + raw

    def section(index: int, payload: bytes):
        return bytes([index]) + fixture_uleb(len(payload)) + payload

    types = b"\x01\x60\0\0"
    imports = b""
    if wasi:
        types = b"\x03\x60\0\0\x60\x04\x7f\x7f\x7f\x7f\x01\x7f\x60\x01\x7f\0"
        imports = section(2, b"\x02" + name("wasi_snapshot_preview1") + name("fd_write") + b"\0\x01"
                          + name("wasi_snapshot_preview1") + name("proc_exit") + b"\0\x02")
    exports = (b"\x02" + name("memory") + b"\x02\0"
               + name("_start" if wasi else "main") + b"\0" + bytes([2 if wasi else 0]))
    # The bare module deliberately contains the exact WASI text in a custom payload.
    return (b"\0asm\x01\0\0\0" + section(1, types) + imports + section(3, b"\x01\0")
            + section(5, b"\x01\0\x01") + section(7, exports) + section(10, b"\x01\x02\0\x0b")
            + section(0, name("documentation") + b"wasi_snapshot_preview1"))


def target_fixtures() -> dict[str, bytes]:
    return {
        "ultrac-macos-arm64": fixture_macho(0x0100000C),
        "ultrac-macos-x86_64": fixture_macho(0x01000007),
        "ultrac-macos-universal": fixture_fat(),
        "ultrac-linux-arm64": fixture_elf(183), "ultrac-linux-x86_64": fixture_elf(62),
        "ultrac-linux-riscv64": fixture_elf(243),
        "ultrac-windows-x86_64.exe": fixture_pe(0x8664),
        "ultrac-windows-arm64.exe": fixture_pe(0xAA64),
        "ultrac.wasm": fixture_wasm(wasi=False), "ultrac.wasi.wasm": fixture_wasm(wasi=True),
    }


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
        with patch.object(boot.platform, "system", return_value="Plan9"):
            with self.assertRaisesRegex(RuntimeError, "no PATH-only fallback"):
                boot.Sandbox(self.root / "policy")

    def test_typed_host_defines_flags_and_registered_runtime_artifact(self):
        for host, system, machine, os_name, arch in (
                (boot.NativeHost.MACOS_ARM64, "Darwin", "arm64", "macos", "arm64"),
                (boot.NativeHost.LINUX_ARM64, "Linux", "aarch64", "linux", "arm64"),
                (boot.NativeHost.LINUX_X86_64, "Linux", "x86_64", "linux", "x86_64")):
            with patch.object(boot.platform, "system", return_value=system), patch.object(boot.platform, "machine", return_value=machine):
                self.assertEqual(boot.NativeHost.detect(), host)
            self.assertEqual(host.build_flags, ("--native", "--target", host.value))
            self.assertEqual(host.native_flags, ("--os", os_name, "--arch", arch))
            self.assertIn(host.compiler_filename, {target.filename for target in target_formats.EXPECTED_TARGETS})

    def test_release_helper_default_host_detection_is_not_candidate_host_selection(self):
        helpers = boot.release_helpers()
        cases = (
            ("Darwin", "arm64", "aarch64-apple-darwin", ["--os", "macos", "--arch", "arm64"]),
            ("Darwin", "x86_64", "x86_64-apple-darwin", None),
            ("Windows", "AMD64", "x86_64-pc-windows-msvc", None),
            ("Linux", "aarch64", "aarch64-unknown-linux-gnu", ["--os", "linux", "--arch", "arm64"]),
            ("Linux", "x86_64", "x86_64-unknown-linux-gnu", ["--os", "linux", "--arch", "x86_64"]),
        )
        for system, machine, triple, flags in cases:
            with self.subTest(system=system, machine=machine):
                with patch.object(helpers.platform, "system", return_value=system), patch.object(helpers.platform, "machine", return_value=machine):
                    self.assertEqual(helpers.detect_host_target(), triple)
                    self.assertEqual(helpers.host_native_ultrac_flags(), flags)
                    if flags is None:
                        with self.assertRaisesRegex(RuntimeError, "unsupported"):
                            boot.NativeHost.detect()

    def test_release_helper_default_bootstrap_keeps_three_previous_host_flag_sets(self):
        helpers = boot.release_helpers()
        source = self.root / "ultrac source"
        source.mkdir()
        seed = self.root / "seed"
        seed.write_bytes(b"old seed")
        for system, machine, os_name, arch, artifact_name in (
                ("Darwin", "arm64", "macos", "arm64", "ultrac-macos-arm64"),
                ("Linux", "aarch64", "linux", "arm64", "ultrac-linux-arm64"),
                ("Linux", "x86_64", "linux", "x86_64", "ultrac-linux-x86_64")):
            calls = []

            def runner(argv, **kwargs):
                calls.append(argv)
                Path(argv[argv.index("-o") + 1]).write_bytes(b"same current compiler")
                return subprocess.CompletedProcess(argv, 0, b"", b""), 0.0

            with patch.object(helpers.platform, "system", return_value=system), patch.object(helpers.platform, "machine", return_value=machine):
                with contextlib.redirect_stdout(io.StringIO()):
                    compiler, _, _ = helpers.bootstrap_and_verify_cross_seeds(
                        ultra_bin=None, ultrac_seed_bin=seed, ultrac_dir=source, std_dir=self.root,
                        out_dir=self.root / artifact_name, include_wasm=False, runner=runner)
            self.assertEqual(compiler.name, artifact_name)
            for argv in calls[:2]:
                self.assertEqual(argv[1:7], ["build", "--native", "--os", os_name, "--arch", arch])

    def test_legacy_windows_and_mac_x86_packaging_callers_remain_supported(self):
        helpers = boot.release_helpers()
        libraries = self.root / "libraries"
        libraries.mkdir()
        (libraries / "lib.ultra").write_text("# unit library")
        binary = self.root / "reference facade binary"
        binary.write_bytes(b"unit archive payload, NEVER EXECUTED")
        for system, machine, triple in (("Windows", "AMD64", "x86_64-pc-windows-msvc"),
                                        ("Darwin", "x86_64", "x86_64-apple-darwin")):
            out = self.root / triple
            with patch.object(helpers.platform, "system", return_value=system), patch.object(helpers.platform, "machine", return_value=machine):
                with contextlib.redirect_stdout(io.StringIO()):
                    # No candidate factory/NativeHost descriptor is passed. Existing
                    # explicit no-bootstrap release packaging remains the same API.
                    status = helpers.main(["--version", "unit", "--target", triple, "--ultra-bin", str(binary),
                        "--lib-dir", str(libraries), "--out-dir", str(out), "--no-bootstrap-seeds"])
            self.assertEqual(status, 0)
            archive = out / helpers.canonical_archive_filename(triple)
            if system == "Windows":
                with zipfile.ZipFile(archive) as packaged:
                    names = packaged.namelist()
                self.assertTrue(any(name.endswith("/bin/ultra.exe") for name in names))
            else:
                with tarfile.open(archive) as packaged:
                    names = packaged.getnames()
                self.assertTrue(any(name.endswith("/bin/ultra") for name in names))
            manifest = json.loads((out / "manifest.json").read_text())
            self.assertFalse(manifest["s2_eq_s3_proof"]["verified"])
            self.assertEqual(manifest["target"], triple)

    def test_one_fake_backend_owns_writer_execute_probe_and_shared_result_boundary(self):
        events = []

        class FakeBackend:
            name = "unit-fake-backend"
            target = "linux-arm64"
            status = 0

            def write_policy(self, path, *, seed, output, stages, unreadable_roots=()):
                events.append(("write", seed, output, stages, unreadable_roots))
                path.write_text("unit fixture policy")

            def execute(self, policy, argv, *, cwd, env):
                events.append(("execute", policy, argv, cwd, env))
                return subprocess.CompletedProcess(argv, self.status, b"stdout\x00\xff", b"stderr\x00\xfe"), 0.01

            def probe(self, runner):
                events.append(("probe", runner.backend is self))
                runner.run(["fixture executable", "arg with spaces"], env={"PATH": "unsafe", "SECRET": "not inherited"})
                return {"backend": self.name, "unit_fixture_only": True}

        backend = FakeBackend()
        policy = self.root / "fake.policy"
        backend.write_policy(policy, seed=self.root / "seed", output=self.root, stages=self.root,
                             unreadable_roots=(self.root / "checkout",))
        runner = boot.Sandbox(policy, backend=backend, phase="unit-fake-backend")
        self.assertTrue(backend.probe(runner)["unit_fixture_only"])
        self.assertEqual(events[-1][-1], {"PATH": "", "_": "fixture executable"})
        self.assertEqual(events[-1][2], ["fixture executable", "arg with spaces"])
        backend.status = 7
        with self.assertRaises(boot.CommandFailure) as failure:
            runner.run(["failing fixture", "spaced arg"], label="failure")
        self.assertEqual(failure.exception.returncode, 7)
        self.assertEqual(failure.exception.result.stdout, b"stdout\x00\xff")
        self.assertEqual(failure.exception.result.stderr, b"stderr\x00\xfe")
        self.assertEqual(runner.calls[-1]["returncode"], 7)
        self.assertEqual(runner.calls[-1]["backend"], backend.name)

    def test_backend_setup_errors_and_invalid_results_are_not_child_exit_failures(self):
        class BrokenBackend:
            name = "unit-broken-enforcer"
            target = "linux-arm64"
            result = None

            def execute(self, policy, argv, *, cwd, env):
                if self.result is None:
                    raise OSError("kernel enforcement setup failed")
                return self.result

        backend = BrokenBackend()
        runner = boot.Sandbox(self.root / "policy", backend=backend)
        with self.assertRaises(OSError):
            runner.run(["must not execute"])
        self.assertIn("enforcement_error", runner.calls[-1])
        self.assertNotIn("returncode", runner.calls[-1])
        for result in ((subprocess.CompletedProcess([], 0, "not bytes", b""), 0.0),
                       (subprocess.CompletedProcess([], 0, b"", b""), float("nan"))):
            backend.result = result
            with self.assertRaisesRegex(RuntimeError, "invalid isolation backend result") as failure:
                runner.run(["bad backend result"])
            self.assertNotIsInstance(failure.exception, boot.CommandFailure)

    def test_fake_linux_host_drives_shared_bridge_helper_and_runtime_filename(self):
        source = self.root / "source"
        (source / "examples/ultrac").mkdir(parents=True)
        (source / "lib").mkdir()
        (source / "examples/ultrac/main.ultra").write_text("unit current compiler")
        seed = self.root / "S0"
        seed.write_bytes(b"old seed")
        out = self.root / "output"
        out.mkdir()

        class FakeBackend:
            name = "unit-fake-linux-not-kernel-proof"
            target = "linux-arm64"

            def execute(self, policy, argv, *, cwd, env):
                Path(argv[argv.index("-o") + 1]).write_bytes(b"current compiler")
                return subprocess.CompletedProcess(argv, 0, b"", b""), 0.0

        runner = boot.Sandbox(self.root / "policy", backend=FakeBackend())
        with contextlib.redirect_stdout(io.StringIO()):
            compiler, _, _ = boot.bootstrap_current(boot.release_helpers(), runner, seed, source, out,
                boot.source_inventory(source), host=boot.NativeHost.LINUX_ARM64)
        self.assertEqual(compiler.name, "ultrac-linux-arm64")
        self.assertEqual(runner.calls[0]["argv"][1:5], ["build", "--native", "--target", "linux-arm64"])
        for call in runner.calls[1:3]:
            self.assertEqual(call["argv"][1:7], ["build", "--native", "--os", "linux", "--arch", "arm64"])
        self.assertTrue(all(call["backend"] == FakeBackend.name for call in runner.calls))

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

    def test_installed_regeneration_compares_exact_target_names_and_digests(self):
        expected = [{"filename": "target-a", "sha256": "a" * 64}, {"filename": "target-b", "sha256": "b" * 64}]
        boot.require_target_identity(list(reversed(expected)), expected)
        for actual in (expected[:-1], [{"filename": "target-a", "sha256": "0" * 64}, expected[1]],
                       [expected[0], {"filename": "wrong-name", "sha256": "b" * 64}]):
            with self.assertRaisesRegex(RuntimeError, "regenerated targets differ"):
                boot.require_target_identity(actual, expected)

    @unittest.skipUnless(boot.platform.system() == "Darwin", "requires actual macOS file-read denial")
    def test_installed_profile_really_denies_original_checkout_reads(self):
        checkout = self.root / "original checkout"
        checkout.mkdir()
        secret = checkout / "source.ultra"
        secret.write_text("checkout source is present\n")
        policy = self.root / "installed-only.sb"
        boot.write_policy(policy, self.root / "unused seed", self.root, self.root, unreadable_roots=(checkout,))
        self.assertIn('(deny file-read* (subpath ', policy.read_text())
        sandbox = boot.Sandbox(policy, phase="installed-only-no-checkout")
        proc, _ = sandbox.run(["/bin/sh", "-c", 'if read value < "$1"; then exit 99; fi; printf "checkout denied\\n"',
                               "fixture", str(secret)], label="read-denial-probe")
        self.assertEqual(proc.stdout, b"checkout denied\n")
        self.assertTrue(secret.is_file())
        self.assertEqual(secret.read_text(), "checkout source is present\n")
        self.assertEqual(sandbox.calls[0]["profile"], "installed-only-no-checkout")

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
            (out / "targets").mkdir()
            for filename, data in target_fixtures().items():
                (out / "targets" / filename).write_bytes(data)
            os.utime(library, (timestamp, timestamp))
            archive, manifest = boot.package_candidate(boot.release_helpers(), compiler, fixture, source, out,
                                                       "macos-arm64", "a" * 64, boot.validate_targets(out / "targets"))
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

    def test_ten_container_fixtures_and_ninety_cross_target_substitutions(self):
        fixtures = target_fixtures()
        for expected in target_formats.EXPECTED_TARGETS:
            parsed = target_formats.parse_target(fixtures[expected.filename], expected)
            self.assertEqual(parsed.architectures, expected.architectures)
            for substituted, payload in fixtures.items():
                if substituted != expected.filename:
                    with self.subTest(expected=expected.filename, substituted=substituted):
                        with self.assertRaises(target_formats.TargetFormatError):
                            target_formats.parse_target(payload, expected)

    def test_all_container_required_headers_tables_and_data_truncation(self):
        for expected in target_formats.EXPECTED_TARGETS:
            payload = target_fixtures()[expected.filename]
            parsed = target_formats.parse_target(payload, expected)
            cuts = {0, 4, 7, 15, 31, 63, len(payload) - 1}
            cuts.update(region.offset + region.size - 1 for region in parsed.regions if region.size and
                        any(word in region.name for word in ("header", "table", "load commands", "section", "signature", "fat slice")))
            for cut in sorted(cut for cut in cuts if 0 <= cut < len(payload)):
                with self.subTest(target=expected.filename, cut=cut):
                    with self.assertRaises(target_formats.TargetFormatError):
                        target_formats.parse_target(payload[:cut], expected)

    def test_macho_entry_is_file_backed_and_nonentry_zero_fill_remains_legal(self):
        cases = macho_entry_regressions()
        self.assertEqual(sum(case["kind"] == "reject-zero-fill-entry" for case in cases), 6)
        self.assertEqual(sum(case["kind"] == "accept-nonentry-zero-fill" for case in cases), 3)

    def test_declared_native_table_counts_offsets_and_imports_fail_closed(self):
        fixtures = target_fixtures()
        expected = {t.filename: t for t in target_formats.EXPECTED_TARGETS}
        # Each mutation leaves the initial magic and architecture intact.
        mutations = [
            ("ultrac-macos-arm64", 16, "<I", 0xFFFFFFFF),
            ("ultrac-macos-arm64", 20, "<I", 0xFFFFFFFF),
            ("ultrac-macos-arm64", 36, "<I", 0xFFFFFFF8),
            ("ultrac-macos-arm64", 32 + 64, "<I", 0xFFFFFFFF),
            ("ultrac-macos-arm64", 32 + 272 + 12, "<I", 0xFFFFFFFF),
            ("ultrac-macos-arm64", 520, "<I", 0xFFFFFFFF),
            ("ultrac-macos-universal", 4, ">I", 0xFFFFFFFF),
            ("ultrac-macos-universal", 16, ">I", 0xFFFFFFF0),
            ("ultrac-macos-universal", 24, ">I", 63),
            ("ultrac-linux-arm64", 32, "<Q", 0xFFFFFFFFFFFFFFF0),
            ("ultrac-linux-arm64", 56, "<H", 0xFFFF),
            ("ultrac-linux-arm64", 40, "<Q", 0xFFFFFFFFFFFFFFF0),
            ("ultrac-linux-arm64", 60, "<H", 0xFFFF),
            ("ultrac-linux-arm64", 62, "<H", 0xFFFF),
            ("ultrac-windows-x86_64.exe", 60, "<I", 0xFFFFFFF0),
            ("ultrac-windows-x86_64.exe", 134, "<H", 0xFFFF),
            ("ultrac-windows-x86_64.exe", 148, "<H", 1),
            ("ultrac-windows-x86_64.exe", 152, "<H", 0x10B),
            ("ultrac-windows-x86_64.exe", 152 + 108, "<I", 0xFFFFFFFF),
            ("ultrac-windows-x86_64.exe", 392 + 20, "<I", 0xFFFFFFF0),
            ("ultrac-windows-x86_64.exe", 152 + 112 + 8, "<I", 0xFFFFF000),
            ("ultrac-windows-x86_64.exe", 1024, "<I", 0xFFFFF000),
            ("ultrac-windows-x86_64.exe", 1024 + 0x40, "<Q", 0xFFFFF000),
        ]
        for filename, offset, fmt, value in mutations:
            payload = bytearray(fixtures[filename])
            struct.pack_into(fmt, payload, offset, value)
            with self.subTest(target=filename, offset=offset, value=value):
                with self.assertRaises(target_formats.TargetFormatError):
                    target_formats.parse_target(bytes(payload), expected[filename])

    def test_wasi_identity_requires_actual_import_section_not_embedded_text(self):
        bare, wasi = fixture_wasm(wasi=False), fixture_wasm(wasi=True)
        expected = {t.filename: t for t in target_formats.EXPECTED_TARGETS}
        self.assertIn(b"wasi_snapshot_preview1", bare)
        self.assertEqual(target_formats.parse_target(bare, expected["ultrac.wasm"]).imports, ())
        with self.assertRaisesRegex(target_formats.TargetFormatError, "import ABI"):
            target_formats.parse_target(bare, expected["ultrac.wasi.wasm"])
        parsed = target_formats.parse_target(wasi, expected["ultrac.wasi.wasm"])
        self.assertEqual({i.name for i in parsed.imports}, {"fd_write", "proc_exit"})
        wrong_signature = wasi.replace(b"fd_write\0\x01", b"fd_write\0\x00", 1)
        with self.assertRaisesRegex(target_formats.TargetFormatError, "fd_write import signature"):
            target_formats.parse_target(wrong_signature, expected["ultrac.wasi.wasm"])
        bad_import_count = bytearray(wasi)
        reader = target_formats.Reader(wasi, "fixture")
        reader.pos = 8
        while reader.remaining:
            section_id, size = reader.byte(), reader.uleb()
            if section_id == 2:
                bad_import_count[reader.pos] = 0x7F
                break
            reader.pos += size
        with self.assertRaises(target_formats.TargetFormatError):
            target_formats.parse_target(bytes(bad_import_count), expected["ultrac.wasi.wasm"])

    def test_wasm_varints_and_counts_are_bounded_before_access_or_iteration(self):
        for data in (b"\x80" * 6, b"\xff\xff\xff\xff\x10"):
            with self.assertRaises(target_formats.TargetFormatError):
                target_formats.Reader(data, "fixture").uleb()
        with self.assertRaises(target_formats.TargetFormatError):
            target_formats.Reader(b"\x80" * 10, "fixture").sleb(64)
        expected = next(t for t in target_formats.EXPECTED_TARGETS if t.filename == "ultrac.wasm")
        for tail in (b"\x01\x80\x80\x80\x80\x80\0", b"\x01\x02\x7f\x60"):
            with self.assertRaises(target_formats.TargetFormatError):
                target_formats.parse_target(b"\0asm\x01\0\0\0" + tail, expected)

    def test_structural_parser_mutations_have_only_controlled_outcomes(self):
        rng = random.Random(12012)
        for expected in target_formats.EXPECTED_TARGETS:
            original = target_fixtures()[expected.filename]
            for trial in range(40):
                payload = bytearray(original)
                if trial % 2:
                    del payload[rng.randrange(len(payload)):]
                else:
                    payload[rng.randrange(len(payload))] ^= rng.randrange(1, 256)
                with self.subTest(target=expected.filename, trial=trial):
                    try:
                        target_formats.parse_target(bytes(payload), expected)
                    except target_formats.TargetFormatError:
                        pass  # Padding/instruction mutations may remain structurally valid.

    def test_malformed_or_swapped_target_rejected_before_archive_or_manifest(self):
        out = self.root / "candidate"
        (out / "targets").mkdir(parents=True)
        for filename, payload in target_fixtures().items():
            (out / "targets" / filename).write_bytes(payload)
        targets = boot.validate_targets(out / "targets")
        self.assertTrue(all(not item["execution_verified"] for item in targets))
        (out / "targets/ultrac.wasi.wasm").write_bytes(fixture_wasm(wasi=False))
        with self.assertRaisesRegex(RuntimeError, "invalid target ultrac.wasi.wasm"):
            boot.package_candidate(boot.release_helpers(), self.root / "unused compiler", self.root / "unused fixture",
                                   self.root, out, "macos-arm64", "a" * 64, targets)
        self.assertFalse((out / "candidate-manifest.json").exists())
        self.assertFalse(list(out.glob("*.tar.gz")))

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


def real_target_regressions(directory: Path, output: Path):
    """Exercise actual emitted artifacts; no foreign-runtime execution claim."""
    payloads = {target.filename: (directory / target.filename).read_bytes()
                for target in target_formats.EXPECTED_TARGETS}
    cases = []
    for expected in target_formats.EXPECTED_TARGETS:
        original = payloads[expected.filename]
        parsed = target_formats.parse_target(original, expected)
        cases.append({"kind": "accept-current-emitted-target", "target": expected.filename,
                      "sha256": boot.hashlib.sha256(original).hexdigest(), "execution_proof": False})
        for name, substituted in payloads.items():
            if name == expected.filename:
                continue
            try:
                target_formats.parse_target(substituted, expected)
            except target_formats.TargetFormatError as error:
                cases.append({"kind": "reject-cross-target-substitution", "expected": expected.filename,
                              "substituted": name, "diagnostic": str(error)})
            else:
                raise RuntimeError(f"accepted wrong target {name} as {expected.filename}")
        cuts = {0, 4, 7, 15, 31, 63, len(original) - 1}
        # One boundary per structural region class, not thousands of individual
        # symbol/local-var bytes. Keep exact original bytes/options; never repair them.
        selected = {}
        for region in parsed.regions:
            if region.size and any(word in region.name for word in ("header", "table", "load commands", "section", "signature", "fat slice")):
                selected[region.name] = region.offset + region.size - 1
        cuts.update(selected.values())
        for cut in sorted(cut for cut in cuts if 0 <= cut < len(original)):
            try:
                target_formats.parse_target(original[:cut], expected)
            except target_formats.TargetFormatError as error:
                cases.append({"kind": "reject-structural-truncation", "target": expected.filename,
                              "cut": cut, "diagnostic": str(error)})
            else:
                raise RuntimeError(f"accepted truncated required target structures: {expected.filename} at {cut}")
    bare = payloads["ultrac.wasm"]
    require_marker = b"wasi_snapshot_preview1" in bare
    if not require_marker:
        raise RuntimeError("actual bare compiler fixture no longer contains WASI text; update this regression deliberately")
    output.write_text(json.dumps({"success": True, "case_count": len(cases),
        "actual_bare_compiler_contains_wasi_text": True,
        "actual_bare_compiler_import_count": len(target_formats.parse_target(bare,
            next(t for t in target_formats.EXPECTED_TARGETS if t.filename == "ultrac.wasm")).imports),
        "scope": "bounded container/target validation, NOT foreign execution", "cases": cases}, indent=2) + "\n")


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
    real_target_regressions(baseline_args.out / "targets", out / "baseline-target-regressions.json")
    args = argparse.Namespace(manifest=boot.MANIFEST, seed=seed, source_root=source, out=out / "candidate")
    boot.build(args)
    real_target_regressions(args.out / "targets", out / "changed-target-regressions.json")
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
    policy = out / "standalone-install.policy"
    backend = boot.backend_for_host(boot.NativeHost.detect())
    backend.write_policy(policy, seed=seed, output=out, stages=out)
    sandbox = boot.Sandbox(policy, backend=backend)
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
