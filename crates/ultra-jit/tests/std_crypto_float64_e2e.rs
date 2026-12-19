use std::path::PathBuf;
use std::process::Command;
use ultra_ir::{IoDef, IoExpr, IoStmt, Module};
use ultra_jit::UltraJit;
use ultra_jit::aot::build_aot_executable;

const CRYPTO_LIB_SRC: &str = include_str!("../../../std/crypto/lib.ultra");
const CRYPTO_HMAC_SRC: &str = include_str!("../../../std/crypto/hmac.ultra");
const CRYPTO_MD5_SRC: &str = include_str!("../../../std/crypto/md5.ultra");
const CRYPTO_SHA1_SRC: &str = include_str!("../../../std/crypto/sha1.ultra");
const CRYPTO_SHA256_SRC: &str = include_str!("../../../std/crypto/sha256.ultra");
const CRYPTO_SHA512_SRC: &str = include_str!("../../../std/crypto/sha512.ultra");
const ENCODING_LIB_SRC: &str = include_str!("../../../std/encoding/lib.ultra");
const ENCODING_HEX_SRC: &str = include_str!("../../../std/encoding/hex.ultra");
const ENCODING_B64_SRC: &str = include_str!("../../../std/encoding/base64.ultra");
const FLOAT64_SRC: &str = include_str!("../../../std/float64.ultra");

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn promote_tests_to_main(mut module: Module) -> (Module, Vec<String>) {
    let tests = std::mem::take(&mut module.tests);
    let mut main_body = Vec::new();
    let mut ran_names = Vec::new();

    for mut t in tests {
        let orig_name = t.name.clone();
        let fn_name = format!("__e2e_inline_test_{orig_name}");
        t.name = fn_name.clone();
        module.ios.push(t);
        main_body.push(IoStmt::Expr(IoExpr::IoCall {
            func: fn_name,
            args: Vec::new(),
        }));
        ran_names.push(orig_name);
    }

    module.ios.retain(|io| io.name != "main");
    module.ios.push(IoDef {
        name: "main".to_string(),
        params: Vec::new(),
        param_structs: Vec::new(),
        param_arrays: Vec::new(),
        body: main_body,
    });
    (module, ran_names)
}

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_crypto_f64_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

#[test]
fn std_crypto_and_float64_purity_and_zero_collision_composition() {
    // 1. Verify all std/crypto/* and std/float64 are 100% pure UltraLang (`ext:0`, zero C builtins).
    for (name, src) in [
        ("std/crypto/hmac", CRYPTO_HMAC_SRC),
        ("std/crypto/md5", CRYPTO_MD5_SRC),
        ("std/crypto/sha1", CRYPTO_SHA1_SRC),
        ("std/crypto/sha256", CRYPTO_SHA256_SRC),
        ("std/crypto/sha512", CRYPTO_SHA512_SRC),
        ("std/encoding/lib", ENCODING_LIB_SRC),
        ("std/encoding/hex", ENCODING_HEX_SRC),
        ("std/encoding/base64", ENCODING_B64_SRC),
    ] {
        assert!(
            !src.contains("mem_sha256"),
            "{name} must remain pure UltraLang without calling mem_sha256"
        );
    }

    let crypto_total_tests = [
        CRYPTO_LIB_SRC,
        CRYPTO_HMAC_SRC,
        CRYPTO_MD5_SRC,
        CRYPTO_SHA1_SRC,
        CRYPTO_SHA256_SRC,
        CRYPTO_SHA512_SRC,
    ]
    .iter()
    .map(|s| {
        s.lines()
            .filter(|l| l.trim_start().starts_with("test "))
            .count()
    })
    .sum::<usize>();
    assert!(
        crypto_total_tests >= 12,
        "std/crypto/* must contain >= 12 inline tests (found {crypto_total_tests})"
    );

    let encoding_total_tests = [ENCODING_LIB_SRC, ENCODING_HEX_SRC, ENCODING_B64_SRC]
        .iter()
        .map(|s| {
            s.lines()
                .filter(|l| l.trim_start().starts_with("test "))
                .count()
        })
        .sum::<usize>();
    assert!(
        encoding_total_tests >= 7,
        "std/encoding/* must contain >= 7 inline tests (found {encoding_total_tests})"
    );

    let f64_mod = ultra_ir::parse_module(FLOAT64_SRC).expect("parse std/float64.ultra");
    assert!(f64_mod.externs.is_empty(), "std/float64 must be ext:0");
    assert!(
        f64_mod.tests.len() >= 8,
        "std/float64.ultra must contain >= 8 inline tests (found {})",
        f64_mod.tests.len()
    );
    ultra_check::check_module(f64_mod).expect("check std/float64.ultra");

    // 2. Verify zero-collision simultaneous composition with `std/crypto`, `std/encoding`,
    //    `std/base64`, `std/blake3`, `std/macho`, and `std/float64` in the same module!
    let composed_src = r#"use std/crypto
use std/encoding
use std/base64
use std/blake3
use std/macho
use std/float64

io main ()
  m = md5_hex "abc" 3
  s1 = sha1_hex "abc" 3
  s224 = sha224_hex "abc" 3
  s256 = crypto_sha256_hex "abc" 3
  s256_macho = sha256_hex "abc" 3
  s384 = sha384_hex "abc" 3
  s512 = sha512_hex "abc" 3
  b3 = blake3_hex "abc" 3
  f = f64_sqrt (f64_from_i64 4)
  raw = bytes_new 4; bytes_push raw "abc" 3
  hx = hex_encode raw
  b64_a = b64_encode raw
  b64_b = base64_encode raw
  b64u = b64url_encode raw
  hm = hmac_sha256_hex raw raw
  if (str_eq (bytes_ptr s256) (bytes_len s256) (bytes_ptr s256_macho) (bytes_len s256_macho)) == 0
    exit 1
  end
  if (bytes_len m) != 32 || (bytes_len s1) != 40 || (bytes_len s224) != 56 || (bytes_len s384) != 96 || (bytes_len s512) != 128 || (bytes_len b3) != 64 || (bytes_len hm) != 64
    exit 2
  end
  if (ct_eq b64_a b64_b) == 0 || (bytes_len hx) != 6 || (bytes_len b64u) != 4
    exit 4
  end
  if (f64_to_i64 f) != 2
    exit 3
  end
  exit 0
"#;
    let parsed = ultra_ir::parse_module(composed_src).expect("parse zero-collision composed module");
    assert!(parsed.externs.is_empty(), "composed module must be ext:0");
    ultra_check::check_module(parsed).expect("check zero-collision composed module");
}

#[test]
fn std_crypto_differential_vs_python_hashlib() {
    let work_dir = unique_tmp("crypto");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let helper_exe = work_dir.join("ultra_crypto_cli");

    let driver_src = r#"use std/crypto

io main ()
  argc = arg_count
  if argc < 2
    exit 1
  end
  alg_p = arg_ptr 0
  alg_l = arg_len 0
  in_p = arg_ptr 1
  in_l = arg_len 1

  fb = file_read in_p in_l
  if fb == 0
    exit 2
  end
  dp = bytes_ptr fb
  dl = bytes_len fb

  out = bytes_new 140
  if (str_eq alg_p alg_l "md5") != 0
    h = md5_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  elif (str_eq alg_p alg_l "sha1") != 0
    h = sha1_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  elif (str_eq alg_p alg_l "sha224") != 0
    h = sha224_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  elif (str_eq alg_p alg_l "sha256") != 0
    h = crypto_sha256_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  elif (str_eq alg_p alg_l "sha384") != 0
    h = sha384_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  elif (str_eq alg_p alg_l "sha512") != 0
    h = sha512_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  elif (str_eq alg_p alg_l "sha512_224") != 0
    h = sha512_224_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  elif (str_eq alg_p alg_l "sha512_256") != 0
    h = sha512_256_hex dp dl
    bytes_push out (bytes_ptr h) (bytes_len h)
  else
    exit 3
  end
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  exit 0
"#;

    let parsed = ultra_ir::parse_module(driver_src).expect("parse crypto AOT driver");
    assert!(parsed.externs.is_empty());
    let checked = ultra_check::check_module(parsed).expect("check crypto AOT driver");
    build_aot_executable(&checked, &[], &helper_exe).expect("build crypto AOT driver");

    let py_script = r#"
import hashlib, os, subprocess, sys, tempfile

exe = sys.argv[1]
work = sys.argv[2]

algos = ["md5", "sha1", "sha224", "sha256", "sha384", "sha512", "sha512_224", "sha512_256"]
lengths = [0, 1, 3, 55, 56, 63, 64, 65, 111, 112, 119, 120, 127, 128, 129, 1000, 4096]

def make_payload(n):
    if n == 3:
        return b"abc"
    return bytes((i * 73 + 19) & 0xFF for i in range(n))

cases = 0
for n in lengths:
    data = make_payload(n)
    p = os.path.join(work, f"payload_{n}.bin")
    with open(p, "wb") as f:
        f.write(data)
    for alg in algos:
        exp = hashlib.new(alg, data).hexdigest()
        r = subprocess.run([exe, alg, p], capture_output=True, text=True, check=True)
        got = r.stdout.strip()
        assert got == exp, f"MISMATCH alg={alg} len={n}: got={got} exp={exp}"
        cases += 1

print(f"CRYPTO_DIFF_OK:{cases}")
"#;

    let out = Command::new("python3")
        .arg("-c")
        .arg(py_script)
        .arg(&helper_exe)
        .arg(&work_dir)
        .output()
        .expect("run python3 crypto differential verifier");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let _ = std::fs::remove_dir_all(&work_dir);
    assert!(
        out.status.success(),
        "std/crypto differential vs hashlib failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("CRYPTO_DIFF_OK:136"),
        "expected 136 differential cases (17 lengths x 8 algorithms), got:\n{stdout}"
    );
}

#[test]
fn std_float64_differential_vs_python_ieee754() {
    let work_dir = unique_tmp("float64");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let helper_exe = work_dir.join("ultra_f64_cli");

    let driver_src = r#"use std/float64
use std/parse

io _parse_bits64 (p, n) -> i64
  acc = 0
  for i in 0..n
    c = ptr_read_u8 p i
    d = 0
    if c >= '0' && c <= '9'
      d = c - '0'
    elif c >= 'a' && c <= 'f'
      d = (c - 'a') + 10
    elif c >= 'A' && c <= 'F'
      d = (c - 'A') + 10
    end
    acc = (acc << 4) | d
  end
  acc

io _print_hex_u64 (v)
  out = bytes_new 24
  hex = "0123456789abcdef"
  i = 60
  while i >= 0
    bytes_push_u8 out (ptr_read_u8 hex ((v >> i) & 15))
    i -= 4
  end
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  0

io main ()
  argc = arg_count
  if argc < 2
    exit 1
  end
  op_p = arg_ptr 0
  op_l = arg_len 0

  if (str_eq op_p op_l "parse") != 0
    v = f64_parse (arg_ptr 1) (arg_len 1)
    _print_hex_u64 v
    exit 0
  end
  if (str_eq op_p op_l "from_i64") != 0
    s = arg_ptr 1
    sl = arg_len 1
    neg = 0
    off = 0
    if sl > 0 && (ptr_read_u8 s 0) == '-'
      neg = 1
      off = 1
    end
    u = parse_u64_strict (s + off) (sl - off)
    iv = if neg != 0 then (0 - u) else u end
    _print_hex_u64 (f64_from_i64 iv)
    exit 0
  end

  a = _parse_bits64 (arg_ptr 1) (arg_len 1)

  if (str_eq op_p op_l "to_i64") != 0
    out = bytes_new 32
    bytes_push_i64 out (f64_to_i64 a)
    bytes_push_u8 out 10
    io_write 1 (bytes_ptr out) (bytes_len out)
    exit 0
  elif (str_eq op_p op_l "fmt") != 0
    out = bytes_new 64
    f64_fmt a out
    bytes_push_u8 out 10
    io_write 1 (bytes_ptr out) (bytes_len out)
    exit 0
  elif (str_eq op_p op_l "sqrt") != 0
    _print_hex_u64 (f64_sqrt a)
    exit 0
  elif (str_eq op_p op_l "trunc") != 0
    _print_hex_u64 (f64_trunc a)
    exit 0
  elif (str_eq op_p op_l "floor") != 0
    _print_hex_u64 (f64_floor a)
    exit 0
  elif (str_eq op_p op_l "exp") != 0
    _print_hex_u64 (f64_exp a)
    exit 0
  elif (str_eq op_p op_l "log") != 0
    _print_hex_u64 (f64_log a)
    exit 0
  elif (str_eq op_p op_l "sin") != 0
    _print_hex_u64 (f64_sin a)
    exit 0
  elif (str_eq op_p op_l "cos") != 0
    _print_hex_u64 (f64_cos a)
    exit 0
  end

  if argc < 3
    exit 1
  end
  b = _parse_bits64 (arg_ptr 2) (arg_len 2)

  if (str_eq op_p op_l "add") != 0
    _print_hex_u64 (f64_add a b)
  elif (str_eq op_p op_l "sub") != 0
    _print_hex_u64 (f64_sub a b)
  elif (str_eq op_p op_l "mul") != 0
    _print_hex_u64 (f64_mul a b)
  elif (str_eq op_p op_l "div") != 0
    _print_hex_u64 (f64_div a b)
  elif (str_eq op_p op_l "mod") != 0
    _print_hex_u64 (f64_mod a b)
  elif (str_eq op_p op_l "pow") != 0
    _print_hex_u64 (f64_pow a b)
  elif (str_eq op_p op_l "cmp") != 0
    out = bytes_new 16
    bytes_push_i64 out (f64_cmp a b)
    bytes_push_u8 out 10
    io_write 1 (bytes_ptr out) (bytes_len out)
  else
    exit 4
  end
  exit 0
"#;

    let parsed = ultra_ir::parse_module(driver_src).expect("parse float64 AOT driver");
    assert!(parsed.externs.is_empty());
    let checked = ultra_check::check_module(parsed).expect("check float64 AOT driver");
    build_aot_executable(&checked, &[], &helper_exe).expect("build float64 AOT driver");

    let py_script = r#"
import math, struct, subprocess, sys

exe = sys.argv[1]

def f2hex(x):
    return f"{struct.unpack('>Q', struct.pack('>d', x))[0]:016x}"

def hex2f(h):
    return struct.unpack('>d', struct.pack('>Q', int(h, 16)))[0]

def run(*args):
    return subprocess.run([exe, *args], capture_output=True, text=True, check=True).stdout.strip()

def check_exact_bits(label, got_hex, exp_f):
    if math.isnan(exp_f):
        assert math.isnan(hex2f(got_hex)), f"{label}: expected NaN, got {got_hex}"
    else:
        exp_hex = f2hex(exp_f)
        assert got_hex == exp_hex, f"{label}: got={got_hex} ({hex2f(got_hex)!r}) exp={exp_hex} ({exp_f!r})"

cases = 0

# 1. Exact IEEE-754 bit parity for from_i64 & to_i64
for iv in [0, 1, -1, 42, -42, 1024, -65535, 10**12, -(10**12), (1 << 53) - 1, -((1 << 53) - 1)]:
    check_exact_bits(f"from_i64({iv})", run("from_i64", str(iv)), float(iv))
    cases += 1

for fv in [0.0, -0.0, 1.9, -1.9, 42.5, -123456.789, 1e12]:
    got = int(run("to_i64", f2hex(fv)))
    exp = int(math.trunc(fv))
    assert got == exp, f"to_i64({fv}): got={got} exp={exp}"
    cases += 1

# 2. Exact IEEE-754 bit parity for add, sub, mul, div, cmp (including NaN, +/-Inf, -0.0)
vals = [0.0, -0.0, 1.0, -1.0, 0.5, 0.1, 0.2, 3.141592653589793, -1234.5678, 1e100, 1e-100, float('inf'), float('-inf'), float('nan')]
pairs = [
    (0.0, 0.0), (0.0, -0.0), (-0.0, -0.0),
    (1.0, 2.0), (0.1, 0.2), (1.5, -1.5), (3.141592653589793, 2.718281828459045),
    (1e100, 1e100), (1e100, 1e-100), (-1234.5678, 9876.5432),
    (1.0, 0.0), (-1.0, 0.0), (0.0, 0.0),
    (float('inf'), 1.0), (float('inf'), float('-inf')), (float('inf'), 0.0),
    (float('nan'), 1.0), (1.0, float('nan')),
]
for a, b in pairs:
    ah, bh = f2hex(a), f2hex(b)
    check_exact_bits(f"add({a},{b})", run("add", ah, bh), a + b)
    check_exact_bits(f"sub({a},{b})", run("sub", ah, bh), a - b)
    check_exact_bits(f"mul({a},{b})", run("mul", ah, bh), a * b)
    if b == 0.0:
        if math.isnan(a) or a == 0.0:
            exp_div = float('nan')
        else:
            sgn = math.copysign(1.0, a) * math.copysign(1.0, b)
            exp_div = math.copysign(float('inf'), sgn)
    else:
        exp_div = a / b
    check_exact_bits(f"div({a},{b})", run("div", ah, bh), exp_div)
    got_cmp = int(run("cmp", ah, bh))
    exp_cmp = 2 if (math.isnan(a) or math.isnan(b)) else (-1 if a < b else (1 if a > b else 0))
    assert got_cmp == exp_cmp, f"cmp({a},{b}): got={got_cmp} exp={exp_cmp}"
    cases += 5

# 3. Exact fmod, trunc, floor
for a, b in [(7.5, 2.0), (-7.5, 2.0), (10.0, 3.0), (5.25, 0.5)]:
    check_exact_bits(f"mod({a},{b})", run("mod", f2hex(a), f2hex(b)), math.fmod(a, b))
    cases += 1

for x in [0.0, -0.0, 3.7, -3.7, 42.0, -42.0, 0.25, -0.25]:
    check_exact_bits(f"trunc({x})", run("trunc", f2hex(x)), math.copysign(float(math.trunc(x)), x))
    check_exact_bits(f"floor({x})", run("floor", f2hex(x)), float(math.floor(x)) if x != 0.0 else x)
    cases += 2

# 4. sqrt, exp, log, sin, cos, pow vs Python math.*
for x in [0.0, -0.0, 0.25, 1.0, 2.0, 3.0, 4.0, 9.0, 100.0, 1e12, -1.0, float('inf')]:
    got = hex2f(run("sqrt", f2hex(x)))
    if x < 0.0:
        assert math.isnan(got)
    elif math.isinf(x):
        assert math.isinf(got) and got > 0
    elif x == 0.0:
        assert f2hex(got) == f2hex(x)
    else:
        exp = math.sqrt(x)
        assert abs(got - exp) <= 2e-15 * max(1.0, abs(exp)), f"sqrt({x}): got={got} exp={exp}"
    cases += 1

for x in [-5.0, -1.0, 0.0, 0.5, 1.0, 2.5, 10.0]:
    got_e = hex2f(run("exp", f2hex(x)))
    exp_e = math.exp(x)
    assert abs(got_e - exp_e) <= 1e-12 * max(1.0, abs(exp_e)), f"exp({x}): {got_e} vs {exp_e}"
    got_s = hex2f(run("sin", f2hex(x)))
    exp_s = math.sin(x)
    assert abs(got_s - exp_s) <= 1e-12, f"sin({x}): {got_s} vs {exp_s}"
    got_c = hex2f(run("cos", f2hex(x)))
    exp_c = math.cos(x)
    assert abs(got_c - exp_c) <= 1e-12, f"cos({x}): {got_c} vs {exp_c}"
    cases += 3

for x in [0.01, 0.5, 1.0, 2.718281828459045, 100.0]:
    got_l = hex2f(run("log", f2hex(x)))
    exp_l = math.log(x)
    assert abs(got_l - exp_l) <= 1e-12 * max(1.0, abs(exp_l)), f"log({x}): {got_l} vs {exp_l}"
    cases += 1

for a, b in [(2.0, 10.0), (9.0, 0.5), (3.0, -2.0), (1.5, 4.0)]:
    got_p = hex2f(run("pow", f2hex(a), f2hex(b)))
    exp_p = math.pow(a, b)
    assert abs(got_p - exp_p) <= 1e-12 * max(1.0, abs(exp_p)), f"pow({a},{b}): {got_p} vs {exp_p}"
    cases += 1

# 5. Decimal parse & format roundtrip vs Python float
for s in ["0", "-0.0", "1", "-42.5", "3.14159265358979", "1.25e-10", "6.02214076e23", "-99999.12345"]:
    got_f = hex2f(run("parse", s))
    exp_f = float(s)
    if exp_f == 0.0:
        assert f2hex(got_f) == f2hex(exp_f)
    else:
        assert abs(got_f - exp_f) <= 1e-14 * abs(exp_f), f"parse({s}): {got_f} vs {exp_f}"
    fmt_s = run("fmt", f2hex(got_f))
    rt_f = float(fmt_s)
    if exp_f != 0.0:
        assert abs(rt_f - exp_f) <= 1e-13 * abs(exp_f), f"fmt_rt({s}): fmt={fmt_s!r} rt={rt_f} exp={exp_f}"
    cases += 1

print(f"FLOAT64_DIFF_OK:{cases}")
"#;

    let out = Command::new("python3")
        .arg("-c")
        .arg(py_script)
        .arg(&helper_exe)
        .output()
        .expect("run python3 float64 differential verifier");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let _ = std::fs::remove_dir_all(&work_dir);
    assert!(
        out.status.success(),
        "std/float64 differential vs Python IEEE-754 failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("FLOAT64_DIFF_OK:"),
        "expected FLOAT64_DIFF_OK, got:\n{stdout}"
    );
}

#[test]
fn std_encoding_and_hmac_inline_tests_jit_and_aot() {
    let root = repo_root();
    let targets = [
        ("std_encoding_hex", root.join("std/encoding/hex.ultra"), 3usize),
        ("std_encoding_base64", root.join("std/encoding/base64.ultra"), 3usize),
        ("std_encoding_lib", root.join("std/encoding/lib.ultra"), 1usize),
        ("std_crypto_hmac", root.join("std/crypto/hmac.ultra"), 3usize),
        ("std_crypto_lib", root.join("std/crypto/lib.ultra"), 3usize),
    ];

    let work_dir = unique_tmp("enc_hmac_inline");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let host_ultra = root.join("target").join("release").join("ultra");

    for (label, path, min_tests) in &targets {
        let (module, _) = ultra_ir::load_module_path(path)
            .unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
        assert!(
            module.externs.is_empty(),
            "{} must be 100% pure UltraLang (ext:0)",
            path.display()
        );
        assert!(
            module.tests.len() >= *min_tests,
            "{} expected >= {min_tests} inline tests (found {})",
            path.display(),
            module.tests.len()
        );

        // 1. Cranelift JIT compile verification
        let (runnable, names) = promote_tests_to_main(module);
        let checked = ultra_check::check_module(runnable)
            .unwrap_or_else(|e| panic!("check {}: {e}", path.display()));
        let mut jit = UltraJit::new().expect("init UltraJit");
        let stats = jit
            .compile_module(&checked)
            .unwrap_or_else(|e| panic!("JIT compile {}: {e}", path.display()));
        assert!(
            stats.newly_compiled_native > 0,
            "{label}: expected Cranelift JIT native compilation"
        );

        // 2. Cranelift AOT executable build & run of all inline tests
        let exe = work_dir.join(format!("{label}_aot"));
        build_aot_executable(&checked, &[], &exe)
            .unwrap_or_else(|e| panic!("build AOT {label}: {e}"));
        let out = Command::new(&exe)
            .output()
            .unwrap_or_else(|e| panic!("run AOT {label}: {e}"));
        assert!(
            out.status.success(),
            "{label} AOT inline tests ({names:?}) failed!\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );

        // 3. If host `ultra` binary is built, verify both `ultra test` (JIT) and `ultra test --aot`.
        if host_ultra.exists() {
            for mode in [&[][..], &["--aot"][..]] {
                let mut cmd = Command::new(&host_ultra);
                cmd.arg("test");
                for m in mode {
                    cmd.arg(m);
                }
                cmd.arg(path);
                let res = cmd.output().expect("run host ultra test");
                assert!(
                    res.status.success(),
                    "host `ultra test {:?} {}` failed!\nstdout:\n{}\nstderr:\n{}",
                    mode,
                    path.display(),
                    String::from_utf8_lossy(&res.stdout),
                    String::from_utf8_lossy(&res.stderr)
                );
            }
        }
    }

    let _ = std::fs::remove_dir_all(&work_dir);
}

#[test]
fn std_encoding_and_hmac_differential_vs_python() {
    let work_dir = unique_tmp("enc_hmac_diff");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let helper_exe = work_dir.join("ultra_enc_hmac_cli");

    let driver_src = r#"use std/encoding
use std/crypto
use std/parse

io _write_raw (b:bytes)
  if b != 0 && (bytes_len b) > 0
    io_write 1 (bytes_ptr b) (bytes_len b)
  end
  0

io _read_file_or_empty (p, l) -> bytes
  if l == 0 || (str_eq p l "-") != 0
    return bytes_new 0
  end
  fb = file_read p l
  if fb == 0
    exit 2
  end
  return fb

io main ()
  argc = arg_count
  if argc < 2
    exit 1
  end
  op_p = arg_ptr 0
  op_l = arg_len 0

  if (str_eq op_p op_l "hex_enc") != 0
    d = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    _write_raw (hex_encode d)
    exit 0
  elif (str_eq op_p op_l "hex_enc_upper") != 0
    d = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    _write_raw (hex_encode_upper d)
    exit 0
  elif (str_eq op_p op_l "hex_dec") != 0
    d = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    out = bytes_new 1024
    rc = hex_decode d out
    if rc != 0
      exit 10
    end
    _write_raw out
    exit 0
  elif (str_eq op_p op_l "b64_enc") != 0
    d = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    _write_raw (b64_encode d)
    exit 0
  elif (str_eq op_p op_l "b64_dec") != 0
    d = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    out = bytes_new 1024
    rc = b64_decode d out
    if rc != 0
      exit 10
    end
    _write_raw out
    exit 0
  elif (str_eq op_p op_l "b64url_enc") != 0
    d = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    _write_raw (b64url_encode d)
    exit 0
  elif (str_eq op_p op_l "b64url_dec") != 0
    d = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    out = bytes_new 1024
    rc = b64url_decode d out
    if rc != 0
      exit 10
    end
    _write_raw out
    exit 0
  elif (str_eq op_p op_l "hmac256") != 0
    k = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    m = _read_file_or_empty (arg_ptr 2) (arg_len 2)
    h = hmac_sha256_hex k m
    raw = hmac_sha256 k m
    hx_check = hex_encode raw
    if (ct_eq h hx_check) == 0
      exit 11
    end
    _write_raw h
    exit 0
  elif (str_eq op_p op_l "hmac512") != 0
    k = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    m = _read_file_or_empty (arg_ptr 2) (arg_len 2)
    h = hmac_sha512_hex k m
    raw = hmac_sha512 k m
    hx_check = hex_encode raw
    if (ct_eq h hx_check) == 0
      exit 11
    end
    _write_raw h
    exit 0
  elif (str_eq op_p op_l "hkdf256") != 0
    salt = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    ikm = _read_file_or_empty (arg_ptr 2) (arg_len 2)
    info = _read_file_or_empty (arg_ptr 3) (arg_len 3)
    out_len = parse_u64_strict (arg_ptr 4) (arg_len 4)
    okm = hkdf_sha256 salt ikm info out_len
    if okm == 0
      exit 12
    end
    _write_raw (hex_encode okm)
    exit 0
  elif (str_eq op_p op_l "ct_eq") != 0
    a = _read_file_or_empty (arg_ptr 1) (arg_len 1)
    b = _read_file_or_empty (arg_ptr 2) (arg_len 2)
    eq = ct_eq a b
    if eq != 0
      io_write 1 "1" 1
    else
      io_write 1 "0" 1
    end
    exit 0
  end
  exit 3
"#;

    let parsed = ultra_ir::parse_module(driver_src).expect("parse encoding+hmac AOT driver");
    assert!(parsed.externs.is_empty(), "driver must be ext:0");
    let checked = ultra_check::check_module(parsed).expect("check encoding+hmac AOT driver");
    build_aot_executable(&checked, &[], &helper_exe).expect("build encoding+hmac AOT driver");

    let py_script = r#"
import base64, hashlib, hmac, os, random, subprocess, sys

exe = sys.argv[1]
work = sys.argv[2]
rng = random.Random(0x554C54524173)

def write_tmp(name, data):
    p = os.path.join(work, name)
    with open(p, "wb") as f:
        f.write(data)
    return p

def run_bytes(*args):
    return subprocess.run([exe, *args], capture_output=True)

def hkdf_sha256(salt, ikm, info, length):
    if not salt:
        salt = b"\x00" * 32
    prk = hmac.new(salt, ikm, hashlib.sha256).digest()
    n = (length + 31) // 32
    okm = bytearray()
    t = b""
    for i in range(1, n + 1):
        t = hmac.new(prk, t + info + bytes([i]), hashlib.sha256).digest()
        okm.extend(t)
    return bytes(okm[:length])

cases = 0

# 1. Differential Hex + Base64 + Base64URL on deterministic + 50 random binary payloads
payloads = [b"", b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", bytes(range(256)), b"\xfb\xef\xfe\xff\x00"]
for i in range(50):
    n = rng.randint(0, 260)
    payloads.append(bytes(rng.getrandbits(8) for _ in range(n)))

for idx, data in enumerate(payloads):
    dp = write_tmp(f"enc_{idx}.bin", data)

    # Hex lower & upper + decode
    exp_hex = data.hex().encode()
    exp_hex_u = data.hex().upper().encode()
    r = run_bytes("hex_enc", dp); assert r.returncode == 0 and r.stdout == exp_hex, f"hex_enc {idx}"
    r = run_bytes("hex_enc_upper", dp); assert r.returncode == 0 and r.stdout == exp_hex_u, f"hex_enc_upper {idx}"
    hp = write_tmp(f"enc_{idx}.hex", exp_hex)
    r = run_bytes("hex_dec", hp); assert r.returncode == 0 and r.stdout == data, f"hex_dec {idx}"

    # Standard Base64 encode + decode
    exp_b64 = base64.b64encode(data)
    r = run_bytes("b64_enc", dp); assert r.returncode == 0 and r.stdout == exp_b64, f"b64_enc {idx}"
    bp = write_tmp(f"enc_{idx}.b64", exp_b64)
    r = run_bytes("b64_dec", bp); assert r.returncode == 0 and r.stdout == data, f"b64_dec {idx}"

    # URL-safe Base64 encode (no pad) + decode (both unpadded AND padded!)
    exp_b64u_pad = base64.urlsafe_b64encode(data)
    exp_b64u = exp_b64u_pad.rstrip(b"=")
    r = run_bytes("b64url_enc", dp); assert r.returncode == 0 and r.stdout == exp_b64u, f"b64url_enc {idx}"
    up = write_tmp(f"enc_{idx}.b64u", exp_b64u)
    r = run_bytes("b64url_dec", up); assert r.returncode == 0 and r.stdout == data, f"b64url_dec unpad {idx}"
    upp = write_tmp(f"enc_{idx}.b64up", exp_b64u_pad)
    r = run_bytes("b64url_dec", upp); assert r.returncode == 0 and r.stdout == data, f"b64url_dec pad {idx}"
    cases += 8

# 2. Malformed input rejections
for idx, bad in enumerate([b"a", b"abc", b"0g", b"ZZ", b"de ad", b"\x000"]):
    bp = write_tmp(f"bad_hex_{idx}", bad)
    r = run_bytes("hex_dec", bp); assert r.returncode == 10, f"expected hex reject for {bad!r}"
    cases += 1

for idx, bad in enumerate([b"A", b"Zg", b"====", b"Z===", b"Zg=", b"Zh==", b"Zm9=", b"--_-", b"Zm 9"]):
    bp = write_tmp(f"bad_b64_{idx}", bad)
    r = run_bytes("b64_dec", bp); assert r.returncode == 10, f"expected b64 reject for {bad!r}"
    cases += 1

for idx, bad in enumerate([b"A", b"====", b"Z===", b"Zg=", b"Zm8==", b"Zh", b"Zm9", b"++/+", b"Zm 9"]):
    bp = write_tmp(f"bad_b64u_{idx}", bad)
    r = run_bytes("b64url_dec", bp); assert r.returncode == 10, f"expected b64url reject for {bad!r}"
    cases += 1

# 3. Differential HMAC-SHA256 & HMAC-SHA512 across boundary key/msg sizes + 40 random pairs
key_lens = [0, 1, 20, 63, 64, 65, 127, 128, 129, 200]
msg_lens = [0, 1, 55, 64, 128, 300]
hmac_pairs = []
for kl in key_lens:
    for ml in msg_lens:
        k = bytes((i * 37 + kl) & 0xFF for i in range(kl))
        m = bytes((i * 53 + ml) & 0xFF for i in range(ml))
        hmac_pairs.append((k, m))
for _ in range(40):
    k = bytes(rng.getrandbits(8) for _ in range(rng.randint(0, 200)))
    m = bytes(rng.getrandbits(8) for _ in range(rng.randint(0, 400)))
    hmac_pairs.append((k, m))

for idx, (k, m) in enumerate(hmac_pairs):
    kp = write_tmp(f"hk_{idx}.bin", k)
    mp = write_tmp(f"hm_{idx}.bin", m)
    exp256 = hmac.new(k, m, hashlib.sha256).hexdigest().encode()
    exp512 = hmac.new(k, m, hashlib.sha512).hexdigest().encode()
    r256 = run_bytes("hmac256", kp, mp)
    assert r256.returncode == 0 and r256.stdout == exp256, f"hmac256 {idx} klen={len(k)} mlen={len(m)}"
    r512 = run_bytes("hmac512", kp, mp)
    assert r512.returncode == 0 and r512.stdout == exp512, f"hmac512 {idx} klen={len(k)} mlen={len(m)}"
    cases += 2

# 4. Differential HKDF-SHA256 across 30 randomized + boundary cases
hkdf_cases = [
    (b"", b"\x0b" * 22, b"", 42),
    (b"salt", b"ikm", b"info", 0),
    (b"salt", b"ikm", b"info", 1),
    (b"salt", b"ikm", b"info", 32),
    (b"salt", b"ikm", b"info", 33),
    (bytes(range(80)), bytes(range(80)), bytes(range(80)), 255),
]
for _ in range(24):
    salt = bytes(rng.getrandbits(8) for _ in range(rng.choice([0, 1, 16, 32, 80])))
    ikm = bytes(rng.getrandbits(8) for _ in range(rng.randint(0, 100)))
    info = bytes(rng.getrandbits(8) for _ in range(rng.randint(0, 100)))
    out_len = rng.choice([0, 1, 15, 31, 32, 33, 42, 64, 82, 128, 255])
    hkdf_cases.append((salt, ikm, info, out_len))

for idx, (salt, ikm, info, out_len) in enumerate(hkdf_cases):
    sp = write_tmp(f"hs_{idx}.bin", salt)
    ip = write_tmp(f"hi_{idx}.bin", ikm)
    fp = write_tmp(f"hf_{idx}.bin", info)
    exp = hkdf_sha256(salt, ikm, info, out_len).hex().encode()
    r = run_bytes("hkdf256", sp, ip, fp, str(out_len))
    assert r.returncode == 0 and r.stdout == exp, f"hkdf256 {idx} out_len={out_len}"
    cases += 1

# 5. ct_eq differential checks
for idx, (a, b) in enumerate([
    (b"", b""),
    (b"abc", b"abc"),
    (b"abc", b"abd"),
    (b"abc", b"Xbc"),
    (b"abc", b"ab"),
    (bytes(range(64)), bytes(range(64))),
    (bytes(range(64)), bytes(range(63)) + b"\x00"),
]):
    ap = write_tmp(f"cta_{idx}.bin", a)
    bp = write_tmp(f"ctb_{idx}.bin", b)
    r = run_bytes("ct_eq", ap, bp)
    exp = b"1" if a == b else b"0"
    assert r.returncode == 0 and r.stdout == exp, f"ct_eq {idx}"
    cases += 1

print(f"ENCODING_HMAC_DIFF_OK:{cases}")
"#;

    let out = Command::new("python3")
        .arg("-c")
        .arg(py_script)
        .arg(&helper_exe)
        .arg(&work_dir)
        .output()
        .expect("run python3 encoding+hmac differential verifier");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let _ = std::fs::remove_dir_all(&work_dir);
    assert!(
        out.status.success(),
        "std/encoding + std/crypto/hmac differential vs Python failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("ENCODING_HMAC_DIFF_OK:"),
        "expected ENCODING_HMAC_DIFF_OK, got:\n{stdout}"
    );
}
