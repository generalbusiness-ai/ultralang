#!/usr/bin/env python3
"""Genuine full-graph imported-model checking; historical false proof stays pinned."""
import argparse
import json
from pathlib import Path
import shutil

from native_harness import NativeHarness, sha256
from rust_oracle import RustOracle
from test_source_preservation import REVIEWED_CANDIDATE_SHA256

# Used ONLY by explicitly pinned historical namespace/coverage reproductions.
UNSUPPORTED = b"ultra-native: model checking with library-root imports is unsupported\n"
MODEL = "state Counter\nreg n 0..2 0\ninv limited reg_bound n <= 1\ntx STEP ()\n  guard n < 2\n  n += 1\nend\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("seed", "output-dir"):
        parser.add_argument("--" + name, required=True)
    for name in ("candidate", "candidate-stage", "compiler", "compiler-stage", "rust-reference"):
        parser.add_argument("--" + name)
    parser.add_argument("--expect-vulnerable", action="store_true")
    args = parser.parse_args()
    if args.candidate and not args.candidate_stage:
        parser.error("--candidate requires --candidate-stage")
    if args.compiler and not args.compiler_stage:
        parser.error("--compiler requires --compiler-stage")
    repo = Path(__file__).resolve().parents[3]
    h = NativeHarness(args.seed, args.output_dir, repo)
    candidate = h.output / "native-cli-input"
    if args.candidate:
        shutil.copyfile(args.candidate, candidate)
        candidate.chmod(0o755)
        stage = args.candidate_stage
    else:
        bridge = h.build_producer_bridge()
        h.build(repo / "examples/ultra", candidate, "build-current-consumer", bridge)
        stage = "current-producer-S1-built-consumer-C1"
    h.record_artifact("native_cli", candidate, stage, args.candidate)
    if args.expect_vulnerable:
        assert sha256(candidate) == REVIEWED_CANDIDATE_SHA256
    oracle = RustOracle(args.rust_reference, h.output, str(repo / "lib")) if args.rust_reference else None
    observations = []
    parse_probe = None
    if args.compiler and not args.expect_vulnerable:
        compiler = h.output / "compiler-input"
        shutil.copyfile(args.compiler, compiler)
        compiler.chmod(0o755)
        h.record_artifact("compiler", compiler, args.compiler_stage, args.compiler)
        parse_probe = h.build(Path(__file__).with_name("coverage_parse_probe.ultra"), h.output / "parse-probe",
                              "build-full-parse-zero-model-probe", compiler)

    def put(path, source):
        path = h.output / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(source)
        return path

    for origin, directive in (("direct", ""), ("relative", "use ./schema"),
                              ("bare", "use sample"), ("alias", "use sample as imported"),
                              ("spoof-core", "use std/math")):
        for safe in (False, True):
            root = h.output / (origin + ("-safe" if safe else "-violating"))
            model = MODEL.replace("<= 1", "<= 2") if safe else MODEL
            if origin == "direct":
                text = model
            else:
                relative = "schema.ultra" if origin == "relative" else "lib/std/math.ultra" if origin == "spoof-core" else "lib/sample/lib.ultra"
                put(root / relative, model)
                text = directive + "\n"
            target = put(root / "main.ultra", text + "io main ()\n  return 0\nend\n")
            expected = 0 if safe else 1
            native = h.run([candidate, "check", target], origin + "-" + str(safe), deny_temp_writes=True)
            if args.expect_vulnerable and origin in ("bare", "alias", "spoof-core"):
                assert native.returncode == 0 and b"states:0 exhaustive:true" in native.stdout, native
                continue
            assert native.returncode == expected, native
            if safe:
                assert not native.stderr and b"exhaustive:true" in native.stdout, native
            else:
                assert not native.stdout and b"invariant violated: limited" in native.stderr, native
            reference_status = None
            if oracle:
                rust = oracle.run(["check", target], origin + "-" + str(safe),
                                  library_path=str(root / "lib") + ":" + str(repo / "lib"))
                assert rust.returncode == expected, rust
                reference_status = rust.returncode
            observations.append({"origin": origin, "safe": safe, "native_status": native.returncode,
                                 "rust_status": reference_status, "actual_model_checking": True})
            if not safe:
                destination = root / "must-not-create/child/image"
                for command in ("build", "run"):
                    extra = ["-o", destination] if command == "build" else []
                    result = h.run([candidate, command, target, *extra], origin + "-before-creation-" + command,
                                   deny_temp_writes=True)
                    assert result.returncode == 1 and not result.stdout and b"invariant violated: limited" in result.stderr, result
                    assert not destination.parent.exists()

    if not args.expect_vulnerable:
        # The importer contributes a second invariant/transaction referencing
        # the imported state. A per-file checker without graph context fails this.
        root = h.output / "cross-module"
        put(root / "lib/base.ultra", MODEL.replace("<= 1", "<= 2"))
        target = put(root / "main.ultra", "use base\ninv root_bound expr n <= 2\ntx RESET ()\n  n = 0\nend\nio main ()\n  return 0\nend\n")
        native = h.run([candidate, "check", target], "cross-module-state-and-rules", deny_temp_writes=True)
        assert native.returncode == 0 and not native.stderr, native
        if oracle:
            rust = oracle.run(["check", target], "cross-module-state-and-rules")
            assert rust.returncode == 0, rust
        observations.append({"origin": "cross-module-state-and-rules", "native_status": 0})
        # Unknown source stays fail-closed even with zero model declarations.
        put(root / "lib/unknown.ultra", "unknown_coverage_item\n")
        unknown = put(root / "unknown-root.ultra", "use unknown\nio main ()\n  return 0\nend\n")
        if parse_probe:
            parsed = h.run([parse_probe, unknown, ""], "full-parse-error-still-zero-model-count")
            assert parsed.returncode == 0 and json.loads(parsed.stdout) == {"loaded": 1, "parse_status": -1, "model_declarations": 0}, parsed
        for command in ("check", "build", "run"):
            destination = root / "unknown-must-not-create/image"
            extra = ["-o", destination] if command == "build" else []
            result = h.run([candidate, command, unknown, *extra], "unknown-source-before-" + command, deny_temp_writes=True)
            assert result.returncode == 1 and not result.stdout and b"coverage is unsupported" in result.stderr, result
            assert not destination.parent.exists()
        # Existing parser SKIP context misses an indented declaration, even
        # though its tokenizer recognizes the model head. Reject the exact line,
        # both without models elsewhere and with an unrelated honest root model.
        hidden = "io harmless ()\n  value = 0\n  state Hidden\n  reg hidden 0..1 0\n  inv impossible expr 0\nend\n"
        put(root / "lib/hidden.ultra", hidden)
        for with_root in (False, True):
            body = MODEL.replace("<= 1", "<= 2").replace("state Counter", "state Hidden") if with_root else ""
            target = put(root / ("hidden-" + str(with_root) + ".ultra"), "use hidden\n" + body + "io main ()\n  return 0\nend\n")
            for command in ("check", "build", "run"):
                destination = root / "hidden-must-not-create/image"
                extra = ["-o", destination] if command == "build" else []
                result = h.run([candidate, command, target, *extra], "hidden-declaration-line-" + str(with_root) + "-" + command, deny_temp_writes=True)
                assert result.returncode == 1 and not result.stdout and b"raw-kind:1 parsed-kind:0" in result.stderr, result
                assert not destination.parent.exists()
            if oracle:
                rust = oracle.run(["check", target], "hidden-declaration-" + str(with_root))
                assert rust.returncode == 1, rust
            observations.append({"origin": "context-skipped-model-" + str(with_root), "native_status": 1,
                                 "specific_original_line_mismatch": True})
        for name in ("actor/actor.ultra", "actor/link.ultra", "net/server.ultra"):
            result = h.run([candidate, "check", repo / "lib" / name], "real-library-model-" + name,
                           library_path=str(repo / "lib"), deny_temp_writes=True)
            assert result.returncode == 0 and not result.stderr and b"states:118 exhaustive:true" in result.stdout, result
            reference_status = None
            if oracle:
                rust = oracle.run(["check", repo / "lib" / name], "real-library-model-" + name)
                assert rust.returncode == 0 and b"states:118, exhaustive:true" in rust.stdout, rust
                reference_status = rust.returncode
            observations.append({"origin": name, "native_status": 0, "rust_status": reference_status, "actual_states": 118})
    assert h.source_digest() == h.provenance["sources_sha256"]
    result = {"passed": True, "candidate_sha256": sha256(candidate), "candidate_stage": stage,
              "observations": observations, "model_inputs": "full merged graph plus per-original-line actual-parser coverage",
              "trusted_origin_inferred_from_name_path_digest": False,
              "all_Rust_parser_and_state_override_semantics_claimed": False,
              "historical_false_proof_reproduction": args.expect_vulnerable,
              "production_cutover_allowed": False}
    (h.output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


if __name__ == "__main__":
    main()
