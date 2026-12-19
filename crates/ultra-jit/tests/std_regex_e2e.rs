use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;
use ultra_jit::aot::build_aot_executable;

const REGEX_STD_SRC: &str = include_str!("../../../lib/std/regex.ultra");

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_regex_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

fn build_regex_aot_helper(work_dir: &std::path::Path) -> PathBuf {
    let helper_exe = work_dir.join("ultra_regex_cli");

    let driver_src = format!(
        r#"{REGEX_STD_SRC}

io __e2e_read_u32_le (ptr, off)
  b0 = ptr_read_u8 ptr off
  b1 = ptr_read_u8 ptr (off + 1)
  b2 = ptr_read_u8 ptr (off + 2)
  b3 = ptr_read_u8 ptr (off + 3)
  return b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)

io __e2e_push_line (out:bytes, p, l)
  if l > 0
    bytes_push out p l
  end
  bytes_push_u8 out 10
  return 0

io __e2e_run_batch (in_p, in_l, out_p, out_l)
  fb = file_read in_p in_l
  if fb == 0
    return 3
  end
  dp = bytes_ptr fb
  dl = bytes_len fb
  out = bytes_new 4096
  caps = vec_new 20
  rep_out = bytes_new 256

  off = 0
  while off < dl
    op = ptr_read_u8 dp off
    off += 1
    if op == 'F'
      # Find: u32 pat_len, pat, u32 txt_len, txt, u32 start_pos
      pl = __e2e_read_u32_le dp off
      off += 4
      pp = dp + off
      off += pl
      tl = __e2e_read_u32_le dp off
      off += 4
      tp = dp + off
      off += tl
      sp = __e2e_read_u32_le dp off
      off += 4

      re = regex_compile pp pl
      if (regex_ok re) == 0
        bytes_push out "INVALID\n" 8
      else
        f = regex_find_at re tp tl sp caps
        if sp == 0
          im = regex_is_match re tp tl
          if im != f
            bytes_push out "MISMATCH_ISMATCH\n" 17
            continue
          end
        end
        if f == 0
          bytes_push out "NOMATCH\n" 8
        else
          bytes_push out "MATCH" 5
          for k in 0..20
            bytes_push_u8 out ' '
            bytes_push_i64 out (vec_get caps k)
          end
          bytes_push_u8 out 10
        end
      end
    elif op == 'R'
      # Replace: u32 pat_len, pat, u32 txt_len, txt, u32 rep_len, rep
      pl = __e2e_read_u32_le dp off
      off += 4
      pp = dp + off
      off += pl
      tl = __e2e_read_u32_le dp off
      off += 4
      tp = dp + off
      off += tl
      rl = __e2e_read_u32_le dp off
      off += 4
      rp = dp + off
      off += rl

      re = regex_compile pp pl
      if (regex_ok re) == 0
        bytes_push out "INVALID\n" 8
      else
        cnt = regex_replace_all re tp tl rp rl rep_out
        bytes_push out "REPL " 5
        bytes_push_i64 out cnt
        bytes_push_u8 out ' '
        bytes_push_i64 out (bytes_len rep_out)
        bytes_push_u8 out ':'
        if (bytes_len rep_out) > 0
          bytes_push out (bytes_ptr rep_out) (bytes_len rep_out)
        end
        bytes_push_u8 out 10
      end
    elif op == 'C'
      # Compile validity check: u32 pat_len, pat
      pl = __e2e_read_u32_le dp off
      off += 4
      pp = dp + off
      off += pl
      re = regex_compile pp pl
      if (regex_ok re) != 0
        bytes_push out "OK\n" 3
      else
        bytes_push out "ERR\n" 4
      end
    else
      return 4
    end
  end

  if (file_write out_p out_l (bytes_ptr out) (bytes_len out)) != 0
    return 5
  end
  return 0

io __e2e_run_redos ()
  out = bytes_new 512
  caps = vec_new 20

  # Bomb 1: (a?){{30}}a{{30}} on "a"*30 -> MUST MATCH (0, 30)
  s30 = bytes_new 32
  for i in 0..30
    bytes_push_u8 s30 'a'
  end
  t0 = clock_ns
  r1 = regex_compile "(a?){{30}}a{{30}}" 13
  ok1 = regex_ok r1
  m1 = regex_find r1 (bytes_ptr s30) (bytes_len s30) caps
  c1_s = vec_get caps 0
  c1_e = vec_get caps 1
  t1 = clock_ns

  # Bomb 2: (a+)+b on "a"*1000 + "c" -> MUST NOT MATCH
  s1000c = bytes_new 1008
  for i in 0..1000
    bytes_push_u8 s1000c 'a'
  end
  bytes_push_u8 s1000c 'c'
  t2 = clock_ns
  r2 = regex_compile "(a+)+b" 6
  ok2 = regex_ok r2
  m2 = regex_is_match r2 (bytes_ptr s1000c) (bytes_len s1000c)
  t3 = clock_ns

  # Bomb 3: (a|aa)+b on "a"*1000 + "c" -> MUST NOT MATCH
  t4 = clock_ns
  r3 = regex_compile "(a|aa)+b" 8
  ok3 = regex_ok r3
  m3 = regex_is_match r3 (bytes_ptr s1000c) (bytes_len s1000c)
  t5 = clock_ns

  # Bomb 4: ([a-zA-Z]+)*$ on "a"*1000 + "!" -> MUST MATCH empty at (1001, 1001) in O(N*M)
  # (backtracking engines hang at sp=0 for 2^1000 steps before ever reaching sp=1001!)
  s1000bang = bytes_new 1008
  for i in 0..1000
    bytes_push_u8 s1000bang 'a'
  end
  bytes_push_u8 s1000bang '!'
  t6 = clock_ns
  r4 = regex_compile "([a-zA-Z]+)*$" 13
  ok4 = regex_ok r4
  m4 = regex_find r4 (bytes_ptr s1000bang) (bytes_len s1000bang) caps
  c4_s = vec_get caps 0
  c4_e = vec_get caps 1
  t7 = clock_ns

  # Bomb 5: ^([a-zA-Z]+)*$ on "a"*1000 + "!" -> MUST NOT MATCH in O(N*M)
  t8 = clock_ns
  r5 = regex_compile "^([a-zA-Z]+)*$" 14
  ok5 = regex_ok r5
  m5 = regex_is_match r5 (bytes_ptr s1000bang) (bytes_len s1000bang)
  t9 = clock_ns

  bytes_push out "B1 " 3
  bytes_push_i64 out ok1
  bytes_push_u8 out ' '
  bytes_push_i64 out m1
  bytes_push_u8 out ' '
  bytes_push_i64 out c1_s
  bytes_push_u8 out ' '
  bytes_push_i64 out c1_e
  bytes_push_u8 out ' '
  bytes_push_i64 out (t1 - t0)
  bytes_push_u8 out 10

  bytes_push out "B2 " 3
  bytes_push_i64 out ok2
  bytes_push_u8 out ' '
  bytes_push_i64 out m2
  bytes_push_u8 out ' '
  bytes_push_i64 out (t3 - t2)
  bytes_push_u8 out 10

  bytes_push out "B3 " 3
  bytes_push_i64 out ok3
  bytes_push_u8 out ' '
  bytes_push_i64 out m3
  bytes_push_u8 out ' '
  bytes_push_i64 out (t5 - t4)
  bytes_push_u8 out 10

  bytes_push out "B4 " 3
  bytes_push_i64 out ok4
  bytes_push_u8 out ' '
  bytes_push_i64 out m4
  bytes_push_u8 out ' '
  bytes_push_i64 out c4_s
  bytes_push_u8 out ' '
  bytes_push_i64 out c4_e
  bytes_push_u8 out ' '
  bytes_push_i64 out (t7 - t6)
  bytes_push_u8 out 10

  bytes_push out "B5 " 3
  bytes_push_i64 out ok5
  bytes_push_u8 out ' '
  bytes_push_i64 out m5
  bytes_push_u8 out ' '
  bytes_push_i64 out (t9 - t8)
  bytes_push_u8 out 10

  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0

io main ()
  argc = arg_count
  if argc < 1
    exit 1
  end
  op_p = arg_ptr 0
  op_l = arg_len 0
  if (str_eq op_p op_l "redos") != 0
    rc = __e2e_run_redos
    exit rc
  end
  if (str_eq op_p op_l "batch") != 0
    if argc < 3
      exit 1
    end
    rc = __e2e_run_batch (arg_ptr 1) (arg_len 1) (arg_ptr 2) (arg_len 2)
    exit rc
  end
  exit 2
"#
    );

    let driver_parsed = ultra_ir::parse_module(&driver_src).expect("parse AOT regex helper");
    assert!(
        driver_parsed.externs.is_empty(),
        "AOT regex helper must remain ext:0"
    );
    let driver_checked = ultra_check::check_module(driver_parsed).expect("check AOT regex helper");
    build_aot_executable(&driver_checked, &[], &helper_exe).expect("build AOT regex helper");
    helper_exe
}

#[test]
fn std_regex_differential_vs_python_and_redos_immunity() {
    // 0. Verify standalone `std/regex.ultra` is 100% pure UltraLang (`ext:0`),
    //    contains ZERO calls to C runtime `regex_match`, has >= 12 inline tests,
    //    and passes full static checking.
    assert!(
        !REGEX_STD_SRC.contains("regex_match"),
        "std/regex.ultra must not invoke C runtime `regex_match` builtin"
    );
    let parsed = ultra_ir::parse_module(REGEX_STD_SRC).expect("parse std/regex.ultra");
    assert!(
        parsed.externs.is_empty(),
        "std/regex.ultra must remain 100% pure UltraLang (ext:0)"
    );
    assert!(
        parsed.tests.len() >= 12,
        "std/regex.ultra must contain >= 12 inline tests (found {})",
        parsed.tests.len()
    );
    let inline_test_count = parsed.tests.len();
    ultra_check::check_module(parsed).expect("check std/regex.ultra");

    // 1. Build AOT helper wrapping `std/regex.ultra` (zero edits to parser.rs!).
    let work_dir = unique_tmp("diff");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let helper_exe = build_regex_aot_helper(&work_dir);

    // 2. Run 100+ differential test cases vs Python `re.search` & `re.subn`.
    let py_script = r#"
import os
import re
import struct
import subprocess
import sys

helper = sys.argv[1]
work = sys.argv[2]

batch_in = os.path.join(work, "batch.bin")
batch_out = os.path.join(work, "batch.out")

# (pat, txt, start_pos)
find_cases = [
    # --- Literals & dot ---
    ("hello", "say hello world", 0),
    ("hello", "say hell world", 0),
    ("hello", "", 0),
    ("", "", 0),
    ("", "abc", 0),
    ("", "abc", 2),
    ("a.c", "abc", 0),
    ("a.c", "a-c", 0),
    ("a.c", "a\nc", 0),
    ("a.c", "ac", 0),
    ("...", "ab\ncde", 0),
    (r"1\.5\+2\*3\?\(\)\[\]\{\}\|\^\$\\", r"1.5+2*3?()[]{}|^$\\", 0),
    (r"1\.5", "1X5", 0),
    (r"a\nb\tc\rd", "a\nb\tc\rd", 0),

    # --- Anchors ^ and $ ---
    ("^abc", "abcdef", 0),
    ("^abc", "xabc", 0),
    ("^abc", "abcabc", 0),
    ("^abc", "abcabc", 3),
    ("xyz$", "123xyz", 0),
    ("xyz$", "xyz1", 0),
    ("^exact$", "exact", 0),
    ("^exact$", "exact!", 0),
    ("^exact$", " exact", 0),
    ("^$", "", 0),
    ("^$", "a", 0),
    ("^a|b$", "aXX", 0),
    ("^a|b$", "XXb", 0),
    ("^a|b$", "XaX", 0),
    ("^(?:a|b)$", "b", 0),
    ("^(?:a|b)$", "ab", 0),
    ("$", "abc", 0),
    ("$", "abc", 3),
    ("^", "abc", 0),
    ("^", "abc", 1),

    # --- Quantifiers *, +, ?, *?, +?, ?? ---
    ("a*", "aaa", 0),
    ("a*", "baa", 0),
    ("a*?", "aaa", 0),
    ("a+", "baaaac", 0),
    ("a+?", "baaaac", 0),
    ("a+?", "bbb", 0),
    ("ab?", "ab", 0),
    ("ab?", "a", 0),
    ("ab??", "ab", 0),
    ("a.*b", "axbyb", 0),
    ("a.*?b", "axbyb", 0),
    ("<.*>", "<a><b><c>", 0),
    ("<.*?>", "<a><b><c>", 0),
    (".*", "line1\nline2", 0),
    ("(a+)(a+)", "aaaa", 0),
    ("(a+?)(a+)", "aaaa", 0),
    ("(a+?)(a+?)", "aaaa", 0),
    ("(a+)(a+?)", "aaaa", 0),

    # --- Bounded quantifiers {m}, {m,}, {m,n}, {,n}, lazy ---
    ("^a{3}$", "aa", 0),
    ("^a{3}$", "aaa", 0),
    ("^a{3}$", "aaaa", 0),
    ("^a{2,}$", "a", 0),
    ("^a{2,}$", "aa", 0),
    ("^a{2,}$", "aaaaa", 0),
    ("a{2,4}", "baaaaa", 0),
    ("a{2,4}?", "baaaaa", 0),
    ("a{2,}?", "baaaaa", 0),
    ("a{,3}", "aaaaa", 0),
    ("^ab{0}c$", "ac", 0),
    ("^ab{0}c$", "abc", 0),
    ("^a{0,0}$", "", 0),
    ("(ab){3}", "ababab", 0),
    ("(ab|c){2,4}", "cababc", 0),
    ("(a?){5}a{5}", "aaaaa", 0),
    ("(a?){10}a{10}", "aaaaaaaaaa", 0),

    # --- Alternation & precedence ---
    ("a|ab", "ab", 0),
    ("ab|a", "ab", 0),
    ("foo|foobar", "foobar", 0),
    ("foobar|foo", "foobar", 0),
    ("a|", "a", 0),
    ("a|", "b", 0),
    ("|a", "a", 0),
    ("^(?:cat|dog)s?$", "dogs", 0),
    ("^(?:cat|dog)s?$", "cat", 0),
    ("^(?:cat|dog)s?$", "bird", 0),
    ("(?:a|bb|ccc)+", "abbcccbb", 0),

    # --- Character classes & negation ---
    ("^[a-z0-9_]+$", "ultra_42", 0),
    ("^[a-z0-9_]+$", "Ultra_42", 0),
    ("^[^0-9]+$", "hello!", 0),
    ("^[^0-9]+$", "abc3", 0),
    ("^[]a-]+$", "]a-]", 0),
    ("^[^]a]+$", "xyz", 0),
    ("^[^]a]+$", "x]z", 0),
    ("^[-a]+$", "-a-a", 0),
    ("^[a-z-0]+$", "az-0", 0),
    (r"^[a\-z]+$", "a-z", 0),
    (r"^[a\-z]+$", "b", 0),
    (r"^[\d_]+$", "12_34", 0),
    (r"^[\d_]+$", "12a34", 0),
    (r"[^\s,]+", "  , alpha,beta", 0),
    ("[a-fA-F0-9]{4,8}", "0xDEADBEEF!", 0),

    # --- Shorthand escapes \d \D \w \W \s \S ---
    (r"\d+", "id=98765!", 0),
    (r"^\D+$", "abc-_", 0),
    (r"^\D+$", "ab3c", 0),
    (r"^\w+$", "Abc_09", 0),
    (r"^\w+$", "a-b", 0),
    (r"\W+", "foo---bar", 0),
    (r"^\S+\s+\S+$", "hi \t\nbye", 0),
    (r"^\s*(\w+)\s*=\s*(-?\d+)\s*$", "  count = -42  ", 0),

    # --- Capture groups (1..9), nested, optional, non-capturing ---
    (r"(\d{4})-(\d{2})-(\d{2})", "date: 2025-12-19 ok", 0),
    ("((a+)(b)?)c", "aaac", 0),
    ("((a+)(b)?)c", "aaabc", 0),
    (r"(?:foo)-(\w+)-(?:bar)-(\d+)", "foo-alpha-bar-77", 0),
    ("(cat)|(dog)", "my dog", 0),
    ("(cat)|(dog)", "my cat", 0),
    ("((a)|b)*", "ab", 0),
    ("((a)b|c)*", "abc", 0),
    ("()a", "a", 0),
    ("(a)(b)(c)(d)(e)(f)(g)(h)(i)", "abcdefghi", 0),

    # --- Real-world patterns ---
    (r"^(https?)://([^/:]+)(?::(\d+))?(/[^\s?]*)?(?:\?(\S*))?$", "https://example.com:8443/v1/api?k=1", 0),
    (r"^(https?)://([^/:]+)(?::(\d+))?(/[^\s?]*)?(?:\?(\S*))?$", "http://localhost/health", 0),
    (r"^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+([0-9A-Za-z.-]+))?$", "1.2.3-rc.1+build.45", 0),
    (r"^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$", "192.168.0.255", 0),
    (r"^\[(\d{4}-\d{2}-\d{2}) (\d{2}:\d{2}:\d{2})\] (INFO|WARN|ERROR): (.*)$", "[2025-12-19 11:45:00] WARN: disk 90%", 0),
    (r"^([A-Za-z0-9-]+):\s*(.*)$", "Content-Type: application/json", 0),
    (r'(\w+)\s*=\s*"([^"]*)"', 'env="prod" port="8080"', 0),
    (r'(\w+)\s*=\s*"([^"]*)"', 'env="prod" port="8080"', 10),
]

# (pat, txt, py_rep, ultra_rep)
replace_cases = [
    ("cat", "cat and cat", "dog", "dog"),
    ("xyz", "hello world", "!", "!"),
    (r"(\w+)=(\d+)", "x=10, y=200", r"\2:\1", "$2:$1"),
    (r"(\w+)=(\d+)", "x=10, y=200", r"\2:\1", r"\2:\1"),
    (r"(\w+)=(\d+)", "x=10, y=200", r"\g<0>->$\1", "$0->$$$1"),
    (r"(\d{4})-(\d{2})-(\d{2})", "A 2025-07-04 B 1999-12-31 C", r"\3/\2/\1", r"\3/\2/\1"),
    (r"(a)(b)?", "a ab", r"[\1:\2]", "[$1:$2]"),
    (r"<[^>]+>", "<b>hi</b> <i>world</i>", "", ""),
    (r"\s+", "a   b\t\nc", " ", " "),
    # Zero-length match progress parity vs Python 3 `re.subn`
    ("a*", "aba", "X", "X"),
    ("a*", "bb", "X", "X"),
    ("a*", "", "X", "X"),
    ("a*", "a", "X", "X"),
    ("", "abc", "-", "-"),
    ("^", "abc", ">", ">"),
    ("$", "abc", "<", "<"),
    ("a?", "aba", "X", "X"),
]

# Invalid patterns that MUST be rejected (`regex_ok == 0`)
invalid_patterns = [
    "(unclosed",
    "unopened)",
    "((a)",
    "[unclosed",
    "[]",
    "[^]",
    "[z-a]",
    r"[\d-z]",
    r"[a-\d]",
    "*leading",
    "+leading",
    "?leading",
    "{2}leading",
    "a{5,2}",
    "a{65}",
    "a**",
    "a*??",
    "a{2}{3}",
    "trailing\\",
    "(?bad)",
    r"\q",
]

# Serialize batch file
buf = bytearray()
for pat, txt, sp in find_cases:
    pb = pat.encode("utf-8")
    tb = txt.encode("utf-8")
    buf.extend(b"F")
    buf.extend(struct.pack("<I", len(pb)))
    buf.extend(pb)
    buf.extend(struct.pack("<I", len(tb)))
    buf.extend(tb)
    buf.extend(struct.pack("<I", sp))

for pat, txt, _py_rep, ultra_rep in replace_cases:
    pb = pat.encode("utf-8")
    tb = txt.encode("utf-8")
    rb = ultra_rep.encode("utf-8")
    buf.extend(b"R")
    buf.extend(struct.pack("<I", len(pb)))
    buf.extend(pb)
    buf.extend(struct.pack("<I", len(tb)))
    buf.extend(tb)
    buf.extend(struct.pack("<I", len(rb)))
    buf.extend(rb)

for pat in invalid_patterns:
    pb = pat.encode("utf-8")
    buf.extend(b"C")
    buf.extend(struct.pack("<I", len(pb)))
    buf.extend(pb)

with open(batch_in, "wb") as f:
    f.write(buf)

proc = subprocess.run([helper, "batch", batch_in, batch_out], capture_output=True)
assert proc.returncode == 0, f"batch failed rc={proc.returncode}: {proc.stderr!r}"

with open(batch_out, "rb") as f:
    raw_out = f.read()

# Parse output lines carefully (REPL payloads may contain newlines!)
pos = 0
passed = 0
total = 0

def read_line():
    global pos
    nl = raw_out.index(b"\n", pos)
    line = raw_out[pos:nl].decode("utf-8")
    pos = nl + 1
    return line

# 1. Compare find_cases against Python `re.compile(pat, re.ASCII).search(txt, sp)`
for idx, (pat, txt, sp) in enumerate(find_cases):
    total += 1
    line = read_line()
    py_re = re.compile(pat, re.ASCII)
    py_m = py_re.search(txt, sp)
    if py_m is None:
        assert line == "NOMATCH", f"find[{idx}] pat={pat!r} txt={txt!r} sp={sp}: expected NOMATCH, got {line!r}"
    else:
        assert line.startswith("MATCH "), f"find[{idx}] pat={pat!r} txt={txt!r} sp={sp}: expected MATCH, got {line!r}"
        vals = [int(x) for x in line.split()[1:]]
        assert len(vals) == 20, f"find[{idx}] expected 20 capture ints, got {len(vals)}"
        expected = []
        for g in range(10):
            if g <= py_re.groups:
                s, e = py_m.span(g)
                expected.extend([s, e])
            else:
                expected.extend([-1, -1])
        assert vals == expected, (
            f"find[{idx}] pat={pat!r} txt={txt!r} sp={sp}:\n"
            f"  ultra   = {vals}\n"
            f"  python  = {expected}"
        )
    passed += 1

# 2. Compare replace_cases against Python `re.compile(pat, re.ASCII).subn(py_rep, txt)`
for idx, (pat, txt, py_rep, ultra_rep) in enumerate(replace_cases):
    total += 1
    assert raw_out[pos:pos+5] == b"REPL ", f"replace[{idx}] unexpected prefix: {raw_out[pos:pos+30]!r}"
    colon = raw_out.index(b":", pos)
    hdr = raw_out[pos+5:colon].decode("utf-8").split()
    u_cnt = int(hdr[0])
    u_len = int(hdr[1])
    payload = raw_out[colon+1:colon+1+u_len].decode("utf-8")
    assert raw_out[colon+1+u_len:colon+2+u_len] == b"\n"
    pos = colon + 2 + u_len

    py_out, py_cnt = re.compile(pat, re.ASCII).subn(py_rep, txt)
    assert u_cnt == py_cnt and payload == py_out, (
        f"replace[{idx}] pat={pat!r} txt={txt!r} rep={ultra_rep!r}:\n"
        f"  ultra  = ({payload!r}, {u_cnt})\n"
        f"  python = ({py_out!r}, {py_cnt})"
    )
    passed += 1

# 3. Verify all invalid patterns are cleanly rejected
for idx, pat in enumerate(invalid_patterns):
    total += 1
    line = read_line()
    assert line == "ERR", f"invalid[{idx}] pat={pat!r}: expected ERR, got {line!r}"
    # Also verify Python rejects syntax errors (excluding our intentional >64 quantifier cap & a{2}{3})
    if pat not in ("a{65}", "a{2}{3}"):
        try:
            re.compile(pat)
            raise AssertionError(f"Python unexpectedly compiled {pat!r}")
        except re.error:
            pass
    passed += 1

assert pos == len(raw_out), f"trailing unparsed bytes: {len(raw_out) - pos}"
print(f"PYTHON_DIFF_PARITY {passed}/{total} (find={len(find_cases)}, replace={len(replace_cases)}, invalid={len(invalid_patterns)})")
"#;

    let py_out = Command::new("python3")
        .arg("-c")
        .arg(py_script)
        .arg(&helper_exe)
        .arg(&work_dir)
        .output()
        .expect("run Python differential regex harness");
    let py_stdout = String::from_utf8_lossy(&py_out.stdout);
    let py_stderr = String::from_utf8_lossy(&py_out.stderr);
    assert!(
        py_out.status.success(),
        "Python differential harness failed:\nstdout:\n{py_stdout}\nstderr:\n{py_stderr}"
    );

    // 3. Adversarial ReDoS Bomb Benchmark — ALL 4 bombs in linear time O(N * M), TOTAL < 25 ms!
    let t_wall_start = Instant::now();
    let redos_out = Command::new(&helper_exe)
        .arg("redos")
        .output()
        .expect("run ReDoS bomb benchmark");
    let wall_ms = t_wall_start.elapsed().as_secs_f64() * 1000.0;
    let redos_stdout = String::from_utf8_lossy(&redos_out.stdout);
    let redos_stderr = String::from_utf8_lossy(&redos_out.stderr);
    assert!(
        redos_out.status.success(),
        "ReDoS benchmark failed:\nstdout:\n{redos_stdout}\nstderr:\n{redos_stderr}"
    );

    let lines: Vec<&str> = redos_stdout.lines().collect();
    assert_eq!(lines.len(), 5, "expected 5 ReDoS bomb lines, got: {lines:?}");

    // Parse B1: "B1 ok m s0 e0 ns"
    let b1: Vec<i64> = lines[0]
        .split_whitespace()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(b1[0], 1, "B1 compile ok");
    assert_eq!(b1[1], 1, "B1 (a?){{30}}a{{30}} must match 30 'a's");
    assert_eq!((b1[2], b1[3]), (0, 30), "B1 span must be (0, 30)");
    let b1_ms = b1[4] as f64 / 1_000_000.0;

    // Parse B2: "B2 ok m ns"
    let b2: Vec<i64> = lines[1]
        .split_whitespace()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!((b2[0], b2[1]), (1, 0), "B2 (a+)+b on a*1000+c must NOT match");
    let b2_ms = b2[2] as f64 / 1_000_000.0;

    // Parse B3: "B3 ok m ns"
    let b3: Vec<i64> = lines[2]
        .split_whitespace()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!((b3[0], b3[1]), (1, 0), "B3 (a|aa)+b on a*1000+c must NOT match");
    let b3_ms = b3[2] as f64 / 1_000_000.0;

    // Parse B4: "B4 ok m s0 e0 ns" — unanchored ([a-zA-Z]+)*$ matches empty at (1001, 1001)
    let b4: Vec<i64> = lines[3]
        .split_whitespace()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(
        (b4[0], b4[1], b4[2], b4[3]),
        (1, 1, 1001, 1001),
        "B4 ([a-zA-Z]+)*$ on a*1000+! must match empty at (1001, 1001) like Python re.search"
    );
    let b4_ms = b4[4] as f64 / 1_000_000.0;

    // Parse B5: "B5 ok m ns" — anchored ^([a-zA-Z]+)*$ must NOT match
    let b5: Vec<i64> = lines[4]
        .split_whitespace()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(
        (b5[0], b5[1]),
        (1, 0),
        "B5 ^([a-zA-Z]+)*$ on a*1000+! must NOT match"
    );
    let b5_ms = b5[2] as f64 / 1_000_000.0;

    let engine_total_ms = b1_ms + b2_ms + b3_ms + b4_ms + b5_ms;
    println!(
        "{}\nINLINE_TESTS: {} (ext:0)\nREDOS_ENGINE_TOTAL: {:.3} ms (wall={:.3} ms) | B1((a?){{30}}a{{30}})={:.3}ms | B2((a+)+b x1000)={:.3}ms | B3((a|aa)+b x1000)={:.3}ms | B4(([a-zA-Z]+)*$ x1000)={:.3}ms | B5(^([a-zA-Z]+)*$ x1000)={:.3}ms",
        py_stdout.trim(),
        inline_test_count,
        engine_total_ms,
        wall_ms,
        b1_ms,
        b2_ms,
        b3_ms,
        b4_ms,
        b5_ms
    );

    assert!(
        engine_total_ms < 25.0,
        "ReDoS bombs exceeded 25 ms engine budget: {engine_total_ms:.3} ms"
    );
    assert!(
        wall_ms < 25.0,
        "ReDoS bombs exceeded 25 ms wall-clock budget: {wall_ms:.3} ms"
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
