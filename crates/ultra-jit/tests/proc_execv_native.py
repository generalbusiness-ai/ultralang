#!/usr/bin/env python3
"""Pinned-S0 native-only proof. Python orchestrates; producers never invoke Rust,
Cargo, cc, an assembler or linker. Every producer runs with env exactly PATH="".

python3 crates/ultra-jit/tests/proc_execv_native.py --seed /path/to/pinned/seed \
  --output /private/temporary/directory

Writes machine-readable lineage.json and retains only this run's fixtures there.
No copied prebuilt bridge, implicit fallback, benchmark or production cutover.
"""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parents[3]
FIXTURES = ROOT / "crates/ultra-jit/tests/fixtures"
EXPECTED_SEED = "37be1d7e670f50c19aff14db8a84f1c52182368c460ec03db644332f38d15bf4"


def digest(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def described(value):
    if isinstance(value, bytes):
        return {"bytes_hex": value.hex()}
    return str(value)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=pathlib.Path, required=True)
    parser.add_argument("--output", type=pathlib.Path, required=True)
    args = parser.parse_args()
    seed = args.seed.resolve(strict=True)
    assert digest(seed) == EXPECTED_SEED, "wrong pinned S0; no alternate seed/fallback"
    work = args.output.resolve()
    work.mkdir(parents=True, exist_ok=False)
    report = {
        "schema": "ultra.proc_execv.native-proof.v1",
        "host": {"platform": platform.platform(), "uname": list(platform.uname())},
        "baseline": {"commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
                     "seed": str(seed), "seed_sha256": digest(seed),
                     "dirty_diff_sha256": hashlib.sha256(subprocess.check_output(["git", "diff", "--binary", "HEAD"], cwd=ROOT)).hexdigest()},
        "producer_source_inventory": [], "consumer_source_inventory": [], "commands": [], "artifacts": {},
        "scope": "macOS ARM64 actual native proof; not Rust reference or production cutover",
        "harness_sha256": digest(__file__),
        "upstream_base": "2fa7e4c999a85c0dbdc0d475e4788bc2d08b7faf",
    }
    # Conservative source inventory, not a claim that every library is imported.
    for base in [ROOT / "lib", ROOT / "examples/ultrac"]:
        for path in sorted(base.rglob("*.ultra")):
            report["producer_source_inventory"].append({"path": str(path.relative_to(ROOT)), "sha256": digest(path)})
    for path in sorted(FIXTURES.glob("proc_execv_*.ultra")):
        report["consumer_source_inventory"].append({"path": str(path.relative_to(ROOT)), "sha256": digest(path)})
    report["core_source_sha256"] = digest(ROOT / "lib/compiler/native_execv_macos_arm64.S")

    def save():
        (work / "lineage.json").write_text(json.dumps(report, ensure_ascii=True, indent=2) + "\n")

    def run(label, argv, env=None, stdin=b"", **options):
        environment = {"PATH": ""} if env is None else env
        command = {"label": label, "argv": [described(a) for a in argv],
                   "env": environment, "cwd": str(ROOT), "producer_sha256": digest(argv[0])}
        report["commands"].append(command)
        save()
        result = subprocess.run(argv, cwd=ROOT, env=environment, input=stdin,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30, **options)
        for name, data in [("stdout", result.stdout), ("stderr", result.stderr)]:
            path = work / (label + "." + name)
            path.write_bytes(data)
            command[name] = {"path": str(path), "bytes": len(data), "sha256": digest(path)}
        command["exit_code"] = result.returncode
        save()
        assert result.returncode == 0, (label, result.returncode, result.stderr)
        return result

    def build(producer, source, output, label):
        run(label, [str(producer), "build", "--native", "--target", "macos-arm64",
                    str(source), "-o", str(output), "--lib-dir", str(ROOT / "lib")])
        report["artifacts"][label] = {"path": str(output), "sha256": digest(output), "bytes": output.stat().st_size}
        save()

    try:
        s1, s2, s3 = (work / ("current-s" + str(i)) for i in [1, 2, 3])
        for producer, output, label in [(seed, s1, "s0-current-s1"), (s1, s2, "current-s1-current-s2"), (s2, s3, "current-s2-current-s3")]:
            build(producer, ROOT / "examples/ultrac", output, label)
        assert s2.read_bytes() == s3.read_bytes(), "current S2 != current S3"
        report["s2_equals_s3"] = True
        capsule = work / "producer-source.ultra"
        run("s3-producer-pull", [str(s3), "pull", str(s3), "-o", str(capsule)])
        report["producer_capsule_sha256"] = digest(capsule)
        # Literal calls exist only in separately compiled consumers, not producer.
        assert not re.search(r"(?:return|=|\()\s*proc_execv\s+(?!\")", capsule.read_text())
        launcher, child, validation = (work / name for name in ["launcher", "child space ' ;λ", "validation"])
        build(s3, FIXTURES / "proc_execv_launcher.ultra", launcher, "s3-launcher")
        build(s3, FIXTURES / "proc_execv_child.ultra", child, "s3-child")
        build(s3, FIXTURES / "proc_execv_validation.ultra", validation, "s3-validation")
        run("native-validation", [str(validation), "/usr/bin/true"])
        vm_consumer = work / "vm-unsupported"
        build(s3, FIXTURES / "proc_execv_vm_unsupported.ultra", vm_consumer, "s3-vm-unsupported")
        run("native-vm-unsupported", [str(vm_consumer)])
        closed_child, closed_launcher = work / "closed-child", work / "closed-launcher"
        build(s3, FIXTURES / "proc_execv_closed_child.ultra", closed_child, "s3-closed-child")
        build(s3, FIXTURES / "proc_execv_closed_launcher.ultra", closed_launcher, "s3-closed-launcher")
        def close_stdio():
            for descriptor in [0, 1, 2]:
                os.close(descriptor)
        run("native-closed-stdio", [str(closed_launcher), str(closed_child)], preexec_fn=close_stdio)
        table = (ROOT / "lib/compiler/native_execv.ultra").read_text().split("const _EXECV_WORDS = [", 1)[1].split("]", 1)[0]
        code = b"".join(int(word.strip()).to_bytes(4, "little") for word in table.split(",") if word.strip())
        assert launcher.read_bytes().count(code) == 1, "S3 artifact must contain exact shared core once"
        report["native_core_byte_identity"] = {"bytes": len(code), "sha256": hashlib.sha256(code).hexdigest()}
        literal = [b"", b"a b", b"'single' \"double\"", b";$()&|<>*?", b"line1\nline2", "λ🦀".encode(), b"\xff", b"--flag=value"]
        stdin = b"stdin-bytes\0\xff"
        result = run("native-boundaries-env-stdio-127", [str(launcher), str(child), *literal],
                     env={"PATH": "", "ULTRA_EXECV_TEST": "inherited λ"}, stdin=stdin)
        expected = b"".join(str(len(arg)).encode() + b":" + arg + b"|" for arg in literal)
        assert result.stdout == expected + "inherited λ".encode() + stdin + b"RC=127\n"
        assert result.stderr == b"child-stderr"
        text = work / "no-shebang"
        marker = work / "must-not-exist"
        text.write_text("touch '" + str(marker) + "'\nexit 127\n")
        text.chmod(0o700)
        assert run("native-enoexec", [str(launcher), str(text)]).stdout == b"RC=-8\n"
        assert not marker.exists(), "implicit shell side effect"
        text.chmod(0o600)
        assert run("native-eacces", [str(launcher), str(text)]).stdout == b"RC=-13\n"
        assert run("native-enoent", [str(launcher), str(work / "missing")]).stdout == b"RC=-2\n"
        assert run("native-no-path-search", [str(launcher), "true"]).stdout == b"RC=-2\n"
        script = work / "explicit-shebang"
        script.write_text("#!/usr/bin/false\n")
        script.chmod(0o700)
        assert run("native-explicit-shebang", [str(launcher), str(script)]).stdout == b"RC=1\n"
        if pathlib.Path("/usr/bin/sandbox-exec").exists():
            profile = "(version 1)(allow default)(deny process-exec (literal " + json.dumps(str(child.resolve()), ensure_ascii=False) + "))"
            assert run("native-sandbox-denial", ["/usr/bin/sandbox-exec", "-p", profile, str(launcher), str(child)]).stdout == b"RC=-1\n"
            report["sandbox_denial_exercised"] = True
        else:
            report["sandbox_denial_exercised"] = False
        # Unsupported targets are not executed by this native-host proof;
        # no foreign-emission result is recorded as runtime success.
        report["untested_runtime_targets"] = ["linux-*", "macos-x86_64", "windows-*", "wasm", "wasi", "c99"]
        report["passed"] = True
    except BaseException as error:
        report["passed"] = False
        report["error"] = repr(error)
        raise
    finally:
        save()
    print(work / "lineage.json")


if __name__ == "__main__":
    main()
