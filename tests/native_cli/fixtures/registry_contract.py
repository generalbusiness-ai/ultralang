"""Executable combined-registry invariants; native consumers prove runtime behavior."""
import hashlib
from pathlib import Path
import re
import struct
import subprocess


def function_body(source, declaration):
    body = source.split(declaration, 1)[1]
    return body.split("\nio ", 1)[0]


def static_c_payload(source):
    return source.split('const STATIC_RT_C: &str = r#"', 1)[1].split('"#;', 1)[0]


def verify_combined_registry(repo):
    repo = Path(repo)
    rust = (repo / "crates/ultra-jit/src/io_jit.rs").read_text()
    table = rust.split("pub fn builtin_net_ext_entries()", 1)[1].split("\n}\n", 1)[0]
    declared = int(re.search(r";\s*(\d+)\s*\]", table)[1])
    names = re.findall(r'\(\s*"([a-z0-9_]+)"\s*,', table)
    required = {"tcp_read", "tcp_write", "tcp_close", "net_set_nonblock", "net_poll_new", "net_poll_add",
                "net_poll_wait", "net_poll_close", "fd_open", "mem_sha256_blocks", "file_write_new", "proc_execv",
                "temp_artifact_new", "temp_artifact_seal", "temp_artifact_dispose"}
    assert len(names) == declared and len(set(names)) == declared and required <= set(names), (declared, names)
    typecheck = (repo / "crates/ultra-check/src/typecheck.rs").read_text()
    assert re.search(r'"file_write_new"\s*=>\s*Some\(5\)', typecheck)
    assert re.search(r'"proc_execv"\s*=>\s*Some\(3\)', typecheck)
    ir = (repo / "lib/compiler/ir.ultra").read_text()
    assert '"file_write_new" 14) != 0; return (5 << 8) | 112;' in ir
    assert '"proc_execv" 10) != 0; return (3 << 8) | 113;' in ir
    assert re.search(r"if a == 112\s+regs\[base \+ dst\] = -4\s+elif a == 113\s+regs\[base \+ dst\] = -95", ir)
    arm = (repo / "lib/compiler/arm64.ultra").read_text()
    dispatcher = function_body(arm, "io __na_emit_builtin (")
    assert "if bid == 112; __na_emit_bl na (-95); return 1; end" in dispatcher
    assert re.search(r"if bid == 113[\s\S]*?__na_emit_bl na \(-96\)", dispatcher)
    assert "if bid >= 114 && bid <= 116" in dispatcher
    assert "__na_emit_bl na (17 - bid)" in dispatcher
    for name, arity, bid in (("temp_artifact_new", 4, 114), ("temp_artifact_seal", 3, 115), ("temp_artifact_dispose", 2, 116)):
        assert re.search(r'"' + name + r'"\s*=>\s*Some\(' + str(arity) + r'\)', typecheck)
        assert f'"{name}" {len(name)}) != 0; return ({arity} << 8) | {bid};' in ir
    # TempArtifact dispatch uses 17-bid, not a literal __na_emit_bl index.
    literal_slots = list(map(int, re.findall(r"__na_emit_bl na \(-([0-9]+)\)", dispatcher)))
    maximum_slot = max(literal_slots + [bid - 17 for bid in range(114, 117)])
    assert maximum_slot == 102
    assert "if bid == 117; __na_emit_bl na (-100); return 1; end" in dispatcher
    assert "if bid == 118; __na_emit_bl na (-101); return 1; end" in dispatcher
    assert "if bid == 119; __na_emit_bl na (-102); return 1; end" in dispatcher
    assert "__u_emit c 45 dst 117 2" in ir
    assert '"thread_join" 11) != 0; return (1 << 8) | 118;' in ir
    assert '"cpu_count" 9) != 0; return 119;' in ir
    capacities = {}
    for name in ("arm64", "win_arm64", "x86_64", "macos_x86_64", "riscv64"):
        source = (repo / f"lib/compiler/{name}.ultra").read_text()
        allocation = list(map(int, re.findall(r"\.rt_offs = vec_new ([0-9]+)", source)))
        initialization = list(map(int, re.findall(r"for i in 0\.\.([0-9]+)\s*(?:;\s*)?\n?\s*vec_push rto 0", source)))
        assert allocation and initialization and min(allocation + initialization) > maximum_slot, (name, allocation, initialization)
        assert set(allocation + initialization) == {104}, (name, allocation, initialization)
        capacities[name] = {"allocated": allocation, "initialized": initialization}
    wasm = (repo / "lib/compiler/wasm.ultra").read_text()
    wasm_dispatch = function_body(wasm, "io __nw_builtin_rt (")
    wasm_maximum = max(map(int, re.findall(r"return ([0-9]+)", wasm_dispatch)))
    wasm_capacity = tuple(map(int, re.search(r"used = vec_new ([0-9]+)\s+rtf = vec_new ([0-9]+)", wasm).groups()))
    assert min(wasm_capacity) > wasm_maximum, (wasm_maximum, wasm_capacity)
    current_aot = (repo / "crates/ultra-jit/src/aot.rs").read_text()
    baseline_aot = subprocess.check_output(["git", "-C", str(repo), "show", "2fa7e4c:crates/ultra-jit/src/aot.rs"], text=True)
    assert static_c_payload(current_aot) == static_c_payload(baseline_aot), "STATIC_RT_C changed"
    assembly = (repo / "lib/compiler/native_execv_macos_arm64.S").read_bytes()
    generated = (repo / "lib/compiler/native_execv.ultra").read_text()
    fingerprint = 0xCBF29CE484222325
    for byte in assembly:
        fingerprint = ((fingerprint ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    assert f"Source FNV1a64 (drift check, not authentication): {fingerprint:016x}" in generated
    words = re.search(r"const _EXECV_WORDS = \[([\s\S]*?)\]", generated)[1]
    code = b"".join(struct.pack("<I", int(word)) for word in re.findall(r"[0-9]+", words))
    assert len(code) == 680
    return {"rust_entries": declared, "rust_entry_names": names, "native_maximum_slot": maximum_slot,
            "native_capacities": capacities, "wasm_maximum_slot": wasm_maximum, "wasm_capacities": wasm_capacity,
            "static_rt_c_unchanged": True, "execv_source_drift_fingerprint_verified": True,
            "execv_table_bytes": len(code), "execv_table_sha256": hashlib.sha256(code).hexdigest(),
            "assembler_or_Rust_invoked_by_this_check": False}
