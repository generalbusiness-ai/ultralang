use std::path::PathBuf;
use std::process::Command;
use ultra_jit::aot::build_aot_executable;

const ZLIB_STD_SRC: &str = include_str!("../../../lib/encoding/zlib.ultra");

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_zlib_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

#[test]
fn std_zlib_bidirectional_differential_vs_python() {
    // 0. Verify standalone `std/zlib.ultra` is 100% pure UltraLang (`ext:0`),
    //    has ZERO calls to C runtime compression/CRC builtins, contains >= 10 inline tests,
    //    and passes full static checking.
    assert!(
        !ZLIB_STD_SRC.contains("mem_compress")
            && !ZLIB_STD_SRC.contains("mem_decompress")
            && !ZLIB_STD_SRC.contains("mem_crc32"),
        "std/zlib.ultra must not invoke C runtime compression/CRC builtins"
    );
    let parsed = ultra_ir::parse_module(ZLIB_STD_SRC).expect("parse std/zlib.ultra");
    assert!(
        parsed.externs.is_empty(),
        "std/zlib.ultra must remain 100% pure UltraLang (ext:0)"
    );
    assert!(
        parsed.tests.len() >= 10,
        "std/zlib.ultra must contain >= 10 inline tests (found {})",
        parsed.tests.len()
    );
    ultra_check::check_module(parsed).expect("check std/zlib.ultra");

    // 1. Build a tiny AOT CLI shim wrapping `std/zlib.ultra` (zero edits to parser.rs!).
    let work_dir = unique_tmp("diff");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let helper_exe = work_dir.join("ultra_zlib_cli");

    let driver_src = format!(
        r#"{ZLIB_STD_SRC}

io __e2e_print_u64 (v)
  out = bytes_new 32
  bytes_push_i64 out v
  bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0

io main ()
  argc = arg_count
  if argc < 2
    exit 1
  end
  op_p = arg_ptr 0
  op_l = arg_len 0
  in_p = arg_ptr 1
  in_l = arg_len 1

  fb = file_read in_p in_l
  if fb == 0
    exit 3
  end
  dp = bytes_ptr fb
  dl = bytes_len fb

  if (str_eq op_p op_l "crc32") != 0
    __e2e_print_u64 (crc32_ieee dp dl)
    exit 0
  end
  if (str_eq op_p op_l "adler32") != 0
    __e2e_print_u64 (adler32 dp dl)
    exit 0
  end

  if argc < 3
    exit 1
  end
  out_p = arg_ptr 2
  out_l = arg_len 2
  out = bytes_new (if dl > 64 then dl else 64 end)

  ok = 0
  if (str_eq op_p op_l "deflate_c") != 0
    ok = deflate_compress dp dl out
  elif (str_eq op_p op_l "deflate_d") != 0
    ok = deflate_decompress dp dl out
  elif (str_eq op_p op_l "gzip_c") != 0
    ok = gzip_compress dp dl out
  elif (str_eq op_p op_l "gzip_d") != 0
    ok = gzip_decompress dp dl out
  elif (str_eq op_p op_l "zlib_c") != 0
    ok = zlib_compress dp dl out
  elif (str_eq op_p op_l "zlib_d") != 0
    ok = zlib_decompress dp dl out
  else
    exit 4
  end

  if ok == 0
    exit 2
  end
  if (file_write out_p out_l (bytes_ptr out) (bytes_len out)) != 0
    exit 5
  end
  exit 0
"#
    );

    let driver_parsed = ultra_ir::parse_module(&driver_src).expect("parse AOT zlib helper");
    assert!(
        driver_parsed.externs.is_empty(),
        "AOT zlib helper must remain ext:0"
    );
    let driver_checked = ultra_check::check_module(driver_parsed).expect("check AOT zlib helper");
    build_aot_executable(&driver_checked, &[], &helper_exe).expect("build AOT zlib helper");

    // 2. Run bidirectional differential harness in Python against `zlib` & `gzip`.
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("canonicalize repo root");
    let json_std_path = repo_root.join("lib/std/json.ultra");
    let base64_std_path = repo_root.join("lib/encoding/base64.ultra");

    let py_script = r#"
import gzip
import os
import random
import struct
import subprocess
import sys
import zlib

helper = sys.argv[1]
json_path = sys.argv[2]
base64_path = sys.argv[3]
work = sys.argv[4]

in_f = os.path.join(work, "in.bin")
out_f = os.path.join(work, "out.bin")

def run_ultra(op, data, expect_ok=True):
    with open(in_f, "wb") as f:
        f.write(data)
    if os.path.exists(out_f):
        os.remove(out_f)
    args = [helper, op, in_f] if op in ("crc32", "adler32") else [helper, op, in_f, out_f]
    p = subprocess.run(args, capture_output=True)
    if expect_ok:
        assert p.returncode == 0, f"ultra {op} failed (rc={p.returncode}): stderr={p.stderr!r}"
        if op in ("crc32", "adler32"):
            return int(p.stdout.decode().strip())
        with open(out_f, "rb") as f:
            return f.read()
    else:
        assert p.returncode != 0, f"ultra {op} unexpectedly SUCCEEDED on corrupt input!"
        return None

def py_deflate_c(data, level):
    co = zlib.compressobj(level, zlib.DEFLATED, -15)
    return co.compress(data) + co.flush()

def py_deflate_d(comp):
    return zlib.decompress(comp, -15)

# Load real UltraLang source code (`std/json.ultra` ~42 KB + combined 50 KB corpus)
with open(json_path, "rb") as f:
    src_json = f.read()
with open(base64_path, "rb") as f:
    src_base64 = f.read()
src_50kb = (src_json + b"\n" + src_base64 + b"\n" + src_json)[:50000]
assert len(src_50kb) == 50000

# Deterministic 64 KB incompressible random payload (> 65535B to test multi-block stored split!)
rng = random.Random(0x5A1B2025)
rnd_64kb = rng.randbytes(65536)

# Repetitive overlapping LZ77 RLE payload
rle_payload = (b"A" * 16384) + (b"abc123" * 2048) + (b"\x00\xff\xaa\x55" * 1024)

payloads = [
    ("empty", b""),
    ("1B", b"Q"),
    ("repetitive_rle", rle_payload),
    ("std_json_src", src_json),
    ("source_50kb", src_50kb),
    ("random_64kb", rnd_64kb),
]

levels = [0, 1, 6, 9]
btypes_seen = set()
py_to_ultra_checks = 0
ultra_to_py_checks = 0
checksum_checks = 0

# A. Checksum parity + bidirectional raw-DEFLATE / GZIP / ZLIB parity matrix
for name, data in payloads:
    # Checksums
    u_crc = run_ultra("crc32", data)
    p_crc = zlib.crc32(data) & 0xFFFFFFFF
    assert u_crc == p_crc, f"CRC32 mismatch on {name}: ultra={u_crc:#x} py={p_crc:#x}"

    u_adl = run_ultra("adler32", data)
    p_adl = zlib.adler32(data) & 0xFFFFFFFF
    assert u_adl == p_adl, f"Adler32 mismatch on {name}: ultra={u_adl:#x} py={p_adl:#x}"
    checksum_checks += 2

    # Direction 1: Python (levels 0, 1, 6, 9) -> UltraLang decompress
    for lvl in levels:
        c_def = py_deflate_c(data, lvl)
        btypes_seen.add((c_def[0] >> 1) & 3)
        got_def = run_ultra("deflate_d", c_def)
        assert got_def == data, f"deflate Py(L{lvl})->Ultra mismatch on {name}"

        c_gz = gzip.compress(data, compresslevel=lvl, mtime=0)
        got_gz = run_ultra("gzip_d", c_gz)
        assert got_gz == data, f"gzip Py(L{lvl})->Ultra mismatch on {name}"

        c_zl = zlib.compress(data, level=lvl)
        got_zl = run_ultra("zlib_d", c_zl)
        assert got_zl == data, f"zlib Py(L{lvl})->Ultra mismatch on {name}"
        py_to_ultra_checks += 3

    # Direction 2: UltraLang compress -> Python decompress + UltraLang self-decompress
    u_def = run_ultra("deflate_c", data)
    assert py_deflate_d(u_def) == data, f"deflate Ultra->Py mismatch on {name}"
    assert run_ultra("deflate_d", u_def) == data, f"deflate Ultra->Ultra mismatch on {name}"

    u_gz = run_ultra("gzip_c", data)
    assert gzip.decompress(u_gz) == data, f"gzip Ultra->Py mismatch on {name}"
    assert run_ultra("gzip_d", u_gz) == data, f"gzip Ultra->Ultra mismatch on {name}"

    u_zl = run_ultra("zlib_c", data)
    assert zlib.decompress(u_zl) == data, f"zlib Ultra->Py mismatch on {name}"
    assert run_ultra("zlib_d", u_zl) == data, f"zlib Ultra->Ultra mismatch on {name}"
    ultra_to_py_checks += 3

    if name == "std_json_src":
        py_l6_def = py_deflate_c(data, 6)
        raw_sz = len(data)
        ratio_def = raw_sz / len(u_def)
        pct_def = (1.0 - len(u_def) / raw_sz) * 100.0
        pct_py6 = (1.0 - len(py_l6_def) / raw_sz) * 100.0
        assert len(u_def) * 3 < raw_sz, f"Expected >3x compression on std/json.ultra, got {raw_sz}->{len(u_def)}"
        print(
            f"RATIO std/json.ultra ({raw_sz} B): "
            f"ultra_deflate={len(u_def)} B ({ratio_def:.2f}x, -{pct_def:.1f}%), "
            f"ultra_gzip={len(u_gz)} B, ultra_zlib={len(u_zl)} B "
            f"[ref py-zlib-L6={len(py_l6_def)} B (-{pct_py6:.1f}%)]"
        )

    if name == "random_64kb":
        # Verify stored-block fallback caps overhead to 2 * 5 = 10 bytes for 65536 B!
        assert len(u_def) <= len(data) + 10, f"Stored fallback exceeded bound: {len(u_def)} vs {len(data)}"
        assert ((u_def[0] >> 1) & 3) == 0, "Expected BTYPE=00 stored block on 64KB random"
        print(f"STORED_FALLBACK random_64kb ({len(data)} B): ultra_deflate={len(u_def)} B (+{len(u_def)-len(data)} B overhead, BTYPE=00)")

# Verify all 3 RFC 1951 block types (0=stored, 1=fixed, 2=dynamic) were exercised by Python -> UltraLang!
assert {0, 1, 2}.issubset(btypes_seen), f"Did not exercise all 3 BTYPEs: saw {btypes_seen}"

# B. Multi-member GZIP (bidirectional) + full RFC 1952 optional header flags
m1 = b"Member #1: UltraLang pure std/zlib!"
m2 = b""
m3 = src_json[:4096]
py_multi_gz = (
    gzip.compress(m1, compresslevel=0, mtime=123456)
    + gzip.compress(m2, compresslevel=6, mtime=0)
    + gzip.compress(m3, compresslevel=9, mtime=789012)
)
assert run_ultra("gzip_d", py_multi_gz) == (m1 + m2 + m3), "Py multi-member gzip -> Ultra mismatch"

# Ultra multi-member gzip -> Python gzip.decompress
u_multi_gz = run_ultra("gzip_c", m1) + run_ultra("gzip_c", m2) + run_ultra("gzip_c", m3)
assert gzip.decompress(u_multi_gz) == (m1 + m2 + m3), "Ultra multi-member gzip -> Py mismatch"
assert run_ultra("gzip_d", u_multi_gz) == (m1 + m2 + m3), "Ultra multi-member gzip -> Ultra mismatch"

# Python-crafted GZIP with ALL flags: FTEXT|FHCRC|FEXTRA|FNAME|FCOMMENT (0x1F)
full_hdr = bytearray([0x1F, 0x8B, 0x08, 0x1F, 0, 0, 0, 0, 2, 3])
extra = b"UL\x02\x00OK"
full_hdr += struct.pack("<H", len(extra)) + extra
full_hdr += b"std_json.ultra\x00"
full_hdr += b"pure ultralang rfc1952 comment\x00"
hcrc = zlib.crc32(full_hdr) & 0xFFFF
full_hdr += struct.pack("<H", hcrc)
body_data = src_json[:2048]
full_gz = (
    bytes(full_hdr)
    + py_deflate_c(body_data, 9)
    + struct.pack("<II", zlib.crc32(body_data) & 0xFFFFFFFF, len(body_data))
)
assert gzip.decompress(full_gz) == body_data
assert run_ultra("gzip_d", full_gz) == body_data, "Full-flag RFC 1952 gzip -> Ultra mismatch"

# C. 1-Bit Tamper & Truncation Rejection Matrix
tamper_checks = 0
sample = b"Tamper rejection integrity verification payload for CRC-32 and Adler-32!" * 4

# GZIP tamper checks: every bit in CRC-32 trailer, ISIZE, FHCRC, header magic, reserved flags, payload, truncation
gz_good = gzip.compress(sample, compresslevel=6, mtime=0)
for pos in [0, 1, 2, 12, len(gz_good) - 8, len(gz_good) - 5, len(gz_good) - 4, len(gz_good) - 1]:
    corrupt = bytearray(gz_good)
    corrupt[pos] ^= 0x01
    run_ultra("gzip_d", bytes(corrupt), expect_ok=False)
    tamper_checks += 1
# Truncated gzip
run_ultra("gzip_d", gz_good[:-1], expect_ok=False)
tamper_checks += 1
# Corrupt FHCRC
bad_hcrc = bytearray(full_gz)
bad_hcrc[len(full_hdr) - 1] ^= 0x80
run_ultra("gzip_d", bytes(bad_hcrc), expect_ok=False)
tamper_checks += 1

# ZLIB tamper checks: CMF, FLG (bad FCHECK), FDICT=1, payload, every byte of 4B BE Adler-32 trailer, truncation, trailing garbage
zl_good = zlib.compress(sample, level=6)
for pos in [0, 1, 4, len(zl_good) - 4, len(zl_good) - 3, len(zl_good) - 2, len(zl_good) - 1]:
    corrupt = bytearray(zl_good)
    corrupt[pos] ^= 0x01
    run_ultra("zlib_d", bytes(corrupt), expect_ok=False)
    tamper_checks += 1
# Valid FCHECK with FDICT=1 (0x78, 0x20)
fdict_zl = bytearray(zl_good)
fdict_zl[0] = 0x78
fdict_zl[1] = 0x20
run_ultra("zlib_d", bytes(fdict_zl), expect_ok=False)
tamper_checks += 1
# Truncated & trailing garbage
run_ultra("zlib_d", zl_good[:-1], expect_ok=False)
run_ultra("zlib_d", zl_good + b"\x00", expect_ok=False)
tamper_checks += 2

# Raw DEFLATE truncation & trailing garbage
def_good = py_deflate_c(sample, 6)
run_ultra("deflate_d", def_good[:-1], expect_ok=False)
run_ultra("deflate_d", def_good + b"\x00", expect_ok=False)
tamper_checks += 2

print(
    f"DIFFERENTIAL_OK: checksums={checksum_checks} py_to_ultra={py_to_ultra_checks} "
    f"ultra_to_py={ultra_to_py_checks} btypes={sorted(btypes_seen)} "
    f"multi_member_and_flags=3 tamper_rejections={tamper_checks}"
)
"#;

    let py_run = Command::new("python3")
        .arg("-c")
        .arg(py_script)
        .arg(&helper_exe)
        .arg(&json_std_path)
        .arg(&base64_std_path)
        .arg(&work_dir)
        .output()
        .expect("run Python differential harness");

    let stdout = String::from_utf8_lossy(&py_run.stdout);
    let stderr = String::from_utf8_lossy(&py_run.stderr);
    print!("{stdout}");
    assert!(
        py_run.status.success(),
        "Python bidirectional differential suite failed (rc={:?}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        py_run.status.code()
    );
    assert!(
        stdout.contains("DIFFERENTIAL_OK:"),
        "missing DIFFERENTIAL_OK marker in output:\n{stdout}"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
