#!/usr/bin/env python3
"""Executable bootstrap contracts. Run unit tests here; --integration adds real builds."""
from __future__ import annotations

import argparse
import base64
import contextlib
from dataclasses import dataclass
import io
import json
import os
import random
import re
import secrets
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

    def test_cutover_unit_protocol_can_satisfy_matrix_but_production_rejects_it(self):
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        with self.assertRaisesRegex(RuntimeError, "unit protocol fixture"):
            validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES))
        cases = validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)
        result = assess_cutover_cases(True, cases, [])
        self.assertTrue(result["ready"])  # UNIT protocol only: not a real executable/native proof.
        self.assertEqual(result["full_cutover"], "READY")
        self.assertFalse(assess_cutover_cases(True, {}, [])["ready"])
        self.assertEqual(assess_cutover_cases(True, {}, [])["full_cutover"], "BLOCKED")
        self.assertEqual(assess_cutover_cases(True, cases, ["mismatched proof"])["full_cutover"], "FAIL")
        self.assertEqual(set(CUTOVER_REQUIRED_VERBS), CUTOVER_CASES)

    def test_cutover_rejects_producer_drift_even_when_s1_records_the_new_live_hash(self):
        for mode in ("changed-bytes", "changed-to-final-consumer-bytes"):
            with self.subTest(mode=mode):
                context, bundle, expected, work = unit_cutover_protocol_fixture(self.root / mode)
                producer = Path(context["producer"]["path"])
                pinned = context["producer"]["sha256"]
                replacement = b"UNIT drift after fresh producer was pinned"
                if mode == "changed-to-final-consumer-bytes":
                    replacement = Path(bundle["artifacts"][0]["stages"]["S3"]["path"]).read_bytes()
                producer.write_bytes(replacement)
                actual = boot.digest(producer)
                self.assertNotEqual(actual, pinned)
                for artifact in bundle["artifacts"]:
                    artifact["stages"]["S1"]["produced_by"]["executable_sha256"] = actual
                with self.assertRaisesRegex(RuntimeError, "pinned producer bytes changed"):
                    validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)
                self.assertEqual(context["producer"]["sha256"], pinned)

    def test_cutover_rejects_consumer_alias_of_matching_pinned_producer(self):
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        producer = Path(context["producer"]["path"])
        producer.write_bytes(Path(bundle["artifacts"][0]["stages"]["S3"]["path"]).read_bytes())
        context["producer"]["sha256"] = boot.digest(producer)
        for artifact in bundle["artifacts"]:
            artifact["stages"]["S1"]["produced_by"]["executable_sha256"] = context["producer"]["sha256"]
        with self.assertRaisesRegex(RuntimeError, "producer/ultrac alias"):
            validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)

    def test_cutover_rejects_producer_path_and_hardlink_as_consumer_stage(self):
        for mode in ("same-path", "hard-link"):
            with self.subTest(mode=mode):
                context, bundle, expected, work = unit_cutover_protocol_fixture(self.root / mode)
                producer = work / "UNIT-pinned-producer"
                producer.write_bytes(Path(context["producer"]["path"]).read_bytes())
                context["producer"]["path"] = str(producer)
                for artifact in bundle["artifacts"]:
                    command = artifact["stages"]["S1"]["produced_by"]
                    command["argv"][0] = command["environment"]["_"] = str(producer)
                alias = producer
                if mode == "hard-link":
                    alias = work / "UNIT-hardlink-alias"
                    os.link(producer, alias)
                stage = bundle["artifacts"][0]["stages"]["S1"]
                stage.update(path=str(alias), sha256=context["producer"]["sha256"])
                stage["produced_by"]["argv"][-1] = str(alias)
                with self.assertRaisesRegex(RuntimeError, "aliases pinned producer file"):
                    validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)

    def test_cutover_rechecks_producer_pin_before_final_ready_even_after_all_cases_validate(self):
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        cases = validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)
        self.assertTrue(finalize_cutover_proof(context, True, cases, [], [])["ready"])  # UNIT predicate only.
        Path(context["producer"]["path"]).write_bytes(b"UNIT late drift after successful bundle validation")
        result = finalize_cutover_proof(context, True, cases, [], [])
        self.assertEqual(result["full_cutover"], "FAIL")
        self.assertFalse(result["ready"])
        self.assertIn("pinned producer bytes changed", result["proof_failures"][0])

    def test_cutover_rejects_stale_source_stage_and_s1_security_commands(self):
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        for mutate in (lambda b: b.update(source_revision="0" * 40),
                       lambda b: b.update(source_tree_sha256="0" * 64),
                       lambda b: b.update(harness_source_sha256="0" * 64),
                       lambda b: b.update(observations_sha256="0" * 64),
                       lambda b: b["artifacts"][0]["stages"]["S2"].update(sha256="0" * 64),
                       lambda b: b["cases"][0]["commands"][0].update(stdout_base64="!malformed!"),
                       lambda b: b["cases"][0]["commands"][0].update(cwd=None),
                       lambda b: b["cases"][0]["commands"][0].update(executable_sha256="0" * 64),
                       lambda b: b["cases"][0]["commands"][0].update(profile_sha256="not-an-isolation-profile"),
                       lambda b: b["cases"][0]["commands"][0]["environment"].update(PATH="/usr/bin"),
                       lambda b: b["artifacts"][0]["stages"]["S2"]["produced_by"]["environment"].update(ULTRA_LIB_PATH="/oracle"),
                       lambda b: b["artifacts"][0]["stages"]["S2"]["produced_by"]["argv"].extend(["--lib-dir", "/oracle"]),
                       lambda b: b.update(nonce="old replay"),
                       lambda b: b["cases"][0].update(stage="S1"),
                       lambda b: b["cases"][0]["commands"][0]["argv"].__setitem__(0, b["artifacts"][0]["stages"]["S1"]["path"])):
            changed = json.loads(json.dumps(bundle))
            mutate(changed)
            with self.assertRaises(RuntimeError):
                validate_cutover_bundle(changed, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)

    def test_cutover_cannot_use_generic_fixture_or_rust_oracle_as_consumer_lineage(self):
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        for mode in ("generic", "extra-unused-entry", "oracle-role", "changed-options"):
            changed = json.loads(json.dumps(bundle))
            command = changed["artifacts"][0]["stages"]["S1"]["produced_by"]
            if mode == "generic":
                command["argv"][2] = str(work / "generic-fixture.ultra")
            elif mode == "extra-unused-entry":
                command["argv"].insert(2, str(work / "generic-fixture.ultra"))
            elif mode == "oracle-role":
                command["role"] = "fixture-oracle"
            else:
                changed["artifacts"][0]["stages"]["S3"]["produced_by"]["argv"].append("--strip")
            with self.subTest(mode=mode), self.assertRaises(RuntimeError):
                validate_cutover_bundle(changed, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)

    def test_cutover_evaluates_approved_observations_not_green_assertion_strings(self):
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        case = bundle["cases"][0]
        case["assertions"] = [{"id": "everything passes", "passed": True}]
        case["commands"][0]["stdout_base64"] = base64.b64encode(b"WRONG ACTUAL OUTPUT").decode()
        with self.assertRaisesRegex(RuntimeError, "observed stream differs"):
            validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)
        context2, bundle2, expected2, work2 = unit_cutover_protocol_fixture(self.root / "second")
        (work2 / "relative-source.ultra").write_bytes(b"clobbered source despite reported success")
        with self.assertRaisesRegex(RuntimeError, "file bytes changed"):
            validate_cutover_bundle(bundle2, context2, work2, expected2, frozenset(CUTOVER_CASES), _unit_protocol=True)

    def test_cutover_requires_negative_behaviors_and_concrete_install_migration_observations(self):
        import copy
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        changed, weaker = copy.deepcopy(bundle), copy.deepcopy(expected)
        for case in changed["cases"]:
            if case["id"] == "checker-soundness-and-honest-bounds":
                for command in case["commands"]:
                    command["returncode"] = 0
        for command in weaker["cases"]["checker-soundness-and-honest-bounds"]["commands"]:
            command["returncode"] = 0
        with self.assertRaisesRegex(RuntimeError, "safe AND failing/unsupported"):
            validate_cutover_bundle(changed, context, work, weaker, frozenset(CUTOVER_CASES), _unit_protocol=True)
        weaker = copy.deepcopy(expected)
        weaker["cases"]["native-only-development-ci-release-install"]["files"] = []
        with self.assertRaisesRegex(RuntimeError, "concrete installation/migration/source"):
            validate_cutover_bundle(bundle, context, work, weaker, frozenset(CUTOVER_CASES), _unit_protocol=True)

    def test_cutover_production_registry_has_no_arbitrary_tracked_script_or_force_flag(self):
        with self.assertRaisesRegex(RuntimeError, "canonical registry"):
            registered_cutover_harness(boot.ROOT, Path("scripts/test_bootstrap.py"))
        pending = HarnessRegistration("scripts/test_bootstrap.py", "bootstrap/seed.json", frozenset())
        with self.assertRaisesRegex(ProofBlocked, "fingerprints not approved"):
            registered_cutover_harness(boot.ROOT, Path("scripts/test_bootstrap.py"), (pending,))
        mismatched = HarnessRegistration("scripts/test_bootstrap.py", "bootstrap/seed.json", frozenset(), "0" * 64, "1" * 64)
        with self.assertRaisesRegex(RuntimeError, "reviewed registry fingerprints"):
            registered_cutover_harness(boot.ROOT, Path("scripts/test_bootstrap.py"), (mismatched,))
        for forbidden_override in ("--force-ready", "--unit-protocol"):
            result = subprocess.run([sys.executable, "-B", str(boot.ROOT / "scripts/test_bootstrap.py"), forbidden_override], capture_output=True)
            self.assertEqual(result.returncode, 2)
            self.assertIn(b"unrecognized arguments", result.stderr)

    def test_cutover_missing_unknown_and_unsupported_contracts_remain_blocked(self):
        context, bundle, expected, work = unit_cutover_protocol_fixture(self.root)
        changed = json.loads(json.dumps(bundle))
        changed["cases"][0]["id"] = "unknown-mandatory-contract"
        with self.assertRaises(ProofBlocked):
            validate_cutover_bundle(changed, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)
        cases = validate_cutover_bundle(bundle, context, work, expected, frozenset(CUTOVER_CASES), _unit_protocol=True)
        cases.pop("run-repl")
        result = assess_cutover_cases(True, cases, [])
        self.assertEqual(result["full_cutover"], "BLOCKED")
        self.assertIn("run-repl", next(row for row in result["gates"] if row["id"] == "public-cli")["missing_cases"])
        unsupported = dict(bundle, cases=[], unsupported_cases=["run-repl"])
        self.assertEqual(validate_cutover_bundle(unsupported, context, work, expected,
                         frozenset(CUTOVER_CASES), _unit_protocol=True), {})
        self.assertEqual(assess_cutover_cases(True, {}, [], ["unsupported run-repl"])["full_cutover"], "BLOCKED")

    def test_cutover_cli_rejects_source_and_proof_output_json_aliases_before_execution(self):
        source_output = boot.ROOT / "UNIT-cutover-report-must-not-create.json"
        self.assertFalse(source_output.exists())
        proof_root = self.root / "fresh-proof-output"
        for output in (source_output, proof_root / "producer/report.json"):
            argv = [sys.executable, "-B", str(boot.ROOT / "scripts/test_bootstrap.py"),
                    "--cutover-matrix", str(self.root / "missing-seed"), "--out", str(proof_root), "--json-output", str(output)]
            result = subprocess.run(argv, capture_output=True)
            self.assertEqual(result.returncode, 2)
            self.assertIn(b"outside the source checkout", result.stderr)
        self.assertFalse(source_output.exists())
        self.assertFalse(proof_root.exists())

    def test_git_provenance_queries_disable_optional_index_mutation(self):
        helpers = boot.release_helpers()
        with patch.object(helpers.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "UNIT", "")) as run:
            helpers.git_info(boot.ROOT)
        self.assertTrue(run.call_args_list)
        for call in run.call_args_list:
            self.assertEqual(call.args[0][:2], ["git", "--no-optional-locks"])

    def test_cutover_registry_accepts_matching_tracked_reviewed_blobs_in_unit_repo_only(self):
        source = self.root / "UNIT-registry-repo"
        source.mkdir()
        harness = source / "UNIT-harness.py"
        harness.write_text("raise RuntimeError('UNIT metadata fixture; never execute')\n")
        observations = source / "UNIT-expected.json"
        observations.write_text(json.dumps({"schema_version": 1, "cases": {}}))
        for argv in (["git", "init", "-q"], ["git", "add", "UNIT-harness.py", "UNIT-expected.json"],
                     ["git", "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", "-c", "user.name=Unit Fixture", "-c", "user.email=unit@example.invalid", "commit", "-qm", "UNIT fixture"]):
            subprocess.run(argv, cwd=source, capture_output=True, check=True)
        registration = HarnessRegistration("UNIT-harness.py", "UNIT-expected.json", frozenset(),
                                           boot.digest(harness), boot.digest(observations))
        approved, path, policy = registered_cutover_harness(source, Path("UNIT-harness.py"), (registration,))
        self.assertEqual(approved, registration)
        self.assertEqual(path, harness.resolve())
        self.assertEqual(policy["cases"], {})
        self.assertEqual(assess_cutover_cases(True, {}, [])["full_cutover"], "BLOCKED")

    def test_cutover_output_is_exclusive_and_never_mutates_source_or_existing_results(self):
        existing = self.root / "existing-results"
        existing.mkdir()
        marker = existing / "readiness.json"
        marker.write_bytes(b"preserve existing user result")
        with self.assertRaisesRegex(RuntimeError, "refusing to clobber"):
            run_cutover_matrix(self.root / "missing seed", existing, [])
        self.assertEqual(marker.read_bytes(), b"preserve existing user result")
        inside_source = boot.ROOT / "cutover-output-must-not-be-created"
        self.assertFalse(inside_source.exists())
        with self.assertRaisesRegex(RuntimeError, "outside the source checkout"):
            run_cutover_matrix(self.root / "missing seed", inside_source, [])
        self.assertFalse(inside_source.exists())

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


# Cutover cases are required contracts, not manually editable status flags. Harnesses
# from the exact clean source revision must freshly produce stage-bound executable proofs.
CUTOVER_GATES = (
    ("native-source", "3c0d8ae4", ("native-source-fixedpoint-final-artifact",)),
    ("native-review-regressions", "3c0d8ae4 / b5b16442", (
        "source-output-aliases", "resolved-library-identity-conflicts", "imported-state-checker-coverage",
        "exec-failure-versus-program-127", "exclusive-temporary-artifact-lifecycle")),
    ("public-cli", "3c0d8ae4", (
        "spec-grammar-coverage", "checker-soundness-and-honest-bounds", "check-against-live",
        "test-discovery-filter-isolation", "run-entry-and-json", "run-repl", "run-bench",
        "build-native-and-live-snapshot", "inspect-swap-rollback-live", "pull-live-and-artifacts",
        "advertised-target-policy")),
    ("linux-proof", "6bac4ef4", ("linux-arm64-glibc-enforced-execution-install", "linux-arm64-musl-enforced-execution-install",
                                         "linux-x86_64-glibc-enforced-execution-install", "linux-x86_64-musl-enforced-execution-install")),
    ("other-platform-proof", "unassigned", ("macos-arm64-native-install", "windows-x86_64-native-install")),
    ("regression-migration", "unassigned", ("rust-regression-inventory-covered",)),
    ("seed-provenance", "unassigned / maintainer", ("seed-immutable-maintainer-provenance",)),
    ("website-pin", "unassigned", ("site-pinned-current-wasm",)),
    ("atomic-defaults", "coordinator / ownership unreserved", ("native-only-development-ci-release-install",)),
    ("independent-review", "coordinator / independent reviewers", ("reviewed-code-and-final-stage",)),
)
CUTOVER_CASES = {case for _, _, cases in CUTOVER_GATES for case in cases}
CUTOVER_REQUIRED_VERBS = {
    "native-source-fixedpoint-final-artifact": {"spec"}, "source-output-aliases": {"build"},
    "resolved-library-identity-conflicts": {"check"}, "imported-state-checker-coverage": {"check"},
    "exec-failure-versus-program-127": {"run"}, "exclusive-temporary-artifact-lifecycle": {"run"},
    "spec-grammar-coverage": {"spec"}, "checker-soundness-and-honest-bounds": {"check"},
    "check-against-live": {"check"}, "test-discovery-filter-isolation": {"test"},
    "run-entry-and-json": {"run"}, "run-repl": {"run"}, "run-bench": {"run"},
    "build-native-and-live-snapshot": {"build"}, "inspect-swap-rollback-live": {"inspect", "swap", "rollback"},
    "pull-live-and-artifacts": {"pull"}, "advertised-target-policy": {"spec", "build"},
    "linux-arm64-glibc-enforced-execution-install": {"spec", "check", "test", "build", "run"},
    "linux-arm64-musl-enforced-execution-install": {"spec", "check", "test", "build", "run"},
    "linux-x86_64-glibc-enforced-execution-install": {"spec", "check", "test", "build", "run"},
    "linux-x86_64-musl-enforced-execution-install": {"spec", "check", "test", "build", "run"},
    "macos-arm64-native-install": {"spec", "check", "test", "build", "run"},
    "windows-x86_64-native-install": {"spec", "check", "test", "build", "run"},
    "rust-regression-inventory-covered": {"test"}, "seed-immutable-maintainer-provenance": {"build"},
    "site-pinned-current-wasm": {"build"}, "native-only-development-ci-release-install": {"spec", "build", "test"},
    "reviewed-code-and-final-stage": {"spec", "check"},
}
CUTOVER_REQUIRED_FLAGS = {"check-against-live": "--against", "test-discovery-filter-isolation": "--filter",
                          "run-repl": "--repl", "run-bench": "--bench", "build-native-and-live-snapshot": "--from"}
CUTOVER_PLATFORM_CASES = {"linux-arm64-glibc-enforced-execution-install": "linux-arm64",
                          "linux-arm64-musl-enforced-execution-install": "linux-arm64",
                          "linux-x86_64-glibc-enforced-execution-install": "linux-x86_64",
                          "linux-x86_64-musl-enforced-execution-install": "linux-x86_64",
                          "macos-arm64-native-install": "macos-arm64", "windows-x86_64-native-install": "windows-x86_64"}
CUTOVER_POSITIVE_NEGATIVE_CASES = frozenset({"resolved-library-identity-conflicts", "imported-state-checker-coverage",
    "checker-soundness-and-honest-bounds", "test-discovery-filter-isolation", "run-entry-and-json",
    "exclusive-temporary-artifact-lifecycle"})
CUTOVER_MIN_COMMANDS = {"source-output-aliases": 2, "resolved-library-identity-conflicts": 3,
    "imported-state-checker-coverage": 2, "checker-soundness-and-honest-bounds": 3,
    "test-discovery-filter-isolation": 3, "run-entry-and-json": 3, "build-native-and-live-snapshot": 2,
    "exclusive-temporary-artifact-lifecycle": 2}
CUTOVER_MIN_FILES = {"source-output-aliases": 2, "exclusive-temporary-artifact-lifecycle": 1,
    "native-only-development-ci-release-install": 4,
    "rust-regression-inventory-covered": 1, "seed-immutable-maintainer-provenance": 1,
    "site-pinned-current-wasm": 2, "reviewed-code-and-final-stage": 1,
    **{case: 2 for case in CUTOVER_PLATFORM_CASES}}


@dataclass(frozen=True)
class HarnessRegistration:
    path: str
    observations_path: str
    cases: frozenset[str]
    code_sha256: str | None = None
    observations_sha256: str | None = None


# Canonical slots are NOT approvals. Hashes are populated only by a reviewed code+
# registry decision. Current candidate infrastructure has no approved native-cutover
# harness, so real CLI mode blocks rather than accept any arbitrary tracked Python file.
CUTOVER_HARNESSES = (
    HarnessRegistration("tests/native_cli/test_contract.py", "tests/native_cli/cutover_expected.json",
        frozenset(case for gate, _, cases in CUTOVER_GATES if gate in ("native-source", "public-cli") for case in cases)),
    HarnessRegistration("tests/native_cli/fixtures/test_loader.py", "tests/native_cli/fixtures/cutover_expected.json",
        frozenset(case for gate, _, cases in CUTOVER_GATES if gate == "native-review-regressions" for case in cases)),
    HarnessRegistration("scripts/test_bootstrap_linux.py", "tests/cutover/linux_expected.json",
        frozenset(case for gate, _, cases in CUTOVER_GATES if gate == "linux-proof" for case in cases)),
    HarnessRegistration("tests/cutover/test_platforms.py", "tests/cutover/platforms_expected.json",
        frozenset(case for gate, _, cases in CUTOVER_GATES if gate == "other-platform-proof" for case in cases)),
    HarnessRegistration("tests/cutover/test_transition.py", "tests/cutover/transition_expected.json",
        frozenset(case for gate, _, cases in CUTOVER_GATES
                  if gate in ("regression-migration", "seed-provenance", "website-pin", "atomic-defaults", "independent-review")
                  for case in cases)),
)


class ProofBlocked(RuntimeError):
    """Missing/unimplemented/unapproved evidence, not a malformed proof or override."""


def proof_require(condition, message):
    if not condition:
        raise RuntimeError(f"invalid cutover executable proof: {message}")


def cutover_inventory(root: Path) -> dict[str, str]:
    inventory = boot.source_inventory(root)
    inventory.update({str(path.relative_to(root)): boot.digest(path)
                      for path in sorted((root / "examples/ultra").rglob("*.ultra"))})
    return inventory


def cutover_controllers(root: Path) -> dict:
    """Bind controllers to committed bytes, not merely to compiler-library inventory."""
    controllers = {}
    for path in sorted((root / "scripts").glob("*.py")):
        relative = path.relative_to(root).as_posix()
        committed = subprocess.run(["git", "--no-optional-locks", "show", f"HEAD:{relative}"], cwd=root, capture_output=True)
        proof_require(committed.returncode == 0 and committed.stdout == path.read_bytes(),
                      f"controller is not byte-equal to committed source: {relative}")
        controllers[relative] = {"sha256": boot.digest(path), "bytes": path.stat().st_size}
    return controllers


def proof_command(record: dict) -> list[str]:
    proof_require(isinstance(record, dict), "command must be an object")
    argv = record.get("argv")
    proof_require(isinstance(argv, list) and argv and
                  all(isinstance(arg, str) and "\0" not in arg for arg in argv), "invalid explicit command argv")
    proof_require(Path(argv[0]).is_absolute(), "command executable must be absolute")
    proof_require(isinstance(record.get("executable_sha256"), str) and
                  re.fullmatch(r"[0-9a-f]{64}", record["executable_sha256"]) is not None,
                  "command lacks executable digest at invocation")
    proof_require(type(record.get("returncode")) is int, "command lacks actual exit status")
    proof_require(isinstance(record.get("cwd"), str) and Path(record["cwd"]).is_absolute(), "command lacks actual absolute cwd")
    environment = record.get("environment")
    proof_require(isinstance(environment, dict) and environment.get("PATH") == "" and environment.get("_") == argv[0] and
                  all(isinstance(key, str) and isinstance(value, str) for key, value in environment.items()),
                  "command lacks actual minimal environment")
    proof_require(isinstance(record.get("profile_sha256"), str) and
                  re.fullmatch(r"[0-9a-f]{64}", record["profile_sha256"]) is not None, "command lacks actual isolation profile identity")
    for key in ("stdout_base64", "stderr_base64"):
        proof_require(isinstance(record.get(key), str), f"missing raw {key}")
        try:
            base64.b64decode(record[key], validate=True)
        except ValueError as error:
            raise RuntimeError(f"invalid cutover executable proof: malformed {key}") from error
    return argv


def proof_path(value, work: Path) -> Path:
    proof_require(isinstance(value, str), "artifact path must be a string")
    path = Path(value)
    proof_require(path.is_absolute() and not path.is_symlink() and path.is_file(), "artifact is absent/not a fresh regular file")
    resolved = path.resolve()
    proof_require(resolved.is_relative_to(work.resolve()), "artifact escapes fresh harness output directory")
    return resolved


def expected_stream(actual: bytes, expected: dict) -> None:
    proof_require(isinstance(expected, dict), "missing registry-owned stream expectation")
    mode = expected.get("mode")
    if mode in ("exact", "contains"):
        proof_require(isinstance(expected.get("base64"), str), "missing concrete expected bytes")
        wanted = base64.b64decode(expected["base64"], validate=True)
        proof_require(mode == "exact" or wanted, "universal empty contains expectation")
        proof_require(actual == wanted if mode == "exact" else wanted in actual, "observed stream differs from approved expected bytes")
    elif mode == "regex":
        pattern = expected.get("pattern")
        proof_require(isinstance(pattern, str) and pattern and pattern not in (".*", "^.*$", "[\\s\\S]*"),
                      "unconstrained stream expectation")
        proof_require(re.fullmatch(pattern.encode(), actual, re.DOTALL) is not None,
                      "observed stream differs from approved expected pattern")
    else:
        raise RuntimeError("invalid cutover executable proof: unsupported expected stream observation")


def expected_path(description: dict, context: dict, work: Path) -> Path:
    proof_require(isinstance(description, dict), "missing approved path observation")
    proof_require(("work_path" in description) != ("source_path" in description), "path observation requires exactly one approved root")
    if "work_path" in description:
        root, relative = work.resolve(), description["work_path"]
    elif "source_path" in description:
        root, relative = Path(context["source_root"]).resolve(), description["source_path"]
    else:
        raise RuntimeError("invalid cutover executable proof: path observation lacks approved root")
    proof_require(isinstance(relative, str) and not Path(relative).is_absolute(), "observation path must be relative")
    path = (root / relative).resolve()
    proof_require(path.is_relative_to(root), "observation escapes approved path root")
    return path


def check_case_observations(case: dict, expected: dict, artifact: dict, context: dict, work: Path) -> tuple[int, int]:
    proof_require(isinstance(expected, dict), "case has no registry-owned concrete expectations")
    commands, wanted = case.get("commands"), expected.get("commands")
    proof_require(isinstance(commands, list) and commands and isinstance(wanted, list) and
                  len(commands) == len(wanted), "missing/mismatched actual command observations")
    proof_require(len(commands) >= CUTOVER_MIN_COMMANDS.get(case["id"], 1), "required concrete scenario variants not exercised")
    codes = {command.get("returncode") for command in commands if isinstance(command, dict)}
    if case["id"] in CUTOVER_POSITIVE_NEGATIVE_CASES:
        proof_require(0 in codes and any(code != 0 for code in codes), "missing safe AND failing/unsupported command observations")
    for command, expectation in zip(commands, wanted):
        argv = proof_command(command)
        proof_require(command.get("role") == "native-cli", "fixture/oracle command cannot qualify as native CLI proof")
        proof_require(Path(argv[0]).resolve() == artifact["path"] and command["executable_sha256"] == artifact["sha256"],
                      "security/command proof ran another generation/bytes (not final S3)")
        proof_require(isinstance(expectation, dict) and type(expectation.get("returncode")) is int and
                      command["returncode"] == expectation["returncode"], "observed exit differs from approved expected outcome")
        tail = expectation.get("argv_tail")
        proof_require(isinstance(tail, list) and len(tail) == len(argv) - 1, "missing approved command arguments")
        for actual_arg, expected_arg in zip(argv[1:], tail):
            if isinstance(expected_arg, str):
                proof_require(actual_arg == expected_arg, "command argument differs from approved case")
            elif isinstance(expected_arg, dict) and set(expected_arg) == {"regex"}:
                pattern = expected_arg["regex"]
                proof_require(isinstance(pattern, str) and pattern and re.fullmatch(pattern, actual_arg) is not None,
                              "command argument does not match approved case")
            else:
                path = expected_path(expected_arg, context, work)
                cwd = Path(command.get("cwd", "")).resolve()
                proof_require((Path(actual_arg) if Path(actual_arg).is_absolute() else cwd / actual_arg).resolve() == path,
                              "command consumed another fixture/source path")
        expected_stream(base64.b64decode(command["stdout_base64"], validate=True), expectation.get("stdout"))
        expected_stream(base64.b64decode(command["stderr_base64"], validate=True), expectation.get("stderr"))
    proof_require(CUTOVER_REQUIRED_VERBS[case["id"]] <= {record["argv"][1] for record in commands if len(record["argv"]) > 1},
                  "required concrete command behavior not exercised")
    flag = CUTOVER_REQUIRED_FLAGS.get(case["id"])
    proof_require(flag is None or any(flag in record["argv"][1:] for record in commands), "required command mode not exercised")
    files = expected.get("files", [])
    absent = expected.get("absent_paths", [])
    proof_require(isinstance(files, list) and isinstance(absent, list), "invalid approved file observations")
    observed_paths = set()
    for observation in files:
        path = expected_path(observation, context, work)
        proof_require(path.is_file() and path not in observed_paths, "missing/duplicate concrete file observation")
        observed_paths.add(path)
        if "bytes_base64" in observation:
            proof_require(isinstance(observation["bytes_base64"], str), "invalid approved file bytes")
            proof_require(path.read_bytes() == base64.b64decode(observation["bytes_base64"], validate=True),
                          "file bytes changed from approved fixture/outcome")
        else:
            expected_sha = observation.get("sha256")
            proof_require(isinstance(expected_sha, str) and re.fullmatch(r"[0-9a-f]{64}", expected_sha) is not None and
                          boot.digest(path) == expected_sha, "file digest differs from approved outcome")
    for observation in absent:
        proof_require(not expected_path(observation, context, work).exists(), "required temporary/artifact cleanup failed")
    proof_require(len(observed_paths) >= CUTOVER_MIN_FILES.get(case["id"], 0), "required concrete installation/migration/source observations missing")
    if case["id"] == "exclusive-temporary-artifact-lifecycle":
        proof_require(absent, "exclusive temporary lifecycle lacks actual cleanup observation")
    if case["id"] == "source-output-aliases":
        proof_require(len(commands) >= 2 and len(observed_paths) >= 2,
                      "relative/absolute source overwrite protection needs actual commands and unchanged fixtures")
    if case["id"] == "exec-failure-versus-program-127":
        codes = {command["returncode"] for command in commands}
        proof_require(127 in codes and any(code != 127 for code in codes), "missing exec-failure/program-127 distinction")
    return len(commands), len(observed_paths) + len(absent)


def native_stage_arguments(argv: list[str], *, producer_entry: bool = False) -> tuple[str, tuple[str, ...]]:
    """Producer ultrac takes a source directly; consumer ultra uses the build verb."""
    inputs, semantic, seen = [], [], set()
    index = 1 if producer_entry else 2
    valued = {"--target", "--arch", "--os", "--lib-dir", "-o"}
    switches = {"--native", "--trace", "--strip", "--no-capsule"}
    while index < len(argv):
        argument = argv[index]
        if argument in valued:
            proof_require(argument not in seen, "duplicate source-build option")
            seen.add(argument)
            proof_require(index + 1 < len(argv), "stage build option lacks value")
            if argument != "-o":
                semantic += argv[index:index + 2]
            index += 2
        elif argument in switches:
            semantic.append(argument)
            index += 1
        else:
            proof_require(not argument.startswith("-"), "unapproved stage build option")
            inputs.append(argument)
            semantic.append(argument)
            index += 1
    proof_require(len(inputs) == 1, "stage must build ONE actual native entry, not a generic fixture plus unused entry argument")
    return inputs[0], tuple(semantic)


def pinned_cutover_producer(context: dict) -> tuple[Path, str]:
    """The fresh report pins the producer; replay may never silently repin live bytes."""
    producer = context.get("producer")
    proof_require(isinstance(producer, dict), "missing pinned producer")
    value, sha256 = producer.get("path"), producer.get("sha256")
    proof_require(isinstance(value, str) and isinstance(sha256, str) and
                  re.fullmatch(r"[0-9a-f]{64}", sha256) is not None, "invalid pinned producer identity")
    path = Path(value)
    proof_require(path.is_absolute() and not path.is_symlink() and path.is_file(), "pinned producer is absent/not a regular file")
    proof_require(boot.digest(path) == sha256, "pinned producer bytes changed")
    return path.resolve(), sha256


def validate_cutover_bundle(bundle: dict, context: dict, work: Path, expectations: dict,
                            allowed_cases: frozenset[str], *, _unit_protocol: bool = False) -> dict[str, dict]:
    """Validate newly replayed, reviewed-harness output; never accept an all-tests flag."""
    producer, producer_sha256 = pinned_cutover_producer(context)
    proof_require(isinstance(bundle, dict) and type(bundle.get("schema_version")) is int and bundle["schema_version"] == 1, "schema")
    proof_require(not bundle.get("unit_fixture_only") or _unit_protocol, "unit protocol fixture cannot qualify as production readiness")
    for key in ("nonce", "source_revision", "source_tree_sha256", "harness_source_sha256", "observations_sha256"):
        proof_require(bundle.get(key) == context[key], f"stale/mismatched {key}")
    source_entry = Path(context["native_entry"]).resolve()
    if not source_entry.is_dir() or not (source_entry / "main.ultra").is_file():
        raise ProofBlocked("native entry source is absent (ultrac is not an ultra alias)")
    proof_require(isinstance(expectations, dict) and expectations.get("schema_version") == 1 and
                  isinstance(expectations.get("cases"), dict), "invalid registry-owned observations schema")
    artifacts = bundle.get("artifacts")
    proof_require(isinstance(artifacts, list), "missing native source-built artifact records")
    bound = {}
    for artifact in artifacts:
        proof_require(isinstance(artifact, dict), "artifact record")
        identity, target = artifact.get("id"), artifact.get("target")
        proof_require(isinstance(identity, str) and identity and identity not in bound, "duplicate/missing artifact id")
        expected = next((item for item in target_formats.EXPECTED_TARGETS
                         if item.filename in (f"ultrac-{target}", f"ultrac-{target}.exe")), None)
        proof_require(expected is not None and expected.container != target_formats.Container.WASM,
                      "unsupported native artifact target")
        stages = artifact.get("stages")
        proof_require(isinstance(stages, dict) and set(stages) == {"S1", "S2", "S3"}, "native S1/S2/S3 records required")
        previous, previous_sha256 = producer, producer_sha256
        paths = []
        current_options = None
        for stage_id in ("S1", "S2", "S3"):
            stage = stages[stage_id]
            proof_require(isinstance(stage, dict), "stage record")
            path = proof_path(stage.get("path"), work)
            proof_require(path != producer and not path.samefile(producer), "consumer stage aliases pinned producer file")
            proof_require(path not in paths, "stage files must be distinct")
            proof_require(stage.get("source_revision") == context["source_revision"] and
                          stage.get("source_tree_sha256") == context["source_tree_sha256"], "stage source mismatch")
            proof_require(stage.get("sha256") == boot.digest(path), "stage file digest mismatch")
            command = stage.get("produced_by")
            argv = proof_command(command)
            proof_require(command.get("role") == "native-build", "Rust/fixture/oracle cannot qualify as native producer")
            proof_require(command["environment"] == {"PATH": "", "_": argv[0]},
                          "native source build inherited undeclared environment/library/toolchain state")
            proof_require(command["executable_sha256"] == previous_sha256, "stage executable bytes differ from pinned previous compiler")
            proof_require(command["returncode"] == 0 and Path(argv[0]).resolve() == previous and
                          len(argv) > 1 and (stage_id == "S1" or argv[1] == "build"),
                          "stage did not use required source-built previous compiler")
            cwd = Path(command.get("cwd", "")).resolve()
            proof_require("--lib-dir" in argv and argv.index("--lib-dir") + 1 < len(argv), "native source build lacks explicit current libraries")
            library_arg = Path(argv[argv.index("--lib-dir") + 1])
            proof_require((library_arg if library_arg.is_absolute() else cwd / library_arg).resolve() ==
                          (Path(context["source_root"]) / "lib").resolve(), "native source build consumed other libraries")
            input_arg, options = native_stage_arguments(argv, producer_entry=stage_id == "S1")
            proof_require((Path(input_arg) if Path(input_arg).is_absolute() else cwd / input_arg).resolve() in
                          (source_entry, source_entry / "main.ultra"),
                          "stage build did not consume current native entry source")
            if stage_id == "S2":
                current_options = options
            elif stage_id == "S3":
                proof_require(options == current_options, "current consumer S2/S3 source/options differ")
            proof_require("-o" in argv and argv.index("-o") + 1 < len(argv), "stage lacks explicit output")
            output_arg = Path(argv[argv.index("-o") + 1])
            proof_require((output_arg if output_arg.is_absolute() else cwd / output_arg).resolve() == path,
                          "stage output does not match produced file")
            paths.append(path)
            previous, previous_sha256 = path, stage["sha256"]
        final_sha = boot.digest(paths[2])
        proof_require(final_sha == boot.digest(paths[1]), "native current S2 != S3")
        proof_require(final_sha != producer_sha256, "native ultra artifact is a producer/ultrac alias")
        target_formats.parse_target(paths[2].read_bytes(), expected)
        bound[identity] = {"path": paths[2], "sha256": final_sha, "target": target}
    cases = bundle.get("cases")
    proof_require(isinstance(cases, list), "missing individual executable contract cases")
    unsupported = bundle.get("unsupported_cases", [])
    proof_require(isinstance(unsupported, list) and all(isinstance(case_id, str) for case_id in unsupported),
                  "invalid unsupported-case declarations")
    if set(unsupported) - CUTOVER_CASES:
        raise ProofBlocked("unknown mandatory unsupported-case contract")
    accepted = {}
    for case in cases:
        proof_require(isinstance(case, dict), "case record")
        case_id = case.get("id")
        proof_require(isinstance(case_id, str), "case id must be a string")
        if case_id not in CUTOVER_CASES:
            raise ProofBlocked(f"unknown mandatory case contract: {case_id}")
        proof_require(case_id in allowed_cases and case_id not in accepted and case_id not in unsupported,
                      "case is not approved for this harness / duplicate or contradictory claim")
        proof_require(isinstance(case.get("artifact_id"), str), "case lacks artifact identity")
        artifact = bound.get(case["artifact_id"])
        proof_require(artifact is not None and case.get("stage") == "S3" and
                      case.get("artifact_sha256") == artifact["sha256"], "case not bound to actual final S3 artifact")
        if case_id in CUTOVER_PLATFORM_CASES:
            proof_require(artifact["target"] == CUTOVER_PLATFORM_CASES[case_id], "wrong execution/install platform")
        count, file_count = check_case_observations(case, expectations["cases"].get(case_id), artifact, context, work)
        accepted[case_id] = {"target": artifact["target"], "artifact_sha256": artifact["sha256"],
                             "stage": "S3", "command_count": count, "file_observation_count": file_count}
    return accepted


def registered_cutover_harness(root: Path, requested: Path, registry=CUTOVER_HARNESSES):
    root = root.resolve()
    harness = (root / requested).resolve() if not requested.is_absolute() else requested.resolve()
    proof_require(harness.is_relative_to(root.resolve()), "harness outside current source")
    relative = harness.relative_to(root.resolve()).as_posix()
    registration = next((item for item in registry if item.path == relative), None)
    proof_require(registration is not None, "not a canonical registry-approved harness slot")
    if registration.code_sha256 is None or registration.observations_sha256 is None:
        raise ProofBlocked(f"{relative}: reviewed code/observation fingerprints not approved")
    observations = (root / registration.observations_path).resolve()
    proof_require(harness.is_file() and observations.is_relative_to(root.resolve()) and observations.is_file(),
                  "approved harness/observations absent")
    proof_require(boot.digest(harness) == registration.code_sha256 and
                  boot.digest(observations) == registration.observations_sha256,
                  "harness/observations differ from reviewed registry fingerprints")
    for path in (harness, observations):
        tracked = subprocess.run(["git", "--no-optional-locks", "ls-files", "--error-unmatch", "--", str(path.relative_to(root))],
                                 cwd=root, capture_output=True)
        proof_require(tracked.returncode == 0, "harness or observations not tracked at current revision")
    expected = json.loads(observations.read_text())
    proof_require(isinstance(expected, dict) and expected.get("schema_version") == 1 and
                  isinstance(expected.get("cases"), dict), "invalid approved observations")
    proof_require(all(isinstance(case_id, str) for case_id in expected["cases"]), "approved case IDs must be strings")
    if set(expected["cases"]) - CUTOVER_CASES:
        raise ProofBlocked("approved observations contain unknown mandatory case contracts")
    proof_require(set(expected["cases"]) <= registration.cases, "observations claim another harness contract scope")
    return registration, harness, expected


def assess_cutover_cases(producer_ok: bool | None, cases: dict, failures: list[str], blockers: list[str] | None = None) -> dict:
    producer_state = "PASS" if producer_ok is True else "FAIL" if producer_ok is False else "BLOCKED"
    rows = [{"id": "producer-candidate", "owner": "bootstrap lead", "status": producer_state}]
    for gate_id, owner, required in CUTOVER_GATES:
        missing = sorted(set(required) - cases.keys())
        rows.append({"id": gate_id, "owner": owner, "required_cases": list(required), "missing_cases": missing,
                     "status": "BLOCKED" if missing else "PASS"})
    blockers = blockers or []
    ready = producer_ok is True and not failures and not blockers and all(row["status"] == "PASS" for row in rows)
    state = "FAIL" if failures or producer_ok is False else "READY" if ready else "BLOCKED"
    return {"candidate_pipeline": "NOT_RUN" if producer_ok is None else producer_state, "full_cutover": state,
            "ready": ready, "gates": rows, "proof_failures": failures, "proof_blockers": blockers}


def finalize_cutover_proof(context: dict, producer_ok: bool, cases: dict,
                           failures: list[str], blockers: list[str]) -> dict:
    """Even a complete case set cannot become READY after producer trust-root drift."""
    failures = list(failures)
    try:
        pinned_cutover_producer(context)
    except (RuntimeError, OSError) as error:
        failures.append(f"producer trust-root recheck failed: {error}")
    return assess_cutover_cases(producer_ok, cases, failures, blockers)


def unit_cutover_protocol_fixture(root: Path):
    """Synthetic UNIT-only records. No compiler/process ran; production rejects this flag."""
    source = root / "UNIT-source"
    entry = source / "examples/ultra"
    entry.mkdir(parents=True)
    (entry / "main.ultra").write_text("# UNIT protocol data, NOT a native compiler\n")
    (source / "lib").mkdir()
    work = root / "UNIT-proof"
    work.mkdir()
    producer = root / "UNIT-producer"
    producer.write_bytes(b"UNIT metadata fixture only, NEVER EXECUTED")
    context = {"schema_version": 1, "nonce": "UNIT-nonce", "source_revision": "f" * 40,
               "source_tree_sha256": "a" * 64, "harness_source_sha256": "b" * 64,
               "observations_sha256": "c" * 64, "native_entry": str(entry), "source_root": str(source),
               "producer": {"path": str(producer), "sha256": boot.digest(producer)}}

    def command(argv, role, status=0, stdout=b"", stderr=b""):
        return {"argv": [str(arg) for arg in argv], "cwd": str(work), "role": role,
                "environment": {"PATH": "", "_": str(argv[0])}, "profile_sha256": "d" * 64,
                "executable_sha256": boot.digest(Path(argv[0])),
                "returncode": status, "stdout_base64": base64.b64encode(stdout).decode(),
                "stderr_base64": base64.b64encode(stderr).decode()}

    bundle = dict(context, unit_fixture_only=True, artifacts=[], cases=[])
    expectations = {"schema_version": 1, "cases": {}}
    formats = {"macos-arm64": fixture_macho(0x0100000C), "linux-arm64": fixture_elf(183),
               "linux-x86_64": fixture_elf(62), "windows-x86_64": fixture_pe(0x8664)}
    final_paths = {}
    for target, payload in formats.items():
        directory = work / target
        directory.mkdir()
        stages = {}
        previous = producer
        for stage_id in ("S1", "S2", "S3"):
            path = directory / stage_id
            path.write_bytes(payload)
            prefix = [previous, entry / "main.ultra", "--native"] if stage_id == "S1" else [previous, "build", entry]
            argv = [*prefix, "--lib-dir", source / "lib", "-o", path]
            stages[stage_id] = {"path": str(path), "sha256": boot.digest(path),
                "source_revision": context["source_revision"], "source_tree_sha256": context["source_tree_sha256"],
                "produced_by": command(argv, "native-build")}
            previous = path
        bundle["artifacts"].append({"id": target, "target": target, "stages": stages})
        final_paths[target] = previous
    for case_id in sorted(CUTOVER_CASES):
        target = CUTOVER_PLATFORM_CASES.get(case_id, "macos-arm64")
        final = final_paths[target]
        records, wanted = [], []
        verbs = sorted(CUTOVER_REQUIRED_VERBS[case_id])
        if case_id in ("source-output-aliases", "exec-failure-versus-program-127"):
            verbs *= 2
        while len(verbs) < CUTOVER_MIN_COMMANDS.get(case_id, 1):
            verbs.append(verbs[0])
        for index, verb in enumerate(verbs):
            tail = [verb, "UNIT literal argument with spaces"]
            if case_id in CUTOVER_REQUIRED_FLAGS:
                tail += [CUTOVER_REQUIRED_FLAGS[case_id]]
            if case_id == "exec-failure-versus-program-127":
                status = 127 if index else 1
            elif case_id == "source-output-aliases":
                status = 1
            else:
                status = int(index > 0 and case_id in CUTOVER_POSITIVE_NEGATIVE_CASES)
            observed = f"UNIT ONLY observation {case_id}/{index}\n".encode()
            records.append(command([final, *tail], "native-cli", status, observed))
            wanted.append({"argv_tail": tail, "returncode": status,
                           "stdout": {"mode": "exact", "base64": base64.b64encode(observed).decode()},
                           "stderr": {"mode": "exact", "base64": ""}})
        files = []
        if case_id == "source-output-aliases":
            for name in ("relative-source.ultra", "absolute-source.ultra"):
                data = b"UNIT original source bytes\n"
                (work / name).write_bytes(data)
                files.append({"work_path": name, "bytes_base64": base64.b64encode(data).decode()})
        for index in range(len(files), CUTOVER_MIN_FILES.get(case_id, 0)):
            name = f"UNIT-{case_id}-observation-{index}.txt"
            data = f"UNIT-only file observation {case_id}/{index}\n".encode()
            (work / name).write_bytes(data)
            files.append({"work_path": name, "bytes_base64": base64.b64encode(data).decode()})
        absent = [{"work_path": "UNIT-temporary-output-must-be-absent"}] if case_id == "exclusive-temporary-artifact-lifecycle" else []
        expectations["cases"][case_id] = {"commands": wanted, "files": files, "absent_paths": absent}
        bundle["cases"].append({"id": case_id, "artifact_id": target, "artifact_sha256": boot.digest(final),
                                "stage": "S3", "commands": records})
    return context, bundle, expectations, work


def run_cutover_matrix(seed: Path, out: Path, harness_paths: list[Path]) -> tuple[dict, int]:
    root = boot.ROOT.resolve()
    proof_require(not out.resolve().is_relative_to(root), "readiness output must be outside the source checkout")
    proof_require(not out.exists(), "readiness requires a NEW output directory; refusing to clobber")
    helpers = boot.release_helpers()
    git = helpers.git_info(root)
    if git["sha"] == "unknown" or git["dirty"]:
        raise ProofBlocked("readiness requires an exact CLEAN source revision")
    out.mkdir(parents=True, exist_ok=False)
    inventory = cutover_inventory(root)
    controllers = cutover_controllers(root)
    source_sha = boot.hashlib.sha256(json.dumps(inventory, sort_keys=True).encode()).hexdigest()
    source_binding = {"schema_version": 1, "source_revision": git["sha"], "source_git": git,
                      "source_tree_sha256": source_sha, "source_files": inventory, "controllers": controllers,
                      "report_file": str(out / "readiness.json")}
    try:
        boot.build(argparse.Namespace(manifest=boot.MANIFEST, seed=seed, source_root=root, out=out / "producer"))
        producer = json.loads((out / "producer/report.json").read_text())
        proof_require(producer["success"] is True and producer["source"]["sha"] == git["sha"] and
                      producer["source"]["dirty"] is False and producer["source_files"] == boot.source_inventory(root),
                      "fresh producer did not prove exact current clean compiler source")
        producer_path = Path(producer["bootstrap"]["stage_roles"]["S3"]["path"]).resolve()
        producer_sha256 = producer["bootstrap"]["host_s3_sha256"]
        pinned_cutover_producer({"producer": {"path": str(producer_path), "sha256": producer_sha256}})
    except (RuntimeError, ValueError, TypeError, KeyError, OSError, subprocess.TimeoutExpired) as error:
        report = assess_cutover_cases(False, {}, [f"fresh producer proof failed: {error}"])
        report.update(source_binding)
        (out / "readiness.json").write_text(json.dumps(report, indent=2) + "\n")
        return report, 1
    context_base = {"schema_version": 1, "nonce": secrets.token_hex(16), "source_root": str(root),
                    "source_revision": git["sha"], "source_tree_sha256": source_sha, "source_files": inventory,
                    "controllers": controllers, "native_entry": str(root / "examples/ultra"),
                    "producer": {"path": str(producer_path), "sha256": producer_sha256},
                    "required_cases": sorted(CUTOVER_CASES)}
    accepted, failures, blockers, replay_records = {}, [], [], []
    if not (root / "examples/ultra/main.ultra").is_file():
        blockers.append("reviewed native ultra entry is absent; producer is not an ultra alias")
    requested_harnesses = harness_paths or [Path(item.path) for item in CUTOVER_HARNESSES]
    for index, requested in enumerate(requested_harnesses):
        work = out / f"proof-{index}"
        work.mkdir()
        try:
            registration, harness, expectations = registered_cutover_harness(root, requested)
            context = dict(context_base, harness_source_sha256=registration.code_sha256,
                           observations_sha256=registration.observations_sha256, work_dir=str(work))
            context_path, result_path = work / "context.json", work / "result.json"
            context_path.write_text(json.dumps(context, indent=2) + "\n")
            argv = [sys.executable, "-B", str(harness), "--cutover-context", str(context_path), "--cutover-result", str(result_path)]
            environment = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
            environment.pop("ULTRA_BOOTSTRAP_POLICY", None)
            environment.pop("ULTRA_BOOTSTRAP_CALL_LOG", None)
            replay = {"argv": argv, "cwd": str(root), "role": "trusted-harness-orchestration",
                "environment_policy": "parent inherited; PYTHONDONTWRITEBYTECODE=1; bootstrap-runner variables removed; secret values not serialized"}
            replay_records.append(replay)
            try:
                process = subprocess.run(argv, cwd=root, env=environment, capture_output=True, timeout=300)
            except subprocess.TimeoutExpired as error:
                replay.update({"status": "TIMEOUT", "returncode": None,
                    "stdout_base64": base64.b64encode(error.stdout or b"").decode(),
                    "stderr_base64": base64.b64encode(error.stderr or b"").decode()})
                raise
            except OSError as error:
                replay.update({"status": "SPAWN_FAILED", "returncode": None, "error": str(error)})
                raise
            replay.update({"status": "EXITED", "returncode": process.returncode,
                "stdout_base64": base64.b64encode(process.stdout).decode(),
                "stderr_base64": base64.b64encode(process.stderr).decode()})
            proof_require(process.returncode == 0 and result_path.is_file(), "harness failed or produced no fresh result")
            proof_require(boot.digest(harness) == context["harness_source_sha256"], "harness source changed during replay")
            bundle = json.loads(result_path.read_text())
            cases = validate_cutover_bundle(bundle, context, work, expectations, registration.cases)
            blockers.extend(f"{requested}: unsupported mandatory case {case_id}" for case_id in bundle.get("unsupported_cases", []))
            proof_require(not accepted.keys() & cases.keys(), "conflicting duplicate contract claims across harnesses")
            accepted.update(cases)
        except ProofBlocked as error:
            blockers.append(f"{requested}: {error}")
        except (RuntimeError, ValueError, TypeError, KeyError, re.error, OSError, subprocess.TimeoutExpired) as error:
            failures.append(f"{requested}: {error}")
    current_git = helpers.git_info(root)
    if (current_git["sha"] != git["sha"] or current_git["dirty"] or cutover_inventory(root) != inventory or
            cutover_controllers(root) != controllers):
        failures.append("source revision/content changed during executable acceptance replay")
    report = finalize_cutover_proof(context_base, producer["success"], accepted, failures, blockers)
    report.update(source_binding)
    report.update({"producer_report": str(out / "producer/report.json"), "accepted_cases": accepted,
                   "harness_replays": replay_records,
                   "registry": [{"path": item.path, "observations_path": item.observations_path,
                                 "code_sha256": item.code_sha256, "observations_sha256": item.observations_sha256}
                                for item in CUTOVER_HARNESSES],
                   "trust_basis": "reviewed code AND canonical registry/golden observations, never harness self-approval",
                   "scope": "executable source-harness replay, not adversarial attestation of the harness or deployment authorization"})
    (out / "readiness.json").write_text(json.dumps(report, indent=2) + "\n")
    return report, 0 if report["ready"] else 1 if report["full_cutover"] == "FAIL" else 2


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
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--integration", type=Path, metavar="SEED")
    mode.add_argument("--cutover-matrix", type=Path, metavar="SEED",
                      help="fresh producer + approved executable acceptance; READY=0, BLOCKED=2, FAIL=1")
    parser.add_argument("--proof-harness", action="append", type=Path, default=[],
                        help="select a canonical reviewed registry harness (never an arbitrary tracked script)")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--json-output", type=Path)
    args = parser.parse_args()
    if args.proof_harness and not args.cutover_matrix:
        parser.error("--proof-harness requires --cutover-matrix")
    if args.cutover_matrix:
        if args.out is None or args.json_output and args.json_output.exists():
            parser.error("--cutover-matrix requires NEW --out and NEW optional --json-output")
        if args.json_output and (args.json_output.resolve().is_relative_to(boot.ROOT.resolve()) or
                                 args.json_output.resolve().is_relative_to(args.out.resolve())):
            parser.error("matrix --json-output must be outside the source checkout and reserved proof output tree")
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(BootstrapContracts)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    unit_summary = {"tests_run": result.testsRun, "failures": len(result.failures),
                    "errors": len(result.errors), "success": result.wasSuccessful()}
    if args.json_output and not args.cutover_matrix:
        args.json_output.write_text(json.dumps(unit_summary) + "\n")
    if not result.wasSuccessful():
        raise SystemExit(1)
    if args.cutover_matrix:
        try:
            report, status = run_cutover_matrix(args.cutover_matrix.resolve(), args.out.resolve(), args.proof_harness)
        except ProofBlocked as error:
            report, status = assess_cutover_cases(None, {}, [], [str(error)]), 2
        except (RuntimeError, ValueError, OSError, subprocess.TimeoutExpired) as error:
            report, status = assess_cutover_cases(None, {}, [str(error)]), 1
        report["unit_contracts"] = unit_summary
        if args.json_output:
            try:
                with args.json_output.open("x") as output:
                    output.write(json.dumps(report, indent=2) + "\n")
            except OSError as error:
                print(f"cannot create exclusive matrix JSON output: {error}", file=sys.stderr)
                raise SystemExit(1) from error
        print(json.dumps({"candidate_pipeline": report["candidate_pipeline"], "full_cutover": report["full_cutover"],
                          "ready": report["ready"], "report": report.get("report_file"),
                          "proof_failures": report["proof_failures"], "proof_blockers": report["proof_blockers"]}))
        raise SystemExit(status)
    if args.integration:
        if args.out is None:
            parser.error("--integration requires --out (new directory)")
        integration(args.integration.resolve(), args.out.resolve())
