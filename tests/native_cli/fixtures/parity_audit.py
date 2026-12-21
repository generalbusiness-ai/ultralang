"""Executable coverage checks for the source-pinned Phase 1 CLI gap inventory."""
import hashlib
import json
from pathlib import Path
import re


def verify_parity_audit(repo):
    repo = Path(repo)
    audit = json.loads((repo / "tests/native_cli/parity_gaps.json").read_text())
    reference = json.loads((repo / "tests/native_cli/reference_oracles.json").read_text())
    assert audit["oracle"]["sha256"] == reference["current"]["sha256"]
    for path, expected in audit["source_sha256"].items():
        assert hashlib.sha256((repo / path).read_bytes()).hexdigest() == expected, ("refresh audit", path)
    main = (repo / "crates/ultra-cli/src/main.rs").read_text()
    tests = (repo / "crates/ultra-cli/src/test_cmd.rs").read_text()
    dispatch = main.split("match args[1].as_str() {", 1)[1].split("\n        other =>", 1)[0]
    actual_commands = set(re.findall(r'"([a-z-]+)"\s*=>', dispatch)) | {"help"}
    declared_commands = {row["name"] for row in audit["commands"]}
    assert actual_commands == declared_commands, (actual_commands, declared_commands)
    actual_flags = set(re.findall(r'"(--[a-z-]*=?|-[a-z])"', main + tests)) - {"--force", "--sign"}
    declared_flags = set(audit["embedded_runtime"]["flags"])
    for row in audit["commands"]:
        declared_flags.update(row["flags"])
        declared_flags.update(x for x in row.get("aliases", []) if x.startswith("-"))
        if row["parity"]:
            assert row["name"] in {"help", "spec"} and row.get("proof") and row["gap"] is None
        assert "gap" in row
    assert actual_flags == declared_flags, (actual_flags, declared_flags)
    assert {row["name"] for row in audit["commands"] if row["parity"]} == {"help", "spec"}
    assert not audit["production_cutover_allowed"]
    # Source-derived bytes, not a hand-written shortened specification or a
    # reference-binary substitution. Runtime parity is checked on S2 AND S3.
    manual = (repo / "lib/cli/manual.ultra").read_text()
    help_text, spec_text = [json.loads(s) for s in re.findall(r'^  io_write 1 (".*")$', manual, re.M)]
    rust_help = main.split("fn print_help() {", 1)[1].split("\nfn main()", 1)[0]
    literal = re.search(r'println!\(\s*("(?:[^"\\]|\\[\s\S])*")\s*\);', rust_help).group(1)
    expected_help = json.loads(re.sub(r"\\\n[ \t]*", "", literal).replace(r"\x20", " ")) + "\n"
    expected_spec = (repo / "crates/ultra-cli/src/spec.rs").read_text().split('r#"', 1)[1].split('"#;', 1)[0]
    assert help_text == expected_help
    assert spec_text == expected_spec
    for name, value in (("help", help_text), ("spec", spec_text)):
        assert (repo / f"tests/native_cli/fixtures/{name}.txt").read_bytes() == value.encode()
    repl = main.split("enum LiveCmd {", 1)[1].split("\n}", 1)[0]
    variants = set(re.findall(r"^    ([A-Z][A-Za-z]+)(?:\s*\{|,)", repl, re.M))
    snake = {re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower() for name in variants}
    assert snake == set(audit["repl"]["commands"]), (snake, audit["repl"])

    inventory = audit["coverage_keyword_guard"]
    parser = (repo / "crates/ultra-ir/src/parser.rs").read_text()
    top = parser.split('match if is_assign { "" } else { first } {', 1)[1].split("_ => match &mut section", 1)[0]
    rust_top = set(re.findall(r'"([a-z_]+)"(?=\s*(?:\||=>))', top))
    assert rust_top == set(inventory["rust_top_level"]), rust_top
    state_items = parser.split("fn parse_state_item(", 1)[1].split("\nfn split_binding", 1)[0]
    assert set(re.findall(r'\["([a-z]+)"', state_items)) <= set(inventory["model_spec_keywords"])
    checker = (repo / "lib/std/checker.ultra").read_text()
    declarations = checker.split("io __chk_is_state_decl", 1)[1].split("io __chk_maybe_top_kw", 1)[0]
    native_top = set(re.findall(r'__chk_tok_eq ch 0 "([a-z_]+)"', declarations))
    classified = set(inventory["model_spec_keywords"]) | set(inventory["allowed_top_level"])
    assert rust_top | native_top <= classified, (rust_top | native_top) - classified
    native = (repo / "lib/cli/native.ultra").read_text()
    root_dispatch = native.split("io native_cli_main", 1)[1]
    native_commands = set(re.findall(r'native_cli_arg_is 0 "([a-z-]+)"', root_dispatch)) - {"--help", "-h"}
    assert native_commands == {row["name"] for row in audit["commands"] if row["wired"]} | set(audit["native_only_commands"])
    host = (repo / "lib/cli/host.ultra").read_text()
    test_run = (repo / "lib/cli/test_run.ultra").read_text()
    bench = (repo / "lib/cli/bench.ultra").read_text()
    assert "target = native_image_target" in host
    assert "native_host_emit u target" in native and "native_host_emit u target" in test_run
    assert "cmd.target = native_host_build_target cmd.target" in native
    assert "ultra_emit_native_arm64_os u 0" not in native + test_run
    assert "macos-arm64" not in bench and "native_target_name target" in bench
    for forbidden in ("proc_exec", "file_read", "path_stat", "env_get"):
        assert forbidden not in host, ("host metadata must not guess filesystem/env or spawn", forbidden)
    native_parse = native.split("io native_cli_parse (", 1)[1].split("\nio ", 1)[0]
    native_flags = set(re.findall(r'native_cli_arg_is i "([a-z-]+)"', native_parse))
    native_frontend = (repo / "lib/cli/test_cmd.ultra").read_text()
    native_flags.update(re.findall(r'"(--[a-z-]*=?|-[a-z])"', native_frontend))
    assert native_flags == {flag for flags in audit["native_public_flags"].values() for flag in flags}
    ledger = (repo / "lib/cli/model_coverage.ultra").read_text()
    raw_heads = set(re.findall(r'__chk_tok_eq tokens 0 "([a-z]+)"', ledger))
    assert raw_heads == set(inventory["always_checked_declaration_heads"])
    assert "unit.raw_source" in ledger and "file_read" not in ledger
    assert "unit.merged_line_start + raw_line - 1" in ledger
    assert "expected != actual" in ledger and "graph.model_line_kind" in ledger
    assert "unaccounted" in ledger
    coverage = native.split("io native_cli_require_model_coverage", 1)[1].split("\nio ", 1)[0]
    assert "native_model_coverage loader graph" in coverage
    for kind in range(1, 8):
        assert f"__chk_mark_model_line ch {kind}" in checker
    assert "checker_parse (bytes_ptr merged) (bytes_len merged)" in native
    return {"commands": sorted(actual_commands), "flags": sorted(actual_flags),
            "repl_commands": sorted(snake), "model_spec_guard_keywords": inventory["model_spec_keywords"],
            "source_pins_verified": True, "complete_cli_parity_claimed": False}
