#!/usr/bin/env python3
"""Cross-platform release artifact packager & reproducible bootstrap verifier for UltraLang.

Zero external Python dependencies (stdlib only); runs identically on macOS, Linux, and Windows.

Capabilities:
  1. Packages the Rust `ultra` compiler (and host-native/C99 `ultrac` when present) alongside
     `std/**/*.ultra` into deterministic, `install.sh`-compatible `.tar.gz` (Unix) or `.zip`
     (Windows) archives (`ultralang-<os>-<arch>[-<libc>].tar.gz` / `ultralang-windows-x86_64.zip`).
  2. When bootstrapping self-hosted `ultrac` seeds (automatic on macOS arm64, Linux arm64,
     Linux x86_64 when `ultra` or a Stage 1 `ultrac` seed is available):
       - Runs Stage 1 -> Stage 2 -> Stage 3 zero-`cc` native compilation with `PATH=""`,
       - Proves `S2 == S3` bit-for-bit on the host native compiler,
       - Cross-compiles and proves `S2 == S3` bit-for-bit for ALL zero-`cc` seed targets:
           * `ultrac-macos-arm64`        (Apple Silicon Mach-O, ad-hoc signed, 0 libc symbols)
           * `ultrac-linux-arm64`        (Linux AArch64 static ELF64, 0 libc symbols)
           * `ultrac-linux-x86_64`       (Linux x86-64 static ELF64, 0 libc symbols)
           * `ultrac-windows-x86_64.exe` (Windows x86-64 PE32+ executable, zero-cc)
           * `ultrac.wasi.wasm`          (Portable WASI Preview 1 CLI compiler)
           * optionally `ultrac-compiler.wasm` (WebAssembly 1.0 library module)
  3. Emits `SHA256SUMS.txt` (standard `sha256sum -c` / `shasum -a 256 -c` format) and
     `manifest.json` (git SHA, version, target, sizes, SHA-256 digests, and `S2 == S3` proof).
  4. Supports `--merge-from <dir...>` to combine per-platform CI artifacts into a unified
     GitHub Release `SHA256SUMS.txt` and `manifest.json`, automatically injecting the verified
     `bin/ultrac` / `bin/ultrac.exe` seed into any platform archive that did not bootstrap locally.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import os
import platform
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable, Protocol


REPO_ROOT = Path(__file__).resolve().parent.parent

CROSS_SEED_TARGETS: list[tuple[str, list[str], bool]] = [
    # (output_filename, ultrac build flags, executable_bit)
    ("ultrac-macos-arm64", ["build", "--native", "--os", "macos", "--arch", "arm64"], True),
    ("ultrac-linux-arm64", ["build", "--native", "--os", "linux", "--arch", "arm64"], True),
    ("ultrac-linux-x86_64", ["build", "--native", "--os", "linux", "--arch", "x86_64"], True),
    ("ultrac-windows-x86_64.exe", ["build", "--native", "--os", "windows", "--arch", "x86_64"], True),
    ("ultrac.wasi.wasm", ["build", "--native", "--target", "wasi"], False),
]

# Canonical `install.sh` / `install.ps1`-matching archive stems per Rust target triple.
CANONICAL_ARCHIVE_STEMS: dict[str, str] = {
    "aarch64-apple-darwin": "ultralang-macos-arm64",
    "x86_64-unknown-linux-gnu": "ultralang-linux-x86_64-glibc",
    "x86_64-unknown-linux-musl": "ultralang-linux-x86_64-musl",
    "aarch64-unknown-linux-gnu": "ultralang-linux-arm64-glibc",
    "aarch64-unknown-linux-musl": "ultralang-linux-arm64-musl",
    "x86_64-pc-windows-msvc": "ultralang-windows-x86_64",
}

# Maps canonical platform archive filenames to (seed_filename, archive_member_relpath).
ARCHIVE_TO_ULTRAC_SEED: dict[str, tuple[str, str]] = {
    "ultralang-macos-arm64.tar.gz": ("ultrac-macos-arm64", "bin/ultrac"),
    "ultralang-linux-x86_64-glibc.tar.gz": ("ultrac-linux-x86_64", "bin/ultrac"),
    "ultralang-linux-x86_64-musl.tar.gz": ("ultrac-linux-x86_64", "bin/ultrac"),
    "ultralang-linux-arm64-glibc.tar.gz": ("ultrac-linux-arm64", "bin/ultrac"),
    "ultralang-linux-arm64-musl.tar.gz": ("ultrac-linux-arm64", "bin/ultrac"),
    "ultralang-windows-x86_64.zip": ("ultrac-windows-x86_64.exe", "bin/ultrac.exe"),
}


def canonical_archive_stem(target: str) -> str:
    return CANONICAL_ARCHIVE_STEMS.get(target, f"ultralang-{target}")


def canonical_archive_filename(target: str) -> str:
    ext = "zip" if is_windows_target(target) else "tar.gz"
    return f"{canonical_archive_stem(target)}.{ext}"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(1 << 20)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def detect_host_target() -> str:
    sys_name = platform.system().lower()
    mach = platform.machine().lower()
    if mach in ("arm64", "aarch64"):
        arch = "aarch64"
    elif mach in ("x86_64", "amd64", "x64"):
        arch = "x86_64"
    else:
        arch = mach or "unknown"

    if sys_name == "darwin":
        return f"{arch}-apple-darwin"
    if sys_name == "linux":
        return f"{arch}-unknown-linux-gnu"
    if sys_name == "windows":
        return f"{arch}-pc-windows-msvc"
    return f"{arch}-unknown-{sys_name or 'unknown'}"


def host_native_ultrac_flags() -> list[str] | None:
    """Returns `ultrac build --native` flags for the current host if zero-cc native is supported."""
    sys_name = platform.system().lower()
    mach = platform.machine().lower()
    if sys_name == "darwin" and mach in ("arm64", "aarch64"):
        return ["--os", "macos", "--arch", "arm64"]
    if sys_name == "linux" and mach in ("arm64", "aarch64"):
        return ["--os", "linux", "--arch", "arm64"]
    if sys_name == "linux" and mach in ("x86_64", "amd64", "x64"):
        return ["--os", "linux", "--arch", "x86_64"]
    return None


def git_info(repo_root: Path) -> dict[str, Any]:
    def _git(args: list[str]) -> str | None:
        try:
            res = subprocess.run(
                ["git", "--no-optional-locks", *args],
                cwd=str(repo_root),
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                check=True,
                text=True,
            )
            return res.stdout.strip()
        except (OSError, subprocess.CalledProcessError):
            return None

    sha = _git(["rev-parse", "HEAD"]) or "unknown"
    short_sha = sha[:12] if sha != "unknown" else "unknown"
    tag = _git(["describe", "--tags", "--exact-match"])
    branch = _git(["rev-parse", "--abbrev-ref", "HEAD"]) or "unknown"
    dirty_out = _git(["status", "--porcelain"])
    dirty = bool(dirty_out) if dirty_out is not None else False
    return {
        "sha": sha,
        "short_sha": short_sha,
        "tag": tag,
        "branch": branch,
        "dirty": dirty,
    }


def read_workspace_version(repo_root: Path) -> str:
    cargo_toml = repo_root / "Cargo.toml"
    if cargo_toml.is_file():
        in_pkg = False
        for line in cargo_toml.read_text(encoding="utf-8").splitlines():
            s = line.strip()
            if s.startswith("["):
                in_pkg = s == "[workspace.package]"
                continue
            if in_pkg and s.startswith("version") and "=" in s:
                val = s.split("=", 1)[1].strip().strip('"').strip("'")
                if val:
                    return val
    return "0.1.0"


def default_version(repo_root: Path, git: dict[str, Any]) -> str:
    if git.get("tag"):
        return str(git["tag"])
    base = read_workspace_version(repo_root)
    short_sha = git.get("short_sha", "unknown")
    return f"v{base}-{short_sha}" if short_sha != "unknown" else f"v{base}"


def is_windows_target(target: str) -> bool:
    return "windows" in target.lower()


def run_cmd(
    cmd: list[str],
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    label: str = "",
) -> tuple[subprocess.CompletedProcess[bytes], float]:
    t0 = time.perf_counter()
    proc = subprocess.run(
        cmd,
        cwd=str(cwd) if cwd else None,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    dt = time.perf_counter() - t0
    if proc.returncode != 0:
        stdout_txt = proc.stdout.decode("utf-8", "replace")
        stderr_txt = proc.stderr.decode("utf-8", "replace")
        raise RuntimeError(
            f"command failed ({label or 'cmd'}, rc={proc.returncode}): {' '.join(cmd)}\n"
            f"--- stdout ---\n{stdout_txt}\n--- stderr ---\n{stderr_txt}"
        )
    return proc, dt


def make_reproducible_tar_gz(archive_path: Path, root_dir: str, files: list[tuple[Path, str, bool]]) -> None:
    """Writes a deterministic `.tar.gz` archive (sorted entries, mtime=0, uid/gid=0)."""
    archive_path.parent.mkdir(parents=True, exist_ok=True)
    sorted_files = sorted(files, key=lambda item: item[1])
    with archive_path.open("wb") as raw_f:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw_f, mtime=0, compresslevel=9) as gz_f:
            with tarfile.open(fileobj=gz_f, mode="w", format=tarfile.GNU_FORMAT) as tf:
                for src, rel_arc, is_exec in sorted_files:
                    data = src.read_bytes()
                    info = tarfile.TarInfo(name=f"{root_dir}/{rel_arc}")
                    info.size = len(data)
                    info.mtime = 0
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    info.mode = 0o755 if is_exec else 0o644
                    tf.addfile(info, io.BytesIO(data))


def make_reproducible_zip(archive_path: Path, root_dir: str, files: list[tuple[Path, str, bool]]) -> None:
    """Writes a deterministic `.zip` archive (sorted entries, fixed timestamp)."""
    archive_path.parent.mkdir(parents=True, exist_ok=True)
    sorted_files = sorted(files, key=lambda item: item[1])
    with zipfile.ZipFile(archive_path, mode="w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for src, rel_arc, is_exec in sorted_files:
            info = zipfile.ZipInfo(
                filename=f"{root_dir}/{rel_arc}",
                date_time=(2026, 1, 1, 0, 0, 0),
            )
            info.compress_type = zipfile.ZIP_DEFLATED
            unix_mode = 0o100755 if is_exec else 0o100644
            info.external_attr = unix_mode << 16
            zf.writestr(info, src.read_bytes())


def inject_seed_into_tar_gz(archive_path: Path, member_rel: str, seed_path: Path) -> bool:
    """Deterministically injects `<root>/<member_rel>` into a `.tar.gz` if not already present."""
    entries: list[tuple[str, bytes, bool]] = []
    root_dir: str | None = None
    with tarfile.open(archive_path, mode="r:gz") as tf:
        for member in tf.getmembers():
            if not member.isfile():
                continue
            fobj = tf.extractfile(member)
            data = fobj.read() if fobj is not None else b""
            name = member.name.lstrip("./")
            if root_dir is None and "/" in name:
                root_dir = name.split("/", 1)[0]
            is_exec = bool(member.mode & 0o111)
            entries.append((name, data, is_exec))

    if root_dir is None:
        root_dir = archive_path.name.removesuffix(".tar.gz")
    target_member = f"{root_dir}/{member_rel}"
    if any(name == target_member for name, _, _ in entries):
        return False

    entries.append((target_member, seed_path.read_bytes(), True))
    entries.sort(key=lambda item: item[0])

    tmp_path = archive_path.with_suffix(".tmp.gz")
    with tmp_path.open("wb") as raw_f:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw_f, mtime=0, compresslevel=9) as gz_f:
            with tarfile.open(fileobj=gz_f, mode="w", format=tarfile.GNU_FORMAT) as tf:
                for name, data, is_exec in entries:
                    info = tarfile.TarInfo(name=name)
                    info.size = len(data)
                    info.mtime = 0
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    info.mode = 0o755 if is_exec else 0o644
                    tf.addfile(info, io.BytesIO(data))
    tmp_path.replace(archive_path)
    return True


def inject_seed_into_zip(archive_path: Path, member_rel: str, seed_path: Path) -> bool:
    """Deterministically injects `<root>/<member_rel>` into a `.zip` if not already present."""
    entries: list[tuple[str, bytes, bool]] = []
    root_dir: str | None = None
    with zipfile.ZipFile(archive_path, mode="r") as zf:
        for info in zf.infolist():
            if info.is_dir():
                continue
            name = info.filename.lstrip("./")
            if root_dir is None and "/" in name:
                root_dir = name.split("/", 1)[0]
            unix_mode = (info.external_attr >> 16) & 0o777
            is_exec = bool(unix_mode & 0o111) or name.endswith(".exe")
            entries.append((name, zf.read(info.filename), is_exec))

    if root_dir is None:
        root_dir = archive_path.name.removesuffix(".zip")
    target_member = f"{root_dir}/{member_rel}"
    if any(name == target_member for name, _, _ in entries):
        return False

    entries.append((target_member, seed_path.read_bytes(), True))
    entries.sort(key=lambda item: item[0])

    tmp_path = archive_path.with_suffix(".tmp.zip")
    with zipfile.ZipFile(tmp_path, mode="w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for name, data, is_exec in entries:
            info = zipfile.ZipInfo(filename=name, date_time=(2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            unix_mode = 0o100755 if is_exec else 0o100644
            info.external_attr = unix_mode << 16
            zf.writestr(info, data)
    tmp_path.replace(archive_path)
    return True


class NativeBootstrapHost(Protocol):
    native_flags: tuple[str, ...]
    compiler_filename: str


def bootstrap_and_verify_cross_seeds(
    *,
    ultra_bin: Path | None,
    ultrac_seed_bin: Path | None,
    ultrac_dir: Path,
    std_dir: Path,
    out_dir: Path,
    include_wasm: bool,
    runner: Callable[..., tuple[subprocess.CompletedProcess[bytes], float]] = run_cmd,
    host: NativeBootstrapHost | None = None,
) -> tuple[Path, dict[str, Any], list[dict[str, Any]]]:
    """Runs S1 -> S2 -> S3 zero-`cc` bootstrap, proves `S2 == S3` bit-for-bit across all targets,
    and writes verified seed binaries into `out_dir`. `runner` owns executable isolation
    when supplied; every stage (including Stage 1) crosses this boundary. An explicit
    host descriptor owns native flags/output identity; default callers retain auto-detection.

    Returns `(host_s3_copy_path, proof_dict, artifact_entries)`.
    """
    host_flags = list(host.native_flags) if host is not None else host_native_ultrac_flags()
    if host_flags is None:
        raise RuntimeError(
            f"zero-cc native ultrac bootstrap requires macOS arm64, Linux arm64, or Linux x86_64 "
            f"(current host: {detect_host_target()})"
        )

    if host is not None and host.compiler_filename not in {name for name, _, _ in CROSS_SEED_TARGETS}:
        raise RuntimeError(f"host compiler is not a registered cross-seed artifact: {host.compiler_filename}")

    env_empty = {"PATH": ""}
    timings_ms: dict[str, float] = {}
    targets_proof: dict[str, Any] = {}
    seed_artifacts: list[dict[str, Any]] = []

    with tempfile.TemporaryDirectory(prefix="ultralang_release_boot_") as td:
        tmp = Path(td)
        if ultrac_seed_bin is not None:
            s1 = ultrac_seed_bin.resolve()
            stage1_source = f"provided:{s1.name}"
        else:
            if ultra_bin is None:
                raise RuntimeError("either --ultra-bin or --ultrac-bin is required for bootstrap")
            s1 = tmp / "ultrac_s1"
            _, dt_s1 = runner(
                [str(ultra_bin), "build", str(ultrac_dir), "-o", str(s1)],
                cwd=REPO_ROOT,
                label="stage1-ultra-build-ultrac",
            )
            timings_ms["stage1_ms"] = round(dt_s1 * 1000.0, 2)
            stage1_source = f"host-ultra:{ultra_bin.name}"

        s2 = tmp / "ultrac_s2"
        s3 = tmp / "ultrac_s3"

        print(f"  [bootstrap] Stage 1 -> Stage 2 ({' '.join(host_flags)})...")
        _, dt_s2 = runner(
            [str(s1), "build", "--native", *host_flags, str(ultrac_dir), "-o", str(s2), "--lib-dir", str(std_dir)],
            cwd=REPO_ROOT,
            label="stage2-native",
        )
        os.chmod(s2, 0o755)
        timings_ms["stage2_ms"] = round(dt_s2 * 1000.0, 2)

        print(f"  [bootstrap] Stage 2 -> Stage 3 ({' '.join(host_flags)}, PATH='')...")
        _, dt_s3 = runner(
            [str(s2), "build", "--native", *host_flags, str(ultrac_dir), "-o", str(s3), "--lib-dir", str(std_dir)],
            cwd=REPO_ROOT,
            env=env_empty,
            label="stage3-native",
        )
        os.chmod(s3, 0o755)
        timings_ms["stage3_ms"] = round(dt_s3 * 1000.0, 2)

        s2_bytes = s2.read_bytes()
        s3_bytes = s3.read_bytes()
        s2_sha = hashlib.sha256(s2_bytes).hexdigest()
        s3_sha = hashlib.sha256(s3_bytes).hexdigest()
        if s2_bytes != s3_bytes:
            raise RuntimeError(
                f"BOOTSTRAP FIXED-POINT FAILURE: host S2 ({len(s2_bytes)} B, {s2_sha}) != "
                f"S3 ({len(s3_bytes)} B, {s3_sha})"
            )
        print(
            f"  [bootstrap] PASS host S2 == S3 BIT-FOR-BIT ({len(s3_bytes):,} B, "
            f"sha256={s3_sha[:16]}..., S2={timings_ms['stage2_ms']}ms, S3={timings_ms['stage3_ms']}ms)"
        )

        # Cross-compile and verify S2 == S3 for EVERY seed target (with PATH="")!
        out_dir.mkdir(parents=True, exist_ok=True)
        for out_name, flags, is_exec in CROSS_SEED_TARGETS:
            t_s2 = tmp / f"{out_name}.s2"
            t_s3 = tmp / f"{out_name}.s3"
            _, dt_t2 = runner(
                [str(s2), *flags, str(ultrac_dir), "-o", str(t_s2), "--lib-dir", str(std_dir)],
                cwd=REPO_ROOT,
                env=env_empty,
                label=f"s2-{out_name}",
            )
            _, dt_t3 = runner(
                [str(s3), *flags, str(ultrac_dir), "-o", str(t_s3), "--lib-dir", str(std_dir)],
                cwd=REPO_ROOT,
                env=env_empty,
                label=f"s3-{out_name}",
            )
            b2 = t_s2.read_bytes()
            b3 = t_s3.read_bytes()
            sha2 = hashlib.sha256(b2).hexdigest()
            sha3 = hashlib.sha256(b3).hexdigest()
            if b2 != b3:
                raise RuntimeError(
                    f"CROSS-TARGET FIXED-POINT FAILURE for `{out_name}`: "
                    f"S2 ({len(b2)} B, {sha2}) != S3 ({len(b3)} B, {sha3})"
                )
            dest = out_dir / out_name
            dest.write_bytes(b3)
            if is_exec:
                os.chmod(dest, 0o755)
            else:
                os.chmod(dest, 0o644)

            targets_proof[out_name] = {
                "s2_eq_s3": True,
                "size_bytes": len(b3),
                "sha256": sha3,
                "s2_ms": round(dt_t2 * 1000.0, 2),
                "s3_ms": round(dt_t3 * 1000.0, 2),
            }
            seed_artifacts.append(
                {
                    "filename": out_name,
                    "kind": "ultrac-seed",
                    "target": out_name.removeprefix("ultrac-").removesuffix(".wasm").removesuffix(".exe"),
                    "size_bytes": len(b3),
                    "sha256": sha3,
                    "s2_eq_s3": True,
                }
            )
            print(
                f"  [bootstrap] PASS {out_name:<22} S2 == S3 ({len(b3):>9,} B, "
                f"sha256={sha3[:16]}..., {targets_proof[out_name]['s3_ms']}ms)"
            )

        if include_wasm:
            # WebAssembly 1.0 library build of `lib/compiler/lib.ultra`
            wasm_name = "ultrac-compiler.wasm"
            w_s2 = tmp / f"{wasm_name}.s2"
            w_s3 = tmp / f"{wasm_name}.s3"
            ultra_mod = std_dir / "compiler" / "lib.ultra"
            _, dt_w2 = runner(
                [str(s2), "build", "--native", "--target", "wasm", str(ultra_mod), "-o", str(w_s2), "--lib-dir", str(std_dir)],
                cwd=REPO_ROOT,
                env=env_empty,
                label="s2-wasm",
            )
            _, dt_w3 = runner(
                [str(s3), "build", "--native", "--target", "wasm", str(ultra_mod), "-o", str(w_s3), "--lib-dir", str(std_dir)],
                cwd=REPO_ROOT,
                env=env_empty,
                label="s3-wasm",
            )
            wb2 = w_s2.read_bytes()
            wb3 = w_s3.read_bytes()
            wsha2 = hashlib.sha256(wb2).hexdigest()
            wsha3 = hashlib.sha256(wb3).hexdigest()
            if wb2 != wb3:
                raise RuntimeError(
                    f"WASM FIXED-POINT FAILURE for `{wasm_name}`: S2 ({wsha2}) != S3 ({wsha3})"
                )
            dest = out_dir / wasm_name
            dest.write_bytes(wb3)
            os.chmod(dest, 0o644)
            targets_proof[wasm_name] = {
                "s2_eq_s3": True,
                "size_bytes": len(wb3),
                "sha256": wsha3,
                "s2_ms": round(dt_w2 * 1000.0, 2),
                "s3_ms": round(dt_w3 * 1000.0, 2),
            }
            seed_artifacts.append(
                {
                    "filename": wasm_name,
                    "kind": "ultrac-wasm-lib",
                    "target": "wasm32",
                    "size_bytes": len(wb3),
                    "sha256": wsha3,
                    "s2_eq_s3": True,
                }
            )
            print(
                f"  [bootstrap] PASS {wasm_name:<22} S2 == S3 ({len(wb3):>9,} B, "
                f"sha256={wsha3[:16]}..., {targets_proof[wasm_name]['s3_ms']}ms)"
            )

        # Persist host S3 copy to match the corresponding seed file in out_dir
        host_seed_name = host.compiler_filename if host is not None else {
            ("--os", "macos", "--arch", "arm64"): "ultrac-macos-arm64",
            ("--os", "linux", "--arch", "arm64"): "ultrac-linux-arm64",
            ("--os", "linux", "--arch", "x86_64"): "ultrac-linux-x86_64",
        }[tuple(host_flags)]
        host_s3_path = out_dir / host_seed_name

        proof = {
            "verified": True,
            "host_target": detect_host_target(),
            "stage1_source": stage1_source,
            "host_s2_eq_s3": True,
            "host_s3_sha256": s3_sha,
            "host_s3_size_bytes": len(s3_bytes),
            "timings_ms": timings_ms,
            "targets": targets_proof,
        }
        return host_s3_path, proof, seed_artifacts


def package_platform_archive(
    *,
    version: str,
    target: str,
    ultra_bin: Path,
    host_ultrac_bin: Path | None,
    c99_ultrac_bin: Path | None,
    std_dir: Path,
    out_dir: Path,
) -> dict[str, Any]:
    win = is_windows_target(target)
    ext = "zip" if win else "tar.gz"
    root_dir = canonical_archive_stem(target)
    archive_name = f"{root_dir}.{ext}"
    archive_path = out_dir / archive_name

    bin_suffix = ".exe" if win else ""
    files: list[tuple[Path, str, bool]] = [
        (ultra_bin, f"bin/ultra{bin_suffix}", True),
    ]
    contents = [f"bin/ultra{bin_suffix}"]

    if host_ultrac_bin is not None and host_ultrac_bin.is_file():
        files.append((host_ultrac_bin, f"bin/ultrac{bin_suffix}", True))
        contents.append(f"bin/ultrac{bin_suffix}")

    if c99_ultrac_bin is not None and c99_ultrac_bin.is_file():
        files.append((c99_ultrac_bin, f"bin/ultrac-c99{bin_suffix}", True))
        contents.append(f"bin/ultrac-c99{bin_suffix}")

    if std_dir.is_dir():
        lib_files = sorted(std_dir.rglob("*.ultra"))
        for f in lib_files:
            rel = f.relative_to(std_dir).as_posix()
            files.append((f, f"lib/{rel}", False))
        contents.append(f"lib/ ({len(lib_files)} modules)")

    for doc_name in ("LICENSE", "README.md"):
        doc_path = REPO_ROOT / doc_name
        if doc_path.is_file():
            files.append((doc_path, doc_name, False))
            contents.append(doc_name)

    if win:
        make_reproducible_zip(archive_path, root_dir, files)
    else:
        make_reproducible_tar_gz(archive_path, root_dir, files)

    size_bytes = archive_path.stat().st_size
    digest = sha256_file(archive_path)
    print(f"  [package]   {archive_name} ({size_bytes:,} B, sha256={digest[:16]}...)")
    return {
        "filename": archive_name,
        "kind": "platform-archive",
        "target": target,
        "format": ext,
        "size_bytes": size_bytes,
        "sha256": digest,
        "contents": contents,
    }


def write_checksums_and_manifest(
    *,
    out_dir: Path,
    version: str,
    target: str,
    git: dict[str, Any],
    artifacts: list[dict[str, Any]],
    s2_eq_s3_proof: dict[str, Any] | None,
) -> tuple[Path, Path]:
    out_dir.mkdir(parents=True, exist_ok=True)
    sorted_artifacts = sorted(artifacts, key=lambda a: a["filename"])

    # Standard `sha256sum` / `shasum -a 256 -c` format (two spaces between hash and filename).
    sums_lines = [f"{a['sha256']}  {a['filename']}\n" for a in sorted_artifacts]
    sums_path = out_dir / "SHA256SUMS.txt"
    sums_path.write_text("".join(sums_lines), encoding="utf-8", newline="\n")

    manifest = {
        "schema_version": 1,
        "project": "ultralang",
        "version": version,
        "target": target,
        "host": detect_host_target(),
        "git": git,
        "built_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "s2_eq_s3_proof": s2_eq_s3_proof
        if s2_eq_s3_proof is not None
        else {"verified": False, "reason": "bootstrap-seeds-skipped"},
        "artifacts": sorted_artifacts,
    }
    manifest_path = out_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=False) + "\n", encoding="utf-8", newline="\n")
    return sums_path, manifest_path


def merge_release_dirs(merge_dirs: list[Path], out_dir: Path, version: str, git: dict[str, Any]) -> None:
    """Combines artifacts, manifests, and SHA256SUMS from multiple platform CI jobs into `out_dir`."""
    out_dir.mkdir(parents=True, exist_ok=True)
    merged_artifacts: dict[str, dict[str, Any]] = {}
    proofs: list[dict[str, Any]] = []

    for src_dir in merge_dirs:
        if not src_dir.is_dir():
            raise RuntimeError(f"--merge-from path is not a directory: {src_dir}")
        src_manifest_path = src_dir / "manifest.json"
        manifest_by_file: dict[str, dict[str, Any]] = {}
        if src_manifest_path.is_file():
            m = json.loads(src_manifest_path.read_text(encoding="utf-8"))
            if isinstance(m.get("s2_eq_s3_proof"), dict) and m["s2_eq_s3_proof"].get("verified"):
                proofs.append(m["s2_eq_s3_proof"])
            for entry in m.get("artifacts", []):
                if isinstance(entry, dict) and "filename" in entry:
                    manifest_by_file[entry["filename"]] = entry

        for child in sorted(src_dir.iterdir()):
            if not child.is_file():
                continue
            if child.name in ("SHA256SUMS.txt", "manifest.json"):
                continue
            digest = sha256_file(child)
            size_bytes = child.stat().st_size
            dest = out_dir / child.name
            if child.name in merged_artifacts:
                prev_sha = merged_artifacts[child.name]["sha256"]
                if prev_sha != digest:
                    raise RuntimeError(
                        f"CONFLICT merging `{child.name}`: existing sha256={prev_sha} != new sha256={digest}"
                    )
                continue
            shutil.copy2(child, dest)
            entry = dict(manifest_by_file.get(child.name, {}))
            entry["filename"] = child.name
            entry["size_bytes"] = size_bytes
            entry["sha256"] = digest
            entry.setdefault("kind", "artifact")
            merged_artifacts[child.name] = entry

    # Ensure every canonical platform archive includes its matching S2==S3 verified `bin/ultrac[.exe]`.
    for archive_name, (seed_name, member_rel) in ARCHIVE_TO_ULTRAC_SEED.items():
        if archive_name not in merged_artifacts or seed_name not in merged_artifacts:
            continue
        archive_path = out_dir / archive_name
        seed_path = out_dir / seed_name
        if archive_name.endswith(".zip"):
            injected = inject_seed_into_zip(archive_path, member_rel, seed_path)
        else:
            injected = inject_seed_into_tar_gz(archive_path, member_rel, seed_path)
        if injected:
            new_size = archive_path.stat().st_size
            new_sha = sha256_file(archive_path)
            entry = merged_artifacts[archive_name]
            entry["size_bytes"] = new_size
            entry["sha256"] = new_sha
            contents = list(entry.get("contents", []))
            if member_rel not in contents:
                contents.insert(1 if contents else 0, member_rel)
                entry["contents"] = contents
            print(
                f"  [merge]     injected {seed_name} -> {archive_name}:{member_rel} "
                f"({new_size:,} B, sha256={new_sha[:16]}...)"
            )

    combined_proof: dict[str, Any] = {
        "verified": bool(proofs),
        "proof_count": len(proofs),
        "hosts": [p.get("host_target") for p in proofs],
        "proofs": proofs,
    }
    sums_path, manifest_path = write_checksums_and_manifest(
        out_dir=out_dir,
        version=version,
        target="multi-platform",
        git=git,
        artifacts=list(merged_artifacts.values()),
        s2_eq_s3_proof=combined_proof,
    )
    print(f"[merge] Combined {len(merged_artifacts)} artifacts into {out_dir}")
    print(f"[merge] Wrote {sums_path} and {manifest_path}")


def verify_checksums_dir(target_dir: Path) -> None:
    """Verifies every entry in `target_dir/SHA256SUMS.txt` matches its file on disk."""
    sums_path = target_dir / "SHA256SUMS.txt"
    if not sums_path.is_file():
        raise RuntimeError(f"SHA256SUMS.txt not found in {target_dir}")
    checked = 0
    for raw_line in sums_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if "  " not in line:
            raise RuntimeError(f"malformed SHA256SUMS.txt line: {line!r}")
        expected_sha, filename = line.split("  ", 1)
        artifact_path = target_dir / filename
        if not artifact_path.is_file():
            raise RuntimeError(f"missing artifact referenced by SHA256SUMS.txt: {artifact_path}")
        actual_sha = sha256_file(artifact_path)
        if actual_sha != expected_sha:
            raise RuntimeError(
                f"SHA-256 mismatch for {filename}: expected {expected_sha}, got {actual_sha}"
            )
        print(f"  {filename}: OK ({actual_sha[:16]}...)")
        checked += 1
    if checked == 0:
        raise RuntimeError(f"SHA256SUMS.txt in {target_dir} contained 0 entries")
    print(f"[verify] PASS {checked}/{checked} artifacts verified in {target_dir}")


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Package UltraLang release artifacts, verify S2==S3 seeds, and generate SHA256SUMS.txt + manifest.json."
    )
    parser.add_argument("--version", default=None, help="Release version tag (default: git tag or Cargo.toml + sha)")
    parser.add_argument("--target", default=None, help="Target triple (default: auto-detected host target)")
    parser.add_argument("--ultra-bin", type=Path, default=None, help="Path to built Rust `ultra` binary")
    parser.add_argument(
        "--ultrac-bin",
        type=Path,
        default=None,
        help="Path to existing runnable `ultrac` binary (used as Stage 1 seed instead of `ultra build`)",
    )
    parser.add_argument(
        "--ultrac-c99-bin",
        type=Path,
        default=None,
        help="Optional C99-compiled `ultrac` binary to include in the platform archive as `bin/ultrac-c99`",
    )
    parser.add_argument("--out-dir", type=Path, default=REPO_ROOT / "dist", help="Output directory (default: ./dist)")
    parser.add_argument("--lib-dir", "--std-dir", dest="std_dir", type=Path, default=REPO_ROOT / "lib", help="Path to lib/ directory")
    parser.add_argument(
        "--ultrac-dir",
        type=Path,
        default=REPO_ROOT / "examples" / "ultrac",
        help="Path to examples/ultrac directory",
    )
    parser.add_argument(
        "--bootstrap-seeds",
        dest="bootstrap_seeds",
        action="store_true",
        default=None,
        help="Force Stage 1->2->3 zero-cc bootstrap and cross-target seed generation",
    )
    parser.add_argument(
        "--no-bootstrap-seeds",
        dest="bootstrap_seeds",
        action="store_false",
        help="Skip Stage 1->2->3 cross-target seed generation",
    )
    parser.add_argument(
        "--seeds-only",
        action="store_true",
        help="Only build & verify the cross-target `ultrac` seed binaries + `ultrac.wasi.wasm` (no platform `ultra` archive)",
    )
    parser.add_argument(
        "--include-wasm",
        action="store_true",
        help="Also emit and S2==S3-verify `ultrac-compiler.wasm` (WebAssembly 1.0 library module)",
    )
    parser.add_argument(
        "--merge-from",
        type=Path,
        nargs="+",
        default=None,
        help="Merge multiple platform artifact directories into --out-dir with unified SHA256SUMS.txt + manifest.json",
    )
    parser.add_argument(
        "--verify",
        type=Path,
        default=None,
        help="Verify every entry in <dir>/SHA256SUMS.txt against files on disk and exit",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Print planned artifacts and verification steps without compiling or writing files",
    )
    return parser.parse_args(argv)


def resolve_default_ultra_bin(target: str) -> Path | None:
    suffix = ".exe" if is_windows_target(target) else ""
    candidates = [
        REPO_ROOT / "target" / target / "release" / f"ultra{suffix}",
        REPO_ROOT / "target" / "release" / f"ultra{suffix}",
        REPO_ROOT / "target" / "debug" / f"ultra{suffix}",
    ]
    for cand in candidates:
        if cand.is_file():
            return cand
    return None


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv if argv is not None else sys.argv[1:])
    git = git_info(REPO_ROOT)
    version = (args.version or default_version(REPO_ROOT, git)).strip()
    target = (args.target or detect_host_target()).strip()
    out_dir: Path = args.out_dir

    if args.verify is not None:
        if args.dry_run:
            print(f"[dry-run] Would verify {args.verify / 'SHA256SUMS.txt'}")
            return 0
        verify_checksums_dir(args.verify)
        return 0

    if args.merge_from:
        if args.dry_run:
            print(f"[dry-run] Would merge {len(args.merge_from)} dirs into {out_dir} for version={version}")
            for d in args.merge_from:
                print(f"  - {d}")
            return 0
        merge_release_dirs(args.merge_from, out_dir, version, git)
        return 0

    ultra_bin: Path | None = args.ultra_bin
    if ultra_bin is None and not args.seeds_only:
        ultra_bin = resolve_default_ultra_bin(target)

    ultrac_bin: Path | None = args.ultrac_bin
    host_flags = host_native_ultrac_flags()
    if args.bootstrap_seeds is None:
        do_bootstrap = (
            host_flags is not None
            and args.ultrac_dir.is_dir()
            and (ultrac_bin is not None or ultra_bin is not None or args.dry_run)
        )
    else:
        do_bootstrap = bool(args.bootstrap_seeds)

    if args.seeds_only:
        do_bootstrap = True

    planned_archive = None if args.seeds_only else canonical_archive_filename(target)
    planned_seeds = [name for name, _, _ in CROSS_SEED_TARGETS] if do_bootstrap else []
    if do_bootstrap and args.include_wasm:
        planned_seeds.append("ultrac-compiler.wasm")

    if args.dry_run:
        plan = {
            "mode": "dry-run",
            "version": version,
            "target": target,
            "host": detect_host_target(),
            "git_sha": git["sha"],
            "out_dir": str(out_dir),
            "ultra_bin": str(ultra_bin) if ultra_bin else None,
            "ultrac_bin": str(ultrac_bin) if ultrac_bin else None,
            "bootstrap_seeds": do_bootstrap,
            "host_native_flags": host_flags,
            "planned_platform_archive": planned_archive,
            "planned_seed_artifacts": planned_seeds,
            "planned_metadata": ["SHA256SUMS.txt", "manifest.json"],
        }
        print(json.dumps(plan, indent=2))
        return 0

    if not args.seeds_only:
        if ultra_bin is None or not ultra_bin.is_file():
            raise SystemExit(
                f"error: Rust `ultra` binary not found ({ultra_bin}); pass --ultra-bin <path> or --seeds-only"
            )
        ultra_bin = ultra_bin.resolve()

    if ultrac_bin is not None:
        if not ultrac_bin.is_file():
            raise SystemExit(f"error: --ultrac-bin does not exist: {ultrac_bin}")
        ultrac_bin = ultrac_bin.resolve()

    print(f"=== UltraLang Release Packager ({version} | target={target} | git={git['short_sha']}) ===")
    out_dir.mkdir(parents=True, exist_ok=True)

    artifacts: list[dict[str, Any]] = []
    host_s3_bin: Path | None = None
    s2_eq_s3_proof: dict[str, Any] | None = None

    if do_bootstrap:
        host_s3_bin, s2_eq_s3_proof, seed_artifacts = bootstrap_and_verify_cross_seeds(
            ultra_bin=ultra_bin,
            ultrac_seed_bin=ultrac_bin,
            ultrac_dir=args.ultrac_dir.resolve(),
            std_dir=args.std_dir.resolve(),
            out_dir=out_dir,
            include_wasm=args.include_wasm,
        )
        artifacts.extend(seed_artifacts)
    elif ultrac_bin is not None:
        host_s3_bin = ultrac_bin

    if not args.seeds_only and ultra_bin is not None:
        archive_entry = package_platform_archive(
            version=version,
            target=target,
            ultra_bin=ultra_bin,
            host_ultrac_bin=host_s3_bin,
            c99_ultrac_bin=args.ultrac_c99_bin.resolve() if args.ultrac_c99_bin else None,
            std_dir=args.std_dir.resolve(),
            out_dir=out_dir,
        )
        artifacts.append(archive_entry)

    sums_path, manifest_path = write_checksums_and_manifest(
        out_dir=out_dir,
        version=version,
        target=target,
        git=git,
        artifacts=artifacts,
        s2_eq_s3_proof=s2_eq_s3_proof,
    )
    print(f"  [checksums] {sums_path} ({len(artifacts)} entries)")
    print(f"  [manifest]  {manifest_path}")
    print("=== DONE ===")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except RuntimeError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        raise SystemExit(1)
