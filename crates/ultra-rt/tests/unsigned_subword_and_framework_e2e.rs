//! Comprehensive differential tests (VM vs Cranelift JIT vs Cranelift AOT) for:
//!   1. Unsigned 64-bit right shift (`ushr`) and unsigned comparisons (`ult`, `ule`, `ugt`, `uge`)
//!   2. Sub-word pointer primitives (`ptr_read_u16`, `ptr_write_u16`, `ptr_read_u32`, `ptr_write_u32`)
//!   3. macOS `.framework` linking in `ultra build` (AOT) with JIT `dlopen()` parity.

use std::process::Command;
use ultra_check::{ModelCheckConfig, check_module};
use ultra_ir::parse_module;
use ultra_jit::{Value, aot::build_aot_executable};
use ultra_rt::LiveRuntime;

fn run_aot_expect_stdout(src: &str, tag: &str) -> String {
    let module = parse_module(src).expect("parse AOT module");
    let checked = check_module(module).expect("check AOT module");
    let pid = std::process::id();
    let bin = std::env::temp_dir().join(format!("ultra_{tag}_aot_{pid}"));
    build_aot_executable(&checked, &[], &bin).expect("build AOT executable");
    let output = Command::new(&bin).output().expect("run AOT executable");
    let _ = std::fs::remove_file(&bin);
    assert!(
        output.status.success(),
        "{tag} AOT failed with {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn unsigned_64bit_ushr_and_ucmp_differential_vm_jit_aot() {
    let src = r#"
fn fn_ushr (a:i64, b:0..63) -> i64
ushr a b

fn fn_ult (a:i64, b:i64) -> i64
ult a b

fn fn_ule (a:i64, b:i64) -> i64
ule a b

fn fn_ugt (a:i64, b:i64) -> i64
ugt a b

fn fn_uge (a:i64, b:i64) -> i64
uge a b

io check_ushr_const ()
# Constant-folded edge cases
if (ushr -1 0) != -1; return -101; end
if (ushr -1 1) != 0x7FFFFFFFFFFFFFFF; return -102; end
if (ushr -1 31) != 0x1FFFFFFFF; return -103; end
if (ushr -1 32) != 0xFFFFFFFF; return -104; end
if (ushr -1 63) != 1; return -105; end
if (ushr -1 64) != -1; return -106; end
if (ushr -1 65) != 0x7FFFFFFFFFFFFFFF; return -107; end
if (ushr -1 -1) != 1; return -108; end
m = 1 << 63
if (ushr m 63) != 1; return -109; end
if (ushr m 1) != 0x4000000000000000; return -110; end
if (ushr 0 31) != 0; return -111; end
return 0

io check_ucmp_const ()
# Constant-folded unsigned comparisons (negative i64 > positive i64 in u64!)
if (ult 0 -1) != 1; return -201; end
if (ult -1 0) != 0; return -202; end
if (ult 0x7FFFFFFFFFFFFFFF (1 << 63)) != 1; return -203; end
if (ult (1 << 63) 0x7FFFFFFFFFFFFFFF) != 0; return -204; end
if (ule -1 -1) != 1; return -205; end
if (ule -2 -1) != 1; return -206; end
if (ule -1 -2) != 0; return -207; end
if (ugt -1 0) != 1; return -208; end
if (ugt 0 -1) != 0; return -209; end
if (ugt (1 << 63) 0x7FFFFFFFFFFFFFFF) != 1; return -210; end
if (uge -1 -1) != 1; return -211; end
if (uge -1 1) != 1; return -212; end
if (uge 1 -1) != 0; return -213; end
return 0

io run_matrix ()
if (check_ushr_const) != 0; return -1; end
if (check_ucmp_const) != 0; return -2; end

vals = buf_alloc 72
ptr_write_i64 vals 0 0
ptr_write_i64 vals 8 1
ptr_write_i64 vals 16 2
ptr_write_i64 vals 24 0x7FFFFFFF
ptr_write_i64 vals 32 0x80000000
ptr_write_i64 vals 40 0x7FFFFFFFFFFFFFFF
ptr_write_i64 vals 48 (1 << 63)
ptr_write_i64 vals 56 -2
ptr_write_i64 vals 64 -1

shifts = buf_alloc 72
ptr_write_i64 shifts 0 0
ptr_write_i64 shifts 8 1
ptr_write_i64 shifts 16 7
ptr_write_i64 shifts 24 31
ptr_write_i64 shifts 32 32
ptr_write_i64 shifts 40 63
ptr_write_i64 shifts 48 64
ptr_write_i64 shifts 56 65
ptr_write_i64 shifts 64 -1

# Accumulate a deterministic checksum over all 81 ushr + 324 ucmp (value + branch) results!
acc = 0
for i in 0..9
  a = ptr_read_i64 vals (i * 8)
  for j in 0..9
    sh = ptr_read_i64 shifts (j * 8)
    r = ushr a sh
    # Also verify pure `fn` matches `io` (fn requires statically-bounded 0..63 shift)
    rf = fn_ushr a (sh & 63)
    if r != rf; return -10; end
    acc = (acc * 31) ^ r
  end
  for j in 0..9
    b = ptr_read_i64 vals (j * 8)
    c_lt = ult a b
    c_le = ule a b
    c_gt = ugt a b
    c_ge = uge a b
    if c_lt != (fn_ult a b); return -20; end
    if c_le != (fn_ule a b); return -21; end
    if c_gt != (fn_ugt a b); return -22; end
    if c_ge != (fn_uge a b); return -23; end
    # Verify branch-fused paths match expression values
    b_lt = if (ult a b) != 0 then 1 else 0 end
    b_le = if (ule a b) != 0 then 1 else 0 end
    b_gt = if (ugt a b) != 0 then 1 else 0 end
    b_ge = if (uge a b) != 0 then 1 else 0 end
    if b_lt != c_lt || b_le != c_le || b_gt != c_gt || b_ge != c_ge; return -24; end
    # Verify algebraic identities: ult == !uge, ule == !ugt
    if c_lt + c_ge != 1; return -25; end
    if c_le + c_gt != 1; return -26; end
    # Check against canonical index order (vals is sorted in unsigned u64 order!)
    exp_lt = if i < j then 1 else 0 end
    exp_le = if i <= j then 1 else 0 end
    exp_gt = if i > j then 1 else 0 end
    exp_ge = if i >= j then 1 else 0 end
    if c_lt != exp_lt || c_le != exp_le || c_gt != exp_gt || c_ge != exp_ge; return -27; end
    acc = (acc * 131) ^ (c_lt | (c_le << 1) | (c_gt << 2) | (c_ge << 3))
  end
end

# Also exercise unsigned loop bound (while ult k lim)
k = 0
cnt = 0
while ult k 10
  cnt += 1
  k += 1
end
if cnt != 10; return -30; end
return acc

io run_matrix_vm ()
hotswap_poll
if (ushr -1 1) != 0x7FFFFFFFFFFFFFFF; return -1; end
if (ushr -1 63) != 1; return -2; end
if (ushr -1 64) != -1; return -3; end
if (ushr (1 << 63) 63) != 1; return -4; end
vals = buf_alloc 72
ptr_write_i64 vals 0 0
ptr_write_i64 vals 8 1
ptr_write_i64 vals 16 2
ptr_write_i64 vals 24 0x7FFFFFFF
ptr_write_i64 vals 32 0x80000000
ptr_write_i64 vals 40 0x7FFFFFFFFFFFFFFF
ptr_write_i64 vals 48 (1 << 63)
ptr_write_i64 vals 56 -2
ptr_write_i64 vals 64 -1
shifts = buf_alloc 72
ptr_write_i64 shifts 0 0
ptr_write_i64 shifts 8 1
ptr_write_i64 shifts 16 7
ptr_write_i64 shifts 24 31
ptr_write_i64 shifts 32 32
ptr_write_i64 shifts 40 63
ptr_write_i64 shifts 48 64
ptr_write_i64 shifts 56 65
ptr_write_i64 shifts 64 -1
acc = 0
for i in 0..9
  a = ptr_read_i64 vals (i * 8)
  for j in 0..9
    sh = ptr_read_i64 shifts (j * 8)
    acc = (acc * 31) ^ (ushr a sh)
  end
  for j in 0..9
    b = ptr_read_i64 vals (j * 8)
    c_lt = ult a b
    c_le = ule a b
    c_gt = ugt a b
    c_ge = uge a b
    acc = (acc * 131) ^ (c_lt | (c_le << 1) | (c_gt << 2) | (c_ge << 3))
  end
end
return acc

io main ()
r = run_matrix
out = bytes_new 32
bytes_push_i64 out r
bytes_push_u8 out 10
_ = io_write 1 (bytes_ptr out) (bytes_len out)
exit 0
"#;

    // 1. Compute reference checksum in pure Rust
    let vals: [i64; 9] = [
        0,
        1,
        2,
        0x7FFF_FFFF,
        0x8000_0000,
        0x7FFF_FFFF_FFFF_FFFF,
        i64::MIN,
        -2,
        -1,
    ];
    let shifts: [i64; 9] = [0, 1, 7, 31, 32, 63, 64, 65, -1];
    let mut expected: i64 = 0;
    for (i, &a) in vals.iter().enumerate() {
        for &sh in &shifts {
            let r = ((a as u64) >> ((sh as u32) & 63)) as i64;
            expected = expected.wrapping_mul(31) ^ r;
        }
        for (j, &b) in vals.iter().enumerate() {
            let c_lt = i64::from((a as u64) < (b as u64));
            let c_le = i64::from((a as u64) <= (b as u64));
            let c_gt = i64::from((a as u64) > (b as u64));
            let c_ge = i64::from((a as u64) >= (b as u64));
            assert_eq!(c_lt, i64::from(i < j));
            assert_eq!(c_le, i64::from(i <= j));
            assert_eq!(c_gt, i64::from(i > j));
            assert_eq!(c_ge, i64::from(i >= j));
            expected =
                expected.wrapping_mul(131) ^ (c_lt | (c_le << 1) | (c_gt << 2) | (c_ge << 3));
        }
    }

    // 2. LiveRuntime: pure `fn` JIT + `io` JIT + `io` VM (via hotswap_poll)
    let (mut rt, _) = LiveRuntime::boot(src, ModelCheckConfig::default()).expect("boot");
    assert_eq!(
        rt.call_fn("fn_ushr", &[Value::Scalar(-1), Value::Scalar(1)])
            .unwrap(),
        Value::Scalar(i64::MAX)
    );
    assert_eq!(
        rt.call_fn("fn_ult", &[Value::Scalar(0), Value::Scalar(-1)])
            .unwrap(),
        Value::Scalar(1)
    );
    assert_eq!(
        rt.call_fn("fn_ugt", &[Value::Scalar(-1), Value::Scalar(i64::MAX)])
            .unwrap(),
        Value::Scalar(1)
    );

    let jit_res = rt.run_io("run_matrix", &[], None).expect("run_matrix JIT");
    assert_eq!(jit_res, expected, "Cranelift JIT checksum mismatch");

    let vm_res = rt
        .run_io("run_matrix_vm", &[], None)
        .expect("run_matrix_vm VM");
    assert_eq!(vm_res, expected, "VM interpreter checksum mismatch");

    // 3. Cranelift AOT
    let aot_out = run_aot_expect_stdout(src, "unsigned_matrix");
    let aot_res: i64 = aot_out.trim().parse().expect("parse AOT checksum");
    assert_eq!(aot_res, expected, "Cranelift AOT checksum mismatch");
}

#[test]
fn subword_ptr_u16_u32_differential_vm_jit_aot() {
    let src = r#"
io run_subword ()
# 1. Null-pointer safety (constant and dynamic offsets)
z = 0
d = 4
if (ptr_read_u16 z 0) != 0; return -1; end
if (ptr_read_u16 z d) != 0; return -2; end
if (ptr_read_u32 z 0) != 0; return -3; end
if (ptr_read_u32 z d) != 0; return -4; end
ptr_write_u16 z 0 0xBEEF
ptr_write_u16 z d 0xCAFE
ptr_write_u32 z 0 0xDEADBEEF
ptr_write_u32 z d 0x12345678

# 2. Fill 32-byte buffer with 0xAA sentinel bytes so we detect any over-wide writes!
p = buf_alloc 32
for i in 0..32
  ptr_write_u8 p i 0xAA
end

# 3. u16 with high bit set (0xFFFF -> 65535, NOT -1) + truncation of upper bits
ptr_write_u16 p 2 0x1234FFFF
v16 = ptr_read_u16 p 2
if v16 != 65535; return -10; end
if (ptr_read_u8 p 1) != 0xAA; return -11; end
if (ptr_read_u8 p 4) != 0xAA; return -12; end

# 4. u16 at unaligned offset (off = 5) with 0x8001 -> little-endian [0x01, 0x80]
ptr_write_u16 p 5 0x8001
if (ptr_read_u16 p 5) != 0x8001; return -20; end
if (ptr_read_u8 p 5) != 0x01; return -21; end
if (ptr_read_u8 p 6) != 0x80; return -22; end
if (ptr_read_u8 p 4) != 0xAA || (ptr_read_u8 p 7) != 0xAA; return -23; end

# 5. u32 with high bit set (-1 -> 0xFFFFFFFF == 4294967295, whereas ptr_read_i32 == -1!)
ptr_write_u32 p 8 -1
v32_u = ptr_read_u32 p 8
v32_s = ptr_read_i32 p 8
if v32_u != 4294967295; return -30; end
if v32_s != -1; return -31; end
if (ptr_read_u8 p 7) != 0xAA || (ptr_read_u8 p 12) != 0xAA; return -32; end

# 6. u32 at unaligned offset (off = 13) with 0x89ABCDEF (dynamic offset!)
off = 13
ptr_write_u32 p off 0x555589ABCDEF
if (ptr_read_u32 p off) != 0x89ABCDEF; return -40; end
if (ptr_read_u8 p 13) != 0xEF; return -41; end
if (ptr_read_u8 p 14) != 0xCD; return -42; end
if (ptr_read_u8 p 15) != 0xAB; return -43; end
if (ptr_read_u8 p 16) != 0x89; return -44; end
if (ptr_read_u8 p 12) != 0xAA || (ptr_read_u8 p 17) != 0xAA; return -45; end

# 7. Dynamic u16 roundtrip over all 4 boundary values
offs = 20
ptr_write_u16 p offs 0x0000
if (ptr_read_u16 p offs) != 0; return -50; end
ptr_write_u16 p offs 0x7FFF
if (ptr_read_u16 p offs) != 32767; return -51; end
ptr_write_u16 p offs 0x8000
if (ptr_read_u16 p offs) != 32768; return -52; end
ptr_write_u16 p offs -1
if (ptr_read_u16 p offs) != 65535; return -53; end

return v16 + v32_u + (ptr_read_u16 p 5) + (ptr_read_u32 p off)

io run_subword_vm ()
hotswap_poll
z = 0
if (ptr_read_u16 z 0) != 0; return -1; end
if (ptr_read_u32 z 0) != 0; return -2; end
ptr_write_u16 z 0 0xBEEF
ptr_write_u32 z 0 0xDEADBEEF
p = buf_alloc 32
for i in 0..32
  ptr_write_u8 p i 0xAA
end
ptr_write_u16 p 2 0x1234FFFF
v16 = ptr_read_u16 p 2
ptr_write_u16 p 5 0x8001
ptr_write_u32 p 8 -1
v32_u = ptr_read_u32 p 8
if (ptr_read_i32 p 8) != -1; return -3; end
off = 13
ptr_write_u32 p off 0x555589ABCDEF
if (ptr_read_u8 p 12) != 0xAA || (ptr_read_u8 p 17) != 0xAA; return -4; end
return v16 + v32_u + (ptr_read_u16 p 5) + (ptr_read_u32 p off)

io main ()
r = run_subword
out = bytes_new 32
bytes_push_i64 out r
bytes_push_u8 out 10
_ = io_write 1 (bytes_ptr out) (bytes_len out)
exit 0
"#;

    let expected: i64 = 65535 + 4_294_967_295 + 0x8001 + 0x89AB_CDEF;

    let (mut rt, _) = LiveRuntime::boot(src, ModelCheckConfig::default()).expect("boot");
    let jit_res = rt
        .run_io("run_subword", &[], None)
        .expect("run_subword JIT");
    assert_eq!(jit_res, expected, "Cranelift JIT subword mismatch");

    let vm_res = rt
        .run_io("run_subword_vm", &[], None)
        .expect("run_subword_vm VM");
    assert_eq!(vm_res, expected, "VM interpreter subword mismatch");

    let aot_out = run_aot_expect_stdout(src, "subword_ptr");
    let aot_res: i64 = aot_out.trim().parse().expect("parse AOT subword result");
    assert_eq!(aot_res, expected, "Cranelift AOT subword mismatch");
}

#[cfg(target_os = "macos")]
#[test]
fn macos_framework_aot_and_jit_corefoundation_e2e() {
    for (tag, fw_path) in [
        (
            "cf_direct",
            "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
        ),
        (
            "cf_versioned",
            "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
        ),
    ] {
        let src = format!(
            r#"
extern "{fw_path}"
ext CFStringCreateWithCString (alloc:i64, cstr:str, encoding:i64) -> i64
ext CFStringGetLength (s:i64) -> i64
ext CFStringGetTypeID () -> i64
ext CFGetTypeID (cf:i64) -> i64
ext CFRelease (cf:i64) -> void

io run_cf ()
s = CFStringCreateWithCString 0 "hello framework" 0x08000100
if s == 0; return -1; end
len = CFStringGetLength s
tid = CFGetTypeID s
str_tid = CFStringGetTypeID
CFRelease s
if tid != str_tid; return -2; end
return len

io main ()
len = run_cf
if len != 15
  exit 1
end
out = bytes_new 16
bytes_push_i64 out len
bytes_push_u8 out 10
_ = io_write 1 (bytes_ptr out) (bytes_len out)
exit 0
"#
        );

        // 1. JIT (`dlopen()` of the framework binary)
        let (mut rt, _) = LiveRuntime::boot(&src, ModelCheckConfig::default())
            .unwrap_or_else(|e| panic!("{tag}: LiveRuntime::boot failed: {e}"));
        let jit_len = rt
            .run_io("run_cf", &[], None)
            .unwrap_or_else(|e| panic!("{tag}: JIT run_cf failed: {e}"));
        assert_eq!(jit_len, 15, "{tag}: JIT CoreFoundation CFStringGetLength");

        // 2. AOT (`-framework CoreFoundation` linker flag)
        let aot_out = run_aot_expect_stdout(&src, tag);
        assert_eq!(
            aot_out.trim(),
            "15",
            "{tag}: AOT CoreFoundation CFStringGetLength"
        );
    }
}
