use std::collections::HashMap;
use std::ffi::c_void;
use std::process::Command;
use ultra_jit::aot::build_aot_executable;
use ultra_jit::{IoHostVtable, NativeEffectfulIoFn, NativeIoFn, UltraJit};

const JSON_STD_SRC: &str = include_str!("../../../lib/std/json.ultra");

#[derive(Clone, Copy)]
enum CompiledIoEntry {
    Pure(NativeIoFn),
    Effectful(NativeEffectfulIoFn),
}

struct JitDispatchCtx {
    ios: Vec<CompiledIoEntry>,
    bufs: Vec<Box<[u8]>>,
}

extern "C" fn stub_reg_get(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn stub_tbl_has(_: *mut c_void, _: usize, _: i64) -> i64 {
    0
}
extern "C" fn stub_tbl_get(_: *mut c_void, _: usize, _: i64, _: usize) -> i64 {
    0
}
extern "C" fn stub_tbl_count(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn stub_rel_count(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn stub_step_tx(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
extern "C" fn stub_ext_call(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
#[allow(unsafe_code)]
extern "C" fn host_io_call(
    ctx: *mut c_void,
    io_idx: usize,
    args_ptr: *const i64,
    _argc: usize,
) -> i64 {
    // SAFETY: `ctx` points to a valid `JitDispatchCtx`; copy the function pointer before
    // recursing so no shared borrow overlaps a nested `host_buf_alloc` mutable borrow.
    let entry = unsafe { (&*ctx.cast::<JitDispatchCtx>()).ios[io_idx] };
    match entry {
        CompiledIoEntry::Pure(f) => f(args_ptr),
        CompiledIoEntry::Effectful(f) => f(ctx, &JSON_VTABLE, args_ptr),
    }
}
extern "C" fn stub_fn_call(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
#[allow(unsafe_code)]
extern "C" fn host_buf_alloc(ctx: *mut c_void, size: usize) -> i64 {
    // SAFETY: `ctx` points to a valid `JitDispatchCtx` for the duration of `CompiledJson::call`.
    let dispatch = unsafe { &mut *(ctx.cast::<JitDispatchCtx>()) };
    let mut buf = vec![0u8; size.max(8)].into_boxed_slice();
    let ptr = buf.as_mut_ptr() as i64;
    dispatch.bufs.push(buf);
    ptr
}
#[allow(unsafe_code)]
extern "C" fn host_buf_op(_: *mut c_void, kind: u32, buf_ptr: i64, off: i64, val: i64) -> i64 {
    if buf_ptr == 0 || off < 0 {
        return 0;
    }
    let p = (buf_ptr as usize + off as usize) as *mut u8;
    // SAFETY: `buf_ptr` was allocated by `host_buf_alloc` with sufficient space for struct fields.
    unsafe {
        match kind {
            0 => {
                p.cast::<i32>().write_unaligned(val as i32);
                0
            }
            1 => {
                p.cast::<i64>().write_unaligned(val);
                0
            }
            2 => {
                p.write(val as u8);
                0
            }
            3 => i64::from(p.cast::<u32>().read_unaligned()),
            4 => p.cast::<i64>().read_unaligned(),
            5 => i64::from(p.read()),
            _ => 0,
        }
    }
}
extern "C" fn stub_arg_op(_: *mut c_void, _: u32, _: i64) -> i64 {
    0
}
extern "C" fn stub_hotswap_poll(_: *mut c_void) -> i64 {
    0
}
extern "C" fn stub_for_tbl_begin(_: *mut c_void, _: usize, _: *mut i64) -> *const i64 {
    std::ptr::null()
}
extern "C" fn stub_for_tbl_end(_: *mut c_void) {}

static JSON_VTABLE: IoHostVtable = IoHostVtable {
    reg_get: stub_reg_get,
    tbl_has: stub_tbl_has,
    tbl_get: stub_tbl_get,
    tbl_count: stub_tbl_count,
    rel_count: stub_rel_count,
    step_tx: stub_step_tx,
    ext_call: stub_ext_call,
    io_call: host_io_call,
    fn_call: stub_fn_call,
    buf_alloc: host_buf_alloc,
    buf_op: host_buf_op,
    arg_op: stub_arg_op,
    hotswap_poll: stub_hotswap_poll,
    for_tbl_begin: stub_for_tbl_begin,
    for_tbl_end: stub_for_tbl_end,
};

struct CompiledJson {
    _jit: UltraJit,
    ctx: Box<JitDispatchCtx>,
    by_name: HashMap<String, usize>,
}

impl CompiledJson {
    fn compile() -> Self {
        let jit_src = format!(
            r#"{JSON_STD_SRC}

io __e2e_parse_ok (ptr, len)
  doc = json_parse ptr len
  return json_ok doc
"#
        );
        let parsed = ultra_ir::parse_module(&jit_src).expect("parse std/json.ultra wrapper");
        assert!(parsed.externs.is_empty());
        let checked = ultra_check::check_module(parsed).expect("check std/json.ultra wrapper");
        let hash = checked.module.content_hash();

        let mut jit = UltraJit::new().expect("init UltraJit");
        jit.compile_module(&checked).expect("compile std/json.ultra");

        let mut ios = Vec::with_capacity(checked.module.ios.len());
        let mut by_name = HashMap::with_capacity(checked.module.ios.len());
        for (idx, io_def) in checked.module.ios.iter().enumerate() {
            let entry = if let Some(f) = jit.get_native_io(hash, &io_def.name) {
                CompiledIoEntry::Pure(f)
            } else if let Some(f) = jit.get_native_effectful_io(hash, &io_def.name) {
                CompiledIoEntry::Effectful(f)
            } else {
                panic!("missing JIT-compiled io `{}`", io_def.name);
            };
            ios.push(entry);
            by_name.insert(io_def.name.clone(), idx);
        }

        Self {
            _jit: jit,
            ctx: Box::new(JitDispatchCtx {
                ios,
                bufs: Vec::new(),
            }),
            by_name,
        }
    }

    fn call(&mut self, name: &str, args: &[i64]) -> i64 {
        let idx = self.by_name[name];
        let entry = self.ctx.ios[idx];
        let ctx_ptr = (&mut *self.ctx as *mut JitDispatchCtx).cast::<c_void>();
        match entry {
            CompiledIoEntry::Pure(f) => f(args.as_ptr()),
            CompiledIoEntry::Effectful(f) => f(ctx_ptr, &JSON_VTABLE, args.as_ptr()),
        }
    }
}

fn unique_tmp(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_json_e2e_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

#[test]
fn std_json_differential_rfc8259_vs_serde_json() {
    // 0. Verify standalone `std/json.ultra` parses as 100% pure UltraLang (`ext:0`),
    //    contains >= 10 native inline tests, and passes full static checking.
    let parsed = ultra_ir::parse_module(JSON_STD_SRC).expect("parse std/json.ultra");
    assert!(
        parsed.externs.is_empty(),
        "std/json.ultra must remain 100% pure UltraLang (ext:0)"
    );
    assert!(
        parsed.tests.len() >= 10,
        "std/json.ultra must contain >= 10 inline tests (found {})",
        parsed.tests.len()
    );
    ultra_check::check_module(parsed).expect("check std/json.ultra");

    // 1. Compile `std/json.ultra` to native Cranelift JIT.
    let mut engine = CompiledJson::compile();

    // 2. Construct 100+ differential RFC 8259 cases (36 valid + 68 adversarial invalid = 104 cases).
    let depth_64_arr = format!("{}1{}", "[".repeat(64), "]".repeat(64));
    let depth_200_arr = format!("{}1{}", "[".repeat(200), "]".repeat(200));
    let depth_200_obj = format!("{}0{}", "{\"a\":".repeat(200), "}".repeat(200));

    let valid_cases: Vec<(&str, Vec<u8>)> = vec![
        // Primitives & literals
        ("null", b"null".to_vec()),
        ("true", b"true".to_vec()),
        ("false", b"false".to_vec()),
        ("zero", b"0".to_vec()),
        ("neg_zero", b"-0".to_vec()),
        ("pos_int", b"42".to_vec()),
        ("neg_int", b"-123456789".to_vec()),
        ("i64_max", b"9223372036854775807".to_vec()),
        ("i64_min", b"-9223372036854775808".to_vec()),
        ("frac_pi", b"3.141592653589793".to_vec()),
        ("neg_frac", b"-0.000125".to_vec()),
        ("exp_lower", b"1e10".to_vec()),
        ("exp_upper_plus", b"1E+10".to_vec()),
        ("frac_exp_neg", b"1.5e-3".to_vec()),
        ("zero_exp", b"-0.0e+0".to_vec()),
        // Whitespace
        (
            "rfc8259_whitespace_all_four",
            b" \t\r\n { \n \"k\" \t : \r\n [ 1 , 2 , 3 ] } \r\n\t ".to_vec(),
        ),
        // Strings & escapes
        ("empty_str", b"\"\"".to_vec()),
        ("simple_str", b"\"hello, world!\"".to_vec()),
        (
            "all_single_escapes",
            b"\"a\\\"b\\\\c\\/d\\be\\ff\\ng\\rh\\ti\"".to_vec(),
        ),
        (
            "unicode_bmp_escapes",
            b"\"\\u0000\\u001f\\u0041\\u00e9\\u20AC\\uFFFF\"".to_vec(),
        ),
        (
            "unicode_surrogate_emoji",
            b"\"\\uD83D\\uDE00\\uD834\\uDD1E\"".to_vec(),
        ),
        (
            "raw_utf8_multibyte",
            "\"café € 🚀 日本語\"".as_bytes().to_vec(),
        ),
        ("del_0x7f_in_str", vec![b'"', b'a', 0x7F, b'b', b'"']),
        // Containers & complex documents
        ("empty_arr", b"[]".to_vec()),
        ("empty_obj", b"{}".to_vec()),
        (
            "mixed_arr",
            b"[null,true,false,0,-1,3.5,\"str\",[],{}]".to_vec(),
        ),
        ("nested_empty", b"[[[]],[{}],{\"a\":[[],{}]}]".to_vec()),
        ("depth_64_arr", depth_64_arr.into_bytes()),
        ("duplicate_keys", b"{\"a\":1,\"a\":2}".to_vec()),
        ("empty_key", b"{\"\":0}".to_vec()),
        (
            "escaped_keys",
            b"{\"a\\\"b\":1,\"line\\n1\":2,\"\\u006b\":3}".to_vec(),
        ),
        (
            "live_inspect_payload",
            br#"{"epoch":2,"hash":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","history":2,"regs":{"msgs":250,"conns":7,"temp":-15,"retries":3}}"#.to_vec(),
        ),
        (
            "package_manifest",
            br#"{"name":"ultralang","version":"0.60.0","pure":true,"ext":0,"targets":["arm64-macho","arm64-elf","x86_64-elf","wasm32"],"meta":{"ci":null,"bench":[1.2,3.4e-2,-5]}}"#.to_vec(),
        ),
        (
            "geojson_feature",
            br#"{"type":"Feature","geometry":{"type":"Polygon","coordinates":[[[100.0,0.0],[101.0,0.0],[101.0,1.0],[100.0,1.0],[100.0,0.0]]]},"properties":{"name":"zone-1","active":true}}"#.to_vec(),
        ),
        (
            "array_of_objects",
            br#"[{"id":1,"tags":["a","b"],"ok":true},{"id":2,"tags":[],"ok":false},{"id":3,"tags":["x\ty"],"ok":null}]"#.to_vec(),
        ),
        (
            "deep_object_chain",
            br#"{"a":{"b":{"c":{"d":{"e":{"f":{"g":{"h":"leaf"}}}}}}}}"#.to_vec(),
        ),
    ];

    let invalid_cases: Vec<(&str, Vec<u8>)> = vec![
        // Empty & whitespace-only
        ("empty", b"".to_vec()),
        ("spaces_only", b"   ".to_vec()),
        ("ws_only", b"\t\r\n ".to_vec()),
        // Non-RFC 8259 whitespace
        ("vtab_ws", vec![0x0B, b't', b'r', b'u', b'e']),
        ("formfeed_ws", vec![0x0C, b'n', b'u', b'l', b'l']),
        ("nbsp_ws", vec![0xC2, 0xA0, b'1']),
        ("utf8_bom", vec![0xEF, 0xBB, 0xBF, b'{', b'}']),
        // Invalid numbers
        ("leading_zero", b"01".to_vec()),
        ("neg_leading_zero", b"-01".to_vec()),
        ("double_zero", b"00".to_vec()),
        ("leading_plus", b"+1".to_vec()),
        ("bare_minus", b"-".to_vec()),
        ("trailing_dot", b"1.".to_vec()),
        ("leading_dot", b".5".to_vec()),
        ("neg_leading_dot", b"-.5".to_vec()),
        ("dot_then_exp", b"1.e5".to_vec()),
        ("incomplete_exp", b"1e".to_vec()),
        ("incomplete_exp_plus", b"1e+".to_vec()),
        ("incomplete_exp_minus", b"1E-".to_vec()),
        ("bad_exp_char", b"1e+a".to_vec()),
        ("nan_literal", b"NaN".to_vec()),
        ("inf_literal", b"Infinity".to_vec()),
        ("neg_inf_literal", b"-Infinity".to_vec()),
        ("hex_num", b"0x10".to_vec()),
        ("underscore_num", b"1_000".to_vec()),
        // Invalid strings & escapes
        ("unterminated_str", b"\"hello".to_vec()),
        ("single_quoted_str", b"'hello'".to_vec()),
        ("bad_escape_x", b"\"\\x41\"".to_vec()),
        ("bad_escape_a", b"\"\\a\"".to_vec()),
        ("bad_escape_squote", b"\"\\'\"".to_vec()),
        ("truncated_u_escape", b"\"\\u123\"".to_vec()),
        ("nonhex_u_escape", b"\"\\u123g\"".to_vec()),
        ("lone_high_surrogate", b"\"\\uD800\"".to_vec()),
        ("lone_low_surrogate", b"\"\\uDC00\"".to_vec()),
        ("high_surrogate_bad_pair", b"\"\\uD83D\\u0041\"".to_vec()),
        ("unescaped_lf_in_str", vec![b'"', b'a', 0x0A, b'b', b'"']),
        ("unescaped_tab_in_str", vec![b'"', b'a', 0x09, b'b', b'"']),
        ("unescaped_nul_in_str", vec![b'"', 0x00, b'"']),
        ("unescaped_us_in_str", vec![b'"', 0x1F, b'"']),
        ("bad_utf8_overlong", vec![b'"', 0xC0, 0xAF, b'"']),
        ("bad_utf8_lone_cont", vec![b'"', 0x80, b'"']),
        ("bad_utf8_truncated", vec![b'"', 0xE2, 0x82, b'"']),
        ("bad_utf8_surrogate", vec![b'"', 0xED, 0xA0, 0x80, b'"']),
        // Invalid literals
        ("capital_true", b"True".to_vec()),
        ("upper_false", b"FALSE".to_vec()),
        ("nil_literal", b"nil".to_vec()),
        ("undefined_literal", b"undefined".to_vec()),
        ("truncated_true", b"tru".to_vec()),
        // Invalid arrays & objects
        ("arr_trailing_comma", b"[1,]".to_vec()),
        ("arr_leading_comma", b"[,1]".to_vec()),
        ("arr_double_comma", b"[1,,2]".to_vec()),
        ("arr_missing_comma", b"[1 2]".to_vec()),
        ("arr_unclosed", b"[1,2".to_vec()),
        ("stray_rbracket", b"]".to_vec()),
        ("obj_trailing_comma", b"{\"a\":1,}".to_vec()),
        ("obj_unquoted_key", b"{a:1}".to_vec()),
        ("obj_single_quoted_key", b"{'a':1}".to_vec()),
        ("obj_numeric_key", b"{1:2}".to_vec()),
        ("obj_missing_colon", b"{\"a\" 1}".to_vec()),
        ("obj_missing_val", b"{\"a\":}".to_vec()),
        ("obj_unclosed", b"{\"a\":1".to_vec()),
        ("mismatched_brackets", b"[}".to_vec()),
        // Trailing garbage
        ("trailing_value", b"{} []".to_vec()),
        ("trailing_number", b"123 456".to_vec()),
        ("trailing_bool", b"true false".to_vec()),
        ("trailing_comma_root", b"null,".to_vec()),
        // Stack-overflow deep nesting
        ("deep_200_arr", depth_200_arr.into_bytes()),
        ("deep_200_obj", depth_200_obj.into_bytes()),
    ];

    let total_cases = valid_cases.len() + invalid_cases.len();
    assert!(
        total_cases >= 60,
        "expected >= 60 differential cases, got {total_cases}"
    );

    let mut matched = 0usize;
    for (expected_valid, group) in [(true, &valid_cases), (false, &invalid_cases)] {
        for (name, bytes) in group {
            let serde_ok = serde_json::from_slice::<serde_json::Value>(bytes).is_ok();
            assert_eq!(
                serde_ok, expected_valid,
                "test corpus expectation mismatch vs serde_json for `{name}`"
            );

            let args = [bytes.as_ptr() as i64, bytes.len() as i64];
            let ultra_valid = engine.call("json_is_valid", &args) != 0;
            let ultra_parse_ok = engine.call("__e2e_parse_ok", &args) != 0;

            assert_eq!(
                ultra_valid, serde_ok,
                "DIFFERENTIAL MISMATCH on `{name}`: std/json json_is_valid={ultra_valid}, serde_json={serde_ok}"
            );
            assert_eq!(
                ultra_parse_ok, serde_ok,
                "DIFFERENTIAL MISMATCH on `{name}`: std/json json_parse={ultra_parse_ok}, serde_json={serde_ok}"
            );
            matched += 1;
        }
    }

    println!(
        "DIFF_SERDE_JSON_PARITY: {matched}/{total_cases} (valid={}, invalid={}, 100.0% 1:1 agreement)",
        valid_cases.len(),
        invalid_cases.len()
    );
}

#[test]
fn std_json_writer_roundtrip_ultra_and_serde_json_e2e() {
    let work_dir = unique_tmp("writer_roundtrip");
    std::fs::create_dir_all(&work_dir).expect("create work dir");
    let out_json_path = work_dir.join("roundtrip.json");
    let driver_exe = work_dir.join("json_writer_driver");
    let p_out = out_json_path.to_str().expect("utf8 path");

    // Pure-UltraLang AOT driver (`ext:0`):
    // 1. Writes a complex JSON object containing quotes, backslashes, newlines, tabs, CR,
    //    BS, FF, control chars (0x00, 0x07, 0x1F), multibyte UTF-8, extreme i64s, bools,
    //    null, nested array, and nested object with an escaped key.
    // 2. Validates & parses its own output with `std/json.ultra` and checks every field!
    // 3. Writes the JSON bytes to disk so Rust `serde_json` independently parses & verifies
    //    exact field-for-field equality!
    let driver_src = format!(
        r#"{JSON_STD_SRC}

io __e2e_fail (code)
  b = bytes_new 32
  bytes_push b "FAIL:" 5
  bytes_push_i64 b code
  bytes_push_u8 b 10
  io_write 2 (bytes_ptr b) (bytes_len b)
  return code

io main ()
  # Tricky string: quotes, backslash, \n, \t, \r, \b(8), \f(12), NUL(0), BEL(7), US(31), and UTF-8 "café € 🚀"
  msg = bytes_new 64
  bytes_push msg "hi \"quoted\" \\ path\n\t\r" 21
  bytes_push_u8 msg 8
  bytes_push_u8 msg 12
  bytes_push_u8 msg 0
  bytes_push_u8 msg 7
  bytes_push_u8 msg 31
  bytes_push msg "caf" 3
  bytes_push_u8 msg 0xC3; bytes_push_u8 msg 0xA9
  bytes_push_u8 msg ' '
  bytes_push_u8 msg 0xE2; bytes_push_u8 msg 0x82; bytes_push_u8 msg 0xAC
  bytes_push_u8 msg ' '
  bytes_push_u8 msg 0xF0; bytes_push_u8 msg 0x9F; bytes_push_u8 msg 0x9A; bytes_push_u8 msg 0x80

  out = bytes_new 512
  bytes_push_u8 out '{{'
  json_write_kv_str out "msg" 3 (bytes_ptr msg) (bytes_len msg) 0
  json_write_kv_i64 out "min_i64" 7 ((-9223372036854775807) - 1) 1
  json_write_kv_i64 out "max_i64" 7 9223372036854775807 1
  json_write_kv_i64 out "neg" 3 -42 1
  json_write_kv_i64 out "zero" 4 0 1
  json_write_kv_bool out "ok" 2 1 1
  json_write_kv_bool out "fail" 4 0 1

  bytes_push_u8 out ','
  json_write_str out "nothing" 7
  bytes_push_u8 out ':'
  json_write_null out

  bytes_push_u8 out ','
  json_write_str out "nums" 4
  bytes_push_u8 out ':'
  bytes_push_u8 out '['
  json_write_i64 out 10
  bytes_push_u8 out ','
  json_write_i64 out -20
  bytes_push_u8 out ','
  json_write_i64 out 30
  bytes_push_u8 out ']'

  bytes_push_u8 out ','
  json_write_str out "meta" 4
  bytes_push_u8 out ':'
  bytes_push_u8 out '{{'
  json_write_kv_str out "k\"1" 3 "v\\1\n2" 5 0
  json_write_kv_bool out "pure" 4 1 1
  bytes_push_u8 out '}}'

  bytes_push_u8 out '}}'

  # Self-check inside pure UltraLang!
  if (json_is_valid (bytes_ptr out) (bytes_len out)) != 1
    return (__e2e_fail 10)
  end
  doc = json_parse (bytes_ptr out) (bytes_len out)
  if (json_ok doc) != 1
    return (__e2e_fail 11)
  end
  r = json_root doc
  if (json_kind doc r) != (JSON_OBJ) || (json_len doc r) != 10
    return (__e2e_fail 12)
  end

  dec = bytes_new 64
  if (json_as_str doc (json_get doc r "msg" 3) dec) != 1
    return (__e2e_fail 13)
  end
  if (bytes_len dec) != (bytes_len msg) || (mem_eq (bytes_ptr dec) (bytes_ptr msg) (bytes_len msg)) != 1
    return (__e2e_fail 14)
  end
  if (json_as_i64 doc (json_get doc r "min_i64" 7) 0) != ((-9223372036854775807) - 1)
    return (__e2e_fail 15)
  end
  if (json_as_i64 doc (json_get doc r "max_i64" 7) 0) != 9223372036854775807
    return (__e2e_fail 16)
  end
  if (json_as_i64 doc (json_get doc r "neg" 3) 0) != -42
    return (__e2e_fail 17)
  end
  if (json_as_i64 doc (json_get doc r "zero" 4) -1) != 0
    return (__e2e_fail 18)
  end
  if (json_as_bool doc (json_get doc r "ok" 2)) != 1 || (json_as_bool doc (json_get doc r "fail" 4)) != 0
    return (__e2e_fail 19)
  end
  if (json_kind doc (json_get doc r "nothing" 7)) != (JSON_NULL)
    return (__e2e_fail 20)
  end

  nums = json_get doc r "nums" 4
  if (json_kind doc nums) != (JSON_ARR) || (json_len doc nums) != 3
    return (__e2e_fail 21)
  end
  if (json_as_i64 doc (json_at doc nums 0) 0) != 10 || (json_as_i64 doc (json_at doc nums 1) 0) != -20 || (json_as_i64 doc (json_at doc nums 2) 0) != 30
    return (__e2e_fail 22)
  end

  meta = json_get doc r "meta" 4
  if (json_kind doc meta) != (JSON_OBJ) || (json_len doc meta) != 2
    return (__e2e_fail 23)
  end
  dec2 = bytes_new 32
  if (json_as_str doc (json_get doc meta "k\"1" 3) dec2) != 1
    return (__e2e_fail 24)
  end
  if (str_eq (bytes_ptr dec2) (bytes_len dec2) "v\\1\n2") == 0
    return (__e2e_fail 25)
  end
  if (json_as_bool doc (json_get doc meta "pure" 4)) != 1
    return (__e2e_fail 26)
  end

  if (file_write "{p_out}" {p_out_len} (bytes_ptr out) (bytes_len out)) != 0
    return (__e2e_fail 27)
  end
  io_write 1 "WRITER_AOT_OK\n" 14
  return 0
"#,
        p_out_len = p_out.len(),
    );

    let parsed = ultra_ir::parse_module(&driver_src).expect("parse writer driver");
    assert!(parsed.externs.is_empty(), "writer driver must be ext:0");
    let checked = ultra_check::check_module(parsed).expect("check writer driver");
    build_aot_executable(&checked, &[], &driver_exe).expect("build AOT writer driver");

    let run = Command::new(&driver_exe)
        .output()
        .expect("run AOT writer driver");
    assert!(
        run.status.success() && run.stdout == b"WRITER_AOT_OK\n",
        "AOT writer driver failed (exit={:?}): stdout={:?} stderr={}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    // Independently parse emitted JSON with Rust `serde_json` and assert exact equality!
    let raw_bytes = std::fs::read(&out_json_path).expect("read emitted roundtrip.json");
    let val: serde_json::Value =
        serde_json::from_slice(&raw_bytes).expect("serde_json must parse std/json writer output");

    let expected_msg = "hi \"quoted\" \\ path\n\t\r\u{0008}\u{000C}\u{0000}\u{0007}\u{001F}café € 🚀";
    assert_eq!(val["msg"].as_str(), Some(expected_msg));
    assert_eq!(val["min_i64"].as_i64(), Some(i64::MIN));
    assert_eq!(val["max_i64"].as_i64(), Some(i64::MAX));
    assert_eq!(val["neg"].as_i64(), Some(-42));
    assert_eq!(val["zero"].as_i64(), Some(0));
    assert_eq!(val["ok"].as_bool(), Some(true));
    assert_eq!(val["fail"].as_bool(), Some(false));
    assert!(val["nothing"].is_null());
    assert_eq!(
        val["nums"],
        serde_json::json!([10, -20, 30]),
        "nested array mismatch"
    );
    assert_eq!(val["meta"]["k\"1"].as_str(), Some("v\\1\n2"));
    assert_eq!(val["meta"]["pure"].as_bool(), Some(true));

    println!(
        "WRITER_ROUNDTRIP_OK: emitted {} bytes, verified byte-exact in both std/json.ultra (AOT) and serde_json",
        raw_bytes.len()
    );

    let _ = std::fs::remove_dir_all(&work_dir);
}
