#!/usr/bin/env python3
"""Restricted full-graph model coverage; not full Rust type/JIT/checker equivalence."""
import argparse
import json
from pathlib import Path
import re
import shutil

from native_harness import NativeHarness, sha256
from rust_oracle import RustOracle

PURE = "fn identity (x:i64) -> i64\n  x\n"
MODEL = "state Foreign\nreg hidden 0..2 0\ninv bad reg_bound hidden <= 1\ntx CHANGE ()\n  guard hidden < 2\n  hidden += 1\nend\n"


def model(import_line, function="identity", limit=2, bound=2, guard=True):
    condition = f"  guard n < {bound}\n" if guard else ""
    return (import_line + "\nstate Counter\n" + f"reg n 0..{bound} 0\n"
            + f"inv limited expr (call {function} n) <= {limit}\n"
            + "tx STEP ()\n" + condition + "  n += 1\nend\nio main ()\n  return 0\nend\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("seed", "output-dir", "rust-reference", "candidate", "candidate-stage", "compiler", "compiler-stage"):
        parser.add_argument("--" + flag, required=True)
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[3]
    h = NativeHarness(args.seed, args.output_dir, repo)
    audit = json.loads((repo / "tests/native_cli/parity_gaps.json").read_text())
    candidate, compiler = h.output / "native-cli-input", h.output / "compiler-input"
    for role, destination, source, stage in (("native_cli", candidate, args.candidate, args.candidate_stage),
                                             ("compiler", compiler, args.compiler, args.compiler_stage)):
        shutil.copyfile(Path(source).resolve(strict=True), destination)
        destination.chmod(0o755)
        h.record_artifact(role, destination, stage, source)
    probe = h.build(Path(__file__).with_name("coverage_snapshot_probe.ultra"), h.output / "snapshot-probe", "build-snapshot-probe", compiler)
    h.record_artifact("coverage_snapshot_probe", probe, "built-by-" + args.compiler_stage)
    lib = h.output / "lib"
    lib.mkdir()
    roots = f"{lib}:{repo / 'lib'}"
    oracle = RustOracle(args.rust_reference, h.output, roots)
    observations = []

    def put(relative, content):
        path = h.output / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
        return path

    put("lib/sample.ultra", PURE)
    put("lib/exported.ultra", "export identity\nfn _private (x:i64) -> i64\n  x\n" + PURE)

    def compare(name, path, status, invariant=None, exact_states=True):
        native = h.run([candidate, "check", path], name, cwd=h.output, library_path=roots, deny_temp_writes=True)
        rust = oracle.run(["check", path], name)
        assert native.returncode == rust.returncode == status, (name, native, rust)
        row = {"case": name, "native_status": native.returncode, "rust_status": rust.returncode}
        if status == 0:
            assert native.stderr == rust.stderr == b"", (native, rust)
            n = re.search(rb"states:(\d+) exhaustive:(true|false)", native.stdout)
            r = re.search(rb"states:(\d+), exhaustive:(true|false)", rust.stdout)
            assert n and r and n[2] == r[2], (name, native, rust)
            if exact_states:
                assert n[1] == r[1], (name, native, rust)
            row.update(native_states=int(n[1]), rust_states=int(r[1]), exhaustive=n[2].decode())
        else:
            assert native.stdout == rust.stdout == b"", (name, native, rust)
            assert f"invariant violated: {invariant}".encode() in native.stderr, native
            assert f"ERR inv `{invariant}` violated".encode() in rust.stderr, rust
            native_steps = native.stderr.count(b" -> STEP")
            rust_steps = len(re.findall(rb"^  \d+\. STEP\(\)", rust.stderr, re.M))
            assert native_steps == rust_steps, (name, native, rust)
            row.update(invariant=invariant, trace_steps=native_steps)
        observations.append(row)
        return native

    for origin, spec, function in (("bare", "sample", "identity"),
                                    ("alias", "sample as helpers", "helpers.identity"),
                                    ("exported-private", "exported", "identity"),
                                    ("std-math", "std/math", "abs_i64"),
                                    ("relative-control", "./lib/sample", "identity")):
        for limit in (1, 2):
            path = put(f"{origin}-{limit}.ultra", model("use " + spec, function, limit))
            compare(f"{origin}-{'violation' if limit == 1 else 'safe'}", path, 1 if limit == 1 else 0,
                    "limited" if limit == 1 else None)
    bounded = put("bounded.ultra", model("use sample", limit=10000, bound=10000))
    result = compare("bounded-never-exhaustive", bounded, 0)
    assert b"exhaustive:false" in result.stdout, result
    bad_range = put("range-safety.ultra", model("use sample", guard=False))
    compare("reg-range-safety-with-library-helper", bad_range, 1, "reg_range_safety")

    # Relaxing root+pure-helper coverage must NOT admit genuine imported models,
    # even when that package also supplies the pure function the root calls.
    for label, limit in (("safe", 2), ("violating", 1)):
        imported = PURE + MODEL.replace("Foreign", "Counter").replace("<= 1", f"<= {limit}")
        put("lib/mixed.ultra", imported)
        path = put(f"mixed-{label}.ultra", model("use mixed"))
        rust = oracle.run(["check", path], "genuine-imported-model-" + label)
        assert rust.returncode == (0 if limit == 2 else 1), rust
        for command in ("check", "build", "run"):
            destination = h.output / "mixed-must-not-create/nested/program"
            extra = ["-o", destination] if command == "build" else []
            native = h.run([candidate, command, path, *extra], f"mixed-{label}-{command}",
                           cwd=h.output, library_path=roots, deny_temp_writes=True)
            assert native.returncode == 1 and native.stdout == b"" and b"library-root imports is unsupported" in native.stderr, native
            assert not destination.parent.exists()
        observations.append({"case": "genuine-imported-model-" + label, "native_status": 1,
                             "rust_status": rust.returncode, "imported_model_containment_preserved": True})

    # An inherited false exhaustion: private keyword functions turn model
    # declarations into compilable IO calls; numeric names evade native model
    # parsing even in raw source. Coverage MUST inspect raw heads unconditionally.
    for label, expression, declaration_name in (("safe", 1, "0"), ("false-initial-invariant", 0, "0"), ("bracket-false-initial-invariant", 0, "[0]"), ("member-false-initial-invariant", 0, ".x")):
        helpers = "export api\n" + "".join(f"io {word} (a)\n  return 0\nend\n" for word in ("state", "inv", "expr"))
        put("lib/masked.ultra", helpers + f"io api ()\n  value = 0\nstate {declaration_name}\ninv {declaration_name}\nexpr {expression}\nend\n")
        path = put(f"masked-{label}.ultra", "use masked\nio main ()\n  return 0\nend\n")
        rust = oracle.run(["check", path], "raw-masked-model-" + label)
        assert rust.returncode == (0 if expression else 1), rust
        if not expression:
            assert b"invariant expr evaluated to 0" in rust.stderr and b"trace (0 steps)" in rust.stderr, rust
        for command in ("check", "build", "run"):
            destination = h.output / "masked-must-not-create/nested/program"
            extra = ["-o", destination] if command == "build" else []
            native = h.run([candidate, command, path, *extra], f"masked-{label}-{command}",
                           cwd=h.output, library_path=roots, deny_temp_writes=True)
            assert native.returncode == 1 and native.stdout == b"" and b"library-root imports is unsupported" in native.stderr, native
            assert not destination.parent.exists()
        observations.append({"case": "raw-masked-model-" + label, "native_status": 1,
                             "rust_status": rust.returncode, "raw_guard_independent_of_merged_model_detection": True})

    # Ordinary assignments using those words are not declaration heads in the
    # model-free route. This matters for compiler/stdlib self-hosting too.
    assignments = "export api\nio api ()\n" + "".join(f"  {word} = 0\n" for word in audit["coverage_keyword_guard"]["always_checked_declaration_heads"])
    put("lib/wordvars.ultra", assignments + "  inv += 1\n  inv -= 1\n  return 0\nend\n")
    compare("model-words-as-assignments-without-model", put("wordvars-root.ultra", "use wordvars\nio main ()\n  return 0\nend\n"), 0)

    # Check every grammar/spec exclusion. Harmless code identifiers deliberately
    # remain conservative false positives; comments/strings use the existing lexer.
    for word in audit["coverage_keyword_guard"]["blocked"]:
        put("lib/sample.ultra", PURE + f"io harmless ()\n  {word} = 0\n  return {word}\nend\n")
        path = put("keyword-guard.ultra", model("use sample"))
        native = h.run([candidate, "check", path], "raw-keyword-" + word,
                       cwd=h.output, library_path=roots, deny_temp_writes=True)
        rust = oracle.run(["check", path], "raw-keyword-" + word)
        assert native.returncode == 1 and native.stdout == b"" and b"library-root imports is unsupported" in native.stderr, native
        assert rust.returncode == 0, rust
        observations.append({"case": "keyword-" + word, "native_status": 1, "rust_status": 0,
                             "intentional_conservative_overrejection": True})
    put("lib/sample.ultra", PURE + "io harmless ()\n  local:bytes = bytes_new 8\n  return 0\nend\n")
    typed_root = put("typed-local-policy.ultra", model("use sample"))
    native = h.run([candidate, "check", typed_root], "inline-field-shape-guard", cwd=h.output,
                   library_path=roots, deny_temp_writes=True)
    rust = oracle.run(["check", typed_root], "inline-field-shape-guard")
    assert native.returncode == 1 and native.stdout == b"" and b"library-root imports is unsupported" in native.stderr, native
    assert rust.returncode == 0, rust
    observations.append({"case": "inline-field-shape-guard", "native_status": 1, "rust_status": 0,
                         "intentional_conservative_overrejection": True})
    put("lib/sample.ultra", "# state reg tbl table rel queue tx inv enum protocol struct fiber extern ext patch init invariant schema transition transaction\n" + PURE + "io harmless ()\n  text = \"state reg tx inv protocol init\"\n  return 0\nend\n")
    compare("comments-strings-not-model-declarations", put("comments-safe.ultra", model("use sample")), 0)
    put("lib/sample.ultra", PURE)

    # Snapshot truth is the bytes already read, NOT the current bytes at a path.
    for label, original, replacement, expected in (("pure-to-model", PURE, MODEL, 1),
                                                    ("model-to-pure", MODEL, PURE, 0)):
        package = put(f"snapshot-{label}/lib/sample.ultra", original)
        entry = put(f"snapshot-{label}/entry.ultra", "use sample\nio main ()\n  return 0\nend\n")
        replace_file = put(f"snapshot-{label}/replacement.ultra", replacement)
        result = h.run([probe, entry, package, replace_file], "raw-snapshot-" + label,
                       cwd=h.output, library_path=str(package.parent))
        assert result.returncode == 0 and result.stderr == b"", result
        data = json.loads(result.stdout)
        assert data["before"] == data["after"] == expected, data
        assert data["retained"] == data["stored"] != data["disk"], data
        assert package.read_text() == replacement
        fresh = h.run([candidate, "check", entry], "fresh-process-after-snapshot-" + label,
                      cwd=h.output, library_path=str(package.parent), deny_temp_writes=True)
        assert fresh.returncode == (1 if replacement == MODEL else 0), fresh
        if replacement == MODEL:
            assert b"library-root imports is unsupported" in fresh.stderr and fresh.stdout == b"", fresh
        observations.append({"case": "raw-snapshot-" + label, "retained_read_used": True,
                             "fresh_process_status": fresh.returncode, "data": data})

    # Newly allowed safe builds/runs use the SAME full-graph verifier, never a
    # check-only bypass. Unsafe roots reject under a write barrier before effects.
    safe = put("build-safe.ultra", model("use sample"))
    binary = h.output / "safe-native-program"
    built = h.run([candidate, "build", safe, "-o", binary], "safe-full-graph-build", cwd=h.output, library_path=roots)
    assert built.returncode == 0 and built.stderr == b"", built
    child = h.run([binary], "execute-safe-built-program", deny_temp_writes=True)
    assert child.returncode == 0 and child.stdout == child.stderr == b"", child
    h.record_artifact("safe_program", binary, "source-built-by-" + args.candidate_stage)
    ran = h.run([candidate, "run", safe], "safe-full-graph-run", cwd=h.output, library_path=roots)
    assert ran.returncode == 0 and ran.stdout == ran.stderr == b"", ran
    unsafe = put("build-unsafe.ultra", model("use sample", limit=1))
    for command in ("check", "build", "run"):
        destination = h.output / "must-not-create/nested/program"
        extra = ["-o", destination] if command == "build" else []
        failure = h.run([candidate, command, unsafe, *extra], "unsafe-root-before-effects-" + command,
                        cwd=h.output, library_path=roots, deny_temp_writes=True)
        assert failure.returncode == 1 and failure.stdout == b"" and b"invariant violated: limited" in failure.stderr, failure
        assert not destination.parent.exists()
    assert h.source_digest() == h.provenance["sources_sha256"]
    result = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": args.candidate_stage,
              "compiler_stage": args.compiler_stage, "cases": observations,
              "coverage": "full merged graph; unconditional exact-read raw declaration-head guard; stricter model-free omitted units for modeled roots",
              "trusted_core_origin_inferred": False, "complete_imported_model_support": False,
              "full_typechecker_or_jit_parity": False, "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


if __name__ == "__main__":
    main()
