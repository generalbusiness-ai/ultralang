use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const WASM_STD_SRC: &str = include_str!("../../../lib/binfmt/wasm.ultra");
const ELF_STD_SRC: &str = include_str!("../../../lib/binfmt/elf.ultra");
const X86_64_STD_SRC: &str = include_str!("../../../lib/binfmt/x86_64.ultra");

const EXPECTED_MEM_MSG: &str = "hello from pure-ultralang wasm!";

fn parse_emission_line(line: &str, prefix: &str) -> (usize, u64) {
    let rest = line
        .strip_prefix(prefix)
        .unwrap_or_else(|| panic!("expected prefix `{prefix}` in `{line}`"));
    let (sz_s, ns_s) = rest.split_once(':').expect("size:ns separator");
    (
        sz_s.parse::<usize>().expect("parse wasm size"),
        ns_s.parse::<u64>().expect("parse emission ns"),
    )
}

#[test]
fn std_wasm_zero_cc_emit_and_live_bun_webassembly_e2e() {
    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    let driver_exe = tmp_dir.join(format!("ultra_wasm_driver_{pid}"));
    let add_mul_wasm = tmp_dir.join(format!("ultra_wasm_add_mul_{pid}.wasm"));
    let fib_wasm = tmp_dir.join(format!("ultra_wasm_fib_{pid}.wasm"));
    let mem_wasm = tmp_dir.join(format!("ultra_wasm_mem_{pid}.wasm"));

    let add_mul_path = add_mul_wasm.to_str().expect("utf8 add_mul path");
    let fib_path = fib_wasm.to_str().expect("utf8 fib path");
    let mem_path = mem_wasm.to_str().expect("utf8 mem path");
    let add_mul_path_len = add_mul_path.len();
    let fib_path_len = fib_path.len();
    let mem_path_len = mem_path.len();
    let msg_len = EXPECTED_MEM_MSG.len();

    let driver_src = format!(
        r#"{WASM_STD_SRC}

io emit_report (label_ptr, label_len, sz, ns)
  out = bytes_new 128
  bytes_push out label_ptr label_len
  bytes_push_u8 out ':'
  bytes_push_i64 out sz
  bytes_push_u8 out ':'
  bytes_push_i64 out ns
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0

io emit_add_mul_wasm (out_path, out_path_len)
  t0 = clock_ns
  m = wasm_mod_new
  params = bytes_new 4
  bytes_push_u8 params (WASM_I64)
  bytes_push_u8 params (WASM_I64)
  results = bytes_new 4
  bytes_push_u8 results (WASM_I64)
  ti = wasm_mod_add_type m params results

  body = bytes_new 32
  wasm_local_get body 0
  wasm_i64_const body 3
  wasm_i64_mul body
  wasm_local_get body 1
  wasm_i64_add body
  fi = wasm_mod_add_func m ti 0 body
  wasm_mod_add_export m "add_mul" 7 (WASM_EXPORT_FUNC) fi

  out = bytes_new 128
  sz = wasm_mod_finish m out
  t1 = clock_ns

  if (wasm_validate_basic (bytes_ptr out) sz) != 1
    return -2
  end
  if (file_write out_path out_path_len (bytes_ptr out) sz) != 0
    return -1
  end
  emit_report "add_mul" 7 sz (t1 - t0)
  return sz

io emit_fib_wasm (out_path, out_path_len)
  t0 = clock_ns
  m = wasm_mod_new
  params = bytes_new 4
  bytes_push_u8 params (WASM_I64)
  results = bytes_new 4
  bytes_push_u8 results (WASM_I64)
  ti = wasm_mod_add_type m params results

  locals = bytes_new 4
  bytes_push_u8 locals (WASM_I64)
  bytes_push_u8 locals (WASM_I64)
  bytes_push_u8 locals (WASM_I64)

  body = bytes_new 128
  wasm_i64_const body 0
  wasm_local_set body 1
  wasm_i64_const body 1
  wasm_local_set body 2
  wasm_block body (WASM_VOID)
  wasm_loop body (WASM_VOID)
  wasm_local_get body 0
  wasm_i64_const body 0
  wasm_i64_le_s body
  wasm_br_if body 1
  wasm_local_get body 1
  wasm_local_get body 2
  wasm_i64_add body
  wasm_local_set body 3
  wasm_local_get body 2
  wasm_local_set body 1
  wasm_local_get body 3
  wasm_local_set body 2
  wasm_local_get body 0
  wasm_i64_const body 1
  wasm_i64_sub body
  wasm_local_set body 0
  wasm_br body 0
  wasm_end body
  wasm_end body
  wasm_local_get body 1

  fi = wasm_mod_add_func m ti locals body
  wasm_mod_add_export m "fib" 3 (WASM_EXPORT_FUNC) fi

  out = bytes_new 256
  sz = wasm_mod_finish m out
  t1 = clock_ns

  if (wasm_validate_basic (bytes_ptr out) sz) != 1
    return -2
  end
  if (file_write out_path out_path_len (bytes_ptr out) sz) != 0
    return -1
  end
  emit_report "fib" 3 sz (t1 - t0)
  return sz

io emit_mem_wasm (out_path, out_path_len)
  t0 = clock_ns
  m = wasm_mod_new
  wasm_mod_set_memory m 1 4
  wasm_mod_export_memory m
  wasm_mod_add_data m 0 "{EXPECTED_MEM_MSG}" {msg_len}

  params = bytes_new 4
  bytes_push_u8 params (WASM_I32)
  bytes_push_u8 params (WASM_I32)
  results = bytes_new 4
  bytes_push_u8 results (WASM_I64)
  ti = wasm_mod_add_type m params results

  # local 0 = ptr (i32), local 1 = len (i32), local 2 = acc (i64), local 3 = i (i32)
  locals = bytes_new 4
  bytes_push_u8 locals (WASM_I64)
  bytes_push_u8 locals (WASM_I32)

  body = bytes_new 128
  wasm_block body (WASM_VOID)
  wasm_loop body (WASM_VOID)
  wasm_local_get body 3
  wasm_local_get body 1
  wasm_i32_lt_s body
  wasm_i32_const body 0
  wasm_i32_eq body
  wasm_br_if body 1
  wasm_local_get body 2
  wasm_local_get body 0
  wasm_local_get body 3
  wasm_i32_add body
  wasm_i64_load8_u body 0 0
  wasm_i64_add body
  wasm_local_set body 2
  wasm_local_get body 3
  wasm_i32_const body 1
  wasm_i32_add body
  wasm_local_set body 3
  wasm_br body 0
  wasm_end body
  wasm_end body
  wasm_local_get body 2

  fi = wasm_mod_add_func m ti locals body
  wasm_mod_add_export m "sum_bytes" 9 (WASM_EXPORT_FUNC) fi

  out = bytes_new 256
  sz = wasm_mod_finish m out
  t1 = clock_ns

  if (wasm_validate_basic (bytes_ptr out) sz) != 1
    return -2
  end
  if (file_write out_path out_path_len (bytes_ptr out) sz) != 0
    return -1
  end
  emit_report "mem" 3 sz (t1 - t0)
  return sz

io main ()
  s1 = emit_add_mul_wasm "{add_mul_path}" {add_mul_path_len}
  if s1 <= 0
    return 1
  end
  s2 = emit_fib_wasm "{fib_path}" {fib_path_len}
  if s2 <= 0
    return 2
  end
  s3 = emit_mem_wasm "{mem_path}" {mem_path_len}
  if s3 <= 0
    return 3
  end
  return 0
"#
    );

    let module = ultra_ir::parse_module(&driver_src).expect("parse std/wasm e2e driver");
    assert!(
        module.externs.is_empty(),
        "std/wasm must remain 100% pure UltraLang (ext:0)"
    );
    let checked = ultra_check::check_module(module).expect("check std/wasm e2e driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build std/wasm driver AOT");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run std/wasm driver");
    let _ = std::fs::remove_file(&driver_exe);
    assert!(
        run.status.success(),
        "std/wasm driver failed (status={:?}): {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr)
    );

    let report = String::from_utf8(run.stdout).expect("utf8 driver stdout");
    let lines: Vec<&str> = report.lines().collect();
    assert_eq!(lines.len(), 3, "expected 3 emission lines, got: {report}");

    let (add_mul_sz, add_mul_ns) = parse_emission_line(lines[0], "add_mul:");
    let (fib_sz, fib_ns) = parse_emission_line(lines[1], "fib:");
    let (mem_sz, mem_ns) = parse_emission_line(lines[2], "mem:");

    eprintln!(
        "[std/wasm e2e] add_mul={}B ({:.2}us), fib={}B ({:.2}us), mem={}B ({:.2}us)",
        add_mul_sz,
        add_mul_ns as f64 / 1000.0,
        fib_sz,
        fib_ns as f64 / 1000.0,
        mem_sz,
        mem_ns as f64 / 1000.0,
    );

    // Compact .wasm sizes and sub-millisecond pure-UltraLang emission.
    assert!(
        add_mul_sz <= 64,
        "add_mul.wasm should be ~50B, got {add_mul_sz}B"
    );
    assert!(fib_sz <= 128, "fib.wasm should be compact, got {fib_sz}B");
    assert!(mem_sz <= 192, "mem.wasm should be compact, got {mem_sz}B");
    assert!(
        add_mul_ns < 1_000_000 && fib_ns < 1_000_000 && mem_ns < 1_000_000,
        "expected sub-ms wasm emission, got add_mul={add_mul_ns}ns fib={fib_ns}ns mem={mem_ns}ns"
    );

    // Verify exact byte counts on disk and `\0asm\x01\0\0\0` magic header.
    for (label, path, expected_sz) in [
        ("add_mul", &add_mul_wasm, add_mul_sz),
        ("fib", &fib_wasm, fib_sz),
        ("mem", &mem_wasm, mem_sz),
    ] {
        let bytes = std::fs::read(path).expect("read emitted wasm");
        assert_eq!(bytes.len(), expected_sz, "{label}: file size mismatch");
        assert_eq!(
            &bytes[0..8],
            b"\x00asm\x01\x00\x00\x00",
            "{label}: invalid WASM header"
        );
    }

    // LIVE WebAssembly execution inside `bun -e` via `WebAssembly.validate` + `WebAssembly.instantiate`!
    let expected_sum: i64 = EXPECTED_MEM_MSG.bytes().map(i64::from).sum();
    let bun_script = r#"
import { readFileSync } from "node:fs";

const [addPath, fibPath, memPath, expectedMsg, expectedSumStr] = process.argv.slice(1);
const expectedSum = BigInt(expectedSumStr);

function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(`${label}: expected ${expected}, got ${actual}`);
  }
}

// 1. add_mul(a, b) -> a * 3 + b
const addBytes = readFileSync(addPath);
assertEq(WebAssembly.validate(addBytes), true, "add_mul WebAssembly.validate");
const { instance: addInst } = await WebAssembly.instantiate(addBytes);
const { add_mul } = addInst.exports;
assertEq(add_mul(0n, 0n), 0n, "add_mul(0, 0)");
assertEq(add_mul(7n, 5n), 26n, "add_mul(7, 5)");
assertEq(add_mul(-10n, 4n), -26n, "add_mul(-10, 4)");
assertEq(add_mul(1000000000000n, 42n), 3000000000042n, "add_mul(1e12, 42)");

// 2. fib(n) -> i64 BigInt
const fibBytes = readFileSync(fibPath);
assertEq(WebAssembly.validate(fibBytes), true, "fib WebAssembly.validate");
const { instance: fibInst } = await WebAssembly.instantiate(fibBytes);
const { fib } = fibInst.exports;
assertEq(fib(0n), 0n, "fib(0)");
assertEq(fib(1n), 1n, "fib(1)");
assertEq(fib(10n), 55n, "fib(10)");
assertEq(fib(20n), 6765n, "fib(20)");
assertEq(fib(40n), 102334155n, "fib(40)");
assertEq(fib(50n), 12586269025n, "fib(50)");

// 3. Linear memory DATA segment + sum_bytes(ptr, len) -> i64
const memBytes = readFileSync(memPath);
assertEq(WebAssembly.validate(memBytes), true, "mem WebAssembly.validate");
const { instance: memInst } = await WebAssembly.instantiate(memBytes);
const { memory, sum_bytes } = memInst.exports;
const slice = new Uint8Array(memory.buffer, 0, expectedMsg.length);
const decoded = new TextDecoder("utf-8").decode(slice);
assertEq(decoded, expectedMsg, "linear memory DATA string");
const total = sum_bytes(0, expectedMsg.length);
assertEq(total, expectedSum, "sum_bytes full message");
assertEq(sum_bytes(0, 5), 532n, "sum_bytes('hello')");
assertEq(sum_bytes(0, 0), 0n, "sum_bytes empty");

console.log(
  `BUN_WASM_OK add_mul(7,5)=${add_mul(7n, 5n)} fib(40)=${fib(40n)} fib(50)=${fib(50n)} mem="${decoded}" sum_bytes=${total}`
);
"#;

    let bun_out = Command::new("bun")
        .arg("-e")
        .arg(bun_script)
        .arg(add_mul_path)
        .arg(fib_path)
        .arg(mem_path)
        .arg(EXPECTED_MEM_MSG)
        .arg(expected_sum.to_string())
        .output()
        .expect("execute bun WebAssembly.instantiate");

    let _ = std::fs::remove_file(&add_mul_wasm);
    let _ = std::fs::remove_file(&fib_wasm);
    let _ = std::fs::remove_file(&mem_wasm);

    assert!(
        bun_out.status.success(),
        "bun WebAssembly execution failed (status={:?}):\nstdout: {}\nstderr: {}",
        bun_out.status.code(),
        String::from_utf8_lossy(&bun_out.stdout),
        String::from_utf8_lossy(&bun_out.stderr)
    );

    let bun_stdout = String::from_utf8(bun_out.stdout).expect("utf8 bun stdout");
    eprintln!("[bun live wasm] {}", bun_stdout.trim());
    assert!(
        bun_stdout.contains("BUN_WASM_OK")
            && bun_stdout.contains("fib(40)=102334155")
            && bun_stdout.contains(EXPECTED_MEM_MSG)
            && bun_stdout.contains(&format!("sum_bytes={expected_sum}")),
        "unexpected bun live output: {bun_stdout}"
    );
}

#[test]
fn std_wasm_coexists_with_arm64_x86_64_macho_and_elf_without_symbol_collisions() {
    // Strip `use binfmt/arm64` from std/elf because binfmt/macho already imports std/arm64.
    let elf_body: String = ELF_STD_SRC
        .lines()
        .filter(|line| line.trim() != "use binfmt/arm64")
        .collect::<Vec<_>>()
        .join("\n");
    let combined = format!(
        "use binfmt/macho\n{elf_body}\n{X86_64_STD_SRC}\n{WASM_STD_SRC}\nio main ()\n  return (WASM_I64) + (x64_elf_code_offset) + (elf_code_offset)\n"
    );
    let module = ultra_ir::parse_module(&combined).expect(
        "std/arm64 + std/macho + std/elf + std/x86_64 + std/wasm must parse with zero collisions",
    );
    assert!(
        module.externs.is_empty(),
        "combined 4-target pure-UltraLang stdlib must remain ext:0"
    );
    ultra_check::check_module(module).expect(
        "combined std/arm64 + std/macho + std/elf + std/x86_64 + std/wasm must typecheck cleanly",
    );
}
