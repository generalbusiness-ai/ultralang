#!/usr/bin/env python3
"""Source-build S2/S3 once, then test those exact bytes with explicit stage lineage."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

from fixtures.native_harness import NativeHarness, sha256
from fixtures.registry_contract import verify_combined_registry


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True)
    parser.add_argument("--rust-reference", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--linux-probe-image", help="separate HOST Docker subject evidence for both Linux image ABIs")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[2]
    harness = NativeHarness(args.seed, args.output_dir, repo)
    assert harness.provenance["source_status"] == "", "final review proof requires a clean committed source tree"
    registry = verify_combined_registry(repo)
    suites = []

    def run(script, name, extra=()):
        output = harness.output / name
        argv = [sys.executable, "-B", str(repo / "tests/native_cli" / script),
                "--seed", str(harness.seed), "--output-dir", str(output), *map(str, extra)]
        result = subprocess.run(argv, cwd=repo, capture_output=True, timeout=600)
        with (harness.output / "orchestration.jsonl").open("a") as stream:
            stream.write(json.dumps({"role": "trusted Python/git orchestration inherits host environment; native builds execute in child deny-exec sandbox with empty PATH",
                                     "argv": argv, "returncode": result.returncode,
                                     "stdout": result.stdout.decode(errors="backslashreplace"),
                                     "stderr": result.stderr.decode(errors="backslashreplace")}) + "\n")
        assert result.returncode == 0, (name, result.stdout, result.stderr)
        data = json.loads((output / "result.json").read_text())
        provenance = json.loads((output / "provenance.json").read_text())
        assert data["passed"] and provenance["source_status"] == "", (name, data, provenance)
        assert provenance["sources_sha256"] == harness.provenance["sources_sha256"], name
        assert provenance["source_revision"] == harness.provenance["source_revision"], name
        suites.append({"suite": name, "result": str(output / "result.json"), "artifacts": provenance["artifacts"]})
        return data, provenance

    commands, command_proof = run(Path("test_contract.py"), "commands")
    assert commands["selfbuilt_current_source_S2_equals_S3"]
    candidates = {stage: Path(command_proof["artifacts"][role]["path"])
                  for stage, role in (("postbridge-S2", "native_cli"), ("postbridge-S3", "native_cli_next"))}
    expected_sha = commands["candidate_sha256"]
    assert all(sha256(path) == expected_sha for path in candidates.values())
    loader, loader_proof = run(Path("fixtures/test_loader.py"), "loader")
    assert loader["S2_sha256"] == loader["S3_sha256"] == loader["source_capsule_rebuild_sha256"]
    assert commands["producer_bridge_sha256"] == loader["bridge_S1_sha256"]
    compiler = Path(loader_proof["artifacts"]["compiler_S3"]["path"])
    assert sha256(compiler) == loader["S3_sha256"]
    metadata, metadata_proof = run(Path("fixtures/test_loader_metadata.py"), "loader-metadata",
                                   ["--compiler", compiler, "--compiler-stage", "postbridge-S3"])
    assert metadata["probe_compiler_stage"] == "postbridge-S3"
    assert metadata_proof["artifacts"]["compiler"]["sha256"] == loader["S3_sha256"]
    probe = Path(metadata_proof["artifacts"]["metadata_probe"]["path"])
    def record_source_graph(role, entry):
        result = harness.run([probe, entry, repo / "lib"], role + "-source-graph-S3-probe")
        assert result.returncode == 0 and result.stderr == b"", result
        graph = json.loads(result.stdout)
        assert graph["error"] == "" and graph["units"]
        path = harness.output / (role + "-source-graph.json")
        path.write_text(json.dumps({"entry": str(entry), "lib_dir": str(repo / "lib"), "units": graph["units"],
                                    "probe_sha256": sha256(probe), "probe_compiler_sha256": sha256(compiler),
                                    "trusted_core_classification_claimed": False}, sort_keys=True, indent=2) + "\n")
        return path, graph

    graph_path, producer_graph = record_source_graph("compiler", repo / "examples/ultrac")
    consumer_graph_path, consumer_graph = record_source_graph("consumer", repo / "examples/ultra")
    artifact_source = str(repo / "lib/compiler/artifact.ultra")
    assert artifact_source not in [u["path"] for u in producer_graph["units"]], "S0 producer graph must exclude builtin112 consumer"
    assert artifact_source in [u["path"] for u in consumer_graph["units"]], "consumer graph must actually use the exclusive writer"
    argv_source = str(repo / "lib/cli/argv.ultra")
    assert argv_source not in [u["path"] for u in producer_graph["units"]], "producer must exclude argv consumer library"
    assert argv_source in [u["path"] for u in consumer_graph["units"]], "CLI must use its owned argv builder"
    frontend_source = str(repo / "lib/cli/test_cmd.ultra")
    assert frontend_source not in [u["path"] for u in producer_graph["units"]], "S0 producer must exclude staged test frontend"
    assert frontend_source in [u["path"] for u in consumer_graph["units"]], "public test must consume the reviewed frontend"
    for name in ("process.ultra", "test_run.ultra", "host.ultra"):
        source = str(repo / "lib/cli" / name)
        assert source not in [u["path"] for u in producer_graph["units"]], "S0 producer must exclude literal TempArtifact consumers"
        assert source in [u["path"] for u in consumer_graph["units"]], "CLI must use the real lifecycle/reporter library"
    for stage in ("postbridge-S2", "postbridge-S3"):
        role = "compiler_" + stage[-2:]
        frontend, proof = run(Path("fixtures/test_test_frontend.py"), "test-frontend-" + stage,
                              ["--compiler", loader_proof["artifacts"][role]["path"], "--compiler-stage", stage,
                               "--rust-reference", Path(args.rust_reference).resolve(strict=True)])
        assert frontend["compiler_stage"] == stage and not frontend["native_cli_test_execution_claimed"]
        assert len(frontend["isolated_native_private_body_executions"]) == 8
        assert all(item["status"] == item["expected_status"] for item in frontend["isolated_native_private_body_executions"])
        assert proof["artifacts"]["compiler"]["sha256"] == loader[stage[-2:] + "_sha256"]
    for stage, candidate in candidates.items():
        audit, audit_proof = run(Path("fixtures/test_cli_parity_audit.py"), "cli-parity-audit-" + stage,
                                ["--candidate", candidate, "--candidate-stage", stage,
                                 "--rust-reference", Path(args.rust_reference).resolve(strict=True)])
        assert audit["candidate_sha256"] == expected_sha and audit["candidate_stage"] == stage
        assert audit_proof["artifacts"]["native_cli"]["sha256"] == expected_sha
        check, check_proof = run(Path("fixtures/test_check_parity.py"), "check-parity-" + stage,
                                ["--candidate", candidate, "--candidate-stage", stage,
                                 "--compiler", loader_proof["artifacts"]["compiler_" + stage[-2:]]["path"],
                                 "--compiler-stage", stage,
                                 "--rust-reference", Path(args.rust_reference).resolve(strict=True)])
        assert check["candidate_sha256"] == expected_sha and check["candidate_stage"] == stage
        assert check_proof["artifacts"]["compiler"]["sha256"] == loader[stage[-2:] + "_sha256"]
        scalar, scalar_proof = run(Path("fixtures/test_scalar_check.py"), "scalar-check-" + stage,
                                   ["--candidate", candidate, "--candidate-stage", stage,
                                    "--compiler", loader_proof["artifacts"]["compiler_" + stage[-2:]]["path"],
                                    "--compiler-stage", stage,
                                    "--rust-reference", Path(args.rust_reference).resolve(strict=True)])
        assert scalar["candidate_sha256"] == expected_sha and scalar["candidate_stage"] == stage
        assert scalar_proof["artifacts"]["compiler"]["sha256"] == loader[stage[-2:] + "_sha256"]
        process, process_proof = run(Path("fixtures/test_process_lifecycle.py"), "process-lifecycle-" + stage,
                                     ["--candidate", candidate, "--candidate-stage", stage,
                                      "--compiler", loader_proof["artifacts"]["compiler_" + stage[-2:]]["path"],
                                      "--compiler-stage", stage,
                                      "--rust-reference", Path(args.rust_reference).resolve(strict=True)])
        assert process["candidate_sha256"] == expected_sha and process["candidate_stage"] == stage
        assert process_proof["artifacts"]["compiler"]["sha256"] == loader[stage[-2:] + "_sha256"]
        linux_extra = ["--linux-probe-image", args.linux_probe_image] if args.linux_probe_image else []
        routes, routes_proof = run(Path("fixtures/test_native_routes.py"), "native-routes-" + stage,
                                   ["--candidate", candidate, "--candidate-stage", stage,
                                    "--compiler", loader_proof["artifacts"]["compiler_" + stage[-2:]]["path"],
                                    "--compiler-stage", stage, *linux_extra])
        assert routes["candidate_sha256"] == expected_sha and routes["candidate_stage"] == stage
        assert len(routes["targets"]) == 10 and not routes["foreign_target_execution_claimed"]
        assert routes_proof["artifacts"]["compiler"]["sha256"] == loader[stage[-2:] + "_sha256"]
        host, host_proof = run(Path("fixtures/test_host_subjects.py"), "host-subjects-" + stage,
                               ["--candidate", candidate, "--candidate-stage", stage,
                                "--compiler", loader_proof["artifacts"]["compiler_" + stage[-2:]]["path"],
                                "--compiler-stage", stage,
                                "--rust-reference", Path(args.rust_reference).resolve(strict=True)])
        assert host["candidate_sha256"] == expected_sha and host["candidate_stage"] == stage
        assert not host["producer_bootstrap_proof_claimed"] and host["host_shell_and_tools_permitted"]
        assert host_proof["artifacts"]["compiler"]["sha256"] == loader[stage[-2:] + "_sha256"]
        for script, label in (("test_source_preservation.py", "sources"),
                              ("test_imported_models.py", "coverage"),
                              ("test_launch_status.py", "launch"),
                              ("test_distinct_module_paths.py", "distinct-paths"),
                              ("test_key_namespaces.py", "key-namespaces"),
                              ("test_artifact_write.py", "artifact-write")):
            extra = ["--candidate", candidate, "--candidate-stage", stage]
            if script in ("test_key_namespaces.py", "test_artifact_write.py", "test_imported_models.py", "test_launch_status.py"):
                extra.extend(["--compiler", compiler, "--compiler-stage", "postbridge-S3"])
            if script == "test_imported_models.py":
                extra.extend(["--rust-reference", Path(args.rust_reference).resolve(strict=True)])
            data, provenance = run(Path("fixtures") / script, label + "-" + stage, extra)
            if script in ("test_key_namespaces.py", "test_artifact_write.py", "test_imported_models.py", "test_launch_status.py"):
                assert provenance["artifacts"]["compiler"]["sha256"] == loader["S3_sha256"]
            assert data["candidate_sha256"] == expected_sha and data["candidate_stage"] == stage
            assert provenance["artifacts"]["native_cli"]["sha256"] == expected_sha
            assert provenance["artifacts"]["native_cli"]["stage"] == stage
    ambiguity, _ = run(Path("fixtures/test_ambiguity.py"), "ambiguity-postbridge-S3",
                       ["--candidate", candidates["postbridge-S3"], "--candidate-stage", "postbridge-S3",
                        "--compiler", compiler, "--compiler-stage", "postbridge-S3",
                        "--rust-reference", Path(args.rust_reference).resolve(strict=True)])
    assert ambiguity["native_cli_sha256"] == expected_sha
    assert ambiguity["native_compiler_sha256"] == loader["S3_sha256"]
    assert harness.source_digest() == harness.provenance["sources_sha256"]
    summary = {"passed": True, "source_revision": harness.provenance["source_revision"],
               "sources_sha256": harness.provenance["sources_sha256"], "candidate_sha256": expected_sha,
               "candidate_stages_tested_by_safety_suites": list(candidates), "safety_suites_per_stage": 6, "suites": suites,
               "compiler_S2_equals_S3_and_capsule": True, "cli_S2_equals_S3": True,
               "combined_registry": registry,
               "compiler_source_graph": str(graph_path), "compiler_source_graph_sha256": sha256(graph_path),
               "consumer_source_graph": str(consumer_graph_path), "consumer_source_graph_sha256": sha256(consumer_graph_path),
               "compiler_pulled_source_capsule_sha256": loader["pulled_source_capsule_sha256"],
               "historical_seed_product_equality_required": False, "arbitrary_convergence_loop_used": False,
               "execution_tiers": {"producer_and_native_consumers": "confined: PATH empty, shell/compiler/linker execution denied",
                                   "host_test_subjects": "separately recorded host-commands.jsonl; host shell/tools allowed; NOT bootstrap proof",
                                   "Linux_host_dispatch": "optional separately recorded Docker/native subjects; possible CPU emulation; NOT producer/fixed-point evidence"},
               "production_cutover_allowed": False}
    (harness.output / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps({k: v for k, v in summary.items() if k != "suites"}))


if __name__ == "__main__":
    main()
