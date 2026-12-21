#!/usr/bin/env python3
"""Linux ARM64 execution boundary, not a bootstrap implementation.

Only trusted controller code runs before restrict_self. Generated-output directories
are executable by design: this proves dependency isolation, not hostile-compiler safety.
UAPI contracts: torvalds/linux v6.12 include/uapi/linux/{landlock,seccomp,filter}.h.
"""
from __future__ import annotations

import ctypes
from dataclasses import dataclass
import errno
import hashlib
import json
import os
from pathlib import Path
import platform
import socket
import subprocess
import sys
import tempfile
import time
from typing import Sequence

EXECUTE, READ_FILE, READ_DIR = 1, 4, 8
PR_SET_NO_NEW_PRIVS, PR_SET_SECCOMP = 38, 22
LANDLOCK_CREATE, LANDLOCK_ADD, LANDLOCK_RESTRICT = 444, 445, 446
# Native ARM64 only. Reject another ABI rather than quietly installing a wrong filter.
AUDIT_ARCH_AARCH64 = 0xC00000B7
# asm-generic/unistd.h: socket through recvmsg; accept4, recvmmsg, sendmmsg;
# io_uring is denied too, so asynchronous network operations are not an alternative.
NETWORK_SYSCALLS = tuple(range(198, 213)) + (242, 243, 269, 425, 426, 427)


class BoundaryUnavailable(RuntimeError):
    pass


@dataclass(frozen=True)
class Policy:
    execute: tuple[Path, ...]
    read: tuple[Path, ...]
    unreadable_roots: tuple[Path, ...] = ()

    @classmethod
    def parse(cls, raw: object) -> Policy:
        if not isinstance(raw, dict) or set(raw) != {"schema_version", "target", "execute", "read", "unreadable_roots"}:
            raise ValueError("invalid Linux policy fields")
        if type(raw["schema_version"]) is not int or raw["schema_version"] != 2:
            raise ValueError("unsupported Linux policy schema")
        if raw["target"] != "linux-arm64":
            raise ValueError("only linux-arm64 is execution-proved by this backend")

        def paths(value: object) -> tuple[Path, ...]:
            if not isinstance(value, list) or not value or len(value) > 128:
                raise ValueError("policy paths must be a bounded nonempty list")
            result = []
            for item in value:
                if not isinstance(item, str) or not Path(item).is_absolute():
                    raise ValueError("policy paths must be absolute")
                path = Path(item).resolve(strict=True)
                if path == Path("/") or not (path.is_file() or path.is_dir()):
                    raise ValueError("root/special-file policy grants are forbidden")
                if path in result:
                    raise ValueError("duplicate policy path")
                result.append(path)
            return tuple(result)

        denied = raw["unreadable_roots"]
        if not isinstance(denied, list):
            raise ValueError("invalid unreadable roots")
        unreadable = paths(denied) if denied else ()
        policy = cls(paths(raw["execute"]), paths(raw["read"]), unreadable)
        if any(root == grant or root.is_relative_to(grant)
               for root in unreadable for grant in policy.read):
            raise ValueError("read grant exposes an unreadable root")
        return policy

    def json(self) -> dict:
        return {"schema_version": 2, "target": "linux-arm64",
                "execute": [str(p) for p in self.execute], "read": [str(p) for p in self.read],
                "unreadable_roots": [str(p) for p in self.unreadable_roots]}

    @classmethod
    def load(cls, path: Path) -> Policy:
        if path.stat().st_size > 65_536:
            raise ValueError("oversized Linux policy")
        return cls.parse(json.loads(path.read_text()))


def libc():
    library = ctypes.CDLL(None, use_errno=True)
    library.syscall.restype = ctypes.c_long
    library.prctl.restype = ctypes.c_int
    return library


def checked(result: int, operation: str) -> int:
    if result < 0:
        code = ctypes.get_errno()
        raise BoundaryUnavailable(f"{operation}: errno={code} {os.strerror(code)}")
    return result


def availability() -> dict:
    if platform.system() != "Linux" or platform.machine() not in ("aarch64", "arm64"):
        raise BoundaryUnavailable("Linux ARM64 kernel required; no alternate ABI/PATH fallback")
    if os.geteuid() == 0:
        raise BoundaryUnavailable("bootstrap proof must run as nonroot")
    status = dict(line.split(":", 1) for line in Path("/proc/self/status").read_text().splitlines()
                  if ":" in line)
    if int(status["CapEff"].strip(), 16) != 0 or status["NoNewPrivs"].strip() != "1":
        raise BoundaryUnavailable("zero capabilities and externally set no-new-privileges required")
    abi = checked(libc().syscall(LANDLOCK_CREATE, 0, 0, 1), "Landlock ABI query")
    if abi < 1:
        raise BoundaryUnavailable("Landlock filesystem enforcement unavailable")
    return {"target": "linux-arm64", "kernel": platform.release(), "machine": platform.machine(),
            "uid": os.geteuid(), "landlock_abi": abi, "cap_eff": status["CapEff"].strip(),
            "no_new_privs": status["NoNewPrivs"].strip(), "outer_seccomp": status["Seccomp"].strip()}


class PathBeneath(ctypes.Structure):
    _pack_ = 1  # The Linux UAPI deliberately has no trailing padding: sizeof == 12.
    _fields_ = [("allowed_access", ctypes.c_uint64), ("parent_fd", ctypes.c_int32)]


class SockFilter(ctypes.Structure):
    _fields_ = [("code", ctypes.c_uint16), ("jt", ctypes.c_uint8),
                ("jf", ctypes.c_uint8), ("k", ctypes.c_uint32)]


class SockProgram(ctypes.Structure):
    _fields_ = [("length", ctypes.c_ushort), ("filter", ctypes.POINTER(SockFilter))]


def restrict_filesystem(policy: Policy) -> None:
    library = libc()
    # The original 8-byte ruleset ABI is intentional: only FS rights are handled.
    rights = ctypes.c_uint64(EXECUTE | READ_FILE | READ_DIR)
    ruleset = checked(library.syscall(LANDLOCK_CREATE, ctypes.byref(rights), 8, 0), "create ruleset")
    try:
        for paths, access in ((policy.execute, EXECUTE), (policy.read, READ_FILE | READ_DIR)):
            for path in paths:
                fd = os.open(path, os.O_PATH | os.O_CLOEXEC)
                try:
                    allowed = access if path.is_dir() else access & ~READ_DIR
                    rule = PathBeneath(allowed, fd)
                    checked(library.syscall(LANDLOCK_ADD, ruleset, 1, ctypes.byref(rule), 0),
                            f"allow {path}")
                finally:
                    os.close(fd)
        checked(library.syscall(LANDLOCK_RESTRICT, ruleset, 0), "restrict_self")
    finally:
        os.close(ruleset)


def restrict_network() -> None:
    # Classic BPF: load audit architecture, reject any other ABI, then deny named
    # networking syscalls with EPERM. Both fork and exec inherit this filter.
    load, equal, ret = 0x20, 0x15, 0x06
    kill, allow, denied = 0x80000000, 0x7FFF0000, 0x00050000 | errno.EPERM
    instructions = [(load, 0, 0, 4), (equal, 1, 0, AUDIT_ARCH_AARCH64),
                    (ret, 0, 0, kill), (load, 0, 0, 0)]
    for number in NETWORK_SYSCALLS:
        instructions.extend(((equal, 0, 1, number), (ret, 0, 0, denied)))
    instructions.append((ret, 0, 0, allow))
    filters = (SockFilter * len(instructions))(*(SockFilter(*i) for i in instructions))
    program = SockProgram(len(filters), filters)
    checked(libc().prctl(PR_SET_SECCOMP, 2, ctypes.byref(program), 0, 0), "seccomp filter")


def enforce(policy: Policy) -> dict:
    facts = availability()
    checked(libc().prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), "no_new_privs")
    restrict_filesystem(policy)
    restrict_network()
    return facts


def network_probe() -> int:
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM):
            pass
    except OSError as error:
        return error.errno
    return 0


def probe(policy: Policy, forbidden: Path, old_source: Path | None) -> dict:
    facts = enforce(policy)
    facts["network_errno"] = network_probe()
    try:
        forbidden.read_bytes()
        facts["forbidden_read_errno"] = 0
    except OSError as error:
        facts["forbidden_read_errno"] = error.errno
    child = os.fork()
    if child == 0:
        os._exit(network_probe())
    _, status = os.waitpid(child, 0)
    facts["descendant_network_errno"] = os.waitstatus_to_exitcode(status)
    # A missing executable is not an execution-denial proof: the parent calibrates
    # these exact bytes successfully first, and this checks for EACCES specifically.
    child = os.fork()
    if child == 0:
        try:
            os.execve(str(forbidden), [str(forbidden)], {"PATH": ""})
        except OSError as error:
            os._exit(error.errno)
    _, status = os.waitpid(child, 0)
    facts["descendant_exec_errno"] = os.waitstatus_to_exitcode(status)
    loader = str(Path("/lib/ld-linux-aarch64.so.1").resolve())
    for label, command in (
        ("direct_loader_ELF", [loader, str(forbidden)]),
        ("direct_loader_Python", [loader, sys.executable, "-c", "print('LOADER_PYTHON_SENTINEL')"]),
    ):
        child_result = subprocess.run(command, capture_output=True, timeout=10)
        facts[label] = {"returncode": child_result.returncode,
                        "stdout": child_result.stdout.decode("utf-8", "replace"),
                        "stderr": child_result.stderr.decode("utf-8", "replace")}
    if old_source is not None:
        try:
            old_source.read_bytes()
            facts["old_source_read_errno"] = 0
        except OSError as error:
            facts["old_source_read_errno"] = error.errno
    return facts


def _kernel_main(argv: list[str]) -> int:
    if len(argv) < 2 or argv[0] not in ("exec", "probe"):
        raise ValueError("expected exec|probe POLICY followed by explicit argv")
    operation, policy_path, *arguments = argv
    policy = Policy.load(Path(policy_path))
    if operation == "probe":
        if not 1 <= len(arguments) <= 2:
            raise ValueError("probe requires forbidden ELF and optional old-source path")
        print(json.dumps(probe(policy, Path(arguments[0]), Path(arguments[1]) if len(arguments) == 2 else None)))
        return 0
    if not arguments or arguments[0] != "--" or len(arguments) < 2:
        raise ValueError("exec requires -- COMMAND [ARGS...]")
    command = arguments[1:]
    setup_fd = int(os.environ["ULTRA_BOOTSTRAP_SETUP_FD"])
    os.set_inheritable(setup_fd, False)
    enforce(policy)
    os.write(setup_fd, b"READY\n")
    try:
        os.execve(command[0], command, {"PATH": "", "_": command[0]})
    except OSError as error:
        os.write(2, f"exec errno={error.errno}: {command[0]}: {error.strerror}\n".encode())
        return 126 if error.errno in (errno.EACCES, errno.EPERM) else 127


def readable_subtrees(roots: Sequence[Path], unreadable: tuple[Path, ...]) -> list[Path]:
    """Grant only explicit data/runtime roots, excluding denied source subtrees."""
    grants = set()

    def visit(path: Path) -> None:
        path = path.resolve(strict=True)
        if any(path == root or path.is_relative_to(root) for root in unreadable):
            return
        if any(root.is_relative_to(path) for root in unreadable):
            for child in path.iterdir():
                visit(child)
        elif path.is_file() or path.is_dir():
            grants.add(path)

    for root in roots:
        visit(root)
    return sorted(grants)


class LinuxBackend:
    name = "linux-arm64-landlock-seccomp"

    def __init__(self, target: str):
        if target != "linux-arm64":
            raise BoundaryUnavailable("only native linux-arm64 is supported")
        self.target = target
        self.facts = availability()

    def write_policy(self, path: Path, *, seed: Path, output: Path, stages: Path,
                     unreadable_roots: tuple[Path, ...] = ()) -> None:
        denied = tuple(root.resolve(strict=True) for root in unreadable_roots)
        # Linux open_exec also checks the ELF PT_INTERP executable. The pinned
        # Debian shell needs this exact loader, not an executable /lib or /usr/bin.
        loader = Path("/lib/ld-linux-aarch64.so.1").resolve(strict=True)
        executable = (seed, output, stages, Path("/tmp"), Path("/bin/sh"), loader)
        # Python reads the source of this runner before confinement. The compiler
        # is then a different process image and cannot exec Python/the controller.
        source = Path("/source")
        if not source.is_dir():
            raise BoundaryUnavailable("proof container requires an explicit /source mount")
        # An allowed ELF interpreter can load a readable ELF without another
        # execve. Read grants are therefore part of the execution boundary: no
        # broad /work, /usr or host reads. Source and generated code are trusted.
        libraries = [Path(p) for p in ("/usr/lib/aarch64-linux-gnu", "/etc", "/dev")]
        policy = Policy.parse({"schema_version": 2, "target": self.target,
            "execute": list(dict.fromkeys(str(p.resolve(strict=True)) for p in executable)),
            "read": [str(p) for p in readable_subtrees([source, *executable, *libraries], denied)],
            "unreadable_roots": [str(p) for p in denied]})
        path.write_text(json.dumps(policy.json(), indent=2) + "\n")

    def execute(self, policy: Path, argv: list[str], *, cwd: Path | None,
                env: dict[str, str]) -> tuple[subprocess.CompletedProcess[bytes], float]:
        command = [str(a) for a in argv]
        if not command or not Path(command[0]).is_absolute():
            raise ValueError("backend requires an absolute executable, never PATH lookup")
        if env.get("PATH") != "" or set(env) - {"PATH", "_"}:
            raise ValueError("compiler environment must be explicit and toolchain-free")
        before = policy.read_bytes()
        start = time.monotonic()
        read_fd, write_fd = os.pipe2(os.O_CLOEXEC)
        try:
            try:
                result = subprocess.run([sys.executable, "-B", str(Path(__file__).resolve()),
                                         "_exec", str(policy.resolve()), "--", *command],
                                        cwd=cwd, env={"PATH": "", "_": command[0],
                                                      "ULTRA_BOOTSTRAP_SETUP_FD": str(write_fd)},
                                        pass_fds=(write_fd,), capture_output=True, timeout=180)
            finally:
                os.close(write_fd)
            setup = os.read(read_fd, 4096)
        finally:
            os.close(read_fd)
        if policy.read_bytes() != before:
            raise RuntimeError("compiler changed its execution policy")
        # A private CLOEXEC channel distinguishes setup failure from ANY target
        # exit/status/stderr, including a target that deliberately returns 125.
        if setup != b"READY\n":
            raise BoundaryUnavailable(f"enforcement handshake failed: {setup!r}; {result.stderr!r}")
        # Nonzero target status/buffers are returned UNCHANGED; SharedRunner owns
        # logging/CommandFailure/transparent --runner forwarding, not this backend.
        return result, time.monotonic() - start

    def probe(self, runner) -> dict:
        policy = Policy.load(runner.policy)
        # /work is the explicitly writable controller mount in the proof container.
        # Unlike the private generated /tmp, this probe dir MUST NOT be executable.
        probe_root = Path(tempfile.mkdtemp(prefix="deny-probe-", dir="/work"))
        if any(probe_root == p or probe_root.is_relative_to(p) for p in policy.execute):
            raise BoundaryUnavailable("calibration probe is covered by an execution grant")
        forbidden = probe_root / "present-harmless-ELF"
        forbidden.write_bytes(Path("/bin/true").read_bytes())
        forbidden.chmod(0o555)
        baseline = subprocess.run([str(forbidden)], capture_output=True, timeout=10)
        loader = str(Path("/lib/ld-linux-aarch64.so.1").resolve(strict=True))
        loader_baseline = subprocess.run([loader, str(forbidden)], capture_output=True, timeout=10)
        if (forbidden.read_bytes()[:4] != b"\x7fELF" or baseline.returncode != 0
                or loader_baseline.returncode != 0):
            raise BoundaryUnavailable("present ELF did not execute directly/through loader before enforcement")
        python_image = Path(sys.executable).resolve(strict=True)
        python_command = [loader, str(python_image), "-c", "print('LOADER_PYTHON_SENTINEL')"]
        python_baseline = subprocess.run(python_command, capture_output=True, timeout=10)
        shell = str(Path("/bin/sh").resolve())
        shell_baseline = subprocess.run([shell, "-c", 'exec "$@"', "baseline", *python_command],
                                        capture_output=True, timeout=10)
        if (python_baseline.returncode or shell_baseline.returncode
                or python_baseline.stdout != b"LOADER_PYTHON_SENTINEL\n"
                or shell_baseline.stdout != b"LOADER_PYTHON_SENTINEL\n"):
            raise BoundaryUnavailable("actual Python loader calibration is not executable before confinement")
        runner.run([shell, "-c", "exit 0"], label="allowed-shell-positive-control")
        command = [str(Path("/bin/sh").resolve()), "-c",
                   '\"$1\"; r=$?; [ \"$r\" -eq 126 ]', "deny-probe", str(forbidden)]
        runner.run(command, label="inherited-absolute-ELF-denial")
        loader_result, _ = runner.run([command[0], "-c", '\"$1\" \"$2\"; r=$?; [ \"$r\" -ne 0 ]',
                                      "loader-denial", loader, str(forbidden)],
                                     label="inherited-loader-read-denial")
        if b"Permission denied" not in loader_result.stderr:
            raise BoundaryUnavailable("explicit loader denial was not a permissions failure")
        python_result, _ = runner.run([shell, "-c", '"$@"; r=$?; [ "$r" -ne 0 ]',
                                      "deny-shell-loader-Python", *python_command],
                                     label="inherited-loader-Python-denial")
        if b"Permission denied" not in python_result.stderr or b"LOADER_PYTHON_SENTINEL" in python_result.stdout:
            raise BoundaryUnavailable("actual Python image loaded through the allowed shell/loader")
        result = subprocess.run([sys.executable, "-B", __file__, "_probe", str(runner.policy), str(forbidden)],
                                capture_output=True, timeout=30)
        if result.returncode:
            raise BoundaryUnavailable(f"calibration failed: {result.stderr!r}")
        facts = json.loads(result.stdout)
        if (facts["network_errno"], facts["descendant_network_errno"], facts["descendant_exec_errno"],
                facts["forbidden_read_errno"]) != (1, 1, 13, 13):
            raise BoundaryUnavailable(f"calibration was not EPERM/EACCES: {facts}")
        for label in ("direct_loader_ELF", "direct_loader_Python"):
            denied = facts[label]
            if denied["returncode"] == 0 or denied["stdout"] or "Permission denied" not in denied["stderr"]:
                raise BoundaryUnavailable(f"mandatory {label} calibration did not deny the image: {denied}")
        source_denials = []
        for root in policy.unreadable_roots:
            old_file = next((p for p in root.rglob("*") if p.is_file()), None) if root.is_dir() else root
            if old_file is None or not old_file.read_bytes():
                raise BoundaryUnavailable("old-source denial probe lacks calibrated contents")
            result = subprocess.run([sys.executable, "-B", __file__, "_probe", str(runner.policy),
                                     str(forbidden), str(old_file)], capture_output=True, timeout=30)
            if result.returncode or json.loads(result.stdout)["old_source_read_errno"] != errno.EACCES:
                raise BoundaryUnavailable("installed compiler can still read old source")
            source_denials.append(str(old_file))
        return {"backend": self.name, "kernel": facts, "probe_sha256": hashlib.sha256(forbidden.read_bytes()).hexdigest(),
                "probe": str(forbidden), "unrestricted_probe_exit": 0, "absolute_exec_errno": errno.EACCES,
                "loader_baseline_exit": 0, "loader_read_denied": True,
                "actual_python_image": str(python_image),
                "actual_python_image_sha256": hashlib.sha256(python_image.read_bytes()).hexdigest(),
                "python_loader_baseline_exit": 0, "shell_python_loader_baseline_exit": 0,
                "mandatory_Python_loader_denied": True,
                "network_denied": True, "unreadable_source_probes": source_denials,
                "policy_sha256": hashlib.sha256(runner.policy.read_bytes()).hexdigest(),
                "trusted_launcher_outside_confinement": True,
                "trust_contract": {"generic_code_execution_isolation": False,
                    "existing_tool_images_outside_trusted_roots_denied": True,
                    "trusted_input_roots": ["/source", "exact seed", "generated output/stages/private tmpfs"],
                    "runtime_image_reads": ["/usr/lib/aarch64-linux-gnu", "/etc", "/dev"],
                    "readable_ELF_interpretation_within_trusted_roots_permitted": True},
                "generated_output_trust": "trusted compiler/repository; readable input/output ELF may be interpreted; not hostile-copy protection"}


def main(argv: list[str]) -> int:
    if argv and argv[0] in ("_exec", "_probe"):
        return _kernel_main([argv[0][1:], *argv[1:]])
    if argv == ["--availability"]:
        print(json.dumps(availability()))
        return 0
    raise ValueError("backend worker expects _exec, _probe, or --availability; shared core owns --runner")


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except (BoundaryUnavailable, OSError, ValueError) as error:
        message = f"Linux enforcement unavailable: {error}\n".encode()
        setup_fd = os.environ.get("ULTRA_BOOTSTRAP_SETUP_FD")
        if setup_fd is not None:
            os.write(int(setup_fd), b"ERROR " + message[:2048])
        os.write(2, message)
        raise SystemExit(125)
