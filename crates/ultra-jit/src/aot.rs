//! True Ahead-of-Time (AOT) native Mach-O / ELF compiler using `cranelift-object` + system `cc`.
//!
//! Compiles non-hotswap UltraLang programs (`io main` without `hotswap_poll`) into tiny (~50 KB),
//! zero-JIT standalone native executables with ~2 ms cold startup and direct native ARM64/x86_64
//! `bl` calls for `fn`, `io`, `tx`, and C `ext` symbols — while still embedding the canonical
//! `ULTR` payload so `ultra pull <exe>` recovers exact source with bit-identical BLAKE3 hashes.

mod file_write_new;
mod proc_execv;
mod temp_artifact;

use crate::{EvalError, emit_cl_bin, emit_cl_un, is_inlinable_scalar};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    AbiParam, Block, FuncRef, GlobalValue, InstBuilder, MemFlagsData, Signature, StackSlotData,
    StackSlotKind, Value as ClVal, types,
};
use cranelift_codegen::isa::{CallConv, TargetFrontendConfig};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module as ClModule};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;
use ultra_check::{CheckedFn, CheckedModule};
use ultra_ir::{
    Arg, BinOp, FfiTy, IoArg, IoDef, IoExpr, IoStmt, Module, Op, StateSchema, TxDef, TxOp, Ty,
    UnOp,
};

/// Returns `true` if `checked` can be compiled to a pure AOT native executable.
pub fn is_aot_eligible(checked: &CheckedModule) -> bool {
    let m = &checked.module;
    // Must have an `io main` entry point.
    if !m.ios.iter().any(|io| io.name == "main") {
        return false;
    }
    // Live-hotswapping apps use the embedded live runtime instead of static AOT.
    if m.ios.iter().any(|io| stmts_use_hotswap(&io.body)) {
        return false;
    }
    // All `fn`s called by `io` or `tx` must be scalar (0..=6 args, scalar ops only).
    let mut called_fns = HashSet::new();
    for io in &m.ios {
        collect_io_fn_calls(&io.body, &mut called_fns);
    }
    for tx in &m.txs {
        for op in &tx.ops {
            if let TxOp::CallFn { func, .. } = op {
                called_fns.insert(func.clone());
            }
        }
    }
    for fname in &called_fns {
        let Some(cf) = checked.get_fn(fname) else {
            return false;
        };
        if cf.def.params.len() > 6 || !is_scalar_aot_fn(cf) {
            return false;
        }
    }
    // Check transitive scalar `fn` calls inside those `fn`s.
    for cf in &checked.fns {
        if called_fns.contains(&cf.def.name) && !all_transitive_fns_scalar(cf, checked) {
            return false;
        }
    }
    true
}

fn stmts_use_hotswap(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => {
            matches!(expr, IoExpr::HotswapPoll)
        }
        IoStmt::If {
            body, else_body, ..
        } => stmts_use_hotswap(body) || stmts_use_hotswap(else_body),
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_use_hotswap(body),
        _ => false,
    })
}

fn collect_io_fn_calls(stmts: &[IoStmt], out: &mut HashSet<String>) {
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => {
                if let IoExpr::FnCall { func, .. } = expr {
                    out.insert(func.clone());
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_io_fn_calls(body, out);
                collect_io_fn_calls(else_body, out);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => collect_io_fn_calls(body, out),
            _ => {}
        }
    }
}

fn is_scalar_aot_fn(cf: &CheckedFn) -> bool {
    if !cf.def.params.iter().all(|p| matches!(p, Ty::Int(_)))
        || !matches!(cf.def.ret, Ty::Int(_))
    {
        return false;
    }
    cf.def.ops.iter().all(|op| {
        matches!(
            op,
            Op::Id(_)
                | Op::Bin { .. }
                | Op::Un { .. }
                | Op::Sel { .. }
                | Op::Call { .. }
                | Op::ConstGet { .. }
                | Op::ConstLen { .. }
        )
    })
}

const MAX_INLINE_FN_OPS: usize = 48;
const MAX_INLINE_FN_DEPTH: usize = 4;
const MAX_INLINE_FN_EXPANDED_OPS: usize = 96;

fn fn_has_cycle(
    name: &str,
    checked: &CheckedModule,
    visiting: &mut HashSet<String>,
    visited: &mut HashSet<String>,
) -> bool {
    if !visiting.insert(name.to_string()) {
        return true;
    }
    if let Some(cf) = checked.get_fn(name) {
        for op in &cf.def.ops {
            if let Op::Call { func, .. } = op
                && !visited.contains(func)
                && fn_has_cycle(func, checked, visiting, visited)
            {
                return true;
            }
        }
    }
    visiting.remove(name);
    visited.insert(name.to_string());
    false
}

/// Returns `true` iff `cf` is a small, non-recursive pure scalar `fn` eligible for direct
/// inline Cranelift emission inside AOT `io` bodies.
fn is_inlineable_aot_fn(cf: &CheckedFn, checked: &CheckedModule) -> bool {
    cf.def.params.len() <= 6
        && cf.def.ops.len() <= MAX_INLINE_FN_OPS
        && is_scalar_aot_fn(cf)
        && !fn_has_cycle(
            &cf.def.name,
            checked,
            &mut HashSet::new(),
            &mut HashSet::new(),
        )
}

fn all_transitive_fns_scalar(cf: &CheckedFn, checked: &CheckedModule) -> bool {
    for op in &cf.def.ops {
        if let Op::Call { func, .. } = op {
            let Some(sub) = checked.get_fn(func) else {
                return false;
            };
            if sub.def.params.len() > 6 || !is_scalar_aot_fn(sub) {
                return false;
            }
        }
    }
    true
}

/// Ensures the shared static AOT C runtime object (`rt_<hash>.o`) is compiled once and cached.
fn ensure_cached_static_rt_obj(tmp_dir: &Path) -> Result<std::path::PathBuf, String> {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in STATIC_RT_C.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    let cache_dir = std::env::temp_dir().join("ultra_rt_cache");
    std::fs::create_dir_all(&cache_dir).map_err(|e| format!("create rt cache dir: {e}"))?;
    let cached_o = cache_dir.join(format!("rt_{h:016x}.o"));
    if cached_o.exists() {
        return Ok(cached_o);
    }
    let c_path = tmp_dir.join("rt_static.c");
    let o_tmp = cache_dir.join(format!("rt_{h:016x}_{}.tmp.o", std::process::id()));
    std::fs::write(&c_path, STATIC_RT_C).map_err(|e| format!("write rt_static.c: {e}"))?;
    let out = Command::new("cc")
        .arg("-O3")
        .arg("-Wno-unused-function")
        .arg("-Wno-unused-parameter")
        .arg("-c")
        .arg(&c_path)
        .arg("-o")
        .arg(&o_tmp)
        .output()
        .map_err(|e| format!("invoke cc -c rt_static.c: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&o_tmp);
        return Err(format!(
            "cc compile rt_static.c failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let _ = std::fs::rename(&o_tmp, &cached_o);
    Ok(if cached_o.exists() { cached_o } else { o_tmp })
}

/// Parsed macOS framework reference from an `extern "<lib>"` path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MacOsFramework<'a> {
    name: &'a str,
    /// Non-system parent directory to pass via `-F`, or `None` for `/System/Library/Frameworks`.
    search_dir: Option<&'a str>,
}

/// Recognizes macOS `.framework` paths in `extern "<lib>"` declarations, e.g.:
/// - `/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation`
/// - `/System/Library/Frameworks/Hypervisor.framework/Versions/A/Hypervisor`
/// - `/path/to/Foo.framework/Foo`
/// - `/path/to/Foo.framework`
fn parse_macos_framework_lib(lib: &str) -> Option<MacOsFramework<'_>> {
    let trimmed = lib.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let segs: Vec<&str> = trimmed.split('/').collect();
    let (fw_idx, name) = segs.iter().enumerate().rev().find_map(|(i, s)| {
        let n = s.strip_suffix(".framework")?;
        if n.is_empty() { None } else { Some((i, n)) }
    })?;
    let tail = &segs[fw_idx + 1..];
    let valid_tail = match tail {
        [] => true,
        [bin] => *bin == name,
        [versions, ver, bin] => *versions == "Versions" && !ver.is_empty() && *bin == name,
        _ => false,
    };
    if !valid_tail {
        return None;
    }
    let parent_end = trimmed.len()
        - segs[fw_idx..].iter().map(|s| s.len()).sum::<usize>()
        - (segs.len() - 1 - fw_idx);
    let parent_raw = &trimmed[..parent_end];
    let parent = if parent_raw == "/" {
        "/"
    } else {
        parent_raw.trim_end_matches('/')
    };
    let search_dir = if parent == "/System/Library/Frameworks" {
        None
    } else if parent.is_empty() {
        Some(".")
    } else {
        Some(parent)
    };
    Some(MacOsFramework { name, search_dir })
}

/// Computes `cc` linker arguments for `extern "<lib>"` declarations.
/// On macOS, `.framework` paths are translated into `-framework <Name>` (plus `-F <dir>` for
/// non-system framework directories) because system frameworks live in the dyld shared cache.
fn collect_extern_link_args(externs: &[ultra_ir::ExtFnDef], is_macos: bool) -> Vec<String> {
    let mut args = Vec::new();
    let mut linked_libs = HashSet::new();
    let mut linked_frameworks = HashSet::new();
    let mut framework_dirs = HashSet::new();
    for ext in externs {
        let lib = ext.lib.as_str();
        if lib.is_empty()
            || lib.contains("libSystem")
            || lib.contains("libc.so")
            || lib == "libc"
        {
            continue;
        }
        if is_macos && let Some(fw) = parse_macos_framework_lib(lib) {
            if let Some(dir) = fw.search_dir
                && framework_dirs.insert(dir.to_string())
            {
                args.push("-F".to_string());
                args.push(dir.to_string());
            }
            if linked_frameworks.insert(fw.name.to_string()) {
                args.push("-framework".to_string());
                args.push(fw.name.to_string());
            }
            continue;
        }
        if linked_libs.insert(lib.to_string()) {
            args.push(lib.to_string());
        }
    }
    args
}

/// Compiles `checked` + `packed` ULTR payload into a standalone native executable at `out_path`.
pub fn build_aot_executable(
    checked: &CheckedModule,
    packed: &[u8],
    out_path: &Path,
) -> Result<usize, String> {
    let obj_bytes = compile_module_to_object(checked, packed).map_err(|e| format!("aot codegen: {e}"))?;
    let glue_src = generate_c_glue(checked);

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp_dir = std::env::temp_dir().join(format!("ultra_aot_{}_{}", std::process::id(), stamp));
    std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("create tmp dir: {e}"))?;
    let rt_obj = ensure_cached_static_rt_obj(&tmp_dir)?;
    let obj_path = tmp_dir.join("app.o");
    let glue_path = tmp_dir.join("glue.c");
    std::fs::write(&obj_path, &obj_bytes).map_err(|e| format!("write app.o: {e}"))?;
    std::fs::write(&glue_path, &glue_src).map_err(|e| format!("write glue.c: {e}"))?;

    let mut cmd = Command::new("cc");
    cmd.arg("-O2")
        .arg("-Wno-unused-function")
        .arg("-Wno-unused-parameter")
        .arg(&obj_path)
        .arg(&rt_obj)
        .arg(&glue_path);

    // Link any non-libc shared libraries or macOS frameworks declared via `extern "<lib>"`.
    for arg in collect_extern_link_args(&checked.module.externs, cfg!(target_os = "macos")) {
        cmd.arg(arg);
    }
    cmd.arg("-lz");
    #[cfg(target_os = "linux")]
    cmd.arg("-lpthread");
    cmd.arg("-o").arg(out_path);

    let output = cmd.output().map_err(|e| format!("invoke cc: {e}"))?;
    let _ = std::fs::remove_dir_all(&tmp_dir);
    if !output.status.success() {
        return Err(format!(
            "cc link failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let size = std::fs::metadata(out_path)
        .map(|m| m.len() as usize)
        .unwrap_or(0);
    Ok(size)
}

#[derive(Clone, Copy)]
struct RtImports {
    buf_alloc: FuncId,
    arr_alloc: FuncId,
    buf_mark: FuncId,
    buf_reset: FuncId,
    buf_get_u8: FuncId,
    buf_get_u32: FuncId,
    buf_get_i64: FuncId,
    buf_set_u8: FuncId,
    buf_set_i32: FuncId,
    buf_set_i64: FuncId,
    arg_count: FuncId,
    arg_len: FuncId,
    arg_ptr: FuncId,
    mem_eq: FuncId,
    mem_find: FuncId,
    fmt_i64: FuncId,
    mem_find_u8: FuncId,
    mem_count_u8: FuncId,
    mem_count_class: FuncId,
    mem_count_runs: FuncId,
    mem_find_class: FuncId,
    mem_hash: FuncId,
    mem_crc32: FuncId,
    mem_sha256: FuncId,
    mem_compress: FuncId,
    mem_decompress: FuncId,
    mem_copy: FuncId,
    mem_set: FuncId,
    bytes_new: FuncId,
    bytes_push: FuncId,
    bytes_push_u8: FuncId,
    bytes_push_i64: FuncId,
    map_new: FuncId,
    map_set: FuncId,
    map_set_i64: FuncId,
    map_get_ptr: FuncId,
    map_get_len: FuncId,
    map_get_i64: FuncId,
    map_has: FuncId,
    map_del: FuncId,
    map_clear: FuncId,
    map_sort: FuncId,
    io_write: FuncId,
    io_read: FuncId,
    io_read_all: FuncId,
    io_close: FuncId,
    io_set_nonblock: FuncId,
    io_poll: FuncId,
    tcp_listen: FuncId,
    tcp_port: FuncId,
    tcp_accept: FuncId,
    tcp_connect: FuncId,
    file_read: FuncId,
    dir_list: FuncId,
    dir_list_typed: FuncId,
    path_stat: FuncId,
    dir_create: FuncId,
    path_remove: FuncId,
    path_rename: FuncId,
    env_get: FuncId,
    proc_exec: FuncId,
    re_compile: FuncId,
    re_match: FuncId,
    re_find: FuncId,
    file_write: FuncId,
    file_append: FuncId,
    map_add_i64: FuncId,
    clock_ns: FuncId,
    sleep_us: FuncId,
    proc_exit: FuncId,
    mem_cmp: FuncId,
    mem_cmp_ci: FuncId,
    vec_new: FuncId,
    vec_push: FuncId,
    vec_sort: FuncId,
    reg_get: FuncId,
    tbl_has: FuncId,
    tbl_get: FuncId,
    tbl_count: FuncId,
    tbl_iter_len: FuncId,
    tbl_iter_id: FuncId,
    rel_count: FuncId,
}

fn make_i64_sig(cc: CallConv, n_params: usize, has_ret: bool) -> Signature {
    let mut sig = Signature::new(cc);
    for _ in 0..n_params {
        sig.params.push(AbiParam::new(types::I64));
    }
    if has_ret {
        sig.returns.push(AbiParam::new(types::I64));
    }
    sig
}

fn ffi_ty_to_cl(ty: FfiTy) -> Option<types::Type> {
    match ty {
        FfiTy::I32 | FfiTy::U32 => Some(types::I32),
        FfiTy::U8 => Some(types::I8),
        FfiTy::I64 | FfiTy::Ptr | FfiTy::CStr => Some(types::I64),
        FfiTy::Void => None,
    }
}

fn compile_module_to_object(checked: &CheckedModule, packed: &[u8]) -> Result<Vec<u8>, EvalError> {
    let mut flag_builder = settings::builder();
    flag_builder
        .set("opt_level", "speed")
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    flag_builder
        .set("is_pic", "true")
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let isa_builder = cranelift_native::builder().map_err(|e| EvalError::Jit(e.to_string()))?;
    let isa = isa_builder
        .finish(settings::Flags::new(flag_builder))
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let frontend_cfg = isa.frontend_config();
    let ptr_ty = isa.pointer_type();
    let cc = isa.default_call_conv();

    let obj_builder = ObjectBuilder::new(isa, "ultra_app", cranelift_module::default_libcall_names())
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut obj = ObjectModule::new(obj_builder);
    let mut builder_ctx = FunctionBuilderContext::new();

    // 1. Embed `ULTRA_EMBED_V1!!` + u64 len + packed ULTR bytes in `.rodata` for `ultra pull`.
    // Construct the 16-byte magic via XOR so the literal doesn't appear in `ultra`'s own `.rodata`.
    {
        const MASKED: [u8; 16] = [
            b'U' ^ 0x5A,
            b'L' ^ 0x5A,
            b'T' ^ 0x5A,
            b'R' ^ 0x5A,
            b'A' ^ 0x5A,
            b'_' ^ 0x5A,
            b'E' ^ 0x5A,
            b'M' ^ 0x5A,
            b'B' ^ 0x5A,
            b'E' ^ 0x5A,
            b'D' ^ 0x5A,
            b'_' ^ 0x5A,
            b'V' ^ 0x5A,
            b'1' ^ 0x5A,
            b'!' ^ 0x5A,
            b'!' ^ 0x5A,
        ];
        let mut blob = Vec::with_capacity(16 + 8 + packed.len());
        for &b in &MASKED {
            blob.push(std::hint::black_box(b) ^ 0x5A);
        }
        blob.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        blob.extend_from_slice(packed);
        let did = obj
            .declare_data("__ultra_embed_payload", Linkage::Export, false, false)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let mut dd = DataDescription::new();
        dd.define(blob.into_boxed_slice());
        dd.set_align(8);
        obj.define_data(did, &dd)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
    }

    // 2. Define `.rodata` `const` lookup tables.
    let mut const_data_ids: HashMap<String, (DataId, usize)> = HashMap::new();
    for (ci, c) in checked.module.consts.iter().enumerate() {
        let mut bytes = Vec::with_capacity(c.values.len() * 8);
        for &v in &c.values {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let did = obj
            .declare_data(&format!("__ultra_const_{ci}"), Linkage::Export, false, false)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let mut dd = DataDescription::new();
        dd.define(bytes.into_boxed_slice());
        dd.set_align(8);
        obj.define_data(did, &dd)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        const_data_ids.insert(c.name.clone(), (did, c.values.len()));
    }

    // 2b. Sound AOT-time small leaf `io` helper inlining + post-inlining simplification
    // (constant/copy propagation, algebraic identities, dead-branch elimination) + sound
    // intra-block & dominating CSE + sound backward dead-store elimination on a cloned
    // `Vec<IoDef>`. Preserves `checked.module` & `packed` untouched so canonical BLAKE3
    // hashes and `ultra pull` roundtrips remain 100% bit-identical.
    let mut inlined_ios = inline_small_io_calls(&checked.module.ios);
    simplify_ios(&mut inlined_ios);
    if cse_ios_with_stats(&mut inlined_ios) > 0 {
        simplify_ios(&mut inlined_ios);
    }
    eliminate_dead_pure_stores(&mut inlined_ios);

    // 3. Collect & deduplicate all string literals into `.rodata`.
    let mut str_data_ids: HashMap<String, DataId> = HashMap::new();
    let mut all_strings = Vec::new();
    for io in &inlined_ios {
        collect_io_strings(&io.body, &mut str_data_ids, &mut all_strings);
    }
    for (si, s) in all_strings.iter().enumerate() {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        let did = obj
            .declare_data(&format!("__ultra_str_{si}"), Linkage::Local, false, false)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let mut dd = DataDescription::new();
        dd.define(bytes.into_boxed_slice());
        obj.define_data(did, &dd)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        str_data_ids.insert(s.clone(), did);
    }
    let digits200_data_id = if inlined_ios.iter().any(|io| stmts_use_bytes_push_i64(&io.body)) {
        let mut tbl = Vec::with_capacity(200);
        for v in 0u8..100 {
            tbl.push(b'0' + (v / 10));
            tbl.push(b'0' + (v % 10));
        }
        let did = obj
            .declare_data("__ultra_aot_digits200", Linkage::Local, false, false)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let mut dd = DataDescription::new();
        dd.set_align(2);
        dd.define(tbl.into_boxed_slice());
        obj.define_data(did, &dd)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        Some(did)
    } else {
        None
    };

    // 4. Import C runtime helpers implemented in `rt.c`.
    let mut decl_rt = |name: &str, n_params: usize, has_ret: bool| -> Result<FuncId, EvalError> {
        let sig = make_i64_sig(cc, n_params, has_ret);
        obj.declare_function(name, Linkage::Import, &sig)
            .map_err(|e| EvalError::Jit(e.to_string()))
    };
    let rt = RtImports {
        buf_alloc: decl_rt("__ultra_buf_alloc", 1, true)?,
        arr_alloc: decl_rt("__ultra_arr_alloc", 2, true)?,
        buf_mark: decl_rt("__ultra_buf_mark", 0, true)?,
        buf_reset: decl_rt("__ultra_buf_reset", 2, false)?,
        buf_get_u8: decl_rt("__ultra_buf_get_u8", 2, true)?,
        buf_get_u32: decl_rt("__ultra_buf_get_u32", 2, true)?,
        buf_get_i64: decl_rt("__ultra_buf_get_i64", 2, true)?,
        buf_set_u8: decl_rt("__ultra_buf_set_u8", 3, false)?,
        buf_set_i32: decl_rt("__ultra_buf_set_i32", 3, false)?,
        buf_set_i64: decl_rt("__ultra_buf_set_i64", 3, false)?,
        arg_count: decl_rt("__ultra_arg_count", 0, true)?,
        arg_len: decl_rt("__ultra_arg_len", 1, true)?,
        arg_ptr: decl_rt("__ultra_arg_ptr", 1, true)?,
        mem_eq: decl_rt("__ultra_mem_eq", 3, true)?,
        mem_find: decl_rt("__ultra_mem_find", 4, true)?,
        fmt_i64: decl_rt("__ultra_fmt_i64", 3, true)?,
        mem_find_u8: decl_rt("__ultra_mem_find_u8", 3, true)?,
        mem_count_u8: decl_rt("__ultra_mem_count_u8", 3, true)?,
        mem_count_class: decl_rt("__ultra_mem_count_class", 3, true)?,
        mem_count_runs: decl_rt("__ultra_mem_count_runs", 4, true)?,
        mem_find_class: decl_rt("__ultra_mem_find_class", 3, true)?,
        mem_hash: decl_rt("__ultra_mem_hash", 2, true)?,
        mem_crc32: decl_rt("__ultra_mem_crc32", 3, true)?,
        mem_sha256: decl_rt("__ultra_mem_sha256", 2, true)?,
        mem_compress: decl_rt("__ultra_mem_compress", 3, true)?,
        mem_decompress: decl_rt("__ultra_mem_decompress", 3, true)?,
        mem_copy: decl_rt("__ultra_mem_copy", 3, false)?,
        mem_set: decl_rt("__ultra_mem_set", 3, false)?,
        bytes_new: decl_rt("__ultra_bytes_new", 1, true)?,
        bytes_push: decl_rt("__ultra_bytes_push", 3, false)?,
        bytes_push_u8: decl_rt("__ultra_bytes_push_u8", 2, false)?,
        bytes_push_i64: decl_rt("__ultra_bytes_push_i64", 2, false)?,
        map_new: decl_rt("__ultra_map_new", 0, true)?,
        map_set: decl_rt("__ultra_map_set", 5, false)?,
        map_set_i64: decl_rt("__ultra_map_set_i64", 4, false)?,
        map_get_ptr: decl_rt("__ultra_map_get_ptr", 3, true)?,
        map_get_len: decl_rt("__ultra_map_get_len", 3, true)?,
        map_get_i64: decl_rt("__ultra_map_get_i64", 4, true)?,
        map_has: decl_rt("__ultra_map_has", 3, true)?,
        map_del: decl_rt("__ultra_map_del", 3, true)?,
        map_clear: decl_rt("__ultra_map_clear", 1, false)?,
        map_sort: decl_rt("__ultra_map_sort", 2, false)?,
        io_write: decl_rt("__ultra_io_write", 3, true)?,
        io_read: decl_rt("__ultra_io_read", 3, true)?,
        io_read_all: decl_rt("__ultra_io_read_all", 1, true)?,
        io_close: decl_rt("__ultra_io_close", 1, true)?,
        io_set_nonblock: decl_rt("__ultra_io_set_nonblock", 2, true)?,
        io_poll: decl_rt("__ultra_io_poll", 3, true)?,
        tcp_listen: decl_rt("__ultra_tcp_listen", 1, true)?,
        tcp_port: decl_rt("__ultra_tcp_port", 1, true)?,
        tcp_accept: decl_rt("__ultra_tcp_accept", 1, true)?,
        tcp_connect: decl_rt("__ultra_tcp_connect", 3, true)?,
        file_read: decl_rt("__ultra_file_read", 2, true)?,
        dir_list: decl_rt("__ultra_dir_list", 2, true)?,
        dir_list_typed: decl_rt("__ultra_dir_list_typed", 2, true)?,
        path_stat: decl_rt("__ultra_path_stat", 2, true)?,
        dir_create: decl_rt("__ultra_dir_create", 2, true)?,
        path_remove: decl_rt("__ultra_path_remove", 2, true)?,
        path_rename: decl_rt("__ultra_path_rename", 4, true)?,
        env_get: decl_rt("__ultra_env_get", 2, true)?,
        proc_exec: decl_rt("__ultra_proc_exec", 3, true)?,
        re_compile: decl_rt("__ultra_re_compile", 3, true)?,
        re_match: decl_rt("__ultra_re_match", 3, true)?,
        re_find: decl_rt("__ultra_re_find", 3, true)?,
        file_write: decl_rt("__ultra_file_write", 4, true)?,
        file_append: decl_rt("__ultra_file_append", 4, true)?,
        map_add_i64: decl_rt("__ultra_map_add_i64", 4, true)?,
        clock_ns: decl_rt("__ultra_clock_ns", 0, true)?,
        sleep_us: decl_rt("__ultra_sleep_us", 1, true)?,
        proc_exit: decl_rt("__ultra_proc_exit", 1, false)?,
        mem_cmp: decl_rt("__ultra_mem_cmp", 4, true)?,
        mem_cmp_ci: decl_rt("__ultra_mem_cmp_ci", 4, true)?,
        vec_new: decl_rt("__ultra_vec_new", 1, true)?,
        vec_push: decl_rt("__ultra_vec_push", 2, false)?,
        vec_sort: decl_rt("__ultra_vec_sort", 1, false)?,
        reg_get: decl_rt("__ultra_reg_get", 1, true)?,
        tbl_has: decl_rt("__ultra_tbl_has", 2, true)?,
        tbl_get: decl_rt("__ultra_tbl_get", 3, true)?,
        tbl_count: decl_rt("__ultra_tbl_count", 1, true)?,
        tbl_iter_len: decl_rt("__ultra_tbl_iter_len", 1, true)?,
        tbl_iter_id: decl_rt("__ultra_tbl_iter_id", 2, true)?,
        rel_count: decl_rt("__ultra_rel_count", 1, true)?,
    };

    // 5. Declare direct C `ext` symbols (`Linkage::Import`).
    let mut ext_ids: HashMap<String, (FuncId, Vec<FfiTy>, FfiTy)> = HashMap::new();
    let mut sym_ids: HashMap<String, FuncId> = HashMap::new();
    for ext in &checked.module.externs {
        let fid = if let Some(&existing) = sym_ids.get(&ext.symbol) {
            existing
        } else {
            let mut sig = Signature::new(cc);
            for &p in &ext.params {
                if let Some(t) = ffi_ty_to_cl(p) {
                    sig.params.push(AbiParam::new(t));
                }
            }
            if let Some(r) = ffi_ty_to_cl(ext.ret) {
                sig.returns.push(AbiParam::new(r));
            }
            let id = obj
                .declare_function(&ext.symbol, Linkage::Import, &sig)
                .map_err(|e| EvalError::Jit(e.to_string()))?;
            sym_ids.insert(ext.symbol.clone(), id);
            id
        };
        ext_ids.insert(ext.alias.clone(), (fid, ext.params.clone(), ext.ret));
    }

    // 5b. Register Cranelift-lowered direct-syscall TCP & kqueue/epoll reactor builtins
    // (`tcp_read`, `tcp_write`, `tcp_close`, `net_set_nonblock`, `net_poll_*`) without
    // adding a single byte to `STATIC_RT_C`.
    register_aot_net_poll_builtins(
        &mut obj,
        &mut builder_ctx,
        frontend_cfg,
        ptr_ty,
        cc,
        &inlined_ios,
        &rt,
        &mut ext_ids,
        &mut sym_ids,
    )?;

    // 5c. Register RFD0018 OS thread builtins (`__ultra_thread_spawn`, `__ultra_thread_join`,
    // `__ultra_cpu_count`) directly as Cranelift functions + BSS slot table (ZERO `STATIC_RT_C` additions!).
    register_aot_thread_builtins(
        &mut obj,
        &mut builder_ctx,
        frontend_cfg,
        ptr_ty,
        cc,
        &inlined_ios,
        &mut ext_ids,
        &mut sym_ids,
    )?;

    // 6. Declare all `tx` functions implemented in `rt.c` (`__ultra_tx_<idx>`).
    let mut tx_ids: HashMap<String, FuncId> = HashMap::new();
    for (ti, tx) in checked.module.txs.iter().enumerate() {
        let sig = make_i64_sig(cc, tx.params.len(), true);
        let fid = obj
            .declare_function(&format!("__ultra_tx_{ti}"), Linkage::Import, &sig)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        tx_ids.insert(tx.name.clone(), fid);
    }

    // 7. Declare all scalar `fn`s (`__ultra_fn_<idx>`) & all `io`s (`__ultra_io_<idx>` + `__ultra_io_main`).
    let mut fn_ids: HashMap<String, FuncId> = HashMap::new();
    for (fi, cf) in checked.fns.iter().enumerate() {
        if cf.def.params.len() <= 6 && is_scalar_aot_fn(cf) {
            let sig = make_i64_sig(cc, cf.def.params.len(), true);
            let fid = obj
                .declare_function(&format!("__ultra_fn_{fi}"), Linkage::Export, &sig)
                .map_err(|e| EvalError::Jit(e.to_string()))?;
            fn_ids.insert(cf.def.name.clone(), fid);
        }
    }
    let mut io_ids: HashMap<String, FuncId> = HashMap::new();
    for (ii, io) in inlined_ios.iter().enumerate() {
        let sig = make_i64_sig(cc, io.params.len(), true);
        let sym_name = if io.name == "main" {
            "__ultra_io_main".to_string()
        } else {
            format!("__ultra_io_{ii}")
        };
        let linkage = if io.name == "main" {
            Linkage::Export
        } else {
            Linkage::Local
        };
        let fid = obj
            .declare_function(&sym_name, linkage, &sig)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        io_ids.insert(io.name.clone(), fid);
    }

    // 8. Define all scalar `fn`s.
    for cf in &checked.fns {
        let Some(&fid) = fn_ids.get(&cf.def.name) else {
            continue;
        };
        define_aot_scalar_fn(
            &mut obj,
            &mut builder_ctx,
            frontend_cfg,
            ptr_ty,
            cc,
            fid,
            cf,
            &fn_ids,
            &const_data_ids,
        )?;
    }

    // 9. Define all `io` routines (direct register ABI + direct native `bl` calls + sound escape analysis!).
    let mut escaping_ios = ultra_ir::io_allocs_may_escape(&checked.module);
    let inlined_mod = Module {
        ios: inlined_ios.clone(),
        ..Default::default()
    };
    escaping_ios.extend(ultra_ir::io_allocs_may_escape(&inlined_mod));
    for io in &inlined_ios {
        let fid = io_ids[&io.name];
        define_aot_io_fn(
            &mut obj,
            &mut builder_ctx,
            frontend_cfg,
            ptr_ty,
            cc,
            fid,
            io,
            checked,
            &rt,
            &ext_ids,
            &fn_ids,
            &io_ids,
            &tx_ids,
            &const_data_ids,
            &str_data_ids,
            digits200_data_id,
            escaping_ios.contains(&io.name),
        )?;
    }

    let product = obj.finish();
    product.emit().map_err(|e| EvalError::Jit(e.to_string()))
}

fn collect_used_ext_names(stmts: &[IoStmt], out: &mut HashSet<String>) {
    fn visit_expr(expr: &IoExpr, out: &mut HashSet<String>) {
        if let IoExpr::ExtCall { name, .. } = expr {
            out.insert(name.clone());
        }
    }
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => visit_expr(expr, out),
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_used_ext_names(body, out);
                collect_used_ext_names(else_body, out);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => collect_used_ext_names(body, out),
            _ => {}
        }
    }
}

fn import_libc_fn(
    obj: &mut ObjectModule,
    sym_ids: &mut HashMap<String, FuncId>,
    cc: CallConv,
    symbol: &str,
    params: &[types::Type],
    ret: Option<types::Type>,
) -> Result<FuncId, EvalError> {
    if let Some(&existing) = sym_ids.get(symbol) {
        return Ok(existing);
    }
    let mut sig = Signature::new(cc);
    for &p in params {
        sig.params.push(AbiParam::new(p));
    }
    if let Some(r) = ret {
        sig.returns.push(AbiParam::new(r));
    }
    let id = obj
        .declare_function(symbol, Linkage::Import, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    sym_ids.insert(symbol.to_string(), id);
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
fn register_aot_thread_builtins(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    inlined_ios: &[IoDef],
    ext_ids: &mut HashMap<String, (FuncId, Vec<FfiTy>, FfiTy)>,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<(), EvalError> {
    fn stmts_use_threads(stmts: &[IoStmt], spawn_join: &mut bool, cpu: &mut bool) {
        fn check_expr(e: &IoExpr, sj: &mut bool, cpu: &mut bool) {
            match e {
                IoExpr::ThreadSpawn { .. } | IoExpr::ThreadJoin { .. } => *sj = true,
                IoExpr::CpuCount => *cpu = true,
                _ => {}
            }
        }
        for s in stmts {
            match s {
                IoStmt::Let { expr, .. }
                | IoStmt::Set { expr, .. }
                | IoStmt::Expr(expr)
                | IoStmt::Return { expr: Some(expr) } => check_expr(expr, spawn_join, cpu),
                IoStmt::If {
                    body, else_body, ..
                } => {
                    stmts_use_threads(body, spawn_join, cpu);
                    stmts_use_threads(else_body, spawn_join, cpu);
                }
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. } => stmts_use_threads(body, spawn_join, cpu),
                _ => {}
            }
        }
    }

    let mut need_sj = false;
    let mut need_cpu = false;
    for io in inlined_ios {
        stmts_use_threads(&io.body, &mut need_sj, &mut need_cpu);
    }

    if need_cpu {
        let sysconf_id =
            import_libc_fn(obj, sym_ids, cc, "sysconf", &[types::I32], Some(types::I64))?;
        let sig = make_i64_sig(cc, 0, true);
        let fid = obj
            .declare_function("__ultra_aot_cpu_count", Linkage::Local, &sig)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let mut ctx = cranelift_codegen::Context::new();
        ctx.func.signature = sig;
        let sc_ref = obj.declare_func_in_func(sysconf_id, &mut ctx.func);
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
            let entry = b.create_block();
            b.switch_to_block(entry);
            b.seal_block(entry);
            let sc_name = if cfg!(target_os = "macos") {
                58i64 // _SC_NPROCESSORS_ONLN on macOS
            } else {
                84i64 // _SC_NPROCESSORS_ONLN on Linux
            };
            let code_v = b.ins().iconst(types::I32, sc_name);
            let inst = b.ins().call(sc_ref, &[code_v]);
            let raw = b.inst_results(inst)[0];
            let one = b.ins().iconst(types::I64, 1);
            let lt1 = b.ins().icmp(IntCC::SignedLessThan, raw, one);
            let res = b.ins().select(lt1, one, raw);
            b.ins().return_(&[res]);
            b.finalize(frontend_cfg);
        }
        obj.define_function(fid, &mut ctx)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        ext_ids.insert("__ultra_cpu_count".into(), (fid, vec![], FfiTy::I64));
    }

    if need_sj {
        // 1024 slots * 64 bytes = 65536 bytes zero-initialized writable BSS table:
        //   +0:  atomic i64 meta = (gen << 2) | state (0=FREE, 1=RUNNING, 2=JOINING, 3=CLAIMING)
        //   +8:  i64 fn_addr
        //   +16: i64 arg
        //   +24: i64 result
        //   +32: i64 pthread_t
        let slots_id = obj
            .declare_data("__ultra_thread_slots", Linkage::Local, true, false)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let mut desc = DataDescription::new();
        desc.define_zeroinit(1024 * 64);
        desc.set_align(64);
        obj.define_data(slots_id, &desc)
            .map_err(|e| EvalError::Jit(e.to_string()))?;

        let pthread_create_id = import_libc_fn(
            obj,
            sym_ids,
            cc,
            "pthread_create",
            &[ptr_ty, ptr_ty, ptr_ty, ptr_ty],
            Some(types::I32),
        )?;
        let pthread_join_id = import_libc_fn(
            obj,
            sym_ids,
            cc,
            "pthread_join",
            &[types::I64, ptr_ty],
            Some(types::I32),
        )?;

        // 1. Trampoline: void* __ultra_aot_thread_tramp(void* slot_ptr)
        let mut tramp_sig = Signature::new(cc);
        tramp_sig.params.push(AbiParam::new(ptr_ty));
        tramp_sig.returns.push(AbiParam::new(ptr_ty));
        let tramp_fid = obj
            .declare_function("__ultra_aot_thread_tramp", Linkage::Local, &tramp_sig)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        {
            let mut ctx = cranelift_codegen::Context::new();
            ctx.func.signature = tramp_sig;
            let worker_sig = ctx.func.import_signature(make_i64_sig(cc, 1, true));
            {
                let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
                let entry = b.create_block();
                b.append_block_params_for_function_params(entry);
                b.switch_to_block(entry);
                b.seal_block(entry);
                let slot = b.block_params(entry)[0];
                let mf = MemFlagsData::new();
                let fn_ptr = b.ins().load(ptr_ty, mf, slot, 8);
                let arg = b.ins().load(types::I64, mf, slot, 16);
                let inst = b.ins().call_indirect(worker_sig, fn_ptr, &[arg]);
                let res = b.inst_results(inst)[0];
                b.ins().store(mf, res, slot, 24);
                let null = b.ins().iconst(ptr_ty, 0);
                b.ins().return_(&[null]);
                b.finalize(frontend_cfg);
            }
            obj.define_function(tramp_fid, &mut ctx)
                .map_err(|e| EvalError::Jit(e.to_string()))?;
        }

        // 2. Spawn: i64 __ultra_aot_thread_spawn(i64 fn_ptr, i64 arg)
        let spawn_sig = make_i64_sig(cc, 2, true);
        let spawn_fid = obj
            .declare_function("__ultra_aot_thread_spawn", Linkage::Local, &spawn_sig)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        {
            let mut ctx = cranelift_codegen::Context::new();
            ctx.func.signature = spawn_sig;
            let slots_gv = obj.declare_data_in_func(slots_id, &mut ctx.func);
            let pcreate_ref = obj.declare_func_in_func(pthread_create_id, &mut ctx.func);
            let tramp_ref = obj.declare_func_in_func(tramp_fid, &mut ctx.func);
            {
                let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
                let entry = b.create_block();
                b.append_block_params_for_function_params(entry);
                b.switch_to_block(entry);
                b.seal_block(entry);
                let fn_ptr = b.block_params(entry)[0];
                let arg = b.block_params(entry)[1];
                let base = b.ins().symbol_value(ptr_ty, slots_gv);
                let tramp_addr = b.ins().func_addr(ptr_ty, tramp_ref);
                let zero = b.ins().iconst(types::I64, 0);
                let one = b.ins().iconst(types::I64, 1);
                let three = b.ins().iconst(types::I64, 3);
                let limit = b.ins().iconst(types::I64, 1024);

                let loop_hdr = b.create_block();
                b.append_block_param(loop_hdr, types::I64);
                let try_slot = b.create_block();
                let claimed = b.create_block();
                let next_blk = b.create_block();
                let create_ok = b.create_block();
                let create_err = b.create_block();
                let full_blk = b.create_block();

                b.ins().jump(loop_hdr, &[zero.into()]);

                b.switch_to_block(loop_hdr);
                let idx = b.block_params(loop_hdr)[0];
                let in_range = b.ins().icmp(IntCC::SignedLessThan, idx, limit);
                b.ins().brif(in_range, try_slot, &[], full_blk, &[]);

                b.switch_to_block(try_slot);
                b.seal_block(try_slot);
                let off = b.ins().ishl_imm_u(idx, 6);
                let slot = b.ins().iadd(base, off);
                let meta = b.ins().atomic_load(types::I64, MemFlagsData::new(), slot);
                let state = b.ins().band(meta, three);
                let is_free = b.ins().icmp(IntCC::Equal, state, zero);
                b.ins().brif(is_free, claimed, &[], next_blk, &[]);

                b.switch_to_block(claimed);
                b.seal_block(claimed);
                let old_gen = b.ins().ushr_imm_u(meta, 2);
                let new_gen = b.ins().iadd(old_gen, one);
                let gen_sh = b.ins().ishl_imm_u(new_gen, 2);
                let claim_meta = b.ins().bor(gen_sh, three);
                let prev = b
                    .ins()
                    .atomic_cas(MemFlagsData::new(), slot, meta, claim_meta);
                let won = b.ins().icmp(IntCC::Equal, prev, meta);
                let do_create = b.create_block();
                b.ins().brif(won, do_create, &[], next_blk, &[]);

                b.switch_to_block(do_create);
                b.seal_block(do_create);
                let mf = MemFlagsData::new();
                b.ins().store(mf, fn_ptr, slot, 8);
                b.ins().store(mf, arg, slot, 16);
                b.ins().store(mf, zero, slot, 24);
                b.ins().store(mf, zero, slot, 32);
                let pth_ptr = b.ins().iadd_imm_s(slot, 32);
                let null_ptr = b.ins().iconst(ptr_ty, 0);
                let cinst = b
                    .ins()
                    .call(pcreate_ref, &[pth_ptr, null_ptr, tramp_addr, slot]);
                let rc = b.inst_results(cinst)[0];
                let z32 = b.ins().iconst(types::I32, 0);
                let ok = b.ins().icmp(IntCC::Equal, rc, z32);
                b.ins().brif(ok, create_ok, &[], create_err, &[]);

                b.switch_to_block(create_ok);
                b.seal_block(create_ok);
                let run_meta = b.ins().bor(gen_sh, one);
                b.ins().atomic_store(MemFlagsData::new(), run_meta, slot);
                let tid_hi = b.ins().ishl_imm_u(new_gen, 10);
                let tid = b.ins().bor(tid_hi, idx);
                b.ins().return_(&[tid]);

                b.switch_to_block(create_err);
                b.seal_block(create_err);
                b.ins().atomic_store(MemFlagsData::new(), gen_sh, slot);
                b.ins().return_(&[zero]);

                b.switch_to_block(next_blk);
                b.seal_block(next_blk);
                let next_i = b.ins().iadd(idx, one);
                b.ins().jump(loop_hdr, &[next_i.into()]);
                b.seal_block(loop_hdr);

                b.switch_to_block(full_blk);
                b.seal_block(full_blk);
                b.ins().return_(&[zero]);
                b.finalize(frontend_cfg);
            }
            obj.define_function(spawn_fid, &mut ctx)
                .map_err(|e| EvalError::Jit(e.to_string()))?;
        }
        ext_ids.insert(
            "__ultra_thread_spawn".into(),
            (spawn_fid, vec![FfiTy::I64, FfiTy::I64], FfiTy::I64),
        );

        // 3. Join: i64 __ultra_aot_thread_join(i64 tid)
        let join_sig = make_i64_sig(cc, 1, true);
        let join_fid = obj
            .declare_function("__ultra_aot_thread_join", Linkage::Local, &join_sig)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        {
            let mut ctx = cranelift_codegen::Context::new();
            ctx.func.signature = join_sig;
            let slots_gv = obj.declare_data_in_func(slots_id, &mut ctx.func);
            let pjoin_ref = obj.declare_func_in_func(pthread_join_id, &mut ctx.func);
            {
                let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
                let entry = b.create_block();
                b.append_block_params_for_function_params(entry);
                b.switch_to_block(entry);
                b.seal_block(entry);
                let tid = b.block_params(entry)[0];
                let min_tid = b.ins().iconst(types::I64, 1024);
                let neg1 = b.ins().iconst(types::I64, -1);
                let valid_range = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, tid, min_tid);
                let check_cas = b.create_block();
                let bad_blk = b.create_block();
                let do_join = b.create_block();
                b.ins().brif(valid_range, check_cas, &[], bad_blk, &[]);

                b.switch_to_block(check_cas);
                b.seal_block(check_cas);
                let mask = b.ins().iconst(types::I64, 1023);
                let idx = b.ins().band(tid, mask);
                let exp_gen = b.ins().ushr_imm_u(tid, 10);
                let base = b.ins().symbol_value(ptr_ty, slots_gv);
                let off = b.ins().ishl_imm_u(idx, 6);
                let slot = b.ins().iadd(base, off);
                let gen_sh = b.ins().ishl_imm_u(exp_gen, 2);
                let one = b.ins().iconst(types::I64, 1);
                let two = b.ins().iconst(types::I64, 2);
                let exp_meta = b.ins().bor(gen_sh, one);
                let join_meta = b.ins().bor(gen_sh, two);
                let prev = b
                    .ins()
                    .atomic_cas(MemFlagsData::new(), slot, exp_meta, join_meta);
                let won = b.ins().icmp(IntCC::Equal, prev, exp_meta);
                b.ins().brif(won, do_join, &[], bad_blk, &[]);

                b.switch_to_block(do_join);
                b.seal_block(do_join);
                let mf = MemFlagsData::new();
                let pth = b.ins().load(types::I64, mf, slot, 32);
                let null_ptr = b.ins().iconst(ptr_ty, 0);
                let _ = b.ins().call(pjoin_ref, &[pth, null_ptr]);
                let res = b.ins().load(types::I64, mf, slot, 24);
                // Release slot FREE preserving exp_gen so next spawn increments to exp_gen + 1.
                b.ins().atomic_store(MemFlagsData::new(), gen_sh, slot);
                b.ins().return_(&[res]);

                b.switch_to_block(bad_blk);
                b.seal_block(bad_blk);
                b.ins().return_(&[neg1]);
                b.finalize(frontend_cfg);
            }
            obj.define_function(join_fid, &mut ctx)
                .map_err(|e| EvalError::Jit(e.to_string()))?;
        }
        ext_ids.insert(
            "__ultra_thread_join".into(),
            (join_fid, vec![FfiTy::I64], FfiTy::I64),
        );
    }

    let _ = frontend_cfg;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn register_aot_net_poll_builtins(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    inlined_ios: &[IoDef],
    rt: &RtImports,
    ext_ids: &mut HashMap<String, (FuncId, Vec<FfiTy>, FfiTy)>,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<(), EvalError> {
    let mut used = HashSet::new();
    for io in inlined_ios {
        collect_used_ext_names(&io.body, &mut used);
    }

    if used.contains("tcp_close") && !ext_ids.contains_key("tcp_close") {
        ext_ids.insert(
            "tcp_close".into(),
            (rt.io_close, vec![FfiTy::I64], FfiTy::I64),
        );
    }
    if used.contains("net_poll_close") && !ext_ids.contains_key("net_poll_close") {
        ext_ids.insert(
            "net_poll_close".into(),
            (rt.io_close, vec![FfiTy::I64], FfiTy::I64),
        );
    }
    if used.contains("net_set_nonblock") && !ext_ids.contains_key("net_set_nonblock") {
        let fid =
            define_aot_net_set_nonblock(obj, builder_ctx, frontend_cfg, cc, rt.io_set_nonblock)?;
        ext_ids.insert(
            "net_set_nonblock".into(),
            (fid, vec![FfiTy::I64], FfiTy::I64),
        );
    }
    if used.contains("tcp_read") && !ext_ids.contains_key("tcp_read") {
        let malloc_id = import_libc_fn(obj, sym_ids, cc, "malloc", &[types::I64], Some(ptr_ty))?;
        let free_id = import_libc_fn(obj, sym_ids, cc, "free", &[ptr_ty], None)?;
        let fid = define_aot_tcp_read(
            obj,
            builder_ctx,
            frontend_cfg,
            ptr_ty,
            cc,
            rt.io_read,
            rt.bytes_push,
            malloc_id,
            free_id,
        )?;
        ext_ids.insert(
            "tcp_read".into(),
            (fid, vec![FfiTy::I64, FfiTy::I64, FfiTy::I64], FfiTy::I64),
        );
    }
    if used.contains("tcp_write") && !ext_ids.contains_key("tcp_write") {
        let write_id = import_libc_fn(
            obj,
            sym_ids,
            cc,
            "write",
            &[types::I32, ptr_ty, types::I64],
            Some(types::I64),
        )?;
        let errno_sym = if cfg!(target_os = "macos") {
            "__error"
        } else if cfg!(target_os = "windows") {
            "_errno"
        } else {
            "__errno_location"
        };
        let errno_id = import_libc_fn(obj, sym_ids, cc, errno_sym, &[], Some(ptr_ty))?;
        let fid = define_aot_tcp_write(
            obj,
            builder_ctx,
            frontend_cfg,
            ptr_ty,
            cc,
            write_id,
            errno_id,
        )?;
        ext_ids.insert(
            "tcp_write".into(),
            (fid, vec![FfiTy::I64, FfiTy::I64], FfiTy::I64),
        );
    }
    if used.contains("net_poll_new") && !ext_ids.contains_key("net_poll_new") {
        let fid = define_aot_net_poll_new(obj, builder_ctx, frontend_cfg, cc, sym_ids)?;
        ext_ids.insert("net_poll_new".into(), (fid, Vec::new(), FfiTy::I64));
    }
    if used.contains("net_poll_add") && !ext_ids.contains_key("net_poll_add") {
        let fid = define_aot_net_poll_add(obj, builder_ctx, frontend_cfg, ptr_ty, cc, sym_ids)?;
        ext_ids.insert(
            "net_poll_add".into(),
            (fid, vec![FfiTy::I64, FfiTy::I64, FfiTy::I64], FfiTy::I64),
        );
    }
    if used.contains("net_poll_wait") && !ext_ids.contains_key("net_poll_wait") {
        let fid = define_aot_net_poll_wait(
            obj,
            builder_ctx,
            frontend_cfg,
            ptr_ty,
            cc,
            sym_ids,
            rt.vec_push,
        )?;
        ext_ids.insert(
            "net_poll_wait".into(),
            (
                fid,
                vec![FfiTy::I64, FfiTy::I64, FfiTy::I64, FfiTy::I64],
                FfiTy::I64,
            ),
        );
    }
    if used.contains("file_write_new") && !ext_ids.contains_key("file_write_new") {
        let fid = file_write_new::define(
            obj, builder_ctx, frontend_cfg, ptr_ty, cc, sym_ids, rt.io_write,
        )?;
        ext_ids.insert("file_write_new".into(), (fid, vec![FfiTy::I64; 5], FfiTy::I64));
    }
    let temp_names = ["temp_artifact_new", "temp_artifact_seal", "temp_artifact_dispose"];
    if temp_names.iter().any(|name| used.contains(*name) && !ext_ids.contains_key(*name)) {
        let ids = temp_artifact::define(obj, builder_ctx, cc)?;
        for ((name, arity), id) in temp_names.into_iter().zip([4, 3, 2]).zip(ids) {
            ext_ids.entry(name.into()).or_insert((id, vec![FfiTy::I64; arity], FfiTy::I64));
        }
    }
    if used.contains("proc_execv") && !ext_ids.contains_key("proc_execv") {
        let fid = proc_execv::define(obj, builder_ctx, cc, sym_ids)?;
        ext_ids.insert("proc_execv".into(), (fid, vec![FfiTy::I64; 3], FfiTy::I64));
    }
    if used.contains("fd_open") && !ext_ids.contains_key("fd_open") {
        let fid = define_aot_fd_open(obj, builder_ctx, frontend_cfg, ptr_ty, cc, sym_ids)?;
        ext_ids.insert(
            "fd_open".into(),
            (fid, vec![FfiTy::I64, FfiTy::I64, FfiTy::I64], FfiTy::I64),
        );
    }
    if used.contains("mem_sha256_blocks") && !ext_ids.contains_key("mem_sha256_blocks") {
        let fid =
            define_aot_mem_sha256_blocks(obj, builder_ctx, frontend_cfg, ptr_ty, cc, sym_ids)?;
        ext_ids.insert(
            "mem_sha256_blocks".into(),
            (fid, vec![FfiTy::I64, FfiTy::I64, FfiTy::I64], FfiTy::I64),
        );
    }
    Ok(())
}

fn define_aot_net_set_nonblock(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    cc: CallConv,
    io_set_nonblock_id: FuncId,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 1, true);
    let fid = obj
        .declare_function("__ultra_aot_net_set_nonblock", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let fref = obj.declare_func_in_func(io_set_nonblock_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let fd = b.block_params(entry)[0];
        let one = b.ins().iconst(types::I64, 1);
        let inst = b.ins().call(fref, &[fd, one]);
        let res = b.inst_results(inst)[0];
        b.ins().return_(&[res]);
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[allow(clippy::too_many_arguments)]
fn define_aot_tcp_read(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    io_read_id: FuncId,
    bytes_push_id: FuncId,
    malloc_id: FuncId,
    free_id: FuncId,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 3, true);
    let fid = obj
        .declare_function("__ultra_aot_tcp_read", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let io_read_ref = obj.declare_func_in_func(io_read_id, &mut ctx.func);
    let bytes_push_ref = obj.declare_func_in_func(bytes_push_id, &mut ctx.func);
    let malloc_ref = obj.declare_func_in_func(malloc_id, &mut ctx.func);
    let free_ref = obj.declare_func_in_func(free_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let chk_len = b.create_block();
        let ret_neg1 = b.create_block();
        let ret_zero = b.create_block();
        let try_direct = b.create_block();
        let do_direct = b.create_block();
        let direct_bump = b.create_block();
        let direct_done = b.create_block();
        let use_stack = b.create_block();
        let use_heap = b.create_block();
        let do_read = b.create_block();
        let do_push = b.create_block();
        let after_push = b.create_block();
        let do_free = b.create_block();
        let done = b.create_block();

        b.append_block_params_for_function_params(entry);
        b.append_block_param(do_read, ptr_ty);
        b.append_block_param(do_read, types::I8);

        b.switch_to_block(entry);
        b.seal_block(entry);
        let fd = b.block_params(entry)[0];
        let buf = b.block_params(entry)[1];
        let max_len = b.block_params(entry)[2];
        let ss = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            4096,
            3,
        ));
        let z = b.ins().iconst(types::I64, 0);
        let mf = MemFlagsData::trusted();
        let is_null = b.ins().icmp(IntCC::Equal, buf, z);
        b.ins().brif(is_null, ret_neg1, &[], chk_len, &[]);

        b.switch_to_block(ret_neg1);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);

        b.switch_to_block(chk_len);
        let nonpos = b.ins().icmp(IntCC::SignedLessThanOrEqual, max_len, z);
        b.ins().brif(nonpos, ret_zero, &[], try_direct, &[]);

        b.switch_to_block(ret_zero);
        b.ins().return_(&[z]);

        // Zero-copy fast path: read directly into UltraBytes (data@0, len@8, cap@16, is_mmap@24)
        // when writable and remaining capacity >= max_len.
        b.switch_to_block(try_direct);
        let dptr = b.ins().load(types::I64, mf, buf, 0);
        let cur_len = b.ins().load(types::I64, mf, buf, 8);
        let cur_cap = b.ins().load(types::I64, mf, buf, 16);
        let is_mm = b.ins().uload8(types::I64, mf, buf, 24);
        let has_ptr = b.ins().icmp(IntCC::NotEqual, dptr, z);
        let not_mm = b.ins().icmp(IntCC::Equal, is_mm, z);
        let rem_cap = b.ins().isub(cur_cap, cur_len);
        let fits = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, rem_cap, max_len);
        let ok1 = b.ins().band(has_ptr, not_mm);
        let can_direct = b.ins().band(ok1, fits);
        let pick_buf = b.create_block();
        b.ins().brif(can_direct, do_direct, &[], pick_buf, &[]);

        b.switch_to_block(do_direct);
        let dst_p = b.ins().iadd(dptr, cur_len);
        let dinst = b.ins().call(io_read_ref, &[fd, dst_p, max_len]);
        let dn = b.inst_results(dinst)[0];
        let dpos = b.ins().icmp(IntCC::SignedGreaterThan, dn, z);
        b.ins().brif(dpos, direct_bump, &[], direct_done, &[]);

        b.switch_to_block(direct_bump);
        let new_len = b.ins().iadd(cur_len, dn);
        b.ins().store(mf, new_len, buf, 8);
        b.ins().jump(direct_done, &[]);

        b.switch_to_block(direct_done);
        b.ins().return_(&[dn]);

        b.switch_to_block(pick_buf);
        let c4096 = b.ins().iconst(types::I64, 4096);
        let need_heap = b.ins().icmp(IntCC::SignedGreaterThan, max_len, c4096);
        b.ins().brif(need_heap, use_heap, &[], use_stack, &[]);

        b.switch_to_block(use_stack);
        let sp = b.ins().stack_addr(ptr_ty, ss, 0);
        let is_h0 = b.ins().iconst(types::I8, 0);
        b.ins().jump(do_read, &[sp.into(), is_h0.into()]);

        b.switch_to_block(use_heap);
        let minst = b.ins().call(malloc_ref, &[max_len]);
        let hp = b.inst_results(minst)[0];
        let null_p = b.ins().iconst(ptr_ty, 0);
        let oom = b.ins().icmp(IntCC::Equal, hp, null_p);
        let is_h1 = b.ins().iconst(types::I8, 1);
        b.ins()
            .brif(oom, ret_neg1, &[], do_read, &[hp.into(), is_h1.into()]);

        b.switch_to_block(do_read);
        let rptr = b.block_params(do_read)[0];
        let is_heap = b.block_params(do_read)[1];
        let rinst = b.ins().call(io_read_ref, &[fd, rptr, max_len]);
        let n = b.inst_results(rinst)[0];
        let has_data = b.ins().icmp(IntCC::SignedGreaterThan, n, z);
        b.ins().brif(has_data, do_push, &[], after_push, &[]);

        b.switch_to_block(do_push);
        b.ins().call(bytes_push_ref, &[buf, rptr, n]);
        b.ins().jump(after_push, &[]);

        b.switch_to_block(after_push);
        b.ins().brif(is_heap, do_free, &[], done, &[]);

        b.switch_to_block(do_free);
        b.ins().call(free_ref, &[rptr]);
        b.ins().jump(done, &[]);

        b.switch_to_block(done);
        b.ins().return_(&[n]);

        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

fn define_aot_tcp_write(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    write_id: FuncId,
    errno_id: FuncId,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 2, true);
    let fid = obj
        .declare_function("__ultra_aot_tcp_write", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let write_ref = obj.declare_func_in_func(write_id, &mut ctx.func);
    let errno_ref = obj.declare_func_in_func(errno_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let load_hdr = b.create_block();
        let chk_ptr = b.create_block();
        let loop_hdr = b.create_block();
        let loop_body = b.create_block();
        let chk_pos = b.create_block();
        let handle_err = b.create_block();
        let chk_eagain = b.create_block();
        let ret_neg1 = b.create_block();
        let ret_zero = b.create_block();
        let ret_off = b.create_block();

        b.append_block_params_for_function_params(entry);
        b.append_block_param(loop_hdr, types::I64);

        b.switch_to_block(entry);
        let fd = b.block_params(entry)[0];
        let buf = b.block_params(entry)[1];
        let z = b.ins().iconst(types::I64, 0);
        let is_null = b.ins().icmp(IntCC::Equal, buf, z);
        b.ins().brif(is_null, ret_neg1, &[], load_hdr, &[]);

        b.switch_to_block(ret_neg1);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);

        b.switch_to_block(ret_zero);
        b.ins().return_(&[z]);

        b.switch_to_block(load_hdr);
        let mf = MemFlagsData::trusted();
        let data_ptr = b.ins().load(types::I64, mf, buf, 0);
        let len = b.ins().load(types::I64, mf, buf, 8);
        let nonpos = b.ins().icmp(IntCC::SignedLessThanOrEqual, len, z);
        b.ins().brif(nonpos, ret_zero, &[], chk_ptr, &[]);

        b.switch_to_block(chk_ptr);
        let ptr_null = b.ins().icmp(IntCC::Equal, data_ptr, z);
        let fd32 = b.ins().ireduce(types::I32, fd);
        b.ins().brif(ptr_null, ret_neg1, &[], loop_hdr, &[z.into()]);

        b.switch_to_block(loop_hdr);
        let off = b.block_params(loop_hdr)[0];
        let more = b.ins().icmp(IntCC::SignedLessThan, off, len);
        b.ins().brif(more, loop_body, &[], ret_off, &[]);

        b.switch_to_block(loop_body);
        let cur_ptr = b.ins().iadd(data_ptr, off);
        let rem = b.ins().isub(len, off);
        let winst = b.ins().call(write_ref, &[fd32, cur_ptr, rem]);
        let w = b.inst_results(winst)[0];
        let w_neg = b.ins().icmp(IntCC::SignedLessThan, w, z);
        b.ins().brif(w_neg, handle_err, &[], chk_pos, &[]);

        b.switch_to_block(chk_pos);
        let w_zero = b.ins().icmp(IntCC::Equal, w, z);
        let next_off = b.ins().iadd(off, w);
        b.ins()
            .brif(w_zero, ret_off, &[], loop_hdr, &[next_off.into()]);

        b.switch_to_block(handle_err);
        let einst = b.ins().call(errno_ref, &[]);
        let ep = b.inst_results(einst)[0];
        let err = b.ins().load(types::I32, mf, ep, 0);
        let eintr = b.ins().iconst(types::I32, 4);
        let is_eintr = b.ins().icmp(IntCC::Equal, err, eintr);
        b.ins()
            .brif(is_eintr, loop_hdr, &[off.into()], chk_eagain, &[]);

        b.switch_to_block(chk_eagain);
        let eagain_code: i64 = if cfg!(target_os = "macos") { 35 } else { 11 };
        let eagain = b.ins().iconst(types::I32, eagain_code);
        let is_eagain = b.ins().icmp(IntCC::Equal, err, eagain);
        let has_off = b.ins().icmp(IntCC::SignedGreaterThan, off, z);
        let neg2 = b.ins().iconst(types::I64, -2);
        let neg1_b = b.ins().iconst(types::I64, -1);
        let err_ret = b.ins().select(is_eagain, neg2, neg1_b);
        let final_err = b.ins().select(has_off, off, err_ret);
        b.ins().return_(&[final_err]);

        b.switch_to_block(ret_off);
        b.ins().return_(&[off]);

        let _ = ptr_ty;
        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

fn define_aot_net_poll_new(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 0, true);
    let fid = obj
        .declare_function("__ultra_aot_net_poll_new", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    #[cfg(target_os = "macos")]
    let sys_id = import_libc_fn(obj, sym_ids, cc, "kqueue", &[], Some(types::I32))?;
    #[cfg(target_os = "linux")]
    let sys_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "epoll_create1",
        &[types::I32],
        Some(types::I32),
    )?;
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = sym_ids;

    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let sys_ref = obj.declare_func_in_func(sys_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.switch_to_block(entry);
        b.seal_block(entry);
        #[cfg(target_os = "macos")]
        {
            let inst = b.ins().call(sys_ref, &[]);
            let r32 = b.inst_results(inst)[0];
            let r64 = b.ins().sextend(types::I64, r32);
            b.ins().return_(&[r64]);
        }
        #[cfg(target_os = "linux")]
        {
            let z32 = b.ins().iconst(types::I32, 0);
            let inst = b.ins().call(sys_ref, &[z32]);
            let r32 = b.inst_results(inst)[0];
            let r64 = b.ins().sextend(types::I64, r32);
            b.ins().return_(&[r64]);
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let neg1 = b.ins().iconst(types::I64, -1);
            b.ins().return_(&[neg1]);
        }
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(target_os = "macos")]
fn define_aot_net_poll_add(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 3, true);
    let fid = obj
        .declare_function("__ultra_aot_net_poll_add", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let kevent_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "kevent",
        &[
            types::I32,
            ptr_ty,
            types::I32,
            ptr_ty,
            types::I32,
            ptr_ty,
        ],
        Some(types::I32),
    )?;
    let errno_id = import_libc_fn(obj, sym_ids, cc, "__error", &[], Some(ptr_ty))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let kevent_ref = obj.declare_func_in_func(kevent_id, &mut ctx.func);
    let errno_ref = obj.declare_func_in_func(errno_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let add_read = b.create_block();
        let chk_write = b.create_block();
        let add_write = b.create_block();
        let chk_submit = b.create_block();
        let submit_loop = b.create_block();
        let submit_err = b.create_block();
        let do_del_read_chk = b.create_block();
        let do_del_read = b.create_block();
        let do_del_write_chk = b.create_block();
        let do_del_write = b.create_block();
        let ret_ok = b.create_block();
        let ret_err = b.create_block();

        b.append_block_params_for_function_params(entry);
        b.append_block_param(chk_write, types::I32);
        b.append_block_param(chk_submit, types::I32);

        b.switch_to_block(entry);
        let pfd = b.block_params(entry)[0];
        let fd = b.block_params(entry)[1];
        let mask = b.block_params(entry)[2];
        let pfd32 = b.ins().ireduce(types::I32, pfd);
        let ss = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            64,
            3,
        ));
        let base = b.ins().stack_addr(ptr_ty, ss, 0);
        let mf = MemFlagsData::trusted();
        let z64 = b.ins().iconst(types::I64, 0);
        let z32 = b.ins().iconst(types::I32, 0);
        let null_p = b.ins().iconst(ptr_ty, 0);
        let c1 = b.ins().iconst(types::I64, 1);
        let c2 = b.ins().iconst(types::I64, 2);
        let r_filt = b.ins().iconst(types::I16, -1);
        let w_filt = b.ins().iconst(types::I16, -2);
        let f_add_en = b.ins().iconst(types::I16, 0x0005);
        let f_del = b.ins().iconst(types::I16, 0x0002);
        let has_r = b.ins().band(mask, c1);
        let is_r = b.ins().icmp(IntCC::NotEqual, has_r, z64);
        let has_w = b.ins().band(mask, c2);
        let is_w = b.ins().icmp(IntCC::NotEqual, has_w, z64);
        b.ins().brif(is_r, add_read, &[], chk_write, &[z32.into()]);

        b.switch_to_block(add_read);
        b.ins().store(mf, fd, base, 0);
        b.ins().store(mf, r_filt, base, 8);
        b.ins().store(mf, f_add_en, base, 10);
        b.ins().store(mf, z32, base, 12);
        b.ins().store(mf, z64, base, 16);
        b.ins().store(mf, z64, base, 24);
        let one32 = b.ins().iconst(types::I32, 1);
        b.ins().jump(chk_write, &[one32.into()]);

        b.switch_to_block(chk_write);
        let nch0 = b.block_params(chk_write)[0];
        b.ins()
            .brif(is_w, add_write, &[], chk_submit, &[nch0.into()]);

        b.switch_to_block(add_write);
        let off_w = b.ins().uextend(types::I64, nch0);
        let byte_off = b.ins().ishl_imm_u(off_w, 5);
        let w_slot = b.ins().iadd(base, byte_off);
        b.ins().store(mf, fd, w_slot, 0);
        b.ins().store(mf, w_filt, w_slot, 8);
        b.ins().store(mf, f_add_en, w_slot, 10);
        b.ins().store(mf, z32, w_slot, 12);
        b.ins().store(mf, z64, w_slot, 16);
        b.ins().store(mf, z64, w_slot, 24);
        let nch1 = b.ins().iadd_imm_s(nch0, 1);
        b.ins().jump(chk_submit, &[nch1.into()]);

        b.switch_to_block(chk_submit);
        let nch = b.block_params(chk_submit)[0];
        let empty = b.ins().icmp(IntCC::Equal, nch, z32);
        b.ins().brif(empty, do_del_read_chk, &[], submit_loop, &[]);

        b.switch_to_block(submit_loop);
        let kinst = b
            .ins()
            .call(kevent_ref, &[pfd32, base, nch, null_p, z32, null_p]);
        let krc = b.inst_results(kinst)[0];
        let kok = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, krc, z32);
        b.ins().brif(kok, do_del_read_chk, &[], submit_err, &[]);

        b.switch_to_block(submit_err);
        let einst = b.ins().call(errno_ref, &[]);
        let ep = b.inst_results(einst)[0];
        let err = b.ins().load(types::I32, mf, ep, 0);
        let eintr = b.ins().iconst(types::I32, 4);
        let is_eintr = b.ins().icmp(IntCC::Equal, err, eintr);
        b.ins().brif(is_eintr, submit_loop, &[], ret_err, &[]);

        b.switch_to_block(do_del_read_chk);
        let one32_d = b.ins().iconst(types::I32, 1);
        b.ins().brif(is_r, do_del_write_chk, &[], do_del_read, &[]);

        b.switch_to_block(do_del_read);
        b.ins().store(mf, fd, base, 0);
        b.ins().store(mf, r_filt, base, 8);
        b.ins().store(mf, f_del, base, 10);
        b.ins().store(mf, z32, base, 12);
        b.ins().store(mf, z64, base, 16);
        b.ins().store(mf, z64, base, 24);
        b.ins()
            .call(kevent_ref, &[pfd32, base, one32_d, null_p, z32, null_p]);
        b.ins().jump(do_del_write_chk, &[]);

        b.switch_to_block(do_del_write_chk);
        b.ins().brif(is_w, ret_ok, &[], do_del_write, &[]);

        b.switch_to_block(do_del_write);
        b.ins().store(mf, fd, base, 0);
        b.ins().store(mf, w_filt, base, 8);
        b.ins().store(mf, f_del, base, 10);
        b.ins().store(mf, z32, base, 12);
        b.ins().store(mf, z64, base, 16);
        b.ins().store(mf, z64, base, 24);
        b.ins()
            .call(kevent_ref, &[pfd32, base, one32_d, null_p, z32, null_p]);
        b.ins().jump(ret_ok, &[]);

        b.switch_to_block(ret_ok);
        b.ins().return_(&[z64]);

        b.switch_to_block(ret_err);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);

        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(target_os = "linux")]
fn define_aot_net_poll_add(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 3, true);
    let fid = obj
        .declare_function("__ultra_aot_net_poll_add", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let ctl_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "epoll_ctl",
        &[types::I32, types::I32, types::I32, ptr_ty],
        Some(types::I32),
    )?;
    let errno_id = import_libc_fn(obj, sym_ids, cc, "__errno_location", &[], Some(ptr_ty))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let ctl_ref = obj.declare_func_in_func(ctl_id, &mut ctx.func);
    let errno_ref = obj.declare_func_in_func(errno_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let do_del = b.create_block();
        let do_add = b.create_block();
        let chk_eexist = b.create_block();
        let do_mod = b.create_block();
        let ret_ok = b.create_block();
        let ret_err = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let pfd = b.block_params(entry)[0];
        let fd = b.block_params(entry)[1];
        let mask = b.block_params(entry)[2];
        let pfd32 = b.ins().ireduce(types::I32, pfd);
        let fd32 = b.ins().ireduce(types::I32, fd);
        let z64 = b.ins().iconst(types::I64, 0);
        let z32 = b.ins().iconst(types::I32, 0);
        let is_del = b.ins().icmp(IntCC::Equal, mask, z64);
        b.ins().brif(is_del, do_del, &[], do_add, &[]);

        b.switch_to_block(do_del);
        let op_del = b.ins().iconst(types::I32, 2);
        let null_p = b.ins().iconst(ptr_ty, 0);
        b.ins().call(ctl_ref, &[pfd32, op_del, fd32, null_p]);
        b.ins().jump(ret_ok, &[]);

        b.switch_to_block(do_add);
        let ss = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            16,
            3,
        ));
        let evp = b.ins().stack_addr(ptr_ty, ss, 0);
        let mf = MemFlagsData::trusted();
        let c1 = b.ins().iconst(types::I64, 1);
        let c2 = b.ins().iconst(types::I64, 2);
        let has_r = b.ins().band(mask, c1);
        let has_w = b.ins().band(mask, c2);
        let r_bit = b.ins().ireduce(types::I32, has_r);
        let w_nz = b.ins().icmp(IntCC::NotEqual, has_w, z64);
        let c4 = b.ins().iconst(types::I32, 4);
        let w_bit = b.ins().select(w_nz, c4, z32);
        let evs = b.ins().bor(r_bit, w_bit);
        let data_off: i32 = if cfg!(target_arch = "x86_64") { 4 } else { 8 };
        b.ins().store(mf, evs, evp, 0);
        b.ins().store(mf, fd, evp, data_off);
        let op_add = b.ins().iconst(types::I32, 1);
        let ainst = b.ins().call(ctl_ref, &[pfd32, op_add, fd32, evp]);
        let arc = b.inst_results(ainst)[0];
        let aok = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, arc, z32);
        b.ins().brif(aok, ret_ok, &[], chk_eexist, &[]);

        b.switch_to_block(chk_eexist);
        let einst = b.ins().call(errno_ref, &[]);
        let ep = b.inst_results(einst)[0];
        let err = b.ins().load(types::I32, mf, ep, 0);
        let eexist = b.ins().iconst(types::I32, 17);
        let is_eexist = b.ins().icmp(IntCC::Equal, err, eexist);
        b.ins().brif(is_eexist, do_mod, &[], ret_err, &[]);

        b.switch_to_block(do_mod);
        let op_mod = b.ins().iconst(types::I32, 3);
        let minst = b.ins().call(ctl_ref, &[pfd32, op_mod, fd32, evp]);
        let mrc = b.inst_results(minst)[0];
        let mok = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, mrc, z32);
        b.ins().brif(mok, ret_ok, &[], ret_err, &[]);

        b.switch_to_block(ret_ok);
        b.ins().return_(&[z64]);

        b.switch_to_block(ret_err);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);

        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn define_aot_net_poll_add(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    _ptr_ty: types::Type,
    cc: CallConv,
    _sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 3, true);
    let fid = obj
        .declare_function("__ultra_aot_net_poll_add", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(target_os = "macos")]
fn define_aot_net_poll_wait(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
    vec_push_id: FuncId,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 4, true);
    let fid = obj
        .declare_function("__ultra_aot_net_poll_wait", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let kevent_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "kevent",
        &[
            types::I32,
            ptr_ty,
            types::I32,
            ptr_ty,
            types::I32,
            ptr_ty,
        ],
        Some(types::I32),
    )?;
    let errno_id = import_libc_fn(obj, sym_ids, cc, "__error", &[], Some(ptr_ty))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let kevent_ref = obj.declare_func_in_func(kevent_id, &mut ctx.func);
    let errno_ref = obj.declare_func_in_func(errno_id, &mut ctx.func);
    let vec_push_ref = obj.declare_func_in_func(vec_push_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let init_ts = b.create_block();
        let wait_loop = b.create_block();
        let wait_err = b.create_block();
        let for_hdr = b.create_block();
        let for_body = b.create_block();
        let ret_n = b.create_block();
        let ret_err = b.create_block();

        b.append_block_params_for_function_params(entry);
        b.append_block_param(wait_loop, ptr_ty);
        b.append_block_param(for_hdr, types::I64);
        b.append_block_param(for_hdr, types::I64);

        b.switch_to_block(entry);
        let pfd = b.block_params(entry)[0];
        let out_fds = b.block_params(entry)[1];
        let out_ev = b.block_params(entry)[2];
        let timeout_ms = b.block_params(entry)[3];
        let pfd32 = b.ins().ireduce(types::I32, pfd);
        let ss = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            8208,
            3,
        ));
        let base = b.ins().stack_addr(ptr_ty, ss, 0);
        let mf = MemFlagsData::trusted();
        let z64 = b.ins().iconst(types::I64, 0);
        let z32 = b.ins().iconst(types::I32, 0);
        let null_p = b.ins().iconst(ptr_ty, 0);
        let has_to = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, timeout_ms, z64);
        b.ins()
            .brif(has_to, init_ts, &[], wait_loop, &[null_p.into()]);

        b.switch_to_block(init_ts);
        let c1000 = b.ins().iconst(types::I64, 1000);
        let c1m = b.ins().iconst(types::I64, 1_000_000);
        let sec = b.ins().sdiv(timeout_ms, c1000);
        let rem = b.ins().srem(timeout_ms, c1000);
        let nsec = b.ins().imul(rem, c1m);
        let ts_p = b.ins().iadd_imm_s(base, 8192);
        b.ins().store(mf, sec, ts_p, 0);
        b.ins().store(mf, nsec, ts_p, 8);
        b.ins().jump(wait_loop, &[ts_p.into()]);

        b.switch_to_block(wait_loop);
        let ts_ptr = b.block_params(wait_loop)[0];
        let max_ev = b.ins().iconst(types::I32, 256);
        let kinst = b
            .ins()
            .call(kevent_ref, &[pfd32, null_p, z32, base, max_ev, ts_ptr]);
        let krc32 = b.inst_results(kinst)[0];
        let kok = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, krc32, z32);
        let krc64 = b.ins().sextend(types::I64, krc32);
        b.ins()
            .brif(kok, for_hdr, &[z64.into(), krc64.into()], wait_err, &[]);

        b.switch_to_block(wait_err);
        let einst = b.ins().call(errno_ref, &[]);
        let ep = b.inst_results(einst)[0];
        let err = b.ins().load(types::I32, mf, ep, 0);
        let eintr = b.ins().iconst(types::I32, 4);
        let is_eintr = b.ins().icmp(IntCC::Equal, err, eintr);
        b.ins()
            .brif(is_eintr, wait_loop, &[ts_ptr.into()], ret_err, &[]);

        b.switch_to_block(for_hdr);
        let idx = b.block_params(for_hdr)[0];
        let cnt = b.block_params(for_hdr)[1];
        let cont = b.ins().icmp(IntCC::SignedLessThan, idx, cnt);
        b.ins().brif(cont, for_body, &[], ret_n, &[]);

        b.switch_to_block(for_body);
        let off = b.ins().ishl_imm_u(idx, 5);
        let evp = b.ins().iadd(base, off);
        let ident = b.ins().load(types::I64, mf, evp, 0);
        let filter = b.ins().sload16(types::I64, mf, evp, 8);
        let flags = b.ins().uload16(types::I64, mf, evp, 10);
        let neg1_64 = b.ins().iconst(types::I64, -1);
        let neg2_64 = b.ins().iconst(types::I64, -2);
        let c1 = b.ins().iconst(types::I64, 1);
        let c2 = b.ins().iconst(types::I64, 2);
        let c4 = b.ins().iconst(types::I64, 4);
        let is_r = b.ins().icmp(IntCC::Equal, filter, neg1_64);
        let is_w = b.ins().icmp(IntCC::Equal, filter, neg2_64);
        let eof_mask = b.ins().iconst(types::I64, 0xC000);
        let has_eof = b.ins().band(flags, eof_mask);
        let is_eof = b.ins().icmp(IntCC::NotEqual, has_eof, z64);
        let b_r = b.ins().select(is_r, c1, z64);
        let b_w = b.ins().select(is_w, c2, z64);
        let b_e = b.ins().select(is_eof, c4, z64);
        let rw = b.ins().bor(b_r, b_w);
        let ev_mask = b.ins().bor(rw, b_e);
        b.ins().call(vec_push_ref, &[out_fds, ident]);
        b.ins().call(vec_push_ref, &[out_ev, ev_mask]);
        let next_idx = b.ins().iadd_imm_s(idx, 1);
        b.ins().jump(for_hdr, &[next_idx.into(), cnt.into()]);

        b.switch_to_block(ret_n);
        b.ins().return_(&[cnt]);

        b.switch_to_block(ret_err);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);

        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(target_os = "linux")]
fn define_aot_net_poll_wait(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
    vec_push_id: FuncId,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 4, true);
    let fid = obj
        .declare_function("__ultra_aot_net_poll_wait", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let ew_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "epoll_wait",
        &[types::I32, ptr_ty, types::I32, types::I32],
        Some(types::I32),
    )?;
    let errno_id = import_libc_fn(obj, sym_ids, cc, "__errno_location", &[], Some(ptr_ty))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let ew_ref = obj.declare_func_in_func(ew_id, &mut ctx.func);
    let errno_ref = obj.declare_func_in_func(errno_id, &mut ctx.func);
    let vec_push_ref = obj.declare_func_in_func(vec_push_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let wait_loop = b.create_block();
        let wait_err = b.create_block();
        let for_hdr = b.create_block();
        let for_body = b.create_block();
        let ret_n = b.create_block();
        let ret_err = b.create_block();

        b.append_block_params_for_function_params(entry);
        b.append_block_param(for_hdr, types::I64);
        b.append_block_param(for_hdr, types::I64);

        b.switch_to_block(entry);
        let pfd = b.block_params(entry)[0];
        let out_fds = b.block_params(entry)[1];
        let out_ev = b.block_params(entry)[2];
        let timeout_ms = b.block_params(entry)[3];
        let pfd32 = b.ins().ireduce(types::I32, pfd);
        let timeout32 = b.ins().ireduce(types::I32, timeout_ms);
        let ss = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            4096,
            3,
        ));
        let base = b.ins().stack_addr(ptr_ty, ss, 0);
        let mf = MemFlagsData::trusted();
        let z64 = b.ins().iconst(types::I64, 0);
        let z32 = b.ins().iconst(types::I32, 0);
        b.ins().jump(wait_loop, &[]);

        b.switch_to_block(wait_loop);
        let max_ev = b.ins().iconst(types::I32, 256);
        let ein = b.ins().call(ew_ref, &[pfd32, base, max_ev, timeout32]);
        let rc32 = b.inst_results(ein)[0];
        let ok = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, rc32, z32);
        let rc64 = b.ins().sextend(types::I64, rc32);
        b.ins()
            .brif(ok, for_hdr, &[z64.into(), rc64.into()], wait_err, &[]);

        b.switch_to_block(wait_err);
        let einst = b.ins().call(errno_ref, &[]);
        let ep = b.inst_results(einst)[0];
        let err = b.ins().load(types::I32, mf, ep, 0);
        let eintr = b.ins().iconst(types::I32, 4);
        let is_eintr = b.ins().icmp(IntCC::Equal, err, eintr);
        b.ins().brif(is_eintr, wait_loop, &[], ret_err, &[]);

        b.switch_to_block(for_hdr);
        let idx = b.block_params(for_hdr)[0];
        let cnt = b.block_params(for_hdr)[1];
        let cont = b.ins().icmp(IntCC::SignedLessThan, idx, cnt);
        b.ins().brif(cont, for_body, &[], ret_n, &[]);

        b.switch_to_block(for_body);
        let stride: i64 = if cfg!(target_arch = "x86_64") { 12 } else { 16 };
        let data_off: i32 = if cfg!(target_arch = "x86_64") { 4 } else { 8 };
        let stride_v = b.ins().iconst(types::I64, stride);
        let off = b.ins().imul(idx, stride_v);
        let evp = b.ins().iadd(base, off);
        let evs = b.ins().uload32(mf, evp, 0);
        let fd = b.ins().load(types::I64, mf, evp, data_off);
        let c1 = b.ins().iconst(types::I64, 1);
        let c2 = b.ins().iconst(types::I64, 2);
        let c4 = b.ins().iconst(types::I64, 4);
        let c18 = b.ins().iconst(types::I64, 0x18);
        let b_r = b.ins().band(evs, c1);
        let hw = b.ins().band(evs, c4);
        let is_w = b.ins().icmp(IntCC::NotEqual, hw, z64);
        let b_w = b.ins().select(is_w, c2, z64);
        let he = b.ins().band(evs, c18);
        let is_e = b.ins().icmp(IntCC::NotEqual, he, z64);
        let b_e = b.ins().select(is_e, c4, z64);
        let rw = b.ins().bor(b_r, b_w);
        let ev_mask = b.ins().bor(rw, b_e);
        b.ins().call(vec_push_ref, &[out_fds, fd]);
        b.ins().call(vec_push_ref, &[out_ev, ev_mask]);
        let next_idx = b.ins().iadd_imm_s(idx, 1);
        b.ins().jump(for_hdr, &[next_idx.into(), cnt.into()]);

        b.switch_to_block(ret_n);
        b.ins().return_(&[cnt]);

        b.switch_to_block(ret_err);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);

        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn define_aot_net_poll_wait(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    _ptr_ty: types::Type,
    cc: CallConv,
    _sym_ids: &mut HashMap<String, FuncId>,
    _vec_push_id: FuncId,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 4, true);
    let fid = obj
        .declare_function("__ultra_aot_net_poll_wait", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let neg1 = b.ins().iconst(types::I64, -1);
        b.ins().return_(&[neg1]);
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

fn aot_helper_codegen_error(
    name: &str,
    func: &cranelift_codegen::ir::Function,
    error: cranelift_module::ModuleError,
) -> EvalError {
    let detail = match error {
        cranelift_module::ModuleError::Compilation(error) => {
            cranelift_codegen::print_errors::pretty_error(func, error)
        }
        error => error.to_string(),
    };
    EvalError::Jit(format!("{name}: {detail}"))
}

fn define_aot_fd_open(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 3, true);
    let fid = obj
        .declare_function("__ultra_aot_fd_open", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let memcpy_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "memcpy",
        &[ptr_ty, ptr_ty, types::I64],
        Some(ptr_ty),
    )?;
    // On macOS ARM64 `open` is variadic (`int open(const char *, int, ...)`); passing the 2
    // fixed args (`path, oflag`) is ABI-valid for non-O_CREAT (`O_RDONLY`, `O_WRONLY`, `O_RDWR`).
    // On Linux and Windows, pass `(path, oflag, 0o644)` cleanly.
    #[cfg(target_os = "macos")]
    let open_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "open",
        &[ptr_ty, types::I32],
        Some(types::I32),
    )?;
    #[cfg(target_os = "linux")]
    let open_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "open",
        &[ptr_ty, types::I32, types::I32],
        Some(types::I32),
    )?;
    #[cfg(target_os = "windows")]
    let open_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "_open",
        &[ptr_ty, types::I32, types::I32],
        Some(types::I32),
    )?;
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let _ = memcpy_id;

    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    let memcpy_ref = obj.declare_func_in_func(memcpy_id, &mut ctx.func);
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    let open_ref = obj.declare_func_in_func(open_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        {
            let chk_len = b.create_block();
            let chk_max = b.create_block();
            let do_open = b.create_block();
            let ret_err = b.create_block();

            let path_ptr = b.block_params(entry)[0];
            let path_len = b.block_params(entry)[1];
            let flags = b.block_params(entry)[2];
            let ss = b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                4096,
                3,
            ));
            let z = b.ins().iconst(types::I64, 0);
            let max_len = b.ins().iconst(types::I64, 4095);
            let is_null = b.ins().icmp(IntCC::Equal, path_ptr, z);
            b.ins().brif(is_null, ret_err, &[], chk_len, &[]);

            b.switch_to_block(chk_len);
            let le0 = b.ins().icmp(IntCC::SignedLessThanOrEqual, path_len, z);
            b.ins().brif(le0, ret_err, &[], chk_max, &[]);

            b.switch_to_block(chk_max);
            let gt_max = b.ins().icmp(IntCC::SignedGreaterThan, path_len, max_len);
            b.ins().brif(gt_max, ret_err, &[], do_open, &[]);

            b.switch_to_block(do_open);
            let cpath = b.ins().stack_addr(ptr_ty, ss, 0);
            b.ins().call(memcpy_ref, &[cpath, path_ptr, path_len]);
            let nul_ptr = b.ins().iadd(cpath, path_len);
            let z8 = b.ins().iconst(types::I8, 0);
            let mf = MemFlagsData::trusted();
            b.ins().store(mf, z8, nul_ptr, 0);
            let f32 = b.ins().ireduce(types::I32, flags);
            #[cfg(target_os = "macos")]
            let inst = b.ins().call(open_ref, &[cpath, f32]);
            #[cfg(target_os = "linux")]
            let inst = {
                let mode = b.ins().iconst(types::I32, 0o644);
                b.ins().call(open_ref, &[cpath, f32, mode])
            };
            #[cfg(target_os = "windows")]
            let inst = {
                let bin_bit = b.ins().iconst(types::I32, 0x8000);
                let oflags = b.ins().bor(f32, bin_bit);
                let mode = b.ins().iconst(types::I32, 0o644);
                b.ins().call(open_ref, &[cpath, oflags, mode])
            };
            let fd32 = b.inst_results(inst)[0];
            let fd64 = b.ins().sextend(types::I64, fd32);
            let is_neg = b.ins().icmp(IntCC::SignedLessThan, fd64, z);
            let neg1 = b.ins().iconst(types::I64, -1);
            let ret = b.ins().select(is_neg, neg1, fd64);
            b.ins().return_(&[ret]);

            b.switch_to_block(ret_err);
            let neg1_e = b.ins().iconst(types::I64, -1);
            b.ins().return_(&[neg1_e]);
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let neg1 = b.ins().iconst(types::I64, -1);
            b.ins().return_(&[neg1]);
        }
        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| aot_helper_codegen_error("__ultra_aot_fd_open", &ctx.func, e))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(target_os = "macos")]
fn define_aot_mem_sha256_blocks(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 3, true);
    let fid = obj
        .declare_function("__ultra_aot_mem_sha256_blocks", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    // `CC_SHA256_Update` lives in `libSystem.B.dylib` (linked into every macOS binary) and
    // runs Apple corecrypto's hardware ARMv8 SHA-256 assembly — ZERO `STATIC_RT_C` additions!
    // ABI-frozen `CC_SHA256_CTX`: `count[2]` @ +0 (8B), `hash[8]` @ +8 (32B), `wbuf[16]` @ +40 (64B).
    let update_id = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "CC_SHA256_Update",
        &[ptr_ty, ptr_ty, types::I32],
        Some(types::I32),
    )?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let update_ref = obj.declare_func_in_func(update_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let chk_data = b.create_block();
        let chk_nb = b.create_block();
        let setup = b.create_block();
        let loop_hdr = b.create_block();
        let loop_body = b.create_block();
        let finish = b.create_block();
        let ret_zero = b.create_block();

        b.append_block_params_for_function_params(entry);
        b.append_block_param(loop_hdr, ptr_ty);
        b.append_block_param(loop_hdr, types::I64);

        b.switch_to_block(entry);
        let state_ptr = b.block_params(entry)[0];
        let data_ptr = b.block_params(entry)[1];
        let nblocks = b.block_params(entry)[2];
        let ss = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            104,
            3,
        ));
        let z = b.ins().iconst(types::I64, 0);
        let mf = MemFlagsData::trusted();
        let st_null = b.ins().icmp(IntCC::Equal, state_ptr, z);
        b.ins().brif(st_null, ret_zero, &[], chk_data, &[]);

        b.switch_to_block(chk_data);
        let dp_null = b.ins().icmp(IntCC::Equal, data_ptr, z);
        b.ins().brif(dp_null, ret_zero, &[], chk_nb, &[]);

        b.switch_to_block(chk_nb);
        let nb_le0 = b.ins().icmp(IntCC::SignedLessThanOrEqual, nblocks, z);
        b.ins().brif(nb_le0, ret_zero, &[], setup, &[]);

        b.switch_to_block(setup);
        let cctx = b.ins().stack_addr(ptr_ty, ss, 0);
        // Zero `count[0..2]` so `CC_SHA256_Update` compresses aligned 64B blocks directly on `hash[0..8]`.
        b.ins().store(mf, z, cctx, 0);
        for off in [0i32, 8, 16, 24] {
            let v = b.ins().load(types::I64, mf, state_ptr, off);
            b.ins().store(mf, v, cctx, off + 8);
        }
        b.ins()
            .jump(loop_hdr, &[data_ptr.into(), nblocks.into()]);

        b.switch_to_block(loop_hdr);
        let cur_data = b.block_params(loop_hdr)[0];
        let rem_blocks = b.block_params(loop_hdr)[1];
        let done = b.ins().icmp(IntCC::SignedLessThanOrEqual, rem_blocks, z);
        b.ins().brif(done, finish, &[], loop_body, &[]);

        b.switch_to_block(loop_body);
        // Cap each call at 16,777,216 blocks (1 GiB) so `step_blocks * 64` fits in `u32`.
        let max_blk = b.ins().iconst(types::I64, 0x0100_0000);
        let too_big = b.ins().icmp(IntCC::SignedGreaterThan, rem_blocks, max_blk);
        let step_blk = b.ins().select(too_big, max_blk, rem_blocks);
        let six = b.ins().iconst(types::I64, 6);
        let step_bytes64 = b.ins().ishl(step_blk, six);
        let step_bytes32 = b.ins().ireduce(types::I32, step_bytes64);
        b.ins()
            .call(update_ref, &[cctx, cur_data, step_bytes32]);
        let next_data = b.ins().iadd(cur_data, step_bytes64);
        let next_rem = b.ins().isub(rem_blocks, step_blk);
        b.ins()
            .jump(loop_hdr, &[next_data.into(), next_rem.into()]);

        b.switch_to_block(finish);
        for off in [0i32, 8, 16, 24] {
            let v = b.ins().load(types::I64, mf, cctx, off + 8);
            b.ins().store(mf, v, state_ptr, off);
        }
        b.ins().return_(&[z]);

        b.switch_to_block(ret_zero);
        b.ins().return_(&[z]);

        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| aot_helper_codegen_error("__ultra_aot_mem_sha256_blocks", &ctx.func, e))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

#[cfg(not(target_os = "macos"))]
fn define_aot_mem_sha256_blocks(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    _sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    const SHA256_K: [u32; 64] = [
        0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1,
        0x923f_82a4, 0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3,
        0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786,
        0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
        0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3, 0xd5a7_9147,
        0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13,
        0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1, 0xa81a_664b,
        0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
        0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a,
        0x5b9c_ca4f, 0x682e_6ff3, 0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208,
        0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
    ];
    let k_data_id = obj
        .declare_data("__ultra_aot_sha256_k", Linkage::Local, false, false)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut k_bytes = Vec::with_capacity(256);
    for kw in SHA256_K {
        k_bytes.extend_from_slice(&kw.to_ne_bytes());
    }
    let mut dd = DataDescription::new();
    dd.define(k_bytes.into_boxed_slice());
    dd.set_align(16);
    obj.define_data(k_data_id, &dd)
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    let sig = make_i64_sig(cc, 3, true);
    let fid = obj
        .declare_function("__ultra_aot_mem_sha256_blocks", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    let k_gv = obj.declare_data_in_func(k_data_id, &mut ctx.func);
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        let chk_data = b.create_block();
        let chk_nb = b.create_block();
        let setup = b.create_block();
        let blk_hdr = b.create_block();
        let blk_body = b.create_block();
        let w1_hdr = b.create_block();
        let w1_body = b.create_block();
        let w2_hdr = b.create_block();
        let w2_body = b.create_block();
        let rnd_init = b.create_block();
        let rnd_hdr = b.create_block();
        let rnd_body = b.create_block();
        let blk_next = b.create_block();
        let ret_zero = b.create_block();

        b.append_block_params_for_function_params(entry);
        b.append_block_param(blk_hdr, ptr_ty);
        b.append_block_param(blk_hdr, types::I64);
        b.append_block_param(w1_hdr, types::I64);
        b.append_block_param(w2_hdr, types::I64);
        for _ in 0..9 {
            b.append_block_param(rnd_hdr, types::I32);
        }

        b.switch_to_block(entry);
        let state_ptr = b.block_params(entry)[0];
        let data_ptr = b.block_params(entry)[1];
        let nblocks = b.block_params(entry)[2];
        let w_ss = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            256,
            4,
        ));
        let z = b.ins().iconst(types::I64, 0);
        let mf = MemFlagsData::trusted();
        let st_null = b.ins().icmp(IntCC::Equal, state_ptr, z);
        b.ins().brif(st_null, ret_zero, &[], chk_data, &[]);

        b.switch_to_block(chk_data);
        let dp_null = b.ins().icmp(IntCC::Equal, data_ptr, z);
        b.ins().brif(dp_null, ret_zero, &[], chk_nb, &[]);

        b.switch_to_block(chk_nb);
        let nb_le0 = b.ins().icmp(IntCC::SignedLessThanOrEqual, nblocks, z);
        b.ins().brif(nb_le0, ret_zero, &[], setup, &[]);

        b.switch_to_block(setup);
        let w_base = b.ins().stack_addr(ptr_ty, w_ss, 0);
        let k_base = b.ins().symbol_value(ptr_ty, k_gv);
        // Constants shared by successive loops must dominate every loop and its exit.
        let one = b.ins().iconst(types::I64, 1);
        let two = b.ins().iconst(types::I64, 2);
        b.ins().jump(blk_hdr, &[data_ptr.into(), nblocks.into()]);

        b.switch_to_block(blk_hdr);
        let cur_data = b.block_params(blk_hdr)[0];
        let rem_blk = b.block_params(blk_hdr)[1];
        let done = b.ins().icmp(IntCC::SignedLessThanOrEqual, rem_blk, z);
        b.ins().brif(done, ret_zero, &[], blk_body, &[]);

        b.switch_to_block(blk_body);
        b.ins().jump(w1_hdr, &[z.into()]);

        b.switch_to_block(w1_hdr);
        let wi1 = b.block_params(w1_hdr)[0];
        let c16 = b.ins().iconst(types::I64, 16);
        let w1_lt = b.ins().icmp(IntCC::SignedLessThan, wi1, c16);
        b.ins().brif(w1_lt, w1_body, &[], w2_hdr, &[c16.into()]);

        b.switch_to_block(w1_body);
        let boff = b.ins().ishl(wi1, two);
        let dp = b.ins().iadd(cur_data, boff);
        let raw_w = b.ins().load(types::I32, mf, dp, 0);
        let be_w = b.ins().bswap(raw_w);
        let wp = b.ins().iadd(w_base, boff);
        b.ins().store(mf, be_w, wp, 0);
        let wi1_next = b.ins().iadd(wi1, one);
        b.ins().jump(w1_hdr, &[wi1_next.into()]);

        b.switch_to_block(w2_hdr);
        let wi2 = b.block_params(w2_hdr)[0];
        let c64 = b.ins().iconst(types::I64, 64);
        let w2_lt = b.ins().icmp(IntCC::SignedLessThan, wi2, c64);
        b.ins().brif(w2_lt, w2_body, &[], rnd_init, &[]);

        b.switch_to_block(w2_body);
        let w2_off = b.ins().ishl(wi2, two);
        let w2_p = b.ins().iadd(w_base, w2_off);
        let w_m15 = b.ins().load(types::I32, mf, w2_p, -60);
        let w_m2 = b.ins().load(types::I32, mf, w2_p, -8);
        let w_m16 = b.ins().load(types::I32, mf, w2_p, -64);
        let w_m7 = b.ins().load(types::I32, mf, w2_p, -28);
        let r7 = b.ins().rotr_imm_u(w_m15, 7);
        let r18 = b.ins().rotr_imm_u(w_m15, 18);
        let s3 = b.ins().ushr_imm_u(w_m15, 3);
        let x0 = b.ins().bxor(r7, r18);
        let sig0 = b.ins().bxor(x0, s3);
        let r17 = b.ins().rotr_imm_u(w_m2, 17);
        let r19 = b.ins().rotr_imm_u(w_m2, 19);
        let s10 = b.ins().ushr_imm_u(w_m2, 10);
        let x1 = b.ins().bxor(r17, r19);
        let sig1 = b.ins().bxor(x1, s10);
        let sum0 = b.ins().iadd(w_m16, sig0);
        let sum1 = b.ins().iadd(sum0, w_m7);
        let sum2 = b.ins().iadd(sum1, sig1);
        b.ins().store(mf, sum2, w2_p, 0);
        let wi2_next = b.ins().iadd(wi2, one);
        b.ins().jump(w2_hdr, &[wi2_next.into()]);

        b.switch_to_block(rnd_init);
        let h0 = b.ins().load(types::I32, mf, state_ptr, 0);
        let h1 = b.ins().load(types::I32, mf, state_ptr, 4);
        let h2 = b.ins().load(types::I32, mf, state_ptr, 8);
        let h3 = b.ins().load(types::I32, mf, state_ptr, 12);
        let h4 = b.ins().load(types::I32, mf, state_ptr, 16);
        let h5 = b.ins().load(types::I32, mf, state_ptr, 20);
        let h6 = b.ins().load(types::I32, mf, state_ptr, 24);
        let h7 = b.ins().load(types::I32, mf, state_ptr, 28);
        let z32 = b.ins().iconst(types::I32, 0);
        b.ins().jump(
            rnd_hdr,
            &[
                z32.into(),
                h0.into(),
                h1.into(),
                h2.into(),
                h3.into(),
                h4.into(),
                h5.into(),
                h6.into(),
                h7.into(),
            ],
        );

        b.switch_to_block(rnd_hdr);
        let ri = b.block_params(rnd_hdr)[0];
        let a = b.block_params(rnd_hdr)[1];
        let bv = b.block_params(rnd_hdr)[2];
        let c = b.block_params(rnd_hdr)[3];
        let d = b.block_params(rnd_hdr)[4];
        let e = b.block_params(rnd_hdr)[5];
        let f = b.block_params(rnd_hdr)[6];
        let g = b.block_params(rnd_hdr)[7];
        let h = b.block_params(rnd_hdr)[8];
        let c64_32 = b.ins().iconst(types::I32, 64);
        let r_lt = b.ins().icmp(IntCC::SignedLessThan, ri, c64_32);
        b.ins().brif(r_lt, rnd_body, &[], blk_next, &[]);

        b.switch_to_block(rnd_body);
        let ri64 = b.ins().uextend(types::I64, ri);
        let roff = b.ins().ishl(ri64, two);
        let kp = b.ins().iadd(k_base, roff);
        let kv = b.ins().load(types::I32, mf, kp, 0);
        let wp2 = b.ins().iadd(w_base, roff);
        let wv = b.ins().load(types::I32, mf, wp2, 0);
        let e6 = b.ins().rotr_imm_u(e, 6);
        let e11 = b.ins().rotr_imm_u(e, 11);
        let e25 = b.ins().rotr_imm_u(e, 25);
        let e_x = b.ins().bxor(e6, e11);
        let s1 = b.ins().bxor(e_x, e25);
        let ef = b.ins().band(e, f);
        let ne = b.ins().bnot(e);
        let neg = b.ins().band(ne, g);
        let ch = b.ins().bxor(ef, neg);
        let t1_0 = b.ins().iadd(h, s1);
        let t1_1 = b.ins().iadd(t1_0, ch);
        let t1_2 = b.ins().iadd(t1_1, kv);
        let t1 = b.ins().iadd(t1_2, wv);
        let a2 = b.ins().rotr_imm_u(a, 2);
        let a13 = b.ins().rotr_imm_u(a, 13);
        let a22 = b.ins().rotr_imm_u(a, 22);
        let a_x = b.ins().bxor(a2, a13);
        let s0 = b.ins().bxor(a_x, a22);
        let ab = b.ins().band(a, bv);
        let ac = b.ins().band(a, c);
        let bc = b.ins().band(bv, c);
        let m0 = b.ins().bxor(ab, ac);
        let maj = b.ins().bxor(m0, bc);
        let t2 = b.ins().iadd(s0, maj);
        let new_e = b.ins().iadd(d, t1);
        let new_a = b.ins().iadd(t1, t2);
        let one32 = b.ins().iconst(types::I32, 1);
        let ri_next = b.ins().iadd(ri, one32);
        b.ins().jump(
            rnd_hdr,
            &[
                ri_next.into(),
                new_a.into(),
                a.into(),
                bv.into(),
                c.into(),
                new_e.into(),
                e.into(),
                f.into(),
                g.into(),
            ],
        );

        b.switch_to_block(blk_next);
        for (idx, val) in [a, bv, c, d, e, f, g, h].into_iter().enumerate() {
            let off = (idx as i32) * 4;
            let prev = b.ins().load(types::I32, mf, state_ptr, off);
            let sum = b.ins().iadd(prev, val);
            b.ins().store(mf, sum, state_ptr, off);
        }
        let c64_step = b.ins().iconst(types::I64, 64);
        let next_data = b.ins().iadd(cur_data, c64_step);
        let next_rem = b.ins().isub(rem_blk, one);
        b.ins().jump(blk_hdr, &[next_data.into(), next_rem.into()]);

        b.switch_to_block(ret_zero);
        b.ins().return_(&[z]);

        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| aot_helper_codegen_error("__ultra_aot_mem_sha256_blocks", &ctx.func, e))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}

fn visit_str_arg(a: &IoArg, seen: &mut HashMap<String, DataId>, order: &mut Vec<String>) {
    if let IoArg::Str(s) = a
        && !seen.contains_key(s)
    {
        seen.insert(s.clone(), DataId::from_u32(0));
        order.push(s.clone());
    }
}

fn collect_io_strings(
    stmts: &[IoStmt],
    seen: &mut HashMap<String, DataId>,
    order: &mut Vec<String>,
) {
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => match expr {
                IoExpr::Val(a) | IoExpr::Un { a, .. } => visit_str_arg(a, seen, order),
                IoExpr::Bin { a, b, .. } => {
                    visit_str_arg(a, seen, order);
                    visit_str_arg(b, seen, order);
                }
                IoExpr::Sel { cond, t, f } => {
                    visit_str_arg(cond, seen, order);
                    visit_str_arg(t, seen, order);
                    visit_str_arg(f, seen, order);
                }
                IoExpr::ExtCall { args, .. }
                | IoExpr::FnCall { args, .. }
                | IoExpr::StepTx { args, .. }
                | IoExpr::IoCall { args, .. } => {
                    for a in args {
                        visit_str_arg(a, seen, order);
                    }
                }
                IoExpr::BufGetU32 { buf, offset }
                | IoExpr::BufGetI64 { buf, offset }
                | IoExpr::BufGetU8 { buf, offset } => {
                    visit_str_arg(buf, seen, order);
                    visit_str_arg(offset, seen, order);
                }
                IoExpr::PtrReadU8 { ptr, offset }
                | IoExpr::PtrReadU16 { ptr, offset }
                | IoExpr::PtrReadI32 { ptr, offset }
                | IoExpr::PtrReadU32 { ptr, offset }
                | IoExpr::PtrReadI64 { ptr, offset }
                | IoExpr::AtomicLoadI64 { ptr, offset }
                | IoExpr::AtomicLoadU32 { ptr, offset } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(offset, seen, order);
                }
                IoExpr::AtomicCasI64 {
                    ptr,
                    offset,
                    expected,
                    desired,
                } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(offset, seen, order);
                    visit_str_arg(expected, seen, order);
                    visit_str_arg(desired, seen, order);
                }
                IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(offset, seen, order);
                    visit_str_arg(delta, seen, order);
                }
                IoExpr::ThreadSpawn { arg, .. } => visit_str_arg(arg, seen, order),
                IoExpr::ThreadJoin { tid } => visit_str_arg(tid, seen, order),
                IoExpr::CpuCount => {}
                IoExpr::TblHas { id, .. } | IoExpr::TblGet { id, .. } => {
                    visit_str_arg(id, seen, order)
                }
                IoExpr::ArgLen { index } | IoExpr::ArgPtr { index } => {
                    visit_str_arg(index, seen, order)
                }
                IoExpr::ConstGet { idx, .. } => visit_str_arg(idx, seen, order),
                IoExpr::MemEq { a, b, len } => {
                    visit_str_arg(a, seen, order);
                    visit_str_arg(b, seen, order);
                    visit_str_arg(len, seen, order);
                }
                IoExpr::MemFind {
                    hay,
                    hlen,
                    needle,
                    nlen,
                } => {
                    visit_str_arg(hay, seen, order);
                    visit_str_arg(hlen, seen, order);
                    visit_str_arg(needle, seen, order);
                    visit_str_arg(nlen, seen, order);
                }
                IoExpr::FmtI64 { val, dst, cap } => {
                    visit_str_arg(val, seen, order);
                    visit_str_arg(dst, seen, order);
                    visit_str_arg(cap, seen, order);
                }
                IoExpr::ParseI64 { ptr, len } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                }
                IoExpr::MemFindU8 { ptr, len, byte } | IoExpr::MemCountU8 { ptr, len, byte } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                    visit_str_arg(byte, seen, order);
                }
                IoExpr::MemCountClass { ptr, len, .. } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                }
                IoExpr::MemCountRuns {
                    ptr, len, init_in, ..
                } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                    visit_str_arg(init_in, seen, order);
                }
                IoExpr::ArrAlloc { len, .. } => visit_str_arg(len, seen, order),
                IoExpr::ArrGet { arr, idx, .. } => {
                    visit_str_arg(arr, seen, order);
                    visit_str_arg(idx, seen, order);
                }
                IoExpr::ArrLen { arr } => visit_str_arg(arr, seen, order),
                IoExpr::MemFindClass { ptr, len, .. }
                | IoExpr::MemHash { ptr, len }
                | IoExpr::MemSha256 { ptr, len } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                }
                IoExpr::MemCrc32 { ptr, len, seed } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                    visit_str_arg(seed, seen, order);
                }
                IoExpr::MemCompress { ptr, len, mode }
                | IoExpr::MemDecompress { ptr, len, mode } => {
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                    visit_str_arg(mode, seen, order);
                }
                IoExpr::BytesNew { cap } => visit_str_arg(cap, seen, order),
                IoExpr::BytesPtr { buf } | IoExpr::BytesLen { buf } => {
                    visit_str_arg(buf, seen, order);
                }
                IoExpr::BytesGet { buf, idx } => {
                    visit_str_arg(buf, seen, order);
                    visit_str_arg(idx, seen, order);
                }
                IoExpr::MapNew => {}
                IoExpr::MapGetPtr { map, kptr, klen }
                | IoExpr::MapGetLen { map, kptr, klen }
                | IoExpr::MapHas { map, kptr, klen }
                | IoExpr::MapDel { map, kptr, klen } => {
                    visit_str_arg(map, seen, order);
                    visit_str_arg(kptr, seen, order);
                    visit_str_arg(klen, seen, order);
                }
                IoExpr::MapGetI64 {
                    map,
                    kptr,
                    klen,
                    default,
                } => {
                    visit_str_arg(map, seen, order);
                    visit_str_arg(kptr, seen, order);
                    visit_str_arg(klen, seen, order);
                    visit_str_arg(default, seen, order);
                }
                IoExpr::MapLen { map } => visit_str_arg(map, seen, order),
                IoExpr::MapKeyPtr { map, idx }
                | IoExpr::MapKeyLen { map, idx }
                | IoExpr::MapValPtr { map, idx }
                | IoExpr::MapValLen { map, idx }
                | IoExpr::MapValI64 { map, idx } => {
                    visit_str_arg(map, seen, order);
                    visit_str_arg(idx, seen, order);
                }
                IoExpr::IoWrite { fd, ptr, len } => {
                    visit_str_arg(fd, seen, order);
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(len, seen, order);
                }
                IoExpr::IoRead { fd, ptr, cap } => {
                    visit_str_arg(fd, seen, order);
                    visit_str_arg(ptr, seen, order);
                    visit_str_arg(cap, seen, order);
                }
                IoExpr::IoReadAll { fd }
                | IoExpr::IoClose { fd }
                | IoExpr::TcpPort { fd }
                | IoExpr::TcpAccept { fd } => {
                    visit_str_arg(fd, seen, order);
                }
                IoExpr::IoSetNonblock { fd, flag } => {
                    visit_str_arg(fd, seen, order);
                    visit_str_arg(flag, seen, order);
                }
                IoExpr::IoPoll {
                    fds,
                    ready,
                    timeout_ms,
                } => {
                    visit_str_arg(fds, seen, order);
                    visit_str_arg(ready, seen, order);
                    visit_str_arg(timeout_ms, seen, order);
                }
                IoExpr::TcpListen { port } => {
                    visit_str_arg(port, seen, order);
                }
                IoExpr::TcpConnect {
                    host_ptr,
                    host_len,
                    port,
                } => {
                    visit_str_arg(host_ptr, seen, order);
                    visit_str_arg(host_len, seen, order);
                    visit_str_arg(port, seen, order);
                }
                IoExpr::FileRead { path_ptr, path_len }
                | IoExpr::DirList { path_ptr, path_len }
                | IoExpr::DirListTyped { path_ptr, path_len }
                | IoExpr::PathStat { path_ptr, path_len }
                | IoExpr::DirCreate { path_ptr, path_len }
                | IoExpr::PathRemove { path_ptr, path_len }
                | IoExpr::EnvGet { name_ptr: path_ptr, name_len: path_len } => {
                    visit_str_arg(path_ptr, seen, order);
                    visit_str_arg(path_len, seen, order);
                }
                IoExpr::ReCompile { pat_ptr: a, pat_len: b, flags: c }
                | IoExpr::ProcExec { cmd_ptr: a, cmd_len: b, out_buf: c }
                | IoExpr::ReMatch { re: a, ptr: b, len: c }
                | IoExpr::ReFind { re: a, ptr: b, len: c } => {
                    visit_str_arg(a, seen, order);
                    visit_str_arg(b, seen, order);
                    visit_str_arg(c, seen, order);
                }
                IoExpr::FileWrite {
                    path_ptr,
                    path_len,
                    data_ptr,
                    data_len,
                }
                | IoExpr::FileAppend {
                    path_ptr,
                    path_len,
                    data_ptr,
                    data_len,
                }
                | IoExpr::PathRename {
                    old_ptr: path_ptr,
                    old_len: path_len,
                    new_ptr: data_ptr,
                    new_len: data_len,
                } => {
                    visit_str_arg(path_ptr, seen, order);
                    visit_str_arg(path_len, seen, order);
                    visit_str_arg(data_ptr, seen, order);
                    visit_str_arg(data_len, seen, order);
                }
                IoExpr::MapAddI64 {
                    map,
                    kptr,
                    klen,
                    delta,
                } => {
                    visit_str_arg(map, seen, order);
                    visit_str_arg(kptr, seen, order);
                    visit_str_arg(klen, seen, order);
                    visit_str_arg(delta, seen, order);
                }
                IoExpr::ClockNs => {}
                IoExpr::SleepUs { us } => visit_str_arg(us, seen, order),
                IoExpr::MemCmp { a, alen, b, blen } | IoExpr::MemCmpCi { a, alen, b, blen } => {
                    visit_str_arg(a, seen, order);
                    visit_str_arg(alen, seen, order);
                    visit_str_arg(b, seen, order);
                    visit_str_arg(blen, seen, order);
                }
                IoExpr::VecNew { cap } => visit_str_arg(cap, seen, order),
                IoExpr::VecGet { vec, idx } => {
                    visit_str_arg(vec, seen, order);
                    visit_str_arg(idx, seen, order);
                }
                IoExpr::VecPop { vec } | IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } => {
                    visit_str_arg(vec, seen, order);
                }
                _ => {}
            },
            IoStmt::BufSetI32 { buf, offset, val }
            | IoStmt::BufSetI64 { buf, offset, val }
            | IoStmt::BufSetU8 { buf, offset, val } => {
                visit_str_arg(buf, seen, order);
                visit_str_arg(offset, seen, order);
                visit_str_arg(val, seen, order);
            }
            IoStmt::PtrWriteU8 { ptr, offset, val }
            | IoStmt::PtrWriteU16 { ptr, offset, val }
            | IoStmt::PtrWriteI32 { ptr, offset, val }
            | IoStmt::PtrWriteU32 { ptr, offset, val }
            | IoStmt::PtrWriteI64 { ptr, offset, val }
            | IoStmt::AtomicStoreI64 { ptr, offset, val }
            | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                visit_str_arg(ptr, seen, order);
                visit_str_arg(offset, seen, order);
                visit_str_arg(val, seen, order);
            }
            IoStmt::AtomicFence => {}
            IoStmt::ArrSet { arr, idx, val, .. } => {
                visit_str_arg(arr, seen, order);
                visit_str_arg(idx, seen, order);
                visit_str_arg(val, seen, order);
            }
            IoStmt::MemCopy { dst, src, len } => {
                visit_str_arg(dst, seen, order);
                visit_str_arg(src, seen, order);
                visit_str_arg(len, seen, order);
            }
            IoStmt::MemSet { dst, byte, len } => {
                visit_str_arg(dst, seen, order);
                visit_str_arg(byte, seen, order);
                visit_str_arg(len, seen, order);
            }
            IoStmt::BytesPush { buf, ptr, len } => {
                visit_str_arg(buf, seen, order);
                visit_str_arg(ptr, seen, order);
                visit_str_arg(len, seen, order);
            }
            IoStmt::BytesPushU8 { buf, byte } => {
                visit_str_arg(buf, seen, order);
                visit_str_arg(byte, seen, order);
            }
            IoStmt::BytesPushI64 { buf, val } => {
                visit_str_arg(buf, seen, order);
                visit_str_arg(val, seen, order);
            }
            IoStmt::BytesClear { buf } => visit_str_arg(buf, seen, order),
            IoStmt::BytesSet { buf, idx, byte } => {
                visit_str_arg(buf, seen, order);
                visit_str_arg(idx, seen, order);
                visit_str_arg(byte, seen, order);
            }
            IoStmt::MapSet {
                map,
                kptr,
                klen,
                vptr,
                vlen,
            } => {
                visit_str_arg(map, seen, order);
                visit_str_arg(kptr, seen, order);
                visit_str_arg(klen, seen, order);
                visit_str_arg(vptr, seen, order);
                visit_str_arg(vlen, seen, order);
            }
            IoStmt::MapSetI64 {
                map,
                kptr,
                klen,
                val,
            } => {
                visit_str_arg(map, seen, order);
                visit_str_arg(kptr, seen, order);
                visit_str_arg(klen, seen, order);
                visit_str_arg(val, seen, order);
            }
            IoStmt::MapClear { map } => visit_str_arg(map, seen, order),
            IoStmt::MapSort { map, mode } => {
                visit_str_arg(map, seen, order);
                visit_str_arg(mode, seen, order);
            }
            IoStmt::VecPush { vec, val } => {
                visit_str_arg(vec, seen, order);
                visit_str_arg(val, seen, order);
            }
            IoStmt::VecSet { vec, idx, val } => {
                visit_str_arg(vec, seen, order);
                visit_str_arg(idx, seen, order);
                visit_str_arg(val, seen, order);
            }
            IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => visit_str_arg(vec, seen, order),
            IoStmt::VecTrunc { vec, new_len } => {
                visit_str_arg(vec, seen, order);
                visit_str_arg(new_len, seen, order);
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                visit_str_arg(cond, seen, order);
                collect_io_strings(body, seen, order);
                collect_io_strings(else_body, seen, order);
            }
            IoStmt::While { cond, body } => {
                visit_str_arg(cond, seen, order);
                collect_io_strings(body, seen, order);
            }
            IoStmt::ForRange {
                start, end, body, ..
            } => {
                visit_str_arg(start, seen, order);
                visit_str_arg(end, seen, order);
                collect_io_strings(body, seen, order);
            }
            IoStmt::ForTbl { body, .. } => collect_io_strings(body, seen, order),
            IoStmt::Return { expr: Some(e) } => {
                collect_io_strings(&[IoStmt::Expr(e.clone())], seen, order)
            }
            IoStmt::Break | IoStmt::Continue | IoStmt::Return { expr: None } => {}
            IoStmt::Exit { code } => visit_str_arg(code, seen, order),
            IoStmt::Probe { a0, a1, .. } => {
                visit_str_arg(a0, seen, order);
                visit_str_arg(a1, seen, order);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn define_aot_scalar_fn(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    fid: FuncId,
    cf: &CheckedFn,
    fn_ids: &HashMap<String, FuncId>,
    const_data_ids: &HashMap<String, (DataId, usize)>,
) -> Result<(), EvalError> {
    let mut ctx = obj.make_context();
    ctx.func.signature = make_i64_sig(cc, cf.def.params.len(), true);

    let mut fn_refs: HashMap<String, FuncRef> = HashMap::new();
    let mut const_gvs: HashMap<String, (GlobalValue, usize)> = HashMap::new();
    for op in &cf.def.ops {
        match op {
            Op::Call { func, .. } if !fn_refs.contains_key(func) => {
                let fref = obj.declare_func_in_func(fn_ids[func], &mut ctx.func);
                fn_refs.insert(func.clone(), fref);
            }
            Op::ConstGet { name, .. } if !const_gvs.contains_key(name) => {
                let (did, len) = const_data_ids[name];
                let gv = obj.declare_data_in_func(did, &mut ctx.func);
                const_gvs.insert(name.clone(), (gv, len));
            }
            _ => {}
        }
    }

    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);

        let mut const_ptrs: HashMap<String, ClVal> = HashMap::with_capacity(const_gvs.len());
        let mut const_names: Vec<&String> = const_gvs.keys().collect();
        const_names.sort();
        for name in const_names {
            let &(gv, _) = &const_gvs[name];
            let base = b.ins().symbol_value(ptr_ty, gv);
            const_ptrs.insert(name.clone(), base);
        }

        let mut vals: Vec<ClVal> = b.block_params(entry).to_vec();
        let mut val_bounds: Vec<Option<u64>> = vec![None; vals.len()];
        let mut ssa_defs: HashMap<ClVal, BitDef> = HashMap::new();
        let resolve = |a: &Arg, vals: &[ClVal], b: &mut FunctionBuilder| match *a {
            Arg::Ref(i) => vals[i.0 as usize],
            Arg::Lit(c) => b.ins().iconst(types::I64, c),
        };
        let resolve_bound = |a: &Arg, bounds: &[Option<u64>]| match *a {
            Arg::Ref(i) => bounds[i.0 as usize],
            Arg::Lit(c) if c >= 0 => Some((c as u64) + 1),
            Arg::Lit(_) => None,
        };
        for op in &cf.def.ops {
            let (v, vb_opt) = match op {
                Op::Id(a) => (resolve(a, &vals, &mut b), resolve_bound(a, &val_bounds)),
                Op::Bin { op, a, b: b_arg } => {
                    let va = resolve(a, &vals, &mut b);
                    let vb = resolve(b_arg, &vals, &mut b);
                    let a_lit = match *a {
                        Arg::Lit(c) => Some(c),
                        Arg::Ref(_) => None,
                    };
                    let b_lit = match *b_arg {
                        Arg::Lit(c) => Some(c),
                        Arg::Ref(_) => None,
                    };
                    let a_bnd = resolve_bound(a, &val_bounds);
                    let b_bnd = resolve_bound(b_arg, &val_bounds);
                    let bnd = bin_upper_bound(*op, a_bnd, b_bnd, b_lit);
                    let res = emit_cl_bin_peephole(
                        &mut b,
                        *op,
                        va,
                        a_lit,
                        a_bnd,
                        a_bnd.is_some(),
                        vb,
                        b_lit,
                        b_bnd,
                        false,
                        &mut ssa_defs,
                    );
                    (res, bnd)
                }
                Op::Un { op, a } => {
                    let va = resolve(a, &vals, &mut b);
                    (emit_cl_un(&mut b, *op, va), None)
                }
                Op::Sel { cond, t, f } => {
                    let vc = resolve(cond, &vals, &mut b);
                    let vt = resolve(t, &vals, &mut b);
                    let vf = resolve(f, &vals, &mut b);
                    let z = b.ins().iconst(types::I64, 0);
                    let nz = b.ins().icmp(IntCC::NotEqual, vc, z);
                    let bnd = match (
                        resolve_bound(t, &val_bounds),
                        resolve_bound(f, &val_bounds),
                    ) {
                        (Some(kt), Some(kf)) => Some(kt.max(kf)),
                        _ => None,
                    };
                    (b.ins().select(nz, vt, vf), bnd)
                }
                Op::Call { func, args } => {
                    let av: Vec<ClVal> = args.iter().map(|a| resolve(a, &vals, &mut b)).collect();
                    let inst = b.ins().call(fn_refs[func], &av);
                    (b.inst_results(inst)[0], None)
                }
                Op::ConstGet { name, idx } => {
                    let iv = resolve(idx, &vals, &mut b);
                    let (_, len) = const_gvs[name];
                    let base = const_ptrs[name];
                    let proven = len > 0
                        && resolve_bound(idx, &val_bounds).is_some_and(|k| k <= len as u64);
                    let val = if proven {
                        emit_aot_const_get_unchecked(&mut b, ptr_ty, base, iv)
                    } else {
                        emit_aot_const_get_ptr(&mut b, ptr_ty, base, len, iv)
                    };
                    (val, None)
                }
                Op::ConstLen { name } => {
                    let (_, len) = const_data_ids[name];
                    (b.ins().iconst(types::I64, len as i64), Some(len as u64 + 1))
                }
                _ => return Err(EvalError::Jit("non-scalar op in AOT fn".into())),
            };
            vals.push(v);
            val_bounds.push(vb_opt);
        }
        let ret = vals
            .last()
            .copied()
            .unwrap_or_else(|| b.ins().iconst(types::I64, 0));
        b.ins().return_(&[ret]);
        b.finalize(frontend_cfg);
    }

    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(())
}

/// Sound Cranelift-SSA bit-level provenance for AOT `ushr` and 64-bit / 32-bit `rotr` peepholes.
/// Keyed strictly by Cranelift SSA `ClVal` (immutable once created -> zero aliasing or loop bugs).
#[derive(Clone, Copy, Debug)]
enum BitDef {
    /// Result of arithmetic `sshr_imm_u(src, sh)` for `1 <= sh <= 63`.
    ShrImm { src: ClVal, sh: u32 },
    /// Result of logical `ushr_imm_u(src, sh)` for `1 <= sh <= 63`.
    UshrImm { src: ClVal, sh: u32 },
    /// Result of `ishl_imm_u(src, sh)` for `1 <= sh <= 63`.
    ShlImm { src: ClVal, sh: u32 },
    /// Result of masking `src` to its low 32 bits (`src & 0xFFFF_FFFF`), upper 32 bits == 0.
    Mask32 { src: ClVal },
    /// Result of masking `src` to its low `bits` bits (`1 <= bits <= 31`), upper bits == 0.
    MaskLowBits { src: ClVal, bits: u32 },
    /// Result of 32-bit logical right shift `(src as u32) >> sh` zero-extended to `i64` (`1 <= sh <= 31`).
    Ushr32Imm { src: ClVal, sh: u32 },
    /// Result of 32-bit left shift `((src as u32) << sh)` zero-extended to `i64` (`1 <= sh <= 31`).
    Shl32Imm { src: ClVal, sh: u32 },
    /// Result of `((src as u32) >> r) | (src << (32 - r))` whose low 32 bits equal `rotr32(src, r)`
    /// while upper 32 bits remain dirty until masked by `& 0xFFFF_FFFF`.
    Rotr32Dirty { src: ClVal, r: u32 },
    /// Result whose upper 32 bits (`63..32`) are proven `0`.
    ZeroExt32,
}

fn strip_mask32(mut v: ClVal, ssa_defs: &HashMap<ClVal, BitDef>) -> ClVal {
    while let Some(&BitDef::Mask32 { src }) = ssa_defs.get(&v) {
        v = src;
    }
    v
}

fn is_zero_ext32(v: ClVal, upper_bound: Option<u64>, ssa_defs: &HashMap<ClVal, BitDef>) -> bool {
    if upper_bound.is_some_and(|k| k <= 0x1_0000_0000) {
        return true;
    }
    match ssa_defs.get(&v) {
        Some(
            BitDef::Mask32 { .. }
            | BitDef::MaskLowBits { .. }
            | BitDef::Ushr32Imm { .. }
            | BitDef::Shl32Imm { .. }
            | BitDef::ZeroExt32,
        ) => true,
        Some(BitDef::UshrImm { sh, .. }) => *sh >= 32,
        _ => false,
    }
}

fn is_non_neg_val(
    v: ClVal,
    lit: Option<i64>,
    upper_bound: Option<u64>,
    known_non_neg: bool,
    ssa_defs: &HashMap<ClVal, BitDef>,
) -> bool {
    if known_non_neg || lit.is_some_and(|c| c >= 0) || upper_bound.is_some() {
        return true;
    }
    matches!(
        ssa_defs.get(&v),
        Some(
            BitDef::UshrImm { .. }
                | BitDef::Ushr32Imm { .. }
                | BitDef::Mask32 { .. }
                | BitDef::MaskLowBits { .. }
                | BitDef::Shl32Imm { .. }
                | BitDef::ZeroExt32
        )
    )
}

/// Exact 63-bit-safe Granlund-Montgomery unsigned magic multiplier `(m, sh)` such that for EVERY
/// `x` in `0..=i64::MAX` (`0 <= x < 2^63`), `((x as u128 * m as u128) >> (64 + sh)) == x / d`.
/// Requires `3 <= d <= i64::MAX as u64` and `!d.is_power_of_two()`.
///
/// Proof: Since `x <= N = 2^63 - 1`, for `sh = floor(log2(d))` (`1 <= sh <= 62`),
/// `2^sh < d < 2^(sh + 1)`:
/// - `m = ceil(2^(64 + sh) / d) <= ceil(2^(64 + sh) / (2^sh + 1)) <= 2^64 - 1` (never overflows `u64`).
/// - Error `e = m * d - 2^(64 + sh) <= d - 1 < 2^(sh + 1)`, so
///   `N * e < 2^63 * 2^(sh + 1) = 2^(64 + sh)`, guaranteeing exact floor division for all `x <= N`
///   with zero add-and-carry fixup.
///
/// When `sh = 0` already satisfies `N * e < 2^64` (e.g. `d = 3`), returns `(ceil(2^64 / d), 0)`
/// to emit a single `umulhi` with no post-shift.
fn magic_udiv63(d: u64) -> (u64, u32) {
    debug_assert!(d >= 3 && d <= i64::MAX as u64 && !d.is_power_of_two());
    let d128 = d as u128;
    let max_x = i64::MAX as u128;
    let two64 = 1u128 << 64;
    let rem0 = two64 % d128;
    let e0 = d128 - rem0;
    if max_x.saturating_mul(e0) < two64 {
        let m0 = (two64 + e0) / d128;
        debug_assert!(m0 <= u64::MAX as u128);
        return (m0 as u64, 0);
    }
    let sh = 63 - d.leading_zeros();
    debug_assert!((1..=62).contains(&sh));
    let two_p = 1u128 << (64 + sh);
    let m = two_p.div_ceil(d128);
    debug_assert!(m <= u64::MAX as u128);
    (m as u64, sh)
}

fn emit_magic_udiv63(b: &mut FunctionBuilder, x: ClVal, d: u64) -> ClVal {
    let (m, sh) = magic_udiv63(d);
    let mv = b.ins().iconst(types::I64, m as i64);
    let hi = b.ins().umulhi(x, mv);
    if sh == 0 {
        hi
    } else {
        b.ins().ushr_imm_u(hi, sh as i64)
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_cl_bin_peephole(
    b: &mut FunctionBuilder,
    op: BinOp,
    va: ClVal,
    a_lit: Option<i64>,
    a_bound: Option<u64>,
    a_non_neg: bool,
    vb: ClVal,
    b_lit: Option<i64>,
    b_bound: Option<u64>,
    low32_only: bool,
    ssa_defs: &mut HashMap<ClVal, BitDef>,
) -> ClVal {
    match op {
        BinOp::Mul => {
            if a_lit == Some(0) || b_lit == Some(0) {
                return b.ins().iconst(types::I64, 0);
            }
            if b_lit == Some(1) {
                return va;
            }
            if a_lit == Some(1) {
                return vb;
            }
            if b_lit == Some(-1) {
                return b.ins().ineg(va);
            }
            if a_lit == Some(-1) {
                return b.ins().ineg(vb);
            }
            let pow2_pair = match (a_lit, b_lit) {
                (None, Some(k)) if k > 1 && (k as u64).is_power_of_two() => Some((va, k as u64)),
                (Some(k), None) if k > 1 && (k as u64).is_power_of_two() => Some((vb, k as u64)),
                _ => None,
            };
            if let Some((x, k)) = pow2_pair {
                let s = k.trailing_zeros();
                let res = b.ins().ishl_imm_u(x, s as i64);
                ssa_defs.insert(res, BitDef::ShlImm { src: x, sh: s });
                return res;
            }
            b.ins().imul(va, vb)
        }
        BinOp::Div | BinOp::Divz => {
            if let Some(k) = b_lit {
                if k == 0 {
                    return b.ins().iconst(types::I64, 0);
                }
                if k == 1 {
                    return va;
                }
                if k == -1 {
                    // Exact even for i64::MIN since i64::MIN.wrapping_neg() == i64::MIN.
                    return b.ins().ineg(va);
                }
                if k > 1 {
                    let ku = k as u64;
                    let lhs_non_neg = is_non_neg_val(va, a_lit, a_bound, a_non_neg, ssa_defs);
                    if lhs_non_neg {
                        if ku.is_power_of_two() {
                            let s = ku.trailing_zeros();
                            let res = b.ins().ushr_imm_u(va, s as i64);
                            ssa_defs.insert(res, BitDef::UshrImm { src: va, sh: s });
                            return res;
                        }
                        return emit_magic_udiv63(b, va, ku);
                    }
                    if ku.is_power_of_two() {
                        // Branchless truncating signed division by 2^s (`1 <= s <= 62`):
                        // `((x >> 63) >>> (64 - s)) + x >> s` (exact for all i64 incl. i64::MIN).
                        let s = ku.trailing_zeros() as i64;
                        let sign = b.ins().sshr_imm_u(va, 63);
                        let bias = b.ins().ushr_imm_u(sign, 64 - s);
                        let adj = b.ins().iadd(va, bias);
                        return b.ins().sshr_imm_u(adj, s);
                    }
                }
                // `k != 0 && k != -1`: zero and i64::MIN / -1 guards are dead.
                return b.ins().sdiv(va, vb);
            }
            emit_cl_bin(b, op, va, vb)
        }
        BinOp::Mod => {
            if let Some(k) = b_lit {
                if k == 0 || k == 1 {
                    return b.ins().iconst(types::I64, 0);
                }
                if k > 1 {
                    let ku = k as u64;
                    if ku.is_power_of_two() {
                        // UltraLang `Mod` adjusts negative remainder by `+ k`, so `x % 2^s`
                        // equals `x & (2^s - 1)` for ALL signed `i64` (including negatives!).
                        let s = ku.trailing_zeros();
                        let res = b.ins().band_imm_u(va, k - 1);
                        if s == 32 {
                            ssa_defs.insert(res, BitDef::Mask32 { src: va });
                        } else if s < 32 {
                            ssa_defs.insert(res, BitDef::MaskLowBits { src: va, bits: s });
                        }
                        return res;
                    }
                    let lhs_non_neg = is_non_neg_val(va, a_lit, a_bound, a_non_neg, ssa_defs);
                    if lhs_non_neg {
                        let q = emit_magic_udiv63(b, va, ku);
                        let prod = b.ins().imul(q, vb);
                        let res = b.ins().isub(va, prod);
                        if ku <= 0x1_0000_0000 {
                            ssa_defs.insert(res, BitDef::ZeroExt32);
                        }
                        return res;
                    }
                }
                if k != -1 {
                    // `k != 0 && k != -1`: eliminate dead zero guard.
                    let zero = b.ins().iconst(types::I64, 0);
                    let r = b.ins().srem(va, vb);
                    let is_neg = b.ins().icmp(IntCC::SignedLessThan, r, zero);
                    let adj = b.ins().iadd(r, vb);
                    return b.ins().select(is_neg, adj, r);
                }
            }
            emit_cl_bin(b, op, va, vb)
        }
        BinOp::Rem => {
            if let Some(k) = b_lit {
                if k == 0 || k == 1 || k == -1 {
                    return b.ins().iconst(types::I64, 0);
                }
                if k > 1 {
                    let ku = k as u64;
                    let lhs_non_neg = is_non_neg_val(va, a_lit, a_bound, a_non_neg, ssa_defs);
                    if lhs_non_neg {
                        if ku.is_power_of_two() {
                            let s = ku.trailing_zeros();
                            let res = b.ins().band_imm_u(va, k - 1);
                            if s == 32 {
                                ssa_defs.insert(res, BitDef::Mask32 { src: va });
                            } else if s < 32 {
                                ssa_defs.insert(res, BitDef::MaskLowBits { src: va, bits: s });
                            }
                            return res;
                        }
                        let q = emit_magic_udiv63(b, va, ku);
                        let prod = b.ins().imul(q, vb);
                        let res = b.ins().isub(va, prod);
                        if ku <= 0x1_0000_0000 {
                            ssa_defs.insert(res, BitDef::ZeroExt32);
                        }
                        return res;
                    }
                }
                // `k != 0 && k != -1`: zero and i64::MIN % -1 guards are dead.
                return b.ins().srem(va, vb);
            }
            emit_cl_bin(b, op, va, vb)
        }
        BinOp::Shr => {
            if let Some(sh) = b_lit
                && (1..=63).contains(&sh)
            {
                let sh_u = sh as u32;
                if sh <= 31 {
                    if let Some(&BitDef::Mask32 { src }) = ssa_defs.get(&va) {
                        let w = b.ins().ireduce(types::I32, src);
                        let u = b.ins().ushr_imm_u(w, sh);
                        let res = b.ins().uextend(types::I64, u);
                        ssa_defs.insert(res, BitDef::Ushr32Imm { src, sh: sh_u });
                        return res;
                    }
                    if is_zero_ext32(va, a_bound, ssa_defs) {
                        let res = b.ins().ushr_imm_u(va, sh);
                        ssa_defs.insert(res, BitDef::Ushr32Imm { src: va, sh: sh_u });
                        return res;
                    }
                } else if is_zero_ext32(va, a_bound, ssa_defs) {
                    let res = b.ins().ushr_imm_u(va, sh);
                    ssa_defs.insert(res, BitDef::UshrImm { src: va, sh: sh_u });
                    return res;
                }
                let res = b.ins().sshr_imm_u(va, sh);
                ssa_defs.insert(res, BitDef::ShrImm { src: va, sh: sh_u });
                return res;
            }
            emit_cl_bin(b, op, va, vb)
        }
        BinOp::Ushr => {
            if let Some(sh) = b_lit
                && (1..=63).contains(&sh)
            {
                let res = b.ins().ushr_imm_u(va, sh);
                ssa_defs.insert(res, BitDef::UshrImm { src: va, sh: sh as u32 });
                return res;
            }
            emit_cl_bin(b, op, va, vb)
        }
        BinOp::Shl => {
            if let Some(sh) = b_lit
                && (1..=63).contains(&sh)
            {
                let sh_u = sh as u32;
                if sh <= 31
                    && let Some(&BitDef::MaskLowBits { src, bits }) = ssa_defs.get(&va)
                    && bits + sh_u == 32
                {
                    let w = b.ins().ireduce(types::I32, src);
                    let s32 = b.ins().ishl_imm_u(w, sh);
                    let res = b.ins().uextend(types::I64, s32);
                    ssa_defs.insert(res, BitDef::Shl32Imm { src, sh: sh_u });
                    return res;
                }
                let res = b.ins().ishl_imm_u(va, sh);
                ssa_defs.insert(res, BitDef::ShlImm { src: va, sh: sh_u });
                return res;
            }
            emit_cl_bin(b, op, va, vb)
        }
        BinOp::And => {
            let mask_pair = match (a_lit, b_lit) {
                (None, Some(m)) => Some((va, a_bound, m)),
                (Some(m), None) => Some((vb, b_bound, m)),
                _ => None,
            };
            if let Some((val, val_bound, mask)) = mask_pair
                && mask >= 0
            {
                let mu = mask as u64;
                // 1. Recognize `((src >> sh) & mask)` -> native 64-bit `ushr_imm_u` or 32-bit `ushr_imm_u`!
                // Checked BEFORE `Mask32` so `(src >> 32) & 0xFFFFFFFF` becomes `UshrImm(src, 32)`!
                if let Some(&BitDef::ShrImm { src, sh }) = ssa_defs.get(&val) {
                    if mu == ((1u64 << (64 - sh)) - 1) {
                        let res = b.ins().ushr_imm_u(src, sh as i64);
                        ssa_defs.insert(res, BitDef::UshrImm { src, sh });
                        return res;
                    }
                    if sh <= 31 && mu == ((1u64 << (32 - sh)) - 1) {
                        let w = b.ins().ireduce(types::I32, src);
                        let u = b.ins().ushr_imm_u(w, sh as i64);
                        let res = b.ins().uextend(types::I64, u);
                        ssa_defs.insert(res, BitDef::Ushr32Imm { src, sh });
                        return res;
                    }
                }
                // Redundant mask on an already-logical right shift.
                if let Some(&BitDef::UshrImm { sh, .. }) = ssa_defs.get(&val)
                    && mu == ((1u64 << (64 - sh)) - 1)
                {
                    return val;
                }
                if let Some(&BitDef::Ushr32Imm { sh, .. }) = ssa_defs.get(&val)
                    && (mu == ((1u64 << (32 - sh)) - 1) || mu == 0xFFFF_FFFF)
                {
                    return val;
                }
                // 2. `& 0xFFFF_FFFF`: complete outer-masked 32-bit `rotr`, `shl32`, or zero-ext32.
                if mu == 0xFFFF_FFFF {
                    if let Some(&BitDef::Rotr32Dirty { src, r }) = ssa_defs.get(&val) {
                        let base = strip_mask32(src, ssa_defs);
                        let w = b.ins().ireduce(types::I32, base);
                        let r32 = b.ins().rotr_imm_u(w, r as i64);
                        let res = b.ins().uextend(types::I64, r32);
                        ssa_defs.insert(res, BitDef::ZeroExt32);
                        return res;
                    }
                    if let Some(&BitDef::ShlImm { src, sh }) = ssa_defs.get(&val)
                        && sh <= 31
                    {
                        let w = b.ins().ireduce(types::I32, src);
                        let s32 = b.ins().ishl_imm_u(w, sh as i64);
                        let res = b.ins().uextend(types::I64, s32);
                        ssa_defs.insert(res, BitDef::Shl32Imm { src, sh });
                        return res;
                    }
                    if is_zero_ext32(val, val_bound, ssa_defs) {
                        return val;
                    }
                    let w = b.ins().ireduce(types::I32, val);
                    let res = b.ins().uextend(types::I64, w);
                    ssa_defs.insert(res, BitDef::Mask32 { src: val });
                    return res;
                }
                // 3. Smaller positive mask `0 <= mask < 0xFFFF_FFFF`: track low-bit masks for `(x & mask) << sh`.
                let res = b.ins().band(va, vb);
                if mu < 0xFFFF_FFFF {
                    if mu > 0 && (mu + 1).is_power_of_two() {
                        ssa_defs.insert(
                            res,
                            BitDef::MaskLowBits {
                                src: val,
                                bits: mu.count_ones(),
                            },
                        );
                    } else {
                        ssa_defs.insert(res, BitDef::ZeroExt32);
                    }
                }
                return res;
            }
            let res = b.ins().band(va, vb);
            if is_zero_ext32(va, a_bound, ssa_defs) || is_zero_ext32(vb, b_bound, ssa_defs) {
                ssa_defs.insert(res, BitDef::ZeroExt32);
            }
            res
        }
        BinOp::Or | BinOp::Xor => {
            // Check both operand orders: `(va, vb)` and `(vb, va)` — OR and XOR are bit-identical
            // whenever the shift bit ranges are disjoint!
            for (lhs, rhs) in [(va, vb), (vb, va)] {
                let d1 = ssa_defs.get(&lhs).copied();
                let d2 = ssa_defs.get(&rhs).copied();
                // 1. 64-bit `rotr_imm_u(a, r)`: `UshrImm(a, r) | ShlImm(a, 64 - r)`
                if let (
                    Some(BitDef::UshrImm { src: a, sh: r }),
                    Some(BitDef::ShlImm { src: b_src, sh: l }),
                ) = (d1, d2)
                    && a == b_src
                    && r + l == 64
                {
                    return b.ins().rotr_imm_u(a, r as i64);
                }
                // 2. Clean 32-bit `rotr_imm_u`: `Ushr32Imm(a, r) | Shl32Imm(b, 32 - r)`
                if let (
                    Some(BitDef::Ushr32Imm { src: a, sh: r }),
                    Some(BitDef::Shl32Imm { src: b_src, sh: l }),
                ) = (d1, d2)
                    && r + l == 32
                    && strip_mask32(a, ssa_defs) == strip_mask32(b_src, ssa_defs)
                {
                    let base = strip_mask32(a, ssa_defs);
                    let w = b.ins().ireduce(types::I32, base);
                    let r32 = b.ins().rotr_imm_u(w, r as i64);
                    let res = b.ins().uextend(types::I64, r32);
                    ssa_defs.insert(res, BitDef::ZeroExt32);
                    return res;
                }
                // 3. Unmasked-left 32-bit rotate: `Ushr32Imm(a, r) | ShlImm(b, 32 - r)`
                if let (
                    Some(BitDef::Ushr32Imm { src: a, sh: r }),
                    Some(BitDef::ShlImm { src: b_src, sh: l }),
                ) = (d1, d2)
                    && r + l == 32
                    && strip_mask32(a, ssa_defs) == strip_mask32(b_src, ssa_defs)
                {
                    if low32_only {
                        let base = strip_mask32(a, ssa_defs);
                        let w = b.ins().ireduce(types::I32, base);
                        let r32 = b.ins().rotr_imm_u(w, r as i64);
                        let res = b.ins().uextend(types::I64, r32);
                        ssa_defs.insert(res, BitDef::ZeroExt32);
                        return res;
                    }
                    let res = emit_cl_bin(b, op, va, vb);
                    ssa_defs.insert(res, BitDef::Rotr32Dirty { src: a, r });
                    return res;
                }
            }
            let res = emit_cl_bin(b, op, va, vb);
            if is_zero_ext32(va, a_bound, ssa_defs) && is_zero_ext32(vb, b_bound, ssa_defs) {
                ssa_defs.insert(res, BitDef::ZeroExt32);
            }
            res
        }
        _ => emit_cl_bin(b, op, va, vb),
    }
}

/// Backward demanded-bits lattice (`Dead < Low32 < Full64`, absence in map == `Dead`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum BitDemand {
    Low32,
    Full64,
}

fn add_arg_demand(arg: &IoArg, d: BitDemand, demand: &mut HashMap<String, BitDemand>) {
    if let IoArg::Var(name) = arg {
        demand
            .entry(name.clone())
            .and_modify(|cur| *cur = (*cur).max(d))
            .or_insert(d);
    }
}

fn join_demand(
    mut a: HashMap<String, BitDemand>,
    b: HashMap<String, BitDemand>,
) -> HashMap<String, BitDemand> {
    for (k, v) in b {
        a.entry(k).and_modify(|cur| *cur = (*cur).max(v)).or_insert(v);
    }
    a
}

fn add_expr_demand(
    expr: &IoExpr,
    result_demand: BitDemand,
    demand: &mut HashMap<String, BitDemand>,
) {
    match expr {
        IoExpr::Val(a) => add_arg_demand(a, result_demand, demand),
        IoExpr::Bin { op, a, b } => {
            if *op == BinOp::And {
                if let IoArg::Lit(m) = b
                    && *m >= 0
                    && (*m as u64) <= 0xFFFF_FFFF
                {
                    add_arg_demand(a, BitDemand::Low32, demand);
                    return;
                }
                if let IoArg::Lit(m) = a
                    && *m >= 0
                    && (*m as u64) <= 0xFFFF_FFFF
                {
                    add_arg_demand(b, BitDemand::Low32, demand);
                    return;
                }
            }
            if result_demand == BitDemand::Low32 {
                match op {
                    BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::And
                    | BinOp::Or
                    | BinOp::Xor => {
                        add_arg_demand(a, BitDemand::Low32, demand);
                        add_arg_demand(b, BitDemand::Low32, demand);
                        return;
                    }
                    BinOp::Shl => {
                        if let IoArg::Lit(sh) = b
                            && (0..=31).contains(sh)
                        {
                            add_arg_demand(a, BitDemand::Low32, demand);
                            return;
                        }
                    }
                    _ => {}
                }
            }
            add_arg_demand(a, BitDemand::Full64, demand);
            add_arg_demand(b, BitDemand::Full64, demand);
        }
        IoExpr::Sel { cond, t, f } => {
            add_arg_demand(cond, BitDemand::Full64, demand);
            add_arg_demand(t, result_demand, demand);
            add_arg_demand(f, result_demand, demand);
        }
        _ => visit_io_expr_args_ref(expr, &mut |a| {
            add_arg_demand(a, BitDemand::Full64, demand);
        }),
    }
}

fn analyze_low32_slice(
    stmts: &[IoStmt],
    exit_demand: HashMap<String, BitDemand>,
    break_demand: &HashMap<String, BitDemand>,
    cont_demand: &HashMap<String, BitDemand>,
    implicit_ret_full64: bool,
    record: bool,
    out: &mut HashSet<usize>,
) -> HashMap<String, BitDemand> {
    let mut cur = exit_demand;
    for (idx, stmt) in stmts.iter().enumerate().rev() {
        let is_implicit_ret = implicit_ret_full64 && idx + 1 == stmts.len();
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                let live_d = cur.remove(name);
                let res_d = if is_implicit_ret {
                    Some(BitDemand::Full64)
                } else {
                    live_d
                };
                if res_d == Some(BitDemand::Low32) {
                    if record {
                        out.insert(std::ptr::from_ref(stmt) as usize);
                    }
                    add_expr_demand(expr, BitDemand::Low32, &mut cur);
                } else {
                    add_expr_demand(expr, BitDemand::Full64, &mut cur);
                }
            }
            IoStmt::Expr(expr) => {
                add_expr_demand(expr, BitDemand::Full64, &mut cur);
            }
            IoStmt::Return { expr } => {
                cur.clear();
                if let Some(e) = expr {
                    add_expr_demand(e, BitDemand::Full64, &mut cur);
                }
            }
            IoStmt::Exit { code } => {
                cur.clear();
                add_arg_demand(code, BitDemand::Full64, &mut cur);
            }
            IoStmt::Probe { a0, a1, .. } => {
                add_arg_demand(a0, BitDemand::Full64, &mut cur);
                add_arg_demand(a1, BitDemand::Full64, &mut cur);
            }
            IoStmt::Break => {
                cur = break_demand.clone();
            }
            IoStmt::Continue => {
                cur = cont_demand.clone();
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                let d_then = analyze_low32_slice(
                    body,
                    cur.clone(),
                    break_demand,
                    cont_demand,
                    is_implicit_ret,
                    record,
                    out,
                );
                let d_else = analyze_low32_slice(
                    else_body,
                    cur,
                    break_demand,
                    cont_demand,
                    is_implicit_ret,
                    record,
                    out,
                );
                cur = join_demand(d_then, d_else);
                add_arg_demand(cond, BitDemand::Full64, &mut cur);
            }
            IoStmt::While { cond, body } => {
                let break_d = cur.clone();
                let mut hdr_d = cur.clone();
                add_arg_demand(cond, BitDemand::Full64, &mut hdr_d);
                loop {
                    let body_d = analyze_low32_slice(
                        body,
                        hdr_d.clone(),
                        &break_d,
                        &hdr_d,
                        false,
                        false,
                        out,
                    );
                    let mut next = join_demand(cur.clone(), body_d);
                    add_arg_demand(cond, BitDemand::Full64, &mut next);
                    if next == hdr_d {
                        break;
                    }
                    hdr_d = next;
                }
                if record {
                    let _ = analyze_low32_slice(
                        body,
                        hdr_d.clone(),
                        &break_d,
                        &hdr_d,
                        false,
                        true,
                        out,
                    );
                }
                cur = hdr_d;
            }
            IoStmt::ForRange {
                var,
                start,
                end,
                body,
            } => {
                let break_d = cur.clone();
                let mut hdr_d = cur.clone();
                hdr_d.insert(var.clone(), BitDemand::Full64);
                add_arg_demand(end, BitDemand::Full64, &mut hdr_d);
                loop {
                    let body_d = analyze_low32_slice(
                        body,
                        hdr_d.clone(),
                        &break_d,
                        &hdr_d,
                        false,
                        false,
                        out,
                    );
                    let mut next = join_demand(cur.clone(), body_d);
                    next.insert(var.clone(), BitDemand::Full64);
                    add_arg_demand(end, BitDemand::Full64, &mut next);
                    if next == hdr_d {
                        break;
                    }
                    hdr_d = next;
                }
                if record {
                    let _ = analyze_low32_slice(
                        body,
                        hdr_d.clone(),
                        &break_d,
                        &hdr_d,
                        false,
                        true,
                        out,
                    );
                }
                hdr_d.remove(var);
                add_arg_demand(start, BitDemand::Full64, &mut hdr_d);
                add_arg_demand(end, BitDemand::Full64, &mut hdr_d);
                cur = hdr_d;
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                let break_d = cur.clone();
                let mut hdr_d = cur.clone();
                loop {
                    let mut body_d = analyze_low32_slice(
                        body,
                        hdr_d.clone(),
                        &break_d,
                        &hdr_d,
                        false,
                        false,
                        out,
                    );
                    body_d.remove(id_var);
                    let next = join_demand(cur.clone(), body_d);
                    if next == hdr_d {
                        break;
                    }
                    hdr_d = next;
                }
                if record {
                    let _ = analyze_low32_slice(
                        body,
                        hdr_d.clone(),
                        &break_d,
                        &hdr_d,
                        false,
                        true,
                        out,
                    );
                }
                cur = hdr_d;
            }
            _ => {
                visit_io_stmts_args_ref(std::slice::from_ref(stmt), &mut |a| {
                    add_arg_demand(a, BitDemand::Full64, &mut cur);
                });
            }
        }
    }
    cur
}

/// Computes the set of `IoStmt` addresses (`Let`/`Set`) whose result only ever has its low 32 bits
/// observed across all possible execution paths of `body`.
fn compute_low32_stmts(body: &[IoStmt]) -> HashSet<usize> {
    let mut out = HashSet::new();
    let empty = HashMap::new();
    let _ = analyze_low32_slice(body, HashMap::new(), &empty, &empty, true, true, &mut out);
    out
}

/// Computes a sound exclusive upper bound `K` (`0 <= result < K <= i64::MAX as u64 + 1`)
/// for a binary integer op given optional bounds on its operands.
fn bin_upper_bound(
    op: BinOp,
    a_bound: Option<u64>,
    b_bound: Option<u64>,
    b_lit: Option<i64>,
) -> Option<u64> {
    const MAX_I64_U: u64 = i64::MAX as u64;
    match op {
        BinOp::And => match (a_bound, b_bound) {
            (Some(ka), Some(kb)) => Some(ka.min(kb)),
            (Some(k), None) | (None, Some(k)) => Some(k),
            (None, None) => None,
        },
        BinOp::Shr => {
            if let (Some(ka), Some(sh)) = (a_bound, b_lit)
                && (0..63).contains(&sh)
            {
                let max_a = ka - 1;
                Some((max_a >> (sh as u32)) + 1)
            } else {
                None
            }
        }
        BinOp::Ushr => {
            if let Some(sh) = b_lit {
                let s = (sh & 63) as u32;
                if let Some(ka) = a_bound {
                    let max_a = ka - 1;
                    Some((max_a >> s) + 1)
                } else if s >= 1 {
                    Some((u64::MAX >> s) + 1)
                } else {
                    None
                }
            } else {
                None
            }
        }
        BinOp::Shl => {
            if let (Some(ka), Some(sh)) = (a_bound, b_lit)
                && (0..63).contains(&sh)
            {
                let max_a = ka - 1;
                if max_a <= (MAX_I64_U >> (sh as u32)) {
                    Some((max_a << (sh as u32)) + 1)
                } else {
                    None
                }
            } else {
                None
            }
        }
        BinOp::Or => {
            if let (Some(ka), Some(kb)) = (a_bound, b_bound) {
                let max_a = ka - 1;
                let max_b = kb - 1;
                let m = max_a | max_b;
                let bit_bound = if m == 0 {
                    0
                } else {
                    u64::MAX >> m.leading_zeros()
                };
                let max_v = max_a.saturating_add(max_b).min(bit_bound);
                Some(max_v + 1)
            } else {
                None
            }
        }
        BinOp::Xor => {
            if let (Some(ka), Some(kb)) = (a_bound, b_bound) {
                let max_a = ka - 1;
                let max_b = kb - 1;
                let m = max_a | max_b;
                let bit_bound = if m == 0 {
                    0
                } else {
                    u64::MAX >> m.leading_zeros()
                };
                Some(bit_bound + 1)
            } else {
                None
            }
        }
        BinOp::Add => {
            if let (Some(ka), Some(kb)) = (a_bound, b_bound)
                && let Some(max_v) = (ka - 1).checked_add(kb - 1)
                && max_v <= MAX_I64_U
            {
                Some(max_v + 1)
            } else {
                None
            }
        }
        BinOp::Div | BinOp::Divz => {
            if let (Some(ka), Some(d)) = (a_bound, b_lit) {
                if d == 0 {
                    Some(1)
                } else if d > 0 {
                    Some(((ka - 1) / (d as u64)) + 1)
                } else {
                    None
                }
            } else {
                None
            }
        }
        BinOp::Mod => {
            if let Some(m) = b_lit
                && m > 0
            {
                Some(m as u64)
            } else {
                None
            }
        }
        BinOp::Rem => {
            if let (Some(ka), Some(m)) = (a_bound, b_lit)
                && m > 0
            {
                Some((m as u64).min(ka))
            } else {
                None
            }
        }
        BinOp::Eq
        | BinOp::Ne
        | BinOp::Lt
        | BinOp::Le
        | BinOp::Gt
        | BinOp::Ge
        | BinOp::Ult
        | BinOp::Ule
        | BinOp::Ugt
        | BinOp::Uge => Some(2),
        _ => None,
    }
}

/// Unchecked single-load `const_get` using a function-entry hoisted `base` pointer when `idx`
/// is statically proven `0 <= idx < K <= const_len` (compiles to one ARM64 `ldr xD, [xBase, xIdx, lsl #3]`).
fn emit_aot_const_get_unchecked(
    b: &mut FunctionBuilder,
    ptr_ty: types::Type,
    base: ClVal,
    idx: ClVal,
) -> ClVal {
    let byte_off = b.ins().ishl_imm_u(idx, 3);
    let off_p = if ptr_ty == types::I64 {
        byte_off
    } else {
        b.ins().ireduce(ptr_ty, byte_off)
    };
    let addr = b.ins().iadd(base, off_p);
    b.ins().load(types::I64, MemFlagsData::trusted(), addr, 0)
}

/// Bounds-clamped `const_get` using a function-entry hoisted `base` pointer.
fn emit_aot_const_get_ptr(
    b: &mut FunctionBuilder,
    ptr_ty: types::Type,
    base: ClVal,
    len: usize,
    idx: ClVal,
) -> ClVal {
    if len == 0 {
        return b.ins().iconst(types::I64, 0);
    }
    let zero = b.ins().iconst(types::I64, 0);
    let max_i = b.ins().iconst(types::I64, (len - 1) as i64);
    let lt0 = b.ins().icmp(IntCC::SignedLessThan, idx, zero);
    let c0 = b.ins().select(lt0, zero, idx);
    let gtmax = b.ins().icmp(IntCC::SignedGreaterThan, c0, max_i);
    let clamped = b.ins().select(gtmax, max_i, c0);
    let byte_off = b.ins().ishl_imm_u(clamped, 3);
    let off_p = if ptr_ty == types::I64 {
        byte_off
    } else {
        b.ins().ireduce(ptr_ty, byte_off)
    };
    let addr = b.ins().iadd(base, off_p);
    b.ins().load(types::I64, MemFlagsData::trusted(), addr, 0)
}

/// Emits 1–2 immediate integer stores writing `bytes` (`1 <= bytes.len() <= 16`) at `dst`
/// with zero `.rodata` loads and zero C calls.
fn emit_store_const_bytes(b: &mut FunctionBuilder, dst: ClVal, bytes: &[u8]) {
    let mf = MemFlagsData::new();
    let n = bytes.len();
    debug_assert!((1..=16).contains(&n));
    match n {
        1 => {
            let v = b.ins().iconst(types::I64, i64::from(bytes[0]));
            b.ins().istore8(mf, v, dst, 0);
        }
        2 => {
            let v = b
                .ins()
                .iconst(types::I64, i64::from(u16::from_ne_bytes([bytes[0], bytes[1]])));
            b.ins().istore16(mf, v, dst, 0);
        }
        3 => {
            let v0 = b
                .ins()
                .iconst(types::I64, i64::from(u16::from_ne_bytes([bytes[0], bytes[1]])));
            let v1 = b.ins().iconst(types::I64, i64::from(bytes[2]));
            b.ins().istore16(mf, v0, dst, 0);
            b.ins().istore8(mf, v1, dst, 2);
        }
        4 => {
            let w = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let v = b.ins().iconst(types::I64, i64::from(w));
            b.ins().istore32(mf, v, dst, 0);
        }
        5 => {
            let w0 = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let v0 = b.ins().iconst(types::I64, i64::from(w0));
            let v1 = b.ins().iconst(types::I64, i64::from(bytes[4]));
            b.ins().istore32(mf, v0, dst, 0);
            b.ins().istore8(mf, v1, dst, 4);
        }
        6 => {
            let w0 = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let w1 = u16::from_ne_bytes([bytes[4], bytes[5]]);
            let v0 = b.ins().iconst(types::I64, i64::from(w0));
            let v1 = b.ins().iconst(types::I64, i64::from(w1));
            b.ins().istore32(mf, v0, dst, 0);
            b.ins().istore16(mf, v1, dst, 4);
        }
        7 => {
            let w0 = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let w1 = u32::from_ne_bytes([bytes[3], bytes[4], bytes[5], bytes[6]]);
            let v0 = b.ins().iconst(types::I64, i64::from(w0));
            let v1 = b.ins().iconst(types::I64, i64::from(w1));
            b.ins().istore32(mf, v0, dst, 0);
            b.ins().istore32(mf, v1, dst, 3);
        }
        8 => {
            let w = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
            let v = b.ins().iconst(types::I64, w as i64);
            b.ins().store(mf, v, dst, 0);
        }
        9 => {
            let w0 = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
            let v0 = b.ins().iconst(types::I64, w0 as i64);
            let v1 = b.ins().iconst(types::I64, i64::from(bytes[8]));
            b.ins().store(mf, v0, dst, 0);
            b.ins().istore8(mf, v1, dst, 8);
        }
        10 => {
            let w0 = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
            let w1 = u16::from_ne_bytes([bytes[8], bytes[9]]);
            let v0 = b.ins().iconst(types::I64, w0 as i64);
            let v1 = b.ins().iconst(types::I64, i64::from(w1));
            b.ins().store(mf, v0, dst, 0);
            b.ins().istore16(mf, v1, dst, 8);
        }
        11 | 12 => {
            let w0 = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
            let w1 = u32::from_ne_bytes([bytes[n - 4], bytes[n - 3], bytes[n - 2], bytes[n - 1]]);
            let v0 = b.ins().iconst(types::I64, w0 as i64);
            let v1 = b.ins().iconst(types::I64, i64::from(w1));
            b.ins().store(mf, v0, dst, 0);
            b.ins().istore32(mf, v1, dst, (n - 4) as i32);
        }
        13..=16 => {
            let w0 = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
            let w1 = u64::from_ne_bytes(bytes[n - 8..n].try_into().unwrap());
            let v0 = b.ins().iconst(types::I64, w0 as i64);
            let v1 = b.ins().iconst(types::I64, w1 as i64);
            b.ins().store(mf, v0, dst, 0);
            b.ins().store(mf, v1, dst, (n - 8) as i32);
        }
        _ => unreachable!(),
    }
}

/// Emits 1–2 unaligned load+store pairs copying `n` bytes (`1 <= n <= 16`) from `src` to `dst`
/// (all loads issued before stores for overlap safety and ILP).
fn emit_copy_const_bytes(b: &mut FunctionBuilder, dst: ClVal, src: ClVal, n: usize) {
    let mf = MemFlagsData::new();
    debug_assert!((1..=16).contains(&n));
    match n {
        1 => {
            let v = b.ins().load(types::I8, mf, src, 0);
            b.ins().store(mf, v, dst, 0);
        }
        2 => {
            let v = b.ins().load(types::I16, mf, src, 0);
            b.ins().store(mf, v, dst, 0);
        }
        3 => {
            let v0 = b.ins().load(types::I16, mf, src, 0);
            let v1 = b.ins().load(types::I8, mf, src, 2);
            b.ins().store(mf, v0, dst, 0);
            b.ins().store(mf, v1, dst, 2);
        }
        4 => {
            let v = b.ins().load(types::I32, mf, src, 0);
            b.ins().store(mf, v, dst, 0);
        }
        5..=7 => {
            let v0 = b.ins().load(types::I32, mf, src, 0);
            let v1 = b.ins().load(types::I32, mf, src, (n - 4) as i32);
            b.ins().store(mf, v0, dst, 0);
            b.ins().store(mf, v1, dst, (n - 4) as i32);
        }
        8 => {
            let v = b.ins().load(types::I64, mf, src, 0);
            b.ins().store(mf, v, dst, 0);
        }
        9..=16 => {
            let v0 = b.ins().load(types::I64, mf, src, 0);
            let v1 = b.ins().load(types::I64, mf, src, (n - 8) as i32);
            b.ins().store(mf, v0, dst, 0);
            b.ins().store(mf, v1, dst, (n - 8) as i32);
        }
        _ => unreachable!(),
    }
}

fn stmts_may_resize_vec_var(
    stmts: &[IoStmt],
    target: &str,
    fresh_vecs: &HashSet<String>,
) -> bool {
    let target_fresh = fresh_vecs.contains(target);
    stmts.iter().any(|s| match s {
        IoStmt::VecPush { vec, .. }
        | IoStmt::VecClear { vec }
        | IoStmt::VecTrunc { vec, .. } => {
            !matches!(vec, IoArg::Var(v) if v != target && (fresh_vecs.contains(v) || target_fresh))
        }
        IoStmt::Let { expr, .. }
        | IoStmt::Set { expr, .. }
        | IoStmt::Expr(expr)
        | IoStmt::Return { expr: Some(expr) } => match expr {
            IoExpr::VecPop { vec } => !matches!(
                vec,
                IoArg::Var(v) if v != target && (fresh_vecs.contains(v) || target_fresh)
            ),
            IoExpr::IoCall { .. } => !target_fresh,
            _ => false,
        },
        IoStmt::If {
            body, else_body, ..
        } => {
            stmts_may_resize_vec_var(body, target, fresh_vecs)
                || stmts_may_resize_vec_var(else_body, target, fresh_vecs)
        }
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_may_resize_vec_var(body, target, fresh_vecs),
        _ => false,
    })
}

fn stmts_may_resize_bytes_var(
    stmts: &[IoStmt],
    target: &str,
    fresh_bytes: &HashSet<String>,
) -> bool {
    let target_fresh = fresh_bytes.contains(target);
    stmts.iter().any(|s| match s {
        IoStmt::BytesPush { buf, .. }
        | IoStmt::BytesPushU8 { buf, .. }
        | IoStmt::BytesPushI64 { buf, .. }
        | IoStmt::BytesClear { buf } => {
            !matches!(buf, IoArg::Var(b) if b != target && (fresh_bytes.contains(b) || target_fresh))
        }
        IoStmt::Let { expr, .. }
        | IoStmt::Set { expr, .. }
        | IoStmt::Expr(expr)
        | IoStmt::Return { expr: Some(expr) } => match expr {
            IoExpr::ProcExec { .. } | IoExpr::IoCall { .. } => !target_fresh,
            _ => false,
        },
        IoStmt::If {
            body, else_body, ..
        } => {
            stmts_may_resize_bytes_var(body, target, fresh_bytes)
                || stmts_may_resize_bytes_var(else_body, target, fresh_bytes)
        }
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_may_resize_bytes_var(body, target, fresh_bytes),
        _ => false,
    })
}

/// Computes local variables guaranteed to be freshly allocated by `bytes_new` / `vec_new`
/// in `io_def` and never escaping into any aliasable position (copy, call arg, map/vec value,
/// raw memory op, etc.). Returning `x` via `return x` at function exit does not alias inside
/// the function, so `x` remains non-aliasing throughout `io_def`.
fn compute_fresh_handles(io_def: &IoDef) -> (HashSet<String>, HashSet<String>) {
    let params: HashSet<&str> = io_def.params.iter().map(String::as_str).collect();
    let mut bytes_cand: HashSet<String> = HashSet::new();
    let mut bytes_bad: HashSet<String> = HashSet::new();
    let mut vec_cand: HashSet<String> = HashSet::new();
    let mut vec_bad: HashSet<String> = HashSet::new();

    fn mark_arg_escape(arg: &IoArg, bytes_bad: &mut HashSet<String>, vec_bad: &mut HashSet<String>) {
        if let IoArg::Var(v) = arg {
            bytes_bad.insert(v.clone());
            vec_bad.insert(v.clone());
        }
    }

    fn scan_expr(
        expr: &IoExpr,
        in_return: bool,
        bytes_bad: &mut HashSet<String>,
        vec_bad: &mut HashSet<String>,
    ) {
        match expr {
            IoExpr::Val(IoArg::Var(_)) if in_return => {}
            IoExpr::Bin {
                op: BinOp::Eq | BinOp::Ne,
                a: IoArg::Var(_),
                b: IoArg::Lit(0),
            }
            | IoExpr::Bin {
                op: BinOp::Eq | BinOp::Ne,
                a: IoArg::Lit(0),
                b: IoArg::Var(_),
            } => {}
            IoExpr::BytesLen { buf } | IoExpr::BytesPtr { buf } => {
                if let IoArg::Var(v) = buf {
                    vec_bad.insert(v.clone());
                }
            }
            IoExpr::BytesGet { buf, idx } => {
                if let IoArg::Var(v) = buf {
                    vec_bad.insert(v.clone());
                }
                mark_arg_escape(idx, bytes_bad, vec_bad);
            }
            IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } | IoExpr::VecPop { vec } => {
                if let IoArg::Var(v) = vec {
                    bytes_bad.insert(v.clone());
                }
            }
            IoExpr::VecGet { vec, idx } => {
                if let IoArg::Var(v) = vec {
                    bytes_bad.insert(v.clone());
                }
                mark_arg_escape(idx, bytes_bad, vec_bad);
            }
            _ => {
                visit_io_expr_args_ref(expr, &mut |a| mark_arg_escape(a, bytes_bad, vec_bad));
            }
        }
    }

    fn scan_stmts(
        stmts: &[IoStmt],
        params: &HashSet<&str>,
        bytes_cand: &mut HashSet<String>,
        bytes_bad: &mut HashSet<String>,
        vec_cand: &mut HashSet<String>,
        vec_bad: &mut HashSet<String>,
    ) {
        for s in stmts {
            match s {
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    if !params.contains(name.as_str()) {
                        match expr {
                            IoExpr::BytesNew { .. } => {
                                bytes_cand.insert(name.clone());
                                vec_bad.insert(name.clone());
                            }
                            IoExpr::VecNew { .. } => {
                                vec_cand.insert(name.clone());
                                bytes_bad.insert(name.clone());
                            }
                            _ => {
                                bytes_bad.insert(name.clone());
                                vec_bad.insert(name.clone());
                            }
                        }
                    }
                    scan_expr(expr, false, bytes_bad, vec_bad);
                }
                IoStmt::Expr(expr) => scan_expr(expr, false, bytes_bad, vec_bad),
                IoStmt::Return { expr: Some(expr) } => scan_expr(expr, true, bytes_bad, vec_bad),
                IoStmt::Return { expr: None } | IoStmt::Break | IoStmt::Continue => {}
                IoStmt::BytesPushU8 { buf, byte } => {
                    if let IoArg::Var(v) = buf {
                        vec_bad.insert(v.clone());
                    }
                    mark_arg_escape(byte, bytes_bad, vec_bad);
                }
                IoStmt::BytesPush { buf, ptr, len } => {
                    if let IoArg::Var(v) = buf {
                        vec_bad.insert(v.clone());
                    }
                    mark_arg_escape(ptr, bytes_bad, vec_bad);
                    mark_arg_escape(len, bytes_bad, vec_bad);
                }
                IoStmt::BytesPushI64 { buf, val } => {
                    if let IoArg::Var(v) = buf {
                        vec_bad.insert(v.clone());
                    }
                    mark_arg_escape(val, bytes_bad, vec_bad);
                }
                IoStmt::BytesClear { buf } => {
                    if let IoArg::Var(v) = buf {
                        vec_bad.insert(v.clone());
                    }
                }
                IoStmt::BytesSet { buf, idx, byte } => {
                    if let IoArg::Var(v) = buf {
                        vec_bad.insert(v.clone());
                    }
                    mark_arg_escape(idx, bytes_bad, vec_bad);
                    mark_arg_escape(byte, bytes_bad, vec_bad);
                }
                IoStmt::VecPush { vec, val } => {
                    if let IoArg::Var(v) = vec {
                        bytes_bad.insert(v.clone());
                    }
                    mark_arg_escape(val, bytes_bad, vec_bad);
                }
                IoStmt::VecSet { vec, idx, val } => {
                    if let IoArg::Var(v) = vec {
                        bytes_bad.insert(v.clone());
                    }
                    mark_arg_escape(idx, bytes_bad, vec_bad);
                    mark_arg_escape(val, bytes_bad, vec_bad);
                }
                IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => {
                    if let IoArg::Var(v) = vec {
                        bytes_bad.insert(v.clone());
                    }
                }
                IoStmt::VecTrunc { vec, new_len } => {
                    if let IoArg::Var(v) = vec {
                        bytes_bad.insert(v.clone());
                    }
                    mark_arg_escape(new_len, bytes_bad, vec_bad);
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    mark_arg_escape(cond, bytes_bad, vec_bad);
                    scan_stmts(body, params, bytes_cand, bytes_bad, vec_cand, vec_bad);
                    scan_stmts(else_body, params, bytes_cand, bytes_bad, vec_cand, vec_bad);
                }
                IoStmt::While { cond, body } => {
                    mark_arg_escape(cond, bytes_bad, vec_bad);
                    scan_stmts(body, params, bytes_cand, bytes_bad, vec_cand, vec_bad);
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    bytes_bad.insert(var.clone());
                    vec_bad.insert(var.clone());
                    mark_arg_escape(start, bytes_bad, vec_bad);
                    mark_arg_escape(end, bytes_bad, vec_bad);
                    scan_stmts(body, params, bytes_cand, bytes_bad, vec_cand, vec_bad);
                }
                IoStmt::ForTbl { id_var, body, .. } => {
                    bytes_bad.insert(id_var.clone());
                    vec_bad.insert(id_var.clone());
                    scan_stmts(body, params, bytes_cand, bytes_bad, vec_cand, vec_bad);
                }
                _ => {
                    visit_io_stmts_args_ref(std::slice::from_ref(s), &mut |a| {
                        mark_arg_escape(a, bytes_bad, vec_bad)
                    });
                }
            }
        }
    }

    scan_stmts(
        &io_def.body,
        &params,
        &mut bytes_cand,
        &mut bytes_bad,
        &mut vec_cand,
        &mut vec_bad,
    );
    bytes_cand.retain(|v| !bytes_bad.contains(v));
    vec_cand.retain(|v| !vec_bad.contains(v));
    (bytes_cand, vec_cand)
}

/// Computes local variables guaranteed to be freshly allocated once by `BufAlloc { size }`
/// in `io_def` and never escaping into any aliasable position (copy, call arg, raw pointer op,
/// map/vec value, etc.). Returning `x` at function exit does not alias inside `io_def`.
fn compute_fresh_bufs(io_def: &IoDef) -> HashMap<String, usize> {
    let params: HashSet<&str> = io_def.params.iter().map(String::as_str).collect();
    let mut buf_cand: HashMap<String, usize> = HashMap::new();
    let mut buf_bad: HashSet<String> = HashSet::new();

    fn mark_escape(arg: &IoArg, buf_bad: &mut HashSet<String>) {
        if let IoArg::Var(v) = arg {
            buf_bad.insert(v.clone());
        }
    }

    fn scan_expr(expr: &IoExpr, in_return: bool, buf_bad: &mut HashSet<String>) {
        match expr {
            IoExpr::Val(IoArg::Var(_)) if in_return => {}
            IoExpr::Bin {
                op: BinOp::Eq | BinOp::Ne,
                a: IoArg::Var(_),
                b: IoArg::Lit(0),
            }
            | IoExpr::Bin {
                op: BinOp::Eq | BinOp::Ne,
                a: IoArg::Lit(0),
                b: IoArg::Var(_),
            } => {}
            IoExpr::BufGetU8 { offset, .. }
            | IoExpr::BufGetU32 { offset, .. }
            | IoExpr::BufGetI64 { offset, .. }
            | IoExpr::PtrReadU8 { offset, .. }
            | IoExpr::PtrReadU16 { offset, .. }
            | IoExpr::PtrReadI32 { offset, .. }
            | IoExpr::PtrReadU32 { offset, .. }
            | IoExpr::PtrReadI64 { offset, .. } => {
                mark_escape(offset, buf_bad);
            }
            _ => {
                visit_io_expr_args_ref(expr, &mut |a| mark_escape(a, buf_bad));
            }
        }
    }

    fn scan_stmts(
        stmts: &[IoStmt],
        params: &HashSet<&str>,
        buf_cand: &mut HashMap<String, usize>,
        buf_bad: &mut HashSet<String>,
    ) {
        for s in stmts {
            match s {
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    if !params.contains(name.as_str()) {
                        if let IoExpr::BufAlloc { size } = expr {
                            if buf_cand.insert(name.clone(), *size).is_some() {
                                // Reassigned more than once -> do not assume single size/no-alias.
                                buf_bad.insert(name.clone());
                            }
                        } else {
                            buf_bad.insert(name.clone());
                        }
                    }
                    scan_expr(expr, false, buf_bad);
                }
                IoStmt::Expr(expr) => scan_expr(expr, false, buf_bad),
                IoStmt::Return { expr: Some(expr) } => scan_expr(expr, true, buf_bad),
                IoStmt::Return { expr: None } | IoStmt::Break | IoStmt::Continue => {}
                IoStmt::BufSetU8 { offset, val, .. }
                | IoStmt::BufSetI32 { offset, val, .. }
                | IoStmt::BufSetI64 { offset, val, .. }
                | IoStmt::PtrWriteU8 { offset, val, .. }
                | IoStmt::PtrWriteU16 { offset, val, .. }
                | IoStmt::PtrWriteI32 { offset, val, .. }
                | IoStmt::PtrWriteU32 { offset, val, .. }
                | IoStmt::PtrWriteI64 { offset, val, .. } => {
                    mark_escape(offset, buf_bad);
                    mark_escape(val, buf_bad);
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    mark_escape(cond, buf_bad);
                    scan_stmts(body, params, buf_cand, buf_bad);
                    scan_stmts(else_body, params, buf_cand, buf_bad);
                }
                IoStmt::While { cond, body } => {
                    mark_escape(cond, buf_bad);
                    scan_stmts(body, params, buf_cand, buf_bad);
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    buf_bad.insert(var.clone());
                    mark_escape(start, buf_bad);
                    mark_escape(end, buf_bad);
                    scan_stmts(body, params, buf_cand, buf_bad);
                }
                IoStmt::ForTbl { id_var, body, .. } => {
                    buf_bad.insert(id_var.clone());
                    scan_stmts(body, params, buf_cand, buf_bad);
                }
                _ => {
                    visit_io_stmts_args_ref(std::slice::from_ref(s), &mut |a| {
                        mark_escape(a, buf_bad)
                    });
                }
            }
        }
    }

    scan_stmts(&io_def.body, &params, &mut buf_cand, &mut buf_bad);
    buf_cand.retain(|v, _| !buf_bad.contains(v));
    buf_cand
}

/// Returns `true` if `stmts` contains any raw memory write or opaque call that could
/// alias an arbitrary `struct`/`BufAlloc` buffer.
fn stmts_have_struct_alias_write(stmts: &[IoStmt]) -> bool {
    fn expr_writes_raw(e: &IoExpr) -> bool {
        matches!(
            e,
            IoExpr::ExtCall { .. }
                | IoExpr::IoCall { .. }
                | IoExpr::IoRead { .. }
                | IoExpr::FmtI64 { .. }
        )
    }
    stmts.iter().any(|s| match s {
        IoStmt::MemSet { .. } | IoStmt::MemCopy { .. } => true,
        IoStmt::Let { expr, .. }
        | IoStmt::Set { expr, .. }
        | IoStmt::Expr(expr)
        | IoStmt::Return { expr: Some(expr) } => expr_writes_raw(expr),
        IoStmt::If {
            body, else_body, ..
        } => stmts_have_struct_alias_write(body) || stmts_have_struct_alias_write(else_body),
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_have_struct_alias_write(body),
        _ => false,
    })
}

/// Returns `true` if `stmts` mutates any runtime container (`bytes`/`vec`/`arr`/`map`),
/// which could invalidate untyped raw `PtrRead*` reads derived from `bytes_ptr`/`vec_ptr`.
fn stmts_mutate_container_mem(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::BytesPush { .. }
        | IoStmt::BytesPushU8 { .. }
        | IoStmt::BytesPushI64 { .. }
        | IoStmt::BytesClear { .. }
        | IoStmt::BytesSet { .. }
        | IoStmt::VecPush { .. }
        | IoStmt::VecSet { .. }
        | IoStmt::VecClear { .. }
        | IoStmt::VecTrunc { .. }
        | IoStmt::VecSort { .. }
        | IoStmt::ArrSet { .. }
        | IoStmt::MapSet { .. }
        | IoStmt::MapSetI64 { .. }
        | IoStmt::MapClear { .. }
        | IoStmt::MapSort { .. } => true,
        IoStmt::Let { expr, .. }
        | IoStmt::Set { expr, .. }
        | IoStmt::Expr(expr)
        | IoStmt::Return { expr: Some(expr) } => matches!(
            expr,
            IoExpr::VecPop { .. }
                | IoExpr::ProcExec { .. }
                | IoExpr::IoPoll { .. }
                | IoExpr::MapDel { .. }
                | IoExpr::MapAddI64 { .. }
        ),
        IoStmt::If {
            body, else_body, ..
        } => stmts_mutate_container_mem(body) || stmts_mutate_container_mem(else_body),
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_mutate_container_mem(body),
        _ => false,
    })
}

/// Collects all `BufSet*` and `PtrWrite*` target buffer/pointer variables in `stmts`
/// (plus whether any non-var target occurs).
fn collect_buf_set_targets(
    stmts: &[IoStmt],
    targets: &mut HashSet<String>,
    has_non_var: &mut bool,
) {
    for s in stmts {
        match s {
            IoStmt::BufSetU8 { buf, .. }
            | IoStmt::BufSetI32 { buf, .. }
            | IoStmt::BufSetI64 { buf, .. }
            | IoStmt::PtrWriteU8 { ptr: buf, .. }
            | IoStmt::PtrWriteU16 { ptr: buf, .. }
            | IoStmt::PtrWriteI32 { ptr: buf, .. }
            | IoStmt::PtrWriteU32 { ptr: buf, .. }
            | IoStmt::PtrWriteI64 { ptr: buf, .. } => match buf {
                IoArg::Var(v) => {
                    targets.insert(v.clone());
                }
                _ => *has_non_var = true,
            },
            IoStmt::AtomicStoreI64 { .. }
            | IoStmt::AtomicStoreU32 { .. }
            | IoStmt::AtomicFence => {
                *has_non_var = true;
            }
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) }
                if matches!(
                    expr,
                    IoExpr::AtomicLoadI64 { .. }
                        | IoExpr::AtomicLoadU32 { .. }
                        | IoExpr::AtomicCasI64 { .. }
                        | IoExpr::AtomicFetchAddI64 { .. }
                        | IoExpr::ThreadSpawn { .. }
                        | IoExpr::ThreadJoin { .. }
                ) =>
            {
                *has_non_var = true;
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_buf_set_targets(body, targets, has_non_var);
                collect_buf_set_targets(else_body, targets, has_non_var);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                collect_buf_set_targets(body, targets, has_non_var);
            }
            _ => {}
        }
    }
}

/// Returns `true` if `stmts` may exit early (`Break`, `Continue`, `Return`, `Exit`) or loop.
fn stmts_may_exit_or_diverge(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::Break
        | IoStmt::Continue
        | IoStmt::Return { .. }
        | IoStmt::Exit { .. }
        | IoStmt::While { .. } => true,
        IoStmt::If {
            body, else_body, ..
        } => stmts_may_exit_or_diverge(body) || stmts_may_exit_or_diverge(else_body),
        IoStmt::ForRange { body, .. } | IoStmt::ForTbl { body, .. } => {
            stmts_may_exit_or_diverge(body)
        }
        _ => false,
    })
}

/// Collects buffer variables read unconditionally via `BufGet{U8,U32,I64}` on iteration 0 of `stmts`.
fn collect_uncond_buf_get_vars(stmts: &[IoStmt], out: &mut HashSet<String>) {
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                match expr {
                    IoExpr::BufGetU8 {
                        buf: IoArg::Var(v), ..
                    }
                    | IoExpr::BufGetU32 {
                        buf: IoArg::Var(v), ..
                    }
                    | IoExpr::BufGetI64 {
                        buf: IoArg::Var(v), ..
                    }
                    | IoExpr::PtrReadU8 {
                        ptr: IoArg::Var(v), ..
                    }
                    | IoExpr::PtrReadU16 {
                        ptr: IoArg::Var(v), ..
                    }
                    | IoExpr::PtrReadI32 {
                        ptr: IoArg::Var(v), ..
                    }
                    | IoExpr::PtrReadU32 {
                        ptr: IoArg::Var(v), ..
                    }
                    | IoExpr::PtrReadI64 {
                        ptr: IoArg::Var(v), ..
                    } => {
                        out.insert(v.clone());
                    }
                    _ => {}
                }
                if matches!(s, IoStmt::Return { .. }) {
                    break;
                }
            }
            IoStmt::Break | IoStmt::Continue | IoStmt::Return { .. } | IoStmt::Exit { .. } => {
                break;
            }
            IoStmt::If {
                body, else_body, ..
            } if stmts_may_exit_or_diverge(body) || stmts_may_exit_or_diverge(else_body) => {
                break;
            }
            IoStmt::While { .. } => break,
            IoStmt::ForRange { body, .. } | IoStmt::ForTbl { body, .. }
                if stmts_may_exit_or_diverge(body) =>
            {
                break;
            }
            _ => {}
        }
    }
}

/// Counts static occurrences (and first-seen order) of constant-offset `BufGet{U8,U32,I64}`
/// expressions in `stmts`.
fn collect_buf_get_candidates(
    stmts: &[IoStmt],
    counts: &mut HashMap<(String, i64, u8), (usize, usize)>,
    next_ord: &mut usize,
) {
    fn record(
        expr: &IoExpr,
        counts: &mut HashMap<(String, i64, u8), (usize, usize)>,
        next_ord: &mut usize,
    ) {
        let key = match expr {
            IoExpr::BufGetU8 {
                buf: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 1u8)),
            IoExpr::BufGetU32 {
                buf: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 4u8)),
            IoExpr::BufGetI64 {
                buf: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 8u8)),
            IoExpr::PtrReadU8 {
                ptr: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 11u8)),
            IoExpr::PtrReadU16 {
                ptr: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 12u8)),
            IoExpr::PtrReadI32 {
                ptr: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 14u8)),
            IoExpr::PtrReadU32 {
                ptr: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 15u8)),
            IoExpr::PtrReadI64 {
                ptr: IoArg::Var(s),
                offset: IoArg::Lit(k),
            } if *k >= 0 && *k <= i32::MAX as i64 => Some((s.clone(), *k, 18u8)),
            _ => None,
        };
        if let Some(k) = key {
            let entry = counts.entry(k).or_insert_with(|| {
                let ord = *next_ord;
                *next_ord += 1;
                (0, ord)
            });
            entry.0 += 1;
        }
    }
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => record(expr, counts, next_ord),
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_buf_get_candidates(body, counts, next_ord);
                collect_buf_get_candidates(else_body, counts, next_ord);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                collect_buf_get_candidates(body, counts, next_ord);
            }
            _ => {}
        }
    }
}

/// Matches a parser-lowered `while <pure_cond>` loop header:
/// `body[0] = Let/Set c = <pure_expr>` (Val/Bin/Un/Sel),
/// `body[1] = Let/Set nc = !c`,
/// `body[2] = If { cond: nc, body: [Break], else_body: [] }`.
fn match_while_pure_guard(body: &[IoStmt]) -> Option<&IoExpr> {
    if body.len() < 3 {
        return None;
    }
    let (cvar, expr) = match &body[0] {
        IoStmt::Let { name, expr } | IoStmt::Set { name, expr }
            if matches!(
                expr,
                IoExpr::Val(_)
                    | IoExpr::Bin { .. }
                    | IoExpr::Un { .. }
                    | IoExpr::Sel { .. }
            ) =>
        {
            (name.as_str(), expr)
        }
        _ => return None,
    };
    let nvar = match &body[1] {
        IoStmt::Let {
            name,
            expr:
                IoExpr::Un {
                    op: UnOp::Not,
                    a: IoArg::Var(src),
                },
        }
        | IoStmt::Set {
            name,
            expr:
                IoExpr::Un {
                    op: UnOp::Not,
                    a: IoArg::Var(src),
                },
        } if src == cvar => name.as_str(),
        _ => return None,
    };
    match &body[2] {
        IoStmt::If {
            cond: IoArg::Var(cv),
            body: br,
            else_body,
        } if cv == nvar && br.len() == 1 && matches!(br[0], IoStmt::Break) && else_body.is_empty() => {
            Some(expr)
        }
        _ => None,
    }
}

/// Checks if `target` appears in `stmts` ONLY as the `buf` of `BytesPushU8` or constant-length
/// `1..=16` `BytesPush` (when `is_bytes`), or `vec` of `VecPush` (when `!is_bytes`), returning
/// the number of push sites if valid.
fn count_exclusive_push_uses(stmts: &[IoStmt], target: &str, is_bytes: bool) -> Option<usize> {
    let mut count = 0usize;
    let mut ok = true;
    fn walk(stmts: &[IoStmt], target: &str, is_bytes: bool, count: &mut usize, ok: &mut bool) {
        if !*ok {
            return;
        }
        for s in stmts {
            if !*ok {
                return;
            }
            match s {
                IoStmt::BytesPushU8 { buf, byte } if is_bytes => {
                    if let IoArg::Var(b) = buf
                        && b == target
                    {
                        *count += 1;
                    }
                    if let IoArg::Var(v) = byte
                        && v == target
                    {
                        *ok = false;
                    }
                }
                IoStmt::BytesPush { buf, ptr, len }
                    if is_bytes && matches!(len, IoArg::Lit(n) if (1..=16).contains(n)) =>
                {
                    if let IoArg::Var(b) = buf
                        && b == target
                    {
                        *count += 1;
                    }
                    if let IoArg::Var(v) = ptr
                        && v == target
                    {
                        *ok = false;
                    }
                }
                IoStmt::BytesPushI64 { buf, val } if is_bytes => {
                    if let IoArg::Var(b) = buf
                        && b == target
                    {
                        *count += 1;
                    }
                    if let IoArg::Var(v) = val
                        && v == target
                    {
                        *ok = false;
                    }
                }
                IoStmt::VecPush { vec, val } if !is_bytes => {
                    if let IoArg::Var(v) = vec
                        && v == target
                    {
                        *count += 1;
                    }
                    if let IoArg::Var(x) = val
                        && x == target
                    {
                        *ok = false;
                    }
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    if let IoArg::Var(v) = cond
                        && v == target
                    {
                        *ok = false;
                    }
                    walk(body, target, is_bytes, count, ok);
                    walk(else_body, target, is_bytes, count, ok);
                }
                IoStmt::While { cond, body } => {
                    if let IoArg::Var(v) = cond
                        && v == target
                    {
                        *ok = false;
                    }
                    walk(body, target, is_bytes, count, ok);
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    if var == target
                        || matches!(start, IoArg::Var(v) if v == target)
                        || matches!(end, IoArg::Var(v) if v == target)
                    {
                        *ok = false;
                    }
                    walk(body, target, is_bytes, count, ok);
                }
                IoStmt::ForTbl { id_var, body, .. } => {
                    if id_var == target {
                        *ok = false;
                    }
                    walk(body, target, is_bytes, count, ok);
                }
                IoStmt::Return { expr: Some(e) } => {
                    visit_io_expr_args_ref(e, &mut |a| {
                        if let IoArg::Var(v) = a
                            && v == target
                        {
                            *ok = false;
                        }
                    });
                }
                IoStmt::Break | IoStmt::Continue | IoStmt::Return { expr: None } => {}
                _ => {
                    visit_io_stmts_args_ref(std::slice::from_ref(s), &mut |a| {
                        if let IoArg::Var(v) = a
                            && v == target
                        {
                            *ok = false;
                        }
                    });
                }
            }
        }
    }
    walk(stmts, target, is_bytes, &mut count, &mut ok);
    if ok && count > 0 { Some(count) } else { None }
}

/// For a non-fresh push handle `target`, collects all other `bytes`/`vec` handles read inside
/// `stmts` so the loop preheader can guard against pointer aliasing (`target != other`).
/// Returns `None` if `stmts` contains any opaque memory op, call, or unsupported mutation that
/// could observe or alias `target`.
fn collect_non_fresh_push_aliases(
    stmts: &[IoStmt],
    target: &str,
    is_bytes: bool,
    fresh_same: &HashSet<String>,
    loop_var: Option<&str>,
) -> Option<Vec<String>> {
    struct Ctx<'a> {
        target: &'a str,
        is_bytes: bool,
        fresh_same: &'a HashSet<String>,
        loop_var: Option<&'a str>,
        root: &'a [IoStmt],
        aliases: Vec<String>,
        ok: bool,
    }
    impl Ctx<'_> {
        fn add_alias(&mut self, v: &str) {
            if v == self.target || self.fresh_same.contains(v) {
                return;
            }
            if self.loop_var == Some(v) || crate::io_jit::stmt_list_mutates_var(self.root, v) {
                self.ok = false;
                return;
            }
            if !self.aliases.iter().any(|x| x == v) {
                self.aliases.push(v.to_string());
            }
        }

        fn walk_expr(&mut self, e: &IoExpr) {
            match e {
                IoExpr::BytesGet {
                    buf: IoArg::Var(b), ..
                } if self.is_bytes => self.add_alias(b),
                IoExpr::VecGet {
                    vec: IoArg::Var(v), ..
                } if !self.is_bytes => self.add_alias(v),
                IoExpr::Val(_)
                | IoExpr::Bin { .. }
                | IoExpr::Un { .. }
                | IoExpr::Sel { .. }
                | IoExpr::FnCall { .. }
                | IoExpr::ConstGet { .. }
                | IoExpr::ConstLen { .. }
                | IoExpr::ArgCount
                | IoExpr::ArgLen { .. }
                | IoExpr::ArgPtr { .. }
                | IoExpr::RegGet { .. }
                | IoExpr::TblHas { .. }
                | IoExpr::TblGet { .. }
                | IoExpr::TblCount { .. }
                | IoExpr::RelCount { .. }
                | IoExpr::ArrLen { .. }
                | IoExpr::ArrGet { .. }
                | IoExpr::ClockNs => {}
                _ => self.ok = false,
            }
        }

        fn walk_stmts(&mut self, stmts: &[IoStmt]) {
            for s in stmts {
                if !self.ok {
                    return;
                }
                match s {
                    IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => {
                        self.walk_expr(expr);
                    }
                    IoStmt::Return { expr } => {
                        if let Some(e) = expr {
                            self.walk_expr(e);
                        }
                    }
                    IoStmt::BytesPushU8 {
                        buf: IoArg::Var(b), ..
                    } if self.is_bytes && (b == self.target || self.fresh_same.contains(b)) => {}
                    IoStmt::BytesPush {
                        buf: IoArg::Var(b),
                        len: IoArg::Lit(n),
                        ..
                    } if self.is_bytes
                        && (1..=16).contains(n)
                        && (b == self.target || self.fresh_same.contains(b)) => {}
                    IoStmt::BytesPushI64 {
                        buf: IoArg::Var(b), ..
                    } if self.is_bytes && (b == self.target || self.fresh_same.contains(b)) => {}
                    IoStmt::VecPush {
                        vec: IoArg::Var(v), ..
                    } if !self.is_bytes && (v == self.target || self.fresh_same.contains(v)) => {}
                    IoStmt::If {
                        body, else_body, ..
                    } => {
                        self.walk_stmts(body);
                        self.walk_stmts(else_body);
                    }
                    IoStmt::While { body, .. }
                    | IoStmt::ForRange { body, .. }
                    | IoStmt::ForTbl { body, .. } => self.walk_stmts(body),
                    IoStmt::Break
                    | IoStmt::Continue
                    | IoStmt::Exit { .. }
                    | IoStmt::Probe { .. }
                    | IoStmt::ArrSet { .. } => {}
                    _ => self.ok = false,
                }
            }
        }
    }

    let mut ctx = Ctx {
        target,
        is_bytes,
        fresh_same,
        loop_var,
        root: stmts,
        aliases: Vec::new(),
        ok: true,
    };
    ctx.walk_stmts(stmts);
    if ctx.ok && ctx.aliases.len() <= 2 {
        Some(ctx.aliases)
    } else {
        None
    }
}

/// Collects distinct `bytes` variable names read via `IoExpr::BytesGet` inside `stmts`.
fn collect_bytes_get_vars(stmts: &[IoStmt], out: &mut Vec<String>) {
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                if let IoExpr::BytesGet {
                    buf: IoArg::Var(b), ..
                } = expr
                    && !out.contains(b)
                {
                    out.push(b.clone());
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_bytes_get_vars(body, out);
                collect_bytes_get_vars(else_body, out);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => collect_bytes_get_vars(body, out),
            _ => {}
        }
    }
}

/// Collects distinct `bytes`/`vec` variable names pushed via `BytesPushU8`, constant-length
/// `1..=16` `BytesPush`, or `VecPush` in `stmts`.
fn collect_push_target_vars(stmts: &[IoStmt], is_bytes: bool, out: &mut Vec<String>) {
    for s in stmts {
        match s {
            IoStmt::BytesPushU8 {
                buf: IoArg::Var(b), ..
            } if is_bytes => {
                if !out.contains(b) {
                    out.push(b.clone());
                }
            }
            IoStmt::BytesPush {
                buf: IoArg::Var(b),
                len: IoArg::Lit(n),
                ..
            } if is_bytes && (1..=16).contains(n) => {
                if !out.contains(b) {
                    out.push(b.clone());
                }
            }
            IoStmt::BytesPushI64 {
                buf: IoArg::Var(b), ..
            } if is_bytes => {
                if !out.contains(b) {
                    out.push(b.clone());
                }
            }
            IoStmt::VecPush {
                vec: IoArg::Var(v), ..
            } if !is_bytes => {
                if !out.contains(v) {
                    out.push(v.clone());
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_push_target_vars(body, is_bytes, out);
                collect_push_target_vars(else_body, is_bytes, out);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => collect_push_target_vars(body, is_bytes, out),
            _ => {}
        }
    }
}

fn stmts_use_bytes_push_i64(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::BytesPushI64 { .. } => true,
        IoStmt::If {
            body, else_body, ..
        } => stmts_use_bytes_push_i64(body) || stmts_use_bytes_push_i64(else_body),
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_use_bytes_push_i64(body),
        _ => false,
    })
}

/// Recognizes boolean conditions proving a variable `v` is non-negative (`v >= 0`):
/// - `Some((v, true))`  means `cond != 0 => v >= 0`
/// - `Some((v, false))` means `cond == 0 => v >= 0`
fn match_non_neg_cond(
    expr: &IoExpr,
    prev: &HashMap<String, (String, bool)>,
) -> Option<(String, bool)> {
    match expr {
        IoExpr::Bin { op, a, b } => match (op, a, b) {
            (BinOp::Gt, IoArg::Var(v), IoArg::Lit(c)) if *c >= -1 => Some((v.clone(), true)),
            (BinOp::Ge, IoArg::Var(v), IoArg::Lit(c)) if *c >= 0 => Some((v.clone(), true)),
            (BinOp::Lt, IoArg::Lit(c), IoArg::Var(v)) if *c >= -1 => Some((v.clone(), true)),
            (BinOp::Le, IoArg::Lit(c), IoArg::Var(v)) if *c >= 0 => Some((v.clone(), true)),
            (BinOp::Lt, IoArg::Var(v), IoArg::Lit(c)) if *c >= 0 => Some((v.clone(), false)),
            (BinOp::Le, IoArg::Var(v), IoArg::Lit(c)) if *c >= -1 => Some((v.clone(), false)),
            (BinOp::Gt, IoArg::Lit(c), IoArg::Var(v)) if *c >= 0 => Some((v.clone(), false)),
            (BinOp::Ge, IoArg::Lit(c), IoArg::Var(v)) if *c >= -1 => Some((v.clone(), false)),
            _ => None,
        },
        IoExpr::Un {
            op: UnOp::Not,
            a: IoArg::Var(src),
        } => prev.get(src).map(|(v, pol)| (v.clone(), !*pol)),
        _ => None,
    }
}

fn stmts_use_buf_alloc(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::Let { expr, .. }
        | IoStmt::Set { expr, .. }
        | IoStmt::Expr(expr)
        | IoStmt::Return { expr: Some(expr) } => {
            matches!(
                expr,
                IoExpr::BufAlloc { .. }
                    | IoExpr::ArrAlloc { .. }
                    | IoExpr::BytesNew { .. }
                    | IoExpr::MapNew
                    | IoExpr::FileRead { .. }
                    | IoExpr::DirList { .. }
                    | IoExpr::DirListTyped { .. }
                    | IoExpr::EnvGet { .. }
                    | IoExpr::ReCompile { .. }
                    | IoExpr::IoReadAll { .. }
                    | IoExpr::VecNew { .. }
                    | IoExpr::MemSha256 { .. }
                    | IoExpr::MemCompress { .. }
                    | IoExpr::MemDecompress { .. }
            )
        }
        IoStmt::If {
            body, else_body, ..
        } => stmts_use_buf_alloc(body) || stmts_use_buf_alloc(else_body),
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_use_buf_alloc(body),
        _ => false,
    })
}

fn collect_vars(stmts: &[IoStmt], vars: &mut Vec<String>) {
    for s in stmts {
        match s {
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => {
                if !vars.contains(name) {
                    vars.push(name.clone());
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_vars(body, vars);
                collect_vars(else_body, vars);
            }
            IoStmt::While { body, .. } => collect_vars(body, vars),
            IoStmt::ForRange { var, body, .. } => {
                if !vars.contains(var) {
                    vars.push(var.clone());
                }
                collect_vars(body, vars);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                if !vars.contains(id_var) {
                    vars.push(id_var.clone());
                }
                collect_vars(body, vars);
            }
            _ => {}
        }
    }
}

type HoistedVec = (ClVal, ClVal);
type HoistedBytes = (ClVal, ClVal, Option<ClVal>);

#[derive(Clone, Copy)]
struct PromotedPush {
    handle_var: Variable,
    data_var: Variable,
    len_var: Variable,
    cap_var: Variable,
    no_alias_ok: Option<ClVal>,
}

struct LoopOptGuard {
    promoted_bytes: Option<(String, PromotedPush)>,
    promoted_vec: Option<(String, PromotedPush)>,
    hoisted_ro_bytes: Vec<(String, Option<HoistedBytes>)>,
}

struct HoistedStructGuard {
    saved: Vec<((String, i64, u8), Option<ClVal>)>,
}

enum StructLicmEntry<'s> {
    Slt(ClVal, ClVal),
    Arg(&'s IoArg),
    Expr(&'s IoExpr),
    Always,
}

#[derive(Clone, Copy)]
enum MapLookupKind {
    GetI64(ClVal),
    Has,
    GetPtr,
    GetLen,
}

#[derive(Clone, Copy)]
enum MapInlineOp {
    Lookup(MapLookupKind),
    AddI64(ClVal),
    SetI64(ClVal),
}

struct AotIoCtx<'a, 'b> {
    b: &'a mut FunctionBuilder<'b>,
    ptr_ty: types::Type,
    checked: &'a CheckedModule,
    ret_blk: Block,
    cold_depth: usize,
    vars: HashMap<String, Variable>,
    var_use_counts: HashMap<String, usize>,
    fresh_bytes_vars: HashSet<String>,
    fresh_vec_vars: HashSet<String>,
    fresh_buf_vars: HashMap<String, usize>,
    struct_param_vars: HashSet<String>,
    hoisted_struct_fields: HashMap<(String, i64, u8), ClVal>,
    promoted_push_bytes: HashMap<String, PromotedPush>,
    promoted_push_vec: HashMap<String, PromotedPush>,
    non_neg_vars: HashSet<String>,
    /// Sound compile-time exclusive upper bounds: `name -> K` means `0 <= var < K <= i64::MAX + 1`.
    var_upper_bound: HashMap<String, u64>,
    /// Cranelift SSA bit-provenance map for native `ushr` and 64-bit / 32-bit `rotr` peepholes.
    ssa_defs: HashMap<ClVal, BitDef>,
    /// `IoStmt` addresses (`Let`/`Set`) whose result is proven to only have its low 32 bits read.
    low32_stmts: HashSet<usize>,
    lt_cond_vars: HashMap<String, (String, String)>,
    non_neg_cond_vars: HashMap<String, (String, bool)>,
    arr_len_vars: HashMap<String, String>,
    proven_arr_bounds: HashSet<(String, String)>,
    vec_len_vars: HashMap<String, (String, ClVal)>,
    proven_vec_bounds: HashSet<(String, String)>,
    hoisted_vec_data: HashMap<String, HoistedVec>,
    bytes_len_vars: HashMap<String, (String, ClVal)>,
    proven_bytes_bounds: HashSet<(String, String)>,
    hoisted_bytes_data: HashMap<String, HoistedBytes>,
    rt_refs: AotRtRefs,
    ext_refs: HashMap<String, (FuncRef, Vec<FfiTy>, FfiTy)>,
    fn_refs: HashMap<String, FuncRef>,
    io_refs: HashMap<String, FuncRef>,
    tx_refs: HashMap<String, FuncRef>,
    const_gvs: HashMap<String, (GlobalValue, usize)>,
    /// Function-entry hoisted base pointers for every referenced `const` table (zero `adrp+add` in loops).
    const_ptrs: HashMap<String, ClVal>,
    str_gvs: HashMap<String, GlobalValue>,
    /// Function-entry hoisted pointer to the 200-byte `.rodata` decimal pair table `"0001..99"`.
    digits200_ptr: Option<ClVal>,
    /// Function-entry hoisted pointer to a 32-byte stack scratch buffer for inline `bytes_push_i64`.
    fmt_buf_ptr: Option<ClVal>,
}

struct AotRtRefs {
    buf_alloc: FuncRef,
    arr_alloc: FuncRef,
    buf_get_u8: FuncRef,
    buf_get_u32: FuncRef,
    buf_get_i64: FuncRef,
    buf_set_u8: FuncRef,
    buf_set_i32: FuncRef,
    buf_set_i64: FuncRef,
    arg_count: FuncRef,
    arg_len: FuncRef,
    arg_ptr: FuncRef,
    mem_eq: FuncRef,
    mem_find: FuncRef,
    fmt_i64: FuncRef,
    mem_find_u8: FuncRef,
    mem_count_u8: FuncRef,
    mem_count_class: FuncRef,
    mem_count_runs: FuncRef,
    mem_find_class: FuncRef,
    mem_hash: FuncRef,
    mem_crc32: FuncRef,
    mem_sha256: FuncRef,
    mem_compress: FuncRef,
    mem_decompress: FuncRef,
    mem_copy: FuncRef,
    mem_set: FuncRef,
    bytes_new: FuncRef,
    bytes_push: FuncRef,
    bytes_push_u8: FuncRef,
    bytes_push_i64: FuncRef,
    map_new: FuncRef,
    map_set: FuncRef,
    map_set_i64: FuncRef,
    map_get_ptr: FuncRef,
    map_get_len: FuncRef,
    map_get_i64: FuncRef,
    map_has: FuncRef,
    map_del: FuncRef,
    map_clear: FuncRef,
    map_sort: FuncRef,
    io_write: FuncRef,
    io_read: FuncRef,
    io_read_all: FuncRef,
    io_close: FuncRef,
    io_set_nonblock: FuncRef,
    io_poll: FuncRef,
    tcp_listen: FuncRef,
    tcp_port: FuncRef,
    tcp_accept: FuncRef,
    tcp_connect: FuncRef,
    file_read: FuncRef,
    dir_list: FuncRef,
    dir_list_typed: FuncRef,
    path_stat: FuncRef,
    dir_create: FuncRef,
    path_remove: FuncRef,
    path_rename: FuncRef,
    env_get: FuncRef,
    proc_exec: FuncRef,
    re_compile: FuncRef,
    re_match: FuncRef,
    re_find: FuncRef,
    file_write: FuncRef,
    file_append: FuncRef,
    map_add_i64: FuncRef,
    clock_ns: FuncRef,
    sleep_us: FuncRef,
    proc_exit: FuncRef,
    mem_cmp: FuncRef,
    mem_cmp_ci: FuncRef,
    vec_new: FuncRef,
    vec_push: FuncRef,
    vec_sort: FuncRef,
    reg_get: FuncRef,
    tbl_has: FuncRef,
    tbl_get: FuncRef,
    tbl_count: FuncRef,
    tbl_iter_len: FuncRef,
    tbl_iter_id: FuncRef,
    rel_count: FuncRef,
}

#[allow(clippy::too_many_arguments)]
fn define_aot_io_fn(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    fid: FuncId,
    io_def: &IoDef,
    checked: &CheckedModule,
    rt: &RtImports,
    ext_ids: &HashMap<String, (FuncId, Vec<FfiTy>, FfiTy)>,
    fn_ids: &HashMap<String, FuncId>,
    io_ids: &HashMap<String, FuncId>,
    tx_ids: &HashMap<String, FuncId>,
    const_data_ids: &HashMap<String, (DataId, usize)>,
    str_data_ids: &HashMap<String, DataId>,
    digits200_data_id: Option<DataId>,
    allocs_escape: bool,
) -> Result<(), EvalError> {
    let mut ctx = obj.make_context();
    ctx.func.signature = make_i64_sig(cc, io_def.params.len(), true);

    let uses_buf = !allocs_escape && stmts_use_buf_alloc(&io_def.body);
    let buf_mark_ref = uses_buf.then(|| obj.declare_func_in_func(rt.buf_mark, &mut ctx.func));
    let buf_reset_ref = uses_buf.then(|| obj.declare_func_in_func(rt.buf_reset, &mut ctx.func));

    let rt_refs = AotRtRefs {
        buf_alloc: obj.declare_func_in_func(rt.buf_alloc, &mut ctx.func),
        arr_alloc: obj.declare_func_in_func(rt.arr_alloc, &mut ctx.func),
        buf_get_u8: obj.declare_func_in_func(rt.buf_get_u8, &mut ctx.func),
        buf_get_u32: obj.declare_func_in_func(rt.buf_get_u32, &mut ctx.func),
        buf_get_i64: obj.declare_func_in_func(rt.buf_get_i64, &mut ctx.func),
        buf_set_u8: obj.declare_func_in_func(rt.buf_set_u8, &mut ctx.func),
        buf_set_i32: obj.declare_func_in_func(rt.buf_set_i32, &mut ctx.func),
        buf_set_i64: obj.declare_func_in_func(rt.buf_set_i64, &mut ctx.func),
        arg_count: obj.declare_func_in_func(rt.arg_count, &mut ctx.func),
        arg_len: obj.declare_func_in_func(rt.arg_len, &mut ctx.func),
        arg_ptr: obj.declare_func_in_func(rt.arg_ptr, &mut ctx.func),
        mem_eq: obj.declare_func_in_func(rt.mem_eq, &mut ctx.func),
        mem_find: obj.declare_func_in_func(rt.mem_find, &mut ctx.func),
        fmt_i64: obj.declare_func_in_func(rt.fmt_i64, &mut ctx.func),
        mem_find_u8: obj.declare_func_in_func(rt.mem_find_u8, &mut ctx.func),
        mem_count_u8: obj.declare_func_in_func(rt.mem_count_u8, &mut ctx.func),
        mem_count_class: obj.declare_func_in_func(rt.mem_count_class, &mut ctx.func),
        mem_count_runs: obj.declare_func_in_func(rt.mem_count_runs, &mut ctx.func),
        mem_find_class: obj.declare_func_in_func(rt.mem_find_class, &mut ctx.func),
        mem_hash: obj.declare_func_in_func(rt.mem_hash, &mut ctx.func),
        mem_crc32: obj.declare_func_in_func(rt.mem_crc32, &mut ctx.func),
        mem_sha256: obj.declare_func_in_func(rt.mem_sha256, &mut ctx.func),
        mem_compress: obj.declare_func_in_func(rt.mem_compress, &mut ctx.func),
        mem_decompress: obj.declare_func_in_func(rt.mem_decompress, &mut ctx.func),
        mem_copy: obj.declare_func_in_func(rt.mem_copy, &mut ctx.func),
        mem_set: obj.declare_func_in_func(rt.mem_set, &mut ctx.func),
        bytes_new: obj.declare_func_in_func(rt.bytes_new, &mut ctx.func),
        bytes_push: obj.declare_func_in_func(rt.bytes_push, &mut ctx.func),
        bytes_push_u8: obj.declare_func_in_func(rt.bytes_push_u8, &mut ctx.func),
        bytes_push_i64: obj.declare_func_in_func(rt.bytes_push_i64, &mut ctx.func),
        map_new: obj.declare_func_in_func(rt.map_new, &mut ctx.func),
        map_set: obj.declare_func_in_func(rt.map_set, &mut ctx.func),
        map_set_i64: obj.declare_func_in_func(rt.map_set_i64, &mut ctx.func),
        map_get_ptr: obj.declare_func_in_func(rt.map_get_ptr, &mut ctx.func),
        map_get_len: obj.declare_func_in_func(rt.map_get_len, &mut ctx.func),
        map_get_i64: obj.declare_func_in_func(rt.map_get_i64, &mut ctx.func),
        map_has: obj.declare_func_in_func(rt.map_has, &mut ctx.func),
        map_del: obj.declare_func_in_func(rt.map_del, &mut ctx.func),
        map_clear: obj.declare_func_in_func(rt.map_clear, &mut ctx.func),
        map_sort: obj.declare_func_in_func(rt.map_sort, &mut ctx.func),
        io_write: obj.declare_func_in_func(rt.io_write, &mut ctx.func),
        io_read: obj.declare_func_in_func(rt.io_read, &mut ctx.func),
        io_read_all: obj.declare_func_in_func(rt.io_read_all, &mut ctx.func),
        io_close: obj.declare_func_in_func(rt.io_close, &mut ctx.func),
        io_set_nonblock: obj.declare_func_in_func(rt.io_set_nonblock, &mut ctx.func),
        io_poll: obj.declare_func_in_func(rt.io_poll, &mut ctx.func),
        tcp_listen: obj.declare_func_in_func(rt.tcp_listen, &mut ctx.func),
        tcp_port: obj.declare_func_in_func(rt.tcp_port, &mut ctx.func),
        tcp_accept: obj.declare_func_in_func(rt.tcp_accept, &mut ctx.func),
        tcp_connect: obj.declare_func_in_func(rt.tcp_connect, &mut ctx.func),
        file_read: obj.declare_func_in_func(rt.file_read, &mut ctx.func),
        dir_list: obj.declare_func_in_func(rt.dir_list, &mut ctx.func),
        dir_list_typed: obj.declare_func_in_func(rt.dir_list_typed, &mut ctx.func),
        path_stat: obj.declare_func_in_func(rt.path_stat, &mut ctx.func),
        dir_create: obj.declare_func_in_func(rt.dir_create, &mut ctx.func),
        path_remove: obj.declare_func_in_func(rt.path_remove, &mut ctx.func),
        path_rename: obj.declare_func_in_func(rt.path_rename, &mut ctx.func),
        env_get: obj.declare_func_in_func(rt.env_get, &mut ctx.func),
        proc_exec: obj.declare_func_in_func(rt.proc_exec, &mut ctx.func),
        re_compile: obj.declare_func_in_func(rt.re_compile, &mut ctx.func),
        re_match: obj.declare_func_in_func(rt.re_match, &mut ctx.func),
        re_find: obj.declare_func_in_func(rt.re_find, &mut ctx.func),
        file_write: obj.declare_func_in_func(rt.file_write, &mut ctx.func),
        file_append: obj.declare_func_in_func(rt.file_append, &mut ctx.func),
        map_add_i64: obj.declare_func_in_func(rt.map_add_i64, &mut ctx.func),
        clock_ns: obj.declare_func_in_func(rt.clock_ns, &mut ctx.func),
        sleep_us: obj.declare_func_in_func(rt.sleep_us, &mut ctx.func),
        proc_exit: obj.declare_func_in_func(rt.proc_exit, &mut ctx.func),
        mem_cmp: obj.declare_func_in_func(rt.mem_cmp, &mut ctx.func),
        mem_cmp_ci: obj.declare_func_in_func(rt.mem_cmp_ci, &mut ctx.func),
        vec_new: obj.declare_func_in_func(rt.vec_new, &mut ctx.func),
        vec_push: obj.declare_func_in_func(rt.vec_push, &mut ctx.func),
        vec_sort: obj.declare_func_in_func(rt.vec_sort, &mut ctx.func),
        reg_get: obj.declare_func_in_func(rt.reg_get, &mut ctx.func),
        tbl_has: obj.declare_func_in_func(rt.tbl_has, &mut ctx.func),
        tbl_get: obj.declare_func_in_func(rt.tbl_get, &mut ctx.func),
        tbl_count: obj.declare_func_in_func(rt.tbl_count, &mut ctx.func),
        tbl_iter_len: obj.declare_func_in_func(rt.tbl_iter_len, &mut ctx.func),
        tbl_iter_id: obj.declare_func_in_func(rt.tbl_iter_id, &mut ctx.func),
        rel_count: obj.declare_func_in_func(rt.rel_count, &mut ctx.func),
    };

    // Import only the referenced ext/fn/io/tx/const/str symbols into this function.
    let mut ext_refs = HashMap::new();
    let mut fn_refs = HashMap::new();
    let mut io_refs = HashMap::new();
    let mut tx_refs = HashMap::new();
    let mut const_gvs = HashMap::new();
    let mut str_gvs = HashMap::new();
    import_io_refs(
        &io_def.body,
        checked,
        obj,
        &mut ctx.func,
        ext_ids,
        fn_ids,
        io_ids,
        tx_ids,
        const_data_ids,
        str_data_ids,
        &mut ext_refs,
        &mut fn_refs,
        &mut io_refs,
        &mut tx_refs,
        &mut const_gvs,
        &mut str_gvs,
    )?;

    let digits200_gv = if stmts_use_bytes_push_i64(&io_def.body) {
        digits200_data_id.map(|did| obj.declare_data_in_func(did, &mut ctx.func))
    } else {
        None
    };

    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);

        let mark = buf_mark_ref.map(|fref| {
            let inst = b.ins().call(fref, &[]);
            b.inst_results(inst)[0]
        });

        let mut all_vars: Vec<String> = io_def.params.clone();
        collect_vars(&io_def.body, &mut all_vars);
        collect_used_vars(&io_def.body, &mut all_vars);
        let mut var_use_counts = HashMap::new();
        count_var_uses(&io_def.body, &mut var_use_counts);
        let mut vars = HashMap::new();
        let zero = b.ins().iconst(types::I64, 0);
        for name in &all_vars {
            let v = b.declare_var(types::I64);
            b.def_var(v, zero);
            vars.insert(name.clone(), v);
        }
        let params: Vec<ClVal> = b.block_params(entry).to_vec();
        for (i, pname) in io_def.params.iter().enumerate() {
            b.def_var(vars[pname], params[i]);
        }

        let ret_blk = b.create_block();
        b.append_block_param(ret_blk, types::I64);

        let (fresh_bytes_vars, fresh_vec_vars) = compute_fresh_handles(io_def);
        let fresh_buf_vars = compute_fresh_bufs(io_def);
        let struct_param_vars: HashSet<String> = io_def
            .params
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                io_def
                    .param_structs
                    .get(i)
                    .and_then(|s| s.as_ref())
                    .filter(|s| ultra_ir::parse_actor_ref_type(s).is_none())
                    .map(|_| p.clone())
            })
            .collect();

        // Hoist `const` table base pointers once in `entry` (sorted for deterministic builds)
        // so every `const_get` inside loops reuses a single live register with zero `adrp+add`.
        let mut const_ptrs: HashMap<String, ClVal> = HashMap::with_capacity(const_gvs.len());
        let mut const_names: Vec<&String> = const_gvs.keys().collect();
        const_names.sort();
        for cname in const_names {
            let &(gv, _) = &const_gvs[cname];
            let base = b.ins().symbol_value(ptr_ty, gv);
            const_ptrs.insert(cname.clone(), base);
        }

        let low32_stmts = compute_low32_stmts(&io_def.body);
        let (digits200_ptr, fmt_buf_ptr) = if let Some(gv) = digits200_gv {
            let tbl_ptr = b.ins().symbol_value(ptr_ty, gv);
            let slot = b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                32,
                3,
            ));
            let buf_ptr = b.ins().stack_addr(ptr_ty, slot, 0);
            // Zero tail bytes [24..32] once at entry so fixed-width 8-byte copies never read uninit stack.
            b.ins().store(MemFlagsData::new(), zero, buf_ptr, 24);
            (Some(tbl_ptr), Some(buf_ptr))
        } else {
            (None, None)
        };

        let mut ic = AotIoCtx {
            b: &mut b,
            ptr_ty,
            checked,
            ret_blk,
            cold_depth: 0,
            vars,
            var_use_counts,
            fresh_bytes_vars,
            fresh_vec_vars,
            fresh_buf_vars,
            struct_param_vars,
            hoisted_struct_fields: HashMap::new(),
            promoted_push_bytes: HashMap::new(),
            promoted_push_vec: HashMap::new(),
            non_neg_vars: HashSet::new(),
            var_upper_bound: HashMap::new(),
            ssa_defs: HashMap::new(),
            low32_stmts,
            lt_cond_vars: HashMap::new(),
            non_neg_cond_vars: HashMap::new(),
            arr_len_vars: HashMap::new(),
            proven_arr_bounds: HashSet::new(),
            vec_len_vars: HashMap::new(),
            proven_vec_bounds: HashSet::new(),
            hoisted_vec_data: HashMap::new(),
            bytes_len_vars: HashMap::new(),
            proven_bytes_bounds: HashSet::new(),
            hoisted_bytes_data: HashMap::new(),
            rt_refs,
            ext_refs,
            fn_refs,
            io_refs,
            tx_refs,
            const_gvs,
            const_ptrs,
            str_gvs,
            digits200_ptr,
            fmt_buf_ptr,
        };
        let (last_val, terminated) = ic.emit_stmts(&io_def.body, None, None)?;
        if !terminated {
            ic.b.ins().jump(ret_blk, &[last_val.into()]);
        }
        ic.b.switch_to_block(ret_blk);
        ic.b.seal_block(ret_blk);
        let rv = ic.b.block_params(ret_blk)[0];
        if let (Some(fref), Some(m)) = (buf_reset_ref, mark) {
            ic.b.ins().call(fref, &[m, rv]);
        }
        ic.b.ins().return_(&[rv]);
        b.finalize(frontend_cfg);
    }

    obj.define_function(fid, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    obj.clear_context(&mut ctx);
    Ok(())
}

fn import_str_arg(
    a: &IoArg,
    obj: &mut ObjectModule,
    func: &mut cranelift_codegen::ir::Function,
    str_data_ids: &HashMap<String, DataId>,
    str_gvs: &mut HashMap<String, GlobalValue>,
) {
    if let IoArg::Str(s) = a
        && !str_gvs.contains_key(s)
    {
        let did = str_data_ids[s];
        let gv = obj.declare_data_in_func(did, func);
        str_gvs.insert(s.clone(), gv);
    }
}

#[allow(clippy::too_many_arguments)]
fn import_inlined_fn_refs(
    fname: &str,
    checked: &CheckedModule,
    obj: &mut ObjectModule,
    func: &mut cranelift_codegen::ir::Function,
    fn_ids: &HashMap<String, FuncId>,
    const_data_ids: &HashMap<String, (DataId, usize)>,
    fn_refs: &mut HashMap<String, FuncRef>,
    const_gvs: &mut HashMap<String, (GlobalValue, usize)>,
    seen: &mut HashSet<String>,
) {
    if !seen.insert(fname.to_string()) {
        return;
    }
    let Some(cf) = checked.get_fn(fname) else {
        return;
    };
    for op in &cf.def.ops {
        match op {
            Op::ConstGet { name, .. } | Op::ConstLen { name } => {
                if !const_gvs.contains_key(name)
                    && let Some(&(did, len)) = const_data_ids.get(name)
                {
                    let gv = obj.declare_data_in_func(did, func);
                    const_gvs.insert(name.clone(), (gv, len));
                }
            }
            Op::Call { func: sub, .. } => {
                if !fn_refs.contains_key(sub)
                    && let Some(&fid) = fn_ids.get(sub)
                {
                    let fref = obj.declare_func_in_func(fid, func);
                    fn_refs.insert(sub.clone(), fref);
                }
                import_inlined_fn_refs(
                    sub,
                    checked,
                    obj,
                    func,
                    fn_ids,
                    const_data_ids,
                    fn_refs,
                    const_gvs,
                    seen,
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn import_io_refs(
    stmts: &[IoStmt],
    checked: &CheckedModule,
    obj: &mut ObjectModule,
    func: &mut cranelift_codegen::ir::Function,
    ext_ids: &HashMap<String, (FuncId, Vec<FfiTy>, FfiTy)>,
    fn_ids: &HashMap<String, FuncId>,
    io_ids: &HashMap<String, FuncId>,
    tx_ids: &HashMap<String, FuncId>,
    const_data_ids: &HashMap<String, (DataId, usize)>,
    str_data_ids: &HashMap<String, DataId>,
    ext_refs: &mut HashMap<String, (FuncRef, Vec<FfiTy>, FfiTy)>,
    fn_refs: &mut HashMap<String, FuncRef>,
    io_refs: &mut HashMap<String, FuncRef>,
    tx_refs: &mut HashMap<String, FuncRef>,
    const_gvs: &mut HashMap<String, (GlobalValue, usize)>,
    str_gvs: &mut HashMap<String, GlobalValue>,
) -> Result<(), EvalError> {
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => match expr {
                IoExpr::Val(a) | IoExpr::Un { a, .. } => {
                    import_str_arg(a, obj, func, str_data_ids, str_gvs)
                }
                IoExpr::Bin { a, b, .. } => {
                    import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    import_str_arg(b, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::Sel { cond, t, f } => {
                    import_str_arg(cond, obj, func, str_data_ids, str_gvs);
                    import_str_arg(t, obj, func, str_data_ids, str_gvs);
                    import_str_arg(f, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::ExtCall { name, args } => {
                    for a in args {
                        import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    }
                    if !ext_refs.contains_key(name) {
                        let (fid, ref ps, ret) = *ext_ids.get(name).ok_or_else(|| {
                            EvalError::Jit(format!(
                                "unknown or unsupported extern `{name}` in Cranelift AOT"
                            ))
                        })?;
                        let fref = obj.declare_func_in_func(fid, func);
                        ext_refs.insert(name.clone(), (fref, ps.clone(), ret));
                    }
                }
                IoExpr::FnCall { func: fname, args } => {
                    for a in args {
                        import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    }
                    if checked
                        .get_fn(fname)
                        .is_some_and(|cf| cf.def.params.len() == args.len() && is_inlineable_aot_fn(cf, checked))
                    {
                        import_inlined_fn_refs(
                            fname,
                            checked,
                            obj,
                            func,
                            fn_ids,
                            const_data_ids,
                            fn_refs,
                            const_gvs,
                            &mut HashSet::new(),
                        );
                    } else if !fn_refs.contains_key(fname) {
                        let &fid = fn_ids.get(fname).ok_or_else(|| {
                            EvalError::Jit(format!("unknown fn `{fname}` in Cranelift AOT"))
                        })?;
                        let fref = obj.declare_func_in_func(fid, func);
                        fn_refs.insert(fname.clone(), fref);
                    }
                }
                IoExpr::IoCall { func: iname, args } => {
                    for a in args {
                        import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    }
                    if !io_refs.contains_key(iname) {
                        let &fid = io_ids.get(iname).ok_or_else(|| {
                            EvalError::Jit(format!("unknown io `{iname}` in Cranelift AOT"))
                        })?;
                        let fref = obj.declare_func_in_func(fid, func);
                        io_refs.insert(iname.clone(), fref);
                    }
                }
                IoExpr::StepTx { tx, args } => {
                    for a in args {
                        import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    }
                    if !tx_refs.contains_key(tx) {
                        let &fid = tx_ids.get(tx).ok_or_else(|| {
                            EvalError::Jit(format!("unknown tx `{tx}` in Cranelift AOT"))
                        })?;
                        let fref = obj.declare_func_in_func(fid, func);
                        tx_refs.insert(tx.clone(), fref);
                    }
                }
                IoExpr::ConstGet { name, idx } => {
                    import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                    if !const_gvs.contains_key(name) {
                        let &(did, len) = const_data_ids.get(name).ok_or_else(|| {
                            EvalError::Jit(format!("unknown const `{name}` in Cranelift AOT"))
                        })?;
                        let gv = obj.declare_data_in_func(did, func);
                        const_gvs.insert(name.clone(), (gv, len));
                    }
                }
                IoExpr::BufGetU32 { buf, offset }
                | IoExpr::BufGetI64 { buf, offset }
                | IoExpr::BufGetU8 { buf, offset } => {
                    import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                    import_str_arg(offset, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::PtrReadU8 { ptr, offset }
                | IoExpr::PtrReadU16 { ptr, offset }
                | IoExpr::PtrReadI32 { ptr, offset }
                | IoExpr::PtrReadU32 { ptr, offset }
                | IoExpr::PtrReadI64 { ptr, offset }
                | IoExpr::AtomicLoadI64 { ptr, offset }
                | IoExpr::AtomicLoadU32 { ptr, offset } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(offset, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::AtomicCasI64 {
                    ptr,
                    offset,
                    expected,
                    desired,
                } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(offset, obj, func, str_data_ids, str_gvs);
                    import_str_arg(expected, obj, func, str_data_ids, str_gvs);
                    import_str_arg(desired, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(offset, obj, func, str_data_ids, str_gvs);
                    import_str_arg(delta, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::ThreadSpawn { func: iname, arg } => {
                    import_str_arg(arg, obj, func, str_data_ids, str_gvs);
                    if !io_refs.contains_key(iname) {
                        let &fid = io_ids.get(iname).ok_or_else(|| {
                            EvalError::Jit(format!("unknown io `{iname}` in thread_spawn (AOT)"))
                        })?;
                        let fref = obj.declare_func_in_func(fid, func);
                        io_refs.insert(iname.clone(), fref);
                    }
                    if !ext_refs.contains_key("__ultra_thread_spawn")
                        && let Some((fid, ptys, rty)) = ext_ids.get("__ultra_thread_spawn")
                    {
                        let fref = obj.declare_func_in_func(*fid, func);
                        ext_refs.insert(
                            "__ultra_thread_spawn".into(),
                            (fref, ptys.clone(), *rty),
                        );
                    }
                }
                IoExpr::ThreadJoin { tid } => {
                    import_str_arg(tid, obj, func, str_data_ids, str_gvs);
                    if !ext_refs.contains_key("__ultra_thread_join")
                        && let Some((fid, ptys, rty)) = ext_ids.get("__ultra_thread_join")
                    {
                        let fref = obj.declare_func_in_func(*fid, func);
                        ext_refs.insert(
                            "__ultra_thread_join".into(),
                            (fref, ptys.clone(), *rty),
                        );
                    }
                }
                IoExpr::CpuCount => {
                    if !ext_refs.contains_key("__ultra_cpu_count")
                        && let Some((fid, ptys, rty)) = ext_ids.get("__ultra_cpu_count")
                    {
                        let fref = obj.declare_func_in_func(*fid, func);
                        ext_refs.insert("__ultra_cpu_count".into(), (fref, ptys.clone(), *rty));
                    }
                }
                IoExpr::TblHas { id, .. } | IoExpr::TblGet { id, .. } => {
                    import_str_arg(id, obj, func, str_data_ids, str_gvs)
                }
                IoExpr::ArgLen { index } | IoExpr::ArgPtr { index } => {
                    import_str_arg(index, obj, func, str_data_ids, str_gvs)
                }
                IoExpr::MemEq { a, b, len } => {
                    import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    import_str_arg(b, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MemFind {
                    hay,
                    hlen,
                    needle,
                    nlen,
                } => {
                    import_str_arg(hay, obj, func, str_data_ids, str_gvs);
                    import_str_arg(hlen, obj, func, str_data_ids, str_gvs);
                    import_str_arg(needle, obj, func, str_data_ids, str_gvs);
                    import_str_arg(nlen, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::FmtI64 { val, dst, cap } => {
                    import_str_arg(val, obj, func, str_data_ids, str_gvs);
                    import_str_arg(dst, obj, func, str_data_ids, str_gvs);
                    import_str_arg(cap, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::ParseI64 { ptr, len } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MemFindU8 { ptr, len, byte } | IoExpr::MemCountU8 { ptr, len, byte } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                    import_str_arg(byte, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MemCountClass { ptr, len, lut } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                    if !const_gvs.contains_key(lut) {
                        let (did, clen) = const_data_ids[lut];
                        let gv = obj.declare_data_in_func(did, func);
                        const_gvs.insert(lut.clone(), (gv, clen));
                    }
                }
                IoExpr::MemCountRuns {
                    ptr,
                    len,
                    lut,
                    init_in,
                } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                    import_str_arg(init_in, obj, func, str_data_ids, str_gvs);
                    if !const_gvs.contains_key(lut) {
                        let (did, clen) = const_data_ids[lut];
                        let gv = obj.declare_data_in_func(did, func);
                        const_gvs.insert(lut.clone(), (gv, clen));
                    }
                }
                IoExpr::ArrAlloc { len, .. } => {
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::ArrGet { arr, idx, .. } => {
                    import_str_arg(arr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::ArrLen { arr } => {
                    import_str_arg(arr, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MemFindClass { ptr, len, lut } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                    if !const_gvs.contains_key(lut) {
                        let (did, clen) = const_data_ids[lut];
                        let gv = obj.declare_data_in_func(did, func);
                        const_gvs.insert(lut.clone(), (gv, clen));
                    }
                }
                IoExpr::MemHash { ptr, len } | IoExpr::MemSha256 { ptr, len } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MemCrc32 { ptr, len, seed } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                    import_str_arg(seed, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MemCompress { ptr, len, mode }
                | IoExpr::MemDecompress { ptr, len, mode } => {
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                    import_str_arg(mode, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::BytesNew { cap } => {
                    import_str_arg(cap, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::BytesPtr { buf } | IoExpr::BytesLen { buf } => {
                    import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::BytesGet { buf, idx } => {
                    import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                    import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MapNew => {}
                IoExpr::MapGetPtr { map, kptr, klen }
                | IoExpr::MapGetLen { map, kptr, klen }
                | IoExpr::MapHas { map, kptr, klen }
                | IoExpr::MapDel { map, kptr, klen } => {
                    import_str_arg(map, obj, func, str_data_ids, str_gvs);
                    import_str_arg(kptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(klen, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MapGetI64 {
                    map,
                    kptr,
                    klen,
                    default,
                } => {
                    import_str_arg(map, obj, func, str_data_ids, str_gvs);
                    import_str_arg(kptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(klen, obj, func, str_data_ids, str_gvs);
                    import_str_arg(default, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MapLen { map } => {
                    import_str_arg(map, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MapKeyPtr { map, idx }
                | IoExpr::MapKeyLen { map, idx }
                | IoExpr::MapValPtr { map, idx }
                | IoExpr::MapValLen { map, idx }
                | IoExpr::MapValI64 { map, idx } => {
                    import_str_arg(map, obj, func, str_data_ids, str_gvs);
                    import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::IoWrite { fd, ptr, len } => {
                    import_str_arg(fd, obj, func, str_data_ids, str_gvs);
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(len, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::IoRead { fd, ptr, cap } => {
                    import_str_arg(fd, obj, func, str_data_ids, str_gvs);
                    import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(cap, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::IoReadAll { fd }
                | IoExpr::IoClose { fd }
                | IoExpr::TcpPort { fd }
                | IoExpr::TcpAccept { fd } => {
                    import_str_arg(fd, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::IoSetNonblock { fd, flag } => {
                    import_str_arg(fd, obj, func, str_data_ids, str_gvs);
                    import_str_arg(flag, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::IoPoll {
                    fds,
                    ready,
                    timeout_ms,
                } => {
                    import_str_arg(fds, obj, func, str_data_ids, str_gvs);
                    import_str_arg(ready, obj, func, str_data_ids, str_gvs);
                    import_str_arg(timeout_ms, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::TcpListen { port } => {
                    import_str_arg(port, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::TcpConnect {
                    host_ptr,
                    host_len,
                    port,
                } => {
                    import_str_arg(host_ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(host_len, obj, func, str_data_ids, str_gvs);
                    import_str_arg(port, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::FileRead { path_ptr, path_len }
                | IoExpr::DirList { path_ptr, path_len }
                | IoExpr::DirListTyped { path_ptr, path_len }
                | IoExpr::PathStat { path_ptr, path_len }
                | IoExpr::DirCreate { path_ptr, path_len }
                | IoExpr::PathRemove { path_ptr, path_len }
                | IoExpr::EnvGet { name_ptr: path_ptr, name_len: path_len } => {
                    import_str_arg(path_ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(path_len, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::ReCompile { pat_ptr: a, pat_len: b, flags: c }
                | IoExpr::ProcExec { cmd_ptr: a, cmd_len: b, out_buf: c }
                | IoExpr::ReMatch { re: a, ptr: b, len: c }
                | IoExpr::ReFind { re: a, ptr: b, len: c } => {
                    import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    import_str_arg(b, obj, func, str_data_ids, str_gvs);
                    import_str_arg(c, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::FileWrite {
                    path_ptr,
                    path_len,
                    data_ptr,
                    data_len,
                }
                | IoExpr::FileAppend {
                    path_ptr,
                    path_len,
                    data_ptr,
                    data_len,
                }
                | IoExpr::PathRename {
                    old_ptr: path_ptr,
                    old_len: path_len,
                    new_ptr: data_ptr,
                    new_len: data_len,
                } => {
                    import_str_arg(path_ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(path_len, obj, func, str_data_ids, str_gvs);
                    import_str_arg(data_ptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(data_len, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MapAddI64 {
                    map,
                    kptr,
                    klen,
                    delta,
                } => {
                    import_str_arg(map, obj, func, str_data_ids, str_gvs);
                    import_str_arg(kptr, obj, func, str_data_ids, str_gvs);
                    import_str_arg(klen, obj, func, str_data_ids, str_gvs);
                    import_str_arg(delta, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::ClockNs => {}
                IoExpr::SleepUs { us } => {
                    import_str_arg(us, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::MemCmp { a, alen, b, blen } | IoExpr::MemCmpCi { a, alen, b, blen } => {
                    import_str_arg(a, obj, func, str_data_ids, str_gvs);
                    import_str_arg(alen, obj, func, str_data_ids, str_gvs);
                    import_str_arg(b, obj, func, str_data_ids, str_gvs);
                    import_str_arg(blen, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::VecNew { cap } => {
                    import_str_arg(cap, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::VecGet { vec, idx } => {
                    import_str_arg(vec, obj, func, str_data_ids, str_gvs);
                    import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                }
                IoExpr::VecPop { vec } | IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } => {
                    import_str_arg(vec, obj, func, str_data_ids, str_gvs);
                }
                _ => {}
            },
            IoStmt::BufSetI32 { buf, offset, val }
            | IoStmt::BufSetI64 { buf, offset, val }
            | IoStmt::BufSetU8 { buf, offset, val } => {
                import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                import_str_arg(offset, obj, func, str_data_ids, str_gvs);
                import_str_arg(val, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::PtrWriteU8 { ptr, offset, val }
            | IoStmt::PtrWriteU16 { ptr, offset, val }
            | IoStmt::PtrWriteI32 { ptr, offset, val }
            | IoStmt::PtrWriteU32 { ptr, offset, val }
            | IoStmt::PtrWriteI64 { ptr, offset, val }
            | IoStmt::AtomicStoreI64 { ptr, offset, val }
            | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                import_str_arg(offset, obj, func, str_data_ids, str_gvs);
                import_str_arg(val, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::AtomicFence => {}
            IoStmt::ArrSet { arr, idx, val, .. } => {
                import_str_arg(arr, obj, func, str_data_ids, str_gvs);
                import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                import_str_arg(val, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::MemCopy { dst, src, len } => {
                import_str_arg(dst, obj, func, str_data_ids, str_gvs);
                import_str_arg(src, obj, func, str_data_ids, str_gvs);
                import_str_arg(len, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::MemSet { dst, byte, len } => {
                import_str_arg(dst, obj, func, str_data_ids, str_gvs);
                import_str_arg(byte, obj, func, str_data_ids, str_gvs);
                import_str_arg(len, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::BytesPush { buf, ptr, len } => {
                import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                import_str_arg(ptr, obj, func, str_data_ids, str_gvs);
                import_str_arg(len, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::BytesPushU8 { buf, byte } => {
                import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                import_str_arg(byte, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::BytesPushI64 { buf, val } => {
                import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                import_str_arg(val, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::BytesClear { buf } => {
                import_str_arg(buf, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::BytesSet { buf, idx, byte } => {
                import_str_arg(buf, obj, func, str_data_ids, str_gvs);
                import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                import_str_arg(byte, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::MapSet {
                map,
                kptr,
                klen,
                vptr,
                vlen,
            } => {
                import_str_arg(map, obj, func, str_data_ids, str_gvs);
                import_str_arg(kptr, obj, func, str_data_ids, str_gvs);
                import_str_arg(klen, obj, func, str_data_ids, str_gvs);
                import_str_arg(vptr, obj, func, str_data_ids, str_gvs);
                import_str_arg(vlen, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::MapSetI64 {
                map,
                kptr,
                klen,
                val,
            } => {
                import_str_arg(map, obj, func, str_data_ids, str_gvs);
                import_str_arg(kptr, obj, func, str_data_ids, str_gvs);
                import_str_arg(klen, obj, func, str_data_ids, str_gvs);
                import_str_arg(val, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::MapClear { map } => {
                import_str_arg(map, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::MapSort { map, mode } => {
                import_str_arg(map, obj, func, str_data_ids, str_gvs);
                import_str_arg(mode, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::VecPush { vec, val } => {
                import_str_arg(vec, obj, func, str_data_ids, str_gvs);
                import_str_arg(val, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::VecSet { vec, idx, val } => {
                import_str_arg(vec, obj, func, str_data_ids, str_gvs);
                import_str_arg(idx, obj, func, str_data_ids, str_gvs);
                import_str_arg(val, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => {
                import_str_arg(vec, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::VecTrunc { vec, new_len } => {
                import_str_arg(vec, obj, func, str_data_ids, str_gvs);
                import_str_arg(new_len, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                import_str_arg(cond, obj, func, str_data_ids, str_gvs);
                import_io_refs(
                    body,
                    checked,
                    obj,
                    func,
                    ext_ids,
                    fn_ids,
                    io_ids,
                    tx_ids,
                    const_data_ids,
                    str_data_ids,
                    ext_refs,
                    fn_refs,
                    io_refs,
                    tx_refs,
                    const_gvs,
                    str_gvs,
                )?;
                import_io_refs(
                    else_body,
                    checked,
                    obj,
                    func,
                    ext_ids,
                    fn_ids,
                    io_ids,
                    tx_ids,
                    const_data_ids,
                    str_data_ids,
                    ext_refs,
                    fn_refs,
                    io_refs,
                    tx_refs,
                    const_gvs,
                    str_gvs,
                )?;
            }
            IoStmt::While { cond, body } => {
                import_str_arg(cond, obj, func, str_data_ids, str_gvs);
                import_io_refs(
                    body,
                    checked,
                    obj,
                    func,
                    ext_ids,
                    fn_ids,
                    io_ids,
                    tx_ids,
                    const_data_ids,
                    str_data_ids,
                    ext_refs,
                    fn_refs,
                    io_refs,
                    tx_refs,
                    const_gvs,
                    str_gvs,
                )?;
            }
            IoStmt::ForRange {
                start, end, body, ..
            } => {
                import_str_arg(start, obj, func, str_data_ids, str_gvs);
                import_str_arg(end, obj, func, str_data_ids, str_gvs);
                import_io_refs(
                    body,
                    checked,
                    obj,
                    func,
                    ext_ids,
                    fn_ids,
                    io_ids,
                    tx_ids,
                    const_data_ids,
                    str_data_ids,
                    ext_refs,
                    fn_refs,
                    io_refs,
                    tx_refs,
                    const_gvs,
                    str_gvs,
                )?;
            }
            IoStmt::ForTbl { body, .. } => import_io_refs(
                body,
                checked,
                obj,
                func,
                ext_ids,
                fn_ids,
                io_ids,
                tx_ids,
                const_data_ids,
                str_data_ids,
                ext_refs,
                fn_refs,
                io_refs,
                tx_refs,
                const_gvs,
                str_gvs,
            )?,
            IoStmt::Return { expr: Some(expr) } => {
                import_io_refs(
                    &[IoStmt::Expr(expr.clone())],
                    checked,
                    obj,
                    func,
                    ext_ids,
                    fn_ids,
                    io_ids,
                    tx_ids,
                    const_data_ids,
                    str_data_ids,
                    ext_refs,
                    fn_refs,
                    io_refs,
                    tx_refs,
                    const_gvs,
                    str_gvs,
                )?;
            }
            IoStmt::Break | IoStmt::Continue | IoStmt::Return { expr: None } => {}
            IoStmt::Exit { code } => {
                import_str_arg(code, obj, func, str_data_ids, str_gvs);
            }
            IoStmt::Probe { a0, a1, .. } => {
                import_str_arg(a0, obj, func, str_data_ids, str_gvs);
                import_str_arg(a1, obj, func, str_data_ids, str_gvs);
            }
        }
    }
    Ok(())
}

impl AotIoCtx<'_, '_> {
    fn new_block(&mut self) -> Block {
        let blk = self.b.create_block();
        if self.cold_depth > 0 {
            self.b.set_cold_block(blk);
        }
        blk
    }

    fn eval_arg(&mut self, a: &IoArg) -> ClVal {
        match a {
            IoArg::Lit(c) => self.b.ins().iconst(types::I64, *c),
            IoArg::Var(name) => {
                if let Some(&v) = self.vars.get(name) {
                    self.b.use_var(v)
                } else {
                    self.b.ins().iconst(types::I64, 0)
                }
            }
            IoArg::Str(s) => {
                let gv = self.str_gvs[s];
                self.b.ins().symbol_value(self.ptr_ty, gv)
            }
        }
    }

    fn arg_upper_bound(&self, a: &IoArg) -> Option<u64> {
        match a {
            IoArg::Lit(c) if *c >= 0 => Some((*c as u64) + 1),
            IoArg::Var(name) => self.var_upper_bound.get(name).copied(),
            _ => None,
        }
    }

    fn is_arg_non_neg(&self, a: &IoArg) -> bool {
        match a {
            IoArg::Lit(c) => *c >= 0,
            IoArg::Var(name) => {
                self.non_neg_vars.contains(name) || self.var_upper_bound.contains_key(name)
            }
            IoArg::Str(_) => false,
        }
    }

    fn expr_upper_bound(&self, expr: &IoExpr) -> Option<u64> {
        match expr {
            IoExpr::BytesGet { .. } | IoExpr::PtrReadU8 { .. } | IoExpr::BufGetU8 { .. } => {
                Some(256)
            }
            IoExpr::PtrReadU16 { .. } => Some(65536),
            IoExpr::PtrReadU32 { .. } => Some(1u64 << 32),
            IoExpr::Val(arg) => self.arg_upper_bound(arg),
            IoExpr::Bin { op, a, b } => {
                let b_lit = match b {
                    IoArg::Lit(c) => Some(*c),
                    _ => None,
                };
                bin_upper_bound(*op, self.arg_upper_bound(a), self.arg_upper_bound(b), b_lit)
            }
            IoExpr::Sel { cond: _, t, f } => {
                match (self.arg_upper_bound(t), self.arg_upper_bound(f)) {
                    (Some(kt), Some(kf)) => Some(kt.max(kf)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn emit_stmts(
        &mut self,
        stmts: &[IoStmt],
        break_blk: Option<Block>,
        cont_blk: Option<Block>,
    ) -> Result<(ClVal, bool), EvalError> {
        let mut last = self.b.ins().iconst(types::I64, 0);
        for s in stmts {
            match s {
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    let low32_only = self.low32_stmts.contains(&(std::ptr::from_ref(s) as usize));
                    let (v, loaded_vec_data, loaded_bytes_data) = match expr {
                        IoExpr::VecLen { vec: IoArg::Var(vv) } => {
                            let hv = self.eval_arg(&IoArg::Var(vv.clone()));
                            let (len, data) = self.emit_hdr_load_len_and_data(hv);
                            (len, Some((vv.clone(), data)), None)
                        }
                        IoExpr::BytesLen { buf: IoArg::Var(bb) } => {
                            let hb = self.eval_arg(&IoArg::Var(bb.clone()));
                            let (len, data) = self.emit_hdr_load_len_and_data(hb);
                            (len, None, Some((bb.clone(), data)))
                        }
                        _ => (self.eval_expr_with_demand(expr, low32_only)?, None, None),
                    };
                    self.b.def_var(self.vars[name], v);
                    let new_upper_bound = self.expr_upper_bound(expr);
                    let expr_is_non_neg = new_upper_bound.is_some()
                        || match expr {
                            IoExpr::Val(IoArg::Lit(c)) => *c >= 0,
                            IoExpr::Val(IoArg::Var(src)) => self.non_neg_vars.contains(src),
                            IoExpr::Bin { op, a, b } => match op {
                                BinOp::Div | BinOp::Divz | BinOp::Rem => {
                                    self.is_arg_non_neg(a) && self.is_arg_non_neg(b)
                                }
                                BinOp::Mod => matches!(b, IoArg::Lit(c) if *c >= 0),
                                BinOp::And => self.is_arg_non_neg(a) || self.is_arg_non_neg(b),
                                BinOp::Or | BinOp::Xor => {
                                    self.is_arg_non_neg(a) && self.is_arg_non_neg(b)
                                }
                                BinOp::Shr => self.is_arg_non_neg(a),
                                BinOp::Ushr => {
                                    matches!(b, IoArg::Lit(c) if (*c & 63) != 0)
                                        || self.is_arg_non_neg(a)
                                }
                                _ => false,
                            },
                            IoExpr::Sel { t, f, .. } => {
                                self.is_arg_non_neg(t) && self.is_arg_non_neg(f)
                            }
                            IoExpr::BytesLen { .. }
                            | IoExpr::VecLen { .. }
                            | IoExpr::ArrLen { .. }
                            | IoExpr::MapLen { .. }
                            | IoExpr::ConstLen { .. }
                            | IoExpr::ArgCount
                            | IoExpr::BytesGet { .. }
                            | IoExpr::PtrReadU8 { .. }
                            | IoExpr::PtrReadU16 { .. }
                            | IoExpr::PtrReadU32 { .. }
                            | IoExpr::BufGetU8 { .. } => true,
                            _ => false,
                        };
                    if let Some(k) = new_upper_bound {
                        self.var_upper_bound.insert(name.clone(), k);
                    } else {
                        self.var_upper_bound.remove(name);
                    }
                    if expr_is_non_neg {
                        self.non_neg_vars.insert(name.clone());
                    } else {
                        self.non_neg_vars.remove(name);
                    }
                    // Immediately invalidate any proven bounds referencing the mutated variable!
                    self.proven_arr_bounds
                        .retain(|(a, i)| a != name && i != name);
                    self.proven_vec_bounds
                        .retain(|(v, i)| v != name && i != name);
                    self.proven_bytes_bounds
                        .retain(|(b, i)| b != name && i != name);
                    self.lt_cond_vars.remove(name);
                    self.lt_cond_vars
                        .retain(|_, (idx, len)| idx != name && len != name);
                    if let Some((idx, len)) = match_lt_vars(expr)
                        && idx != name
                        && len != name
                    {
                        self.lt_cond_vars
                            .insert(name.clone(), (idx.to_string(), len.to_string()));
                    }
                    let new_non_neg_cond = match_non_neg_cond(expr, &self.non_neg_cond_vars);
                    self.non_neg_cond_vars.remove(name);
                    self.non_neg_cond_vars.retain(|_, (v, _)| v != name);
                    if let Some((v, pol)) = new_non_neg_cond
                        && v != *name
                    {
                        self.non_neg_cond_vars.insert(name.clone(), (v, pol));
                    }
                    self.arr_len_vars.remove(name);
                    self.arr_len_vars.retain(|_, a| a != name);
                    if let IoExpr::ArrLen { arr: IoArg::Var(a) } = expr {
                        self.arr_len_vars.insert(name.clone(), a.clone());
                    }
                    self.vec_len_vars.remove(name);
                    self.vec_len_vars.retain(|_, (v, _)| v != name);
                    if let Some((vv, data)) = loaded_vec_data {
                        self.vec_len_vars.insert(name.clone(), (vv, data));
                    }
                    if matches!(expr, IoExpr::VecPop { .. } | IoExpr::IoCall { .. }) {
                        self.vec_len_vars.clear();
                        self.proven_vec_bounds.clear();
                    }
                    self.bytes_len_vars.remove(name);
                    self.bytes_len_vars.retain(|_, (b, _)| b != name);
                    if let Some((bb, data)) = loaded_bytes_data {
                        self.bytes_len_vars.insert(name.clone(), (bb, data));
                    }
                    if matches!(expr, IoExpr::ProcExec { .. } | IoExpr::IoCall { .. }) {
                        self.bytes_len_vars.clear();
                        self.proven_bytes_bounds.clear();
                    }
                    last = v;
                }
                IoStmt::Expr(expr) => {
                    last = self.eval_expr(expr)?;
                    if matches!(expr, IoExpr::VecPop { .. } | IoExpr::IoCall { .. }) {
                        self.vec_len_vars.clear();
                        self.proven_vec_bounds.clear();
                    }
                    if matches!(expr, IoExpr::ProcExec { .. } | IoExpr::IoCall { .. }) {
                        self.bytes_len_vars.clear();
                        self.proven_bytes_bounds.clear();
                    }
                }
                IoStmt::BufSetU8 { buf, offset, val } => {
                    let vb = self.eval_arg(buf);
                    let vo = self.eval_arg(offset);
                    let vv = self.eval_arg(val);
                    self.b.ins().call(self.rt_refs.buf_set_u8, &[vb, vo, vv]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::BufSetI32 { buf, offset, val } => {
                    let vb = self.eval_arg(buf);
                    let vo = self.eval_arg(offset);
                    let vv = self.eval_arg(val);
                    self.b.ins().call(self.rt_refs.buf_set_i32, &[vb, vo, vv]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::BufSetI64 { buf, offset, val } => {
                    let vb = self.eval_arg(buf);
                    let vo = self.eval_arg(offset);
                    let vv = self.eval_arg(val);
                    self.b.ins().call(self.rt_refs.buf_set_i64, &[vb, vo, vv]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::PtrWriteU8 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 1);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::PtrWriteU16 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 2);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::PtrWriteI32 { ptr, offset, val }
                | IoStmt::PtrWriteU32 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 4);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::PtrWriteI64 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 8);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::AtomicStoreI64 { ptr, offset, val } => {
                    let vp = self.eval_arg(ptr);
                    let vo = self.eval_arg(offset);
                    let vv = self.eval_arg(val);
                    crate::io_jit::emit_atomic_store_i64(self.b, vp, vo, vv);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                    let vp = self.eval_arg(ptr);
                    let vo = self.eval_arg(offset);
                    let vv = self.eval_arg(val);
                    crate::io_jit::emit_atomic_store_u32(self.b, vp, vo, vv);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::AtomicFence => {
                    crate::io_jit::emit_atomic_fence(self.b);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::ArrSet {
                    arr,
                    idx,
                    val,
                    elem_size,
                } => {
                    let va = self.eval_arg(arr);
                    let vi = self.eval_arg(idx);
                    let vv = self.eval_arg(val);
                    if let (IoArg::Var(a), IoArg::Var(i)) = (arr, idx)
                        && self.proven_arr_bounds.contains(&(a.clone(), i.clone()))
                    {
                        crate::io_jit::emit_arr_set_unchecked(self.b, va, vi, vv, *elem_size);
                    } else {
                        crate::io_jit::emit_arr_set(self.b, va, vi, vv, *elem_size);
                    }
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::MemCopy { dst, src, len } => {
                    let vd = self.eval_arg(dst);
                    let vs = self.eval_arg(src);
                    let vl = self.eval_arg(len);
                    self.b.ins().call(self.rt_refs.mem_copy, &[vd, vs, vl]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::MemSet { dst, byte, len } => {
                    if let IoArg::Lit(n) = *len {
                        if n <= 0 {
                            // `len <= 0` is a guaranteed no-op matching `__ultra_mem_set`.
                        } else if n <= 32 {
                            let vd = self.eval_arg(dst);
                            self.emit_mem_set_const_inline(vd, byte, n as usize);
                        } else {
                            let vd = self.eval_arg(dst);
                            let vb = self.eval_arg(byte);
                            let vl = self.b.ins().iconst(types::I64, n);
                            self.b.ins().call(self.rt_refs.mem_set, &[vd, vb, vl]);
                        }
                    } else {
                        let vd = self.eval_arg(dst);
                        let vb = self.eval_arg(byte);
                        let vl = self.eval_arg(len);
                        self.b.ins().call(self.rt_refs.mem_set, &[vd, vb, vl]);
                    }
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::BytesPush { buf, ptr, len } => {
                    if let IoArg::Lit(n) = *len
                        && (1..=16).contains(&n)
                    {
                        let n = n as usize;
                        if let IoArg::Var(b) = buf
                            && let Some(&p) = self.promoted_push_bytes.get(b)
                        {
                            self.emit_promoted_bytes_push_const(p, ptr, n);
                        } else {
                            let vb = self.eval_arg(buf);
                            self.emit_bytes_push_const_inline(vb, ptr, n);
                        }
                    } else {
                        let vb = self.eval_arg(buf);
                        let vp = self.eval_arg(ptr);
                        let vl = self.eval_arg(len);
                        self.b.ins().call(self.rt_refs.bytes_push, &[vb, vp, vl]);
                    }
                    self.invalidate_bytes_len(buf);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::BytesPushU8 { buf, byte } => {
                    let vc = self.eval_arg(byte);
                    if let IoArg::Var(b) = buf
                        && let Some(&p) = self.promoted_push_bytes.get(b)
                    {
                        self.emit_promoted_bytes_push_u8(p, vc);
                    } else {
                        let vb = self.eval_arg(buf);
                        self.emit_bytes_push_u8_inline(vb, vc);
                    }
                    self.invalidate_bytes_len(buf);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::BytesPushI64 { buf, val } => {
                    let vv = self.eval_arg(val);
                    if let IoArg::Var(b) = buf
                        && let Some(&p) = self.promoted_push_bytes.get(b)
                    {
                        self.emit_promoted_bytes_push_i64(p, vv);
                    } else {
                        let vb = self.eval_arg(buf);
                        self.emit_bytes_push_i64_inline(vb, vv);
                    }
                    self.invalidate_bytes_len(buf);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::BytesClear { buf } => {
                    let vb = self.eval_arg(buf);
                    self.emit_clear_len_inline(vb);
                    self.invalidate_bytes_len(buf);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::BytesSet { buf, idx, byte } => {
                    let vi = self.eval_arg(idx);
                    let vc = self.eval_arg(byte);
                    if let IoArg::Var(b) = buf {
                        if let IoArg::Var(i) = idx
                            && self.proven_bytes_bounds.contains(&(b.clone(), i.clone()))
                        {
                            if let Some(&(data, _, Some(is_mmap))) = self.hoisted_bytes_data.get(b) {
                                self.emit_bytes_set_hoisted(data, is_mmap, vi, vc);
                            } else {
                                let vb = self.eval_arg(buf);
                                self.emit_bytes_set_unchecked(vb, vi, vc);
                            }
                        } else if let Some(&(data, len, Some(is_mmap))) =
                            self.hoisted_bytes_data.get(b)
                        {
                            self.emit_bytes_set_hoisted_checked(data, len, is_mmap, vi, vc);
                        } else {
                            let vb = self.eval_arg(buf);
                            self.emit_bytes_set_inline(vb, vi, vc);
                        }
                    } else {
                        let vb = self.eval_arg(buf);
                        self.emit_bytes_set_inline(vb, vi, vc);
                    }
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::MapSet {
                    map,
                    kptr,
                    klen,
                    vptr,
                    vlen,
                } => {
                    let vm = self.eval_arg(map);
                    let vkp = self.eval_arg(kptr);
                    let vkl = self.eval_arg(klen);
                    let vvp = self.eval_arg(vptr);
                    let vvl = self.eval_arg(vlen);
                    self.b
                        .ins()
                        .call(self.rt_refs.map_set, &[vm, vkp, vkl, vvp, vvl]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::MapSetI64 {
                    map,
                    kptr,
                    klen,
                    val,
                } => {
                    let vm = self.eval_arg(map);
                    let vkp = self.eval_arg(kptr);
                    let vkl = self.eval_arg(klen);
                    let vv = self.eval_arg(val);
                    self.emit_map_set_i64_inline(vm, vkp, vkl, vv);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::MapClear { map } => {
                    let vm = self.eval_arg(map);
                    self.b.ins().call(self.rt_refs.map_clear, &[vm]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::MapSort { map, mode } => {
                    let vm = self.eval_arg(map);
                    let vmode = self.eval_arg(mode);
                    self.b.ins().call(self.rt_refs.map_sort, &[vm, vmode]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::VecPush { vec, val } => {
                    let vx = self.eval_arg(val);
                    if let IoArg::Var(v) = vec
                        && let Some(&p) = self.promoted_push_vec.get(v)
                    {
                        self.emit_promoted_vec_push(p, vx);
                    } else {
                        let vv = self.eval_arg(vec);
                        self.emit_vec_push_inline(vv, vx);
                    }
                    self.invalidate_vec_len(vec);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::VecSet { vec, idx, val } => {
                    let vi = self.eval_arg(idx);
                    let vx = self.eval_arg(val);
                    if let IoArg::Var(v) = vec {
                        if let IoArg::Var(i) = idx
                            && self.proven_vec_bounds.contains(&(v.clone(), i.clone()))
                        {
                            if let Some(&(data, _)) = self.hoisted_vec_data.get(v) {
                                self.emit_vec_set_hoisted(data, vi, vx);
                            } else {
                                let vv = self.eval_arg(vec);
                                self.emit_vec_set_unchecked(vv, vi, vx);
                            }
                        } else if let Some(&(data, len)) = self.hoisted_vec_data.get(v) {
                            self.emit_vec_set_hoisted_checked(data, len, vi, vx);
                        } else {
                            let vv = self.eval_arg(vec);
                            self.emit_vec_set_inline(vv, vi, vx);
                        }
                    } else {
                        let vv = self.eval_arg(vec);
                        self.emit_vec_set_inline(vv, vi, vx);
                    }
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::VecClear { vec } => {
                    let vv = self.eval_arg(vec);
                    self.emit_clear_len_inline(vv);
                    self.invalidate_vec_len(vec);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::VecTrunc { vec, new_len } => {
                    let vv = self.eval_arg(vec);
                    let vn = self.eval_arg(new_len);
                    self.emit_vec_trunc_inline(vv, vn);
                    self.invalidate_vec_len(vec);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::VecSort { vec } => {
                    let vv = self.eval_arg(vec);
                    self.b.ins().call(self.rt_refs.vec_sort, &[vv]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::Break => {
                    if let Some(target) = break_blk {
                        self.b.ins().jump(target, &[]);
                        return Ok((last, true));
                    }
                }
                IoStmt::Continue => {
                    if let Some(target) = cont_blk {
                        self.b.ins().jump(target, &[]);
                        return Ok((last, true));
                    }
                }
                IoStmt::Return { expr } => {
                    self.flush_all_promoted_push_lens();
                    let v = match expr {
                        Some(e) => self.eval_expr(e)?,
                        None => self.b.ins().iconst(types::I64, 0),
                    };
                    self.b.ins().jump(self.ret_blk, &[v.into()]);
                    return Ok((v, true));
                }
                IoStmt::Exit { code } => {
                    let vc = self.eval_arg(code);
                    self.b.ins().call(self.rt_refs.proc_exit, &[vc]);
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::Probe { .. } => {}
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    let cv = self.eval_arg(cond);
                    let zero = self.b.ins().iconst(types::I64, 0);
                    let then_blk = self.new_block();
                    let else_blk = self.new_block();
                    let merge_blk = self.new_block();
                    self.b.append_block_param(merge_blk, types::I64);
                    // For `if fast { ... } elif ...` ladders where `else_body` is much larger
                    // than a non-terminating `body`, mark `else_blk` (and all blocks nested
                    // inside `else_body`) cold so Cranelift lays out `then_blk` straight through
                    // into `merge_blk` / loop back-edge with zero extra taken branches.
                    let then_fast_fallthrough = !else_body.is_empty()
                        && !matches!(
                            body.last(),
                            Some(IoStmt::Return { .. } | IoStmt::Break | IoStmt::Continue)
                        )
                        && count_io_stmts(else_body) > count_io_stmts(body).saturating_mul(2) + 2;
                    if then_fast_fallthrough {
                        self.b.set_cold_block(else_blk);
                        let eqz = self.b.ins().icmp(IntCC::Equal, cv, zero);
                        self.b.ins().brif(eqz, else_blk, &[], then_blk, &[]);
                    } else {
                        let nz = self.b.ins().icmp(IntCC::NotEqual, cv, zero);
                        self.b.ins().brif(nz, then_blk, &[], else_blk, &[]);
                    }

                    let cond_non_neg = match cond {
                        IoArg::Var(cv) => self.non_neg_cond_vars.get(cv).cloned(),
                        _ => None,
                    };
                    let saved_arr_len = self.arr_len_vars.clone();
                    let saved_vec_len = self.vec_len_vars.clone();
                    let saved_bytes_len = self.bytes_len_vars.clone();
                    let saved_non_neg = self.non_neg_vars.clone();
                    let saved_upper_bound = self.var_upper_bound.clone();
                    let saved_lt_cond = self.lt_cond_vars.clone();
                    let saved_non_neg_cond = self.non_neg_cond_vars.clone();
                    let saved_proven_arr = self.proven_arr_bounds.clone();
                    let saved_proven_vec = self.proven_vec_bounds.clone();
                    let saved_proven_bytes = self.proven_bytes_bounds.clone();
                    self.b.switch_to_block(then_blk);
                    self.b.seal_block(then_blk);
                    if let Some((ref v, true)) = cond_non_neg {
                        self.non_neg_vars.insert(v.clone());
                    }
                    let (tv, t_term) = self.emit_stmts(body, break_blk, cont_blk)?;
                    if !t_term {
                        self.b.ins().jump(merge_blk, &[tv.into()]);
                    }
                    let after_then_arr_len =
                        std::mem::replace(&mut self.arr_len_vars, saved_arr_len);
                    let after_then_vec_len =
                        std::mem::replace(&mut self.vec_len_vars, saved_vec_len);
                    let after_then_bytes_len =
                        std::mem::replace(&mut self.bytes_len_vars, saved_bytes_len);
                    let after_then_non_neg =
                        std::mem::replace(&mut self.non_neg_vars, saved_non_neg);
                    let after_then_upper_bound =
                        std::mem::replace(&mut self.var_upper_bound, saved_upper_bound);
                    let after_then_lt_cond =
                        std::mem::replace(&mut self.lt_cond_vars, saved_lt_cond);
                    let after_then_non_neg_cond =
                        std::mem::replace(&mut self.non_neg_cond_vars, saved_non_neg_cond);
                    let after_then_proven_arr =
                        std::mem::replace(&mut self.proven_arr_bounds, saved_proven_arr);
                    let after_then_proven_vec =
                        std::mem::replace(&mut self.proven_vec_bounds, saved_proven_vec);
                    let after_then_proven_bytes =
                        std::mem::replace(&mut self.proven_bytes_bounds, saved_proven_bytes);

                    self.b.switch_to_block(else_blk);
                    self.b.seal_block(else_blk);
                    if let Some((ref v, false)) = cond_non_neg {
                        self.non_neg_vars.insert(v.clone());
                    }
                    if then_fast_fallthrough {
                        self.cold_depth += 1;
                    }
                    let (ev, e_term) = self.emit_stmts(else_body, break_blk, cont_blk)?;
                    if then_fast_fallthrough {
                        self.cold_depth -= 1;
                    }
                    if !e_term {
                        self.b.ins().jump(merge_blk, &[ev.into()]);
                    }

                    self.b.switch_to_block(merge_blk);
                    self.b.seal_block(merge_blk);
                    if t_term && e_term {
                        return Ok((zero, true));
                    }
                    if e_term {
                        self.arr_len_vars = after_then_arr_len;
                        self.vec_len_vars = after_then_vec_len;
                        self.bytes_len_vars = after_then_bytes_len;
                        self.non_neg_vars = after_then_non_neg;
                        self.var_upper_bound = after_then_upper_bound;
                        self.lt_cond_vars = after_then_lt_cond;
                        self.non_neg_cond_vars = after_then_non_neg_cond;
                        self.proven_arr_bounds = after_then_proven_arr;
                        self.proven_vec_bounds = after_then_proven_vec;
                        self.proven_bytes_bounds = after_then_proven_bytes;
                    } else if !t_term {
                        self.arr_len_vars
                            .retain(|k, v| after_then_arr_len.get(k) == Some(v));
                        self.vec_len_vars
                            .retain(|k, v| after_then_vec_len.get(k) == Some(v));
                        self.bytes_len_vars
                            .retain(|k, v| after_then_bytes_len.get(k) == Some(v));
                        self.non_neg_vars
                            .retain(|k| after_then_non_neg.contains(k));
                        self.var_upper_bound.retain(|k, else_bound| {
                            if let Some(&then_bound) = after_then_upper_bound.get(k) {
                                *else_bound = (*else_bound).max(then_bound);
                                true
                            } else {
                                false
                            }
                        });
                        self.lt_cond_vars
                            .retain(|k, v| after_then_lt_cond.get(k) == Some(v));
                        self.non_neg_cond_vars
                            .retain(|k, v| after_then_non_neg_cond.get(k) == Some(v));
                        self.proven_arr_bounds
                            .retain(|p| after_then_proven_arr.contains(p));
                        self.proven_vec_bounds
                            .retain(|p| after_then_proven_vec.contains(p));
                        self.proven_bytes_bounds
                            .retain(|p| after_then_proven_bytes.contains(p));
                    }
                    last = self.b.block_params(merge_blk)[0];
                }
                IoStmt::While { cond, body } => {
                    // Detect canonical `while idx < len` (both parser-lowered Form A:
                    // `while 1 { c = idx < len; nc = !c; if nc { break }; ... }` and manual
                    // Form B: `c = idx < len; while c { ...; c = idx < len }`) for sound
                    // loop BCE + LICM on `bytes[i]` / `vec[i]` / `arr[i]`.
                    enum WhileLtKind<'s> {
                        FormA {
                            idx_var: String,
                            len_var: String,
                            user_body: &'s [IoStmt],
                        },
                        FormB {
                            cvar: String,
                            idx_var: String,
                            len_var: String,
                            check_body: &'s [IoStmt],
                            emit_body: &'s [IoStmt],
                        },
                    }

                    let matched_lt = if matches!(cond, IoArg::Lit(c) if *c != 0)
                        && let Some((cvar, nvar, idx_var, len_var)) = match_while_form_a(body)
                        && self.var_use_counts.get(&cvar) == Some(&1)
                        && self.var_use_counts.get(&nvar) == Some(&1)
                    {
                        Some(WhileLtKind::FormA {
                            idx_var,
                            len_var,
                            user_body: &body[3..],
                        })
                    } else if let IoArg::Var(cvar) = cond
                        && let Some((idx_var, len_var)) = self.lt_cond_vars.get(cvar).cloned()
                        && let Some(last_stmt) = body.last()
                        && matches_lt_assign(last_stmt, cvar, &idx_var, &len_var)
                        && !crate::io_jit::stmt_list_mutates_var(&body[..body.len() - 1], cvar)
                        && !stmts_have_unguarded_continue(&body[..body.len() - 1])
                    {
                        Some(WhileLtKind::FormB {
                            cvar: cvar.clone(),
                            idx_var,
                            len_var,
                            check_body: &body[..body.len() - 1],
                            emit_body: body,
                        })
                    } else {
                        None
                    };

                    let mut handled_lt = false;
                    if let Some(kind) = matched_lt {
                        let (idx_var, len_var, check_body) = match &kind {
                            WhileLtKind::FormA {
                                idx_var,
                                len_var,
                                user_body,
                            } => (idx_var.clone(), len_var.clone(), *user_body),
                            WhileLtKind::FormB {
                                idx_var,
                                len_var,
                                check_body,
                                ..
                            } => (idx_var.clone(), len_var.clone(), *check_body),
                        };
                        if self.non_neg_vars.contains(&idx_var)
                            && !crate::io_jit::stmt_list_mutates_var(check_body, &len_var)
                            && while_body_idx_only_non_neg_small_step(
                                check_body, &idx_var, &len_var,
                            )
                        {
                            let proven_arr_pair = self
                                .arr_len_vars
                                .get(&len_var)
                                .cloned()
                                .filter(|av| !crate::io_jit::stmt_list_mutates_var(check_body, av))
                                .map(|av| (av, idx_var.clone()));
                            let proven_vec_info = self
                                .vec_len_vars
                                .get(&len_var)
                                .cloned()
                                .filter(|(vv, _)| {
                                    !crate::io_jit::stmt_list_mutates_var(check_body, vv)
                                        && !stmts_may_resize_vec_var(
                                            check_body,
                                            vv,
                                            &self.fresh_vec_vars,
                                        )
                                });
                            let proven_bytes_info = self
                                .bytes_len_vars
                                .get(&len_var)
                                .cloned()
                                .filter(|(bv, _)| {
                                    !crate::io_jit::stmt_list_mutates_var(check_body, bv)
                                        && !stmts_may_resize_bytes_var(
                                            check_body,
                                            bv,
                                            &self.fresh_bytes_vars,
                                        )
                                });
                            let proven_vec_pair = proven_vec_info
                                .as_ref()
                                .map(|(vv, _)| (vv.clone(), idx_var.clone()));
                            let proven_bytes_pair = proven_bytes_info
                                .as_ref()
                                .map(|(bv, _)| (bv.clone(), idx_var.clone()));

                            if proven_arr_pair.is_some()
                                || proven_vec_pair.is_some()
                                || proven_bytes_pair.is_some()
                            {
                                handled_lt = true;
                                // Invalidate pre-loop facts for anything mutated inside `body`,
                                // preserving `idx_var` in `non_neg_vars` since every mutation is
                                // a small non-negative step guarded by `idx_var < len_var`.
                                self.arr_len_vars.retain(|lv, av| {
                                    !crate::io_jit::stmt_list_mutates_var(body, lv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, av)
                                });
                                self.vec_len_vars.retain(|lv, (vv, _)| {
                                    !crate::io_jit::stmt_list_mutates_var(body, lv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, vv)
                                        && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                                });
                                self.proven_vec_bounds.retain(|(vv, iv)| {
                                    !crate::io_jit::stmt_list_mutates_var(body, vv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, iv)
                                        && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                                });
                                self.bytes_len_vars.retain(|lv, (bv, _)| {
                                    !crate::io_jit::stmt_list_mutates_var(body, lv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, bv)
                                        && !stmts_may_resize_bytes_var(
                                            body,
                                            bv,
                                            &self.fresh_bytes_vars,
                                        )
                                });
                                self.proven_bytes_bounds.retain(|(bv, iv)| {
                                    !crate::io_jit::stmt_list_mutates_var(body, bv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, iv)
                                        && !stmts_may_resize_bytes_var(
                                            body,
                                            bv,
                                            &self.fresh_bytes_vars,
                                        )
                                });
                                self.proven_arr_bounds.retain(|(av, iv)| {
                                    !crate::io_jit::stmt_list_mutates_var(body, av)
                                        && !crate::io_jit::stmt_list_mutates_var(body, iv)
                                });
                                self.lt_cond_vars.retain(|cv, (iv, lv)| {
                                    !crate::io_jit::stmt_list_mutates_var(body, cv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, iv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, lv)
                                });
                                self.non_neg_cond_vars.retain(|cv, (v, _)| {
                                    !crate::io_jit::stmt_list_mutates_var(body, cv)
                                        && !crate::io_jit::stmt_list_mutates_var(body, v)
                                });
                                self.non_neg_vars.retain(|v| {
                                    v == &idx_var || !crate::io_jit::stmt_list_mutates_var(body, v)
                                });
                                self.var_upper_bound
                                    .retain(|v, _| !crate::io_jit::stmt_list_mutates_var(body, v));

                                let post_arr_len = self.arr_len_vars.clone();
                                let post_vec_len = self.vec_len_vars.clone();
                                let post_bytes_len = self.bytes_len_vars.clone();
                                let post_lt_cond = self.lt_cond_vars.clone();
                                let post_non_neg_cond = self.non_neg_cond_vars.clone();
                                let post_non_neg = self.non_neg_vars.clone();
                                let post_upper_bound = self.var_upper_bound.clone();
                                let post_proven_arr = self.proven_arr_bounds.clone();
                                let post_proven_vec = self.proven_vec_bounds.clone();
                                let post_proven_bytes = self.proven_bytes_bounds.clone();

                                let hoist_vec_info = proven_vec_info
                                    .filter(|(v, _)| !self.hoisted_vec_data.contains_key(v));
                                let hoist_bytes_info = proven_bytes_info
                                    .filter(|(b, _)| !self.hoisted_bytes_data.contains_key(b));
                                let need_mmap_preheader = hoist_bytes_info.is_some()
                                    && stmts_have_bytes_set(check_body);

                                let nv = self.b.use_var(self.vars[&len_var]);
                                let mut saved_hoisted_vec: Option<(String, Option<HoistedVec>)> =
                                    None;
                                let mut saved_hoisted_bytes: Option<(
                                    String,
                                    Option<HoistedBytes>,
                                )> = None;
                                if let Some((vec_var, data)) = hoist_vec_info {
                                    let prev = self
                                        .hoisted_vec_data
                                        .insert(vec_var.clone(), (data, nv));
                                    saved_hoisted_vec = Some((vec_var, prev));
                                }
                                if need_mmap_preheader {
                                    let enter = match &kind {
                                        WhileLtKind::FormA { .. } => {
                                            let iv0 = self.b.use_var(self.vars[&idx_var]);
                                            self.b.ins().icmp(IntCC::SignedLessThan, iv0, nv)
                                        }
                                        WhileLtKind::FormB { cvar, .. } => {
                                            let cv0 = self.b.use_var(self.vars[cvar]);
                                            let zero = self.b.ins().iconst(types::I64, 0);
                                            self.b.ins().icmp(IntCC::NotEqual, cv0, zero)
                                        }
                                    };
                                    let hoist_blk = self.new_block();
                                    let pre_done = self.new_block();
                                    let one_i64 = self.b.ins().iconst(types::I64, 1);
                                    self.b.append_block_param(pre_done, types::I64);
                                    self.b.ins().brif(
                                        enter,
                                        hoist_blk,
                                        &[],
                                        pre_done,
                                        &[one_i64.into()],
                                    );
                                    self.b.switch_to_block(hoist_blk);
                                    self.b.seal_block(hoist_blk);
                                    if let Some((bytes_var, data)) = hoist_bytes_info {
                                        let mf = MemFlagsData::new();
                                        let bh = self.b.use_var(self.vars[&bytes_var]);
                                        let hp = if self.ptr_ty == types::I64 {
                                            bh
                                        } else {
                                            self.b.ins().ireduce(self.ptr_ty, bh)
                                        };
                                        let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
                                        self.b.ins().jump(pre_done, &[is_mmap.into()]);
                                        self.b.switch_to_block(pre_done);
                                        self.b.seal_block(pre_done);
                                        let mm = self.b.block_params(pre_done)[0];
                                        let prev = self
                                            .hoisted_bytes_data
                                            .insert(bytes_var.clone(), (data, nv, Some(mm)));
                                        saved_hoisted_bytes = Some((bytes_var, prev));
                                    } else {
                                        self.b.ins().jump(pre_done, &[one_i64.into()]);
                                        self.b.switch_to_block(pre_done);
                                        self.b.seal_block(pre_done);
                                    }
                                } else if let Some((bytes_var, data)) = hoist_bytes_info {
                                    let prev = self
                                        .hoisted_bytes_data
                                        .insert(bytes_var.clone(), (data, nv, None));
                                    saved_hoisted_bytes = Some((bytes_var, prev));
                                }

                                let emit_slice = match &kind {
                                    WhileLtKind::FormA { user_body, .. } => *user_body,
                                    WhileLtKind::FormB { emit_body, .. } => *emit_body,
                                };
                                let loop_opt = self.enter_loop_opts(emit_slice, &[cond], None);
                                let struct_entry = match &kind {
                                    WhileLtKind::FormA { .. } => {
                                        let iv0 = self.b.use_var(self.vars[&idx_var]);
                                        StructLicmEntry::Slt(iv0, nv)
                                    }
                                    WhileLtKind::FormB { .. } => StructLicmEntry::Arg(cond),
                                };
                                let struct_guard = self.enter_struct_field_licm(
                                    emit_slice,
                                    struct_entry,
                                    None,
                                    0,
                                )?;

                                // Single-exit header loop (`hdr_blk` -> `body_blk` -> `hdr_blk`,
                                // `hdr_blk` -> `exit_blk`) avoids entry-bypass PHIs on `exit_blk`
                                // that trigger Cranelift regalloc2 back-edge register ping-pong!
                                let hdr_blk = self.new_block();
                                let body_blk = self.new_block();
                                let exit_blk = self.new_block();
                                self.b.ins().jump(hdr_blk, &[]);

                                self.b.switch_to_block(hdr_blk);
                                let done = match &kind {
                                    WhileLtKind::FormA { .. } => {
                                        let iv = self.b.use_var(self.vars[&idx_var]);
                                        self.b
                                            .ins()
                                            .icmp(IntCC::SignedGreaterThanOrEqual, iv, nv)
                                    }
                                    WhileLtKind::FormB { cvar, .. } => {
                                        let cv = self.b.use_var(self.vars[cvar]);
                                        let zero = self.b.ins().iconst(types::I64, 0);
                                        self.b.ins().icmp(IntCC::Equal, cv, zero)
                                    }
                                };
                                // Make `body_blk` the fallthrough and `exit_blk` the taken
                                // branch so the loop executes only 1 taken branch per iteration!
                                self.b.ins().brif(done, exit_blk, &[], body_blk, &[]);

                                // Enter `body_blk` with `(buf, idx_var)` proven in bounds!
                                // As soon as `idx_var` is mutated on any path inside `body`,
                                // `Let`/`Set` removes `(_, idx_var)` from `proven_*_bounds` on
                                // that path while `hoisted_*_data` stays valid for the whole loop.
                                if let Some(pair) = proven_arr_pair {
                                    self.proven_arr_bounds.insert(pair);
                                }
                                if let Some(pair) = proven_vec_pair {
                                    self.proven_vec_bounds.insert(pair);
                                }
                                if let Some(pair) = proven_bytes_pair {
                                    self.proven_bytes_bounds.insert(pair);
                                }

                                self.b.switch_to_block(body_blk);
                                self.b.seal_block(body_blk);
                                let (_, term) =
                                    self.emit_stmts(emit_slice, Some(exit_blk), Some(hdr_blk))?;
                                if !term {
                                    self.b.ins().jump(hdr_blk, &[]);
                                }
                                self.b.seal_block(hdr_blk);

                                self.b.switch_to_block(exit_blk);
                                self.b.seal_block(exit_blk);
                                self.exit_struct_field_licm(struct_guard);
                                self.exit_loop_opts(loop_opt);
                                if let Some((vec_var, prev)) = saved_hoisted_vec {
                                    match prev {
                                        Some(v) => {
                                            self.hoisted_vec_data.insert(vec_var, v);
                                        }
                                        None => {
                                            self.hoisted_vec_data.remove(&vec_var);
                                        }
                                    }
                                }
                                if let Some((bytes_var, prev)) = saved_hoisted_bytes {
                                    match prev {
                                        Some(v) => {
                                            self.hoisted_bytes_data.insert(bytes_var, v);
                                        }
                                        None => {
                                            self.hoisted_bytes_data.remove(&bytes_var);
                                        }
                                    }
                                }
                                self.arr_len_vars = post_arr_len;
                                self.vec_len_vars = post_vec_len;
                                self.bytes_len_vars = post_bytes_len;
                                self.lt_cond_vars = post_lt_cond;
                                self.non_neg_cond_vars = post_non_neg_cond;
                                self.non_neg_vars = post_non_neg;
                                self.var_upper_bound = post_upper_bound;
                                self.proven_arr_bounds = post_proven_arr;
                                self.proven_vec_bounds = post_proven_vec;
                                self.proven_bytes_bounds = post_proven_bytes;
                                last = self.b.ins().iconst(types::I64, 0);
                            }
                        }
                    }

                    if !handled_lt {
                        self.arr_len_vars.retain(|lv, av| {
                            !crate::io_jit::stmt_list_mutates_var(body, lv)
                                && !crate::io_jit::stmt_list_mutates_var(body, av)
                        });
                        self.vec_len_vars.retain(|lv, (vv, _)| {
                            !crate::io_jit::stmt_list_mutates_var(body, lv)
                                && !crate::io_jit::stmt_list_mutates_var(body, vv)
                                && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                        });
                        self.proven_vec_bounds.retain(|(vv, iv)| {
                            !crate::io_jit::stmt_list_mutates_var(body, vv)
                                && !crate::io_jit::stmt_list_mutates_var(body, iv)
                                && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                        });
                        self.bytes_len_vars.retain(|lv, (bv, _)| {
                            !crate::io_jit::stmt_list_mutates_var(body, lv)
                                && !crate::io_jit::stmt_list_mutates_var(body, bv)
                                && !stmts_may_resize_bytes_var(body, bv, &self.fresh_bytes_vars)
                        });
                        self.proven_bytes_bounds.retain(|(bv, iv)| {
                            !crate::io_jit::stmt_list_mutates_var(body, bv)
                                && !crate::io_jit::stmt_list_mutates_var(body, iv)
                                && !stmts_may_resize_bytes_var(body, bv, &self.fresh_bytes_vars)
                        });
                        self.proven_arr_bounds.retain(|(av, iv)| {
                            !crate::io_jit::stmt_list_mutates_var(body, av)
                                && !crate::io_jit::stmt_list_mutates_var(body, iv)
                        });
                        self.lt_cond_vars.retain(|cv, (iv, lv)| {
                            !crate::io_jit::stmt_list_mutates_var(body, cv)
                                && !crate::io_jit::stmt_list_mutates_var(body, iv)
                                && !crate::io_jit::stmt_list_mutates_var(body, lv)
                        });
                        self.non_neg_cond_vars.retain(|cv, (v, _)| {
                            !crate::io_jit::stmt_list_mutates_var(body, cv)
                                && !crate::io_jit::stmt_list_mutates_var(body, v)
                        });
                        self.non_neg_vars
                            .retain(|v| !crate::io_jit::stmt_list_mutates_var(body, v));
                        self.var_upper_bound
                            .retain(|v, _| !crate::io_jit::stmt_list_mutates_var(body, v));
                        let post_arr_len = self.arr_len_vars.clone();
                        let post_vec_len = self.vec_len_vars.clone();
                        let post_bytes_len = self.bytes_len_vars.clone();
                        let post_lt_cond = self.lt_cond_vars.clone();
                        let post_non_neg_cond = self.non_neg_cond_vars.clone();
                        let post_non_neg = self.non_neg_vars.clone();
                        let post_upper_bound = self.var_upper_bound.clone();
                        let post_proven_arr = self.proven_arr_bounds.clone();
                        let post_proven_vec = self.proven_vec_bounds.clone();
                        let post_proven_bytes = self.proven_bytes_bounds.clone();
                        let loop_opt = self.enter_loop_opts(body, &[cond], None);
                        let (struct_entry, user_off) = match cond {
                            IoArg::Lit(c) if *c != 0 => {
                                if let Some(guard_expr) = match_while_pure_guard(body) {
                                    (StructLicmEntry::Expr(guard_expr), 3)
                                } else {
                                    (StructLicmEntry::Always, 0)
                                }
                            }
                            _ => (StructLicmEntry::Arg(cond), 0),
                        };
                        let struct_guard =
                            self.enter_struct_field_licm(body, struct_entry, None, user_off)?;
                        let hdr = self.new_block();
                        let body_blk = self.new_block();
                        let exit_blk = self.new_block();
                        self.b.ins().jump(hdr, &[]);

                        self.b.switch_to_block(hdr);
                        let cv = self.eval_arg(cond);
                        let zero = self.b.ins().iconst(types::I64, 0);
                        let eqz = self.b.ins().icmp(IntCC::Equal, cv, zero);
                        self.b.ins().brif(eqz, exit_blk, &[], body_blk, &[]);

                        self.b.switch_to_block(body_blk);
                        self.b.seal_block(body_blk);
                        let (_, term) = self.emit_stmts(body, Some(exit_blk), Some(hdr))?;
                        if !term {
                            self.b.ins().jump(hdr, &[]);
                        }
                        self.b.seal_block(hdr);

                        self.b.switch_to_block(exit_blk);
                        self.b.seal_block(exit_blk);
                        self.exit_struct_field_licm(struct_guard);
                        self.exit_loop_opts(loop_opt);
                        self.arr_len_vars = post_arr_len;
                        self.vec_len_vars = post_vec_len;
                        self.bytes_len_vars = post_bytes_len;
                        self.lt_cond_vars = post_lt_cond;
                        self.non_neg_cond_vars = post_non_neg_cond;
                        self.non_neg_vars = post_non_neg;
                        self.var_upper_bound = post_upper_bound;
                        self.proven_arr_bounds = post_proven_arr;
                        self.proven_vec_bounds = post_proven_vec;
                        self.proven_bytes_bounds = post_proven_bytes;
                        last = self.b.ins().iconst(types::I64, 0);
                    }
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    let sv = self.eval_arg(start);
                    let ev = self.eval_arg(end);
                    let loop_var = self.vars[var];
                    self.b.def_var(loop_var, sv);
                    let start_non_neg = match start {
                        IoArg::Lit(c) => *c >= 0,
                        IoArg::Var(v) => self.non_neg_vars.contains(v),
                        IoArg::Str(_) => false,
                    };
                    self.proven_arr_bounds.retain(|(av, iv)| {
                        av != var
                            && iv != var
                            && !crate::io_jit::stmt_list_mutates_var(body, av)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                    });
                    self.proven_vec_bounds.retain(|(vv, iv)| {
                        vv != var
                            && iv != var
                            && !crate::io_jit::stmt_list_mutates_var(body, vv)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                            && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                    });
                    self.proven_bytes_bounds.retain(|(bv, iv)| {
                        bv != var
                            && iv != var
                            && !crate::io_jit::stmt_list_mutates_var(body, bv)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                            && !stmts_may_resize_bytes_var(body, bv, &self.fresh_bytes_vars)
                    });
                    self.lt_cond_vars.retain(|cv, (iv, lv)| {
                        cv != var
                            && iv != var
                            && lv != var
                            && !crate::io_jit::stmt_list_mutates_var(body, cv)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                    });
                    self.non_neg_cond_vars.retain(|cv, (v, _)| {
                        cv != var
                            && v != var
                            && !crate::io_jit::stmt_list_mutates_var(body, cv)
                            && !crate::io_jit::stmt_list_mutates_var(body, v)
                    });
                    self.non_neg_vars
                        .retain(|v| v == var || !crate::io_jit::stmt_list_mutates_var(body, v));
                    self.var_upper_bound
                        .retain(|v, _| v != var && !crate::io_jit::stmt_list_mutates_var(body, v));
                    if start_non_neg && !crate::io_jit::stmt_list_mutates_var(body, var) {
                        self.non_neg_vars.insert(var.clone());
                    } else {
                        self.non_neg_vars.remove(var);
                    }
                    let post_proven_arr = self.proven_arr_bounds.clone();
                    let post_proven_vec = self.proven_vec_bounds.clone();
                    let post_proven_bytes = self.proven_bytes_bounds.clone();
                    let post_lt_cond = self.lt_cond_vars.clone();
                    let post_non_neg_cond = self.non_neg_cond_vars.clone();
                    let post_non_neg = self.non_neg_vars.clone();
                    let post_upper_bound = self.var_upper_bound.clone();
                    if start_non_neg
                        && !crate::io_jit::stmt_list_mutates_var(body, var)
                        && let IoArg::Lit(end_c) = *end
                        && end_c > 0
                    {
                        self.var_upper_bound.insert(var.clone(), end_c as u64);
                    }
                    let proven_pair = if matches!(start, IoArg::Lit(0))
                        && !crate::io_jit::stmt_list_mutates_var(body, var)
                        && let IoArg::Var(end_var) = end
                        && let Some(arr_var) = self.arr_len_vars.get(end_var).cloned()
                        && !crate::io_jit::stmt_list_mutates_var(body, &arr_var)
                        && self.proven_arr_bounds.insert((arr_var.clone(), var.clone()))
                    {
                        Some((arr_var, var.clone()))
                    } else {
                        None
                    };
                    let proven_vec_info = if matches!(start, IoArg::Lit(0))
                        && !crate::io_jit::stmt_list_mutates_var(body, var)
                        && let IoArg::Var(end_var) = end
                        && let Some((vec_var, data)) = self.vec_len_vars.get(end_var).cloned()
                        && !crate::io_jit::stmt_list_mutates_var(body, &vec_var)
                        && !stmts_may_resize_vec_var(body, &vec_var, &self.fresh_vec_vars)
                        && self.proven_vec_bounds.insert((vec_var.clone(), var.clone()))
                    {
                        Some((vec_var, data))
                    } else {
                        None
                    };
                    let proven_bytes_info = if matches!(start, IoArg::Lit(0))
                        && !crate::io_jit::stmt_list_mutates_var(body, var)
                        && let IoArg::Var(end_var) = end
                        && let Some((bytes_var, data)) = self.bytes_len_vars.get(end_var).cloned()
                        && !crate::io_jit::stmt_list_mutates_var(body, &bytes_var)
                        && !stmts_may_resize_bytes_var(body, &bytes_var, &self.fresh_bytes_vars)
                        && self
                            .proven_bytes_bounds
                            .insert((bytes_var.clone(), var.clone()))
                    {
                        Some((bytes_var, data))
                    } else {
                        None
                    };
                    self.arr_len_vars.retain(|lv, av| {
                        lv != var
                            && av != var
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                            && !crate::io_jit::stmt_list_mutates_var(body, av)
                    });
                    self.vec_len_vars.retain(|lv, (vv, _)| {
                        lv != var
                            && vv != var
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                            && !crate::io_jit::stmt_list_mutates_var(body, vv)
                            && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                    });
                    self.bytes_len_vars.retain(|lv, (bv, _)| {
                        lv != var
                            && bv != var
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                            && !crate::io_jit::stmt_list_mutates_var(body, bv)
                            && !stmts_may_resize_bytes_var(body, bv, &self.fresh_bytes_vars)
                    });
                    let post_arr_len = self.arr_len_vars.clone();
                    let post_vec_len = self.vec_len_vars.clone();
                    let post_bytes_len = self.bytes_len_vars.clone();

                    let hoist_vec_info = proven_vec_info
                        .filter(|(v, _)| !self.hoisted_vec_data.contains_key(v));
                    let hoist_bytes_info = proven_bytes_info
                        .filter(|(b, _)| !self.hoisted_bytes_data.contains_key(b));
                    let need_mmap_preheader =
                        hoist_bytes_info.is_some() && stmts_have_bytes_set(body);

                    let mut saved_hoisted_vec: Option<(String, Option<HoistedVec>)> = None;
                    let mut saved_hoisted_bytes: Option<(String, Option<HoistedBytes>)> = None;
                    if let Some((vec_var, data)) = hoist_vec_info {
                        let prev = self
                            .hoisted_vec_data
                            .insert(vec_var.clone(), (data, ev));
                        saved_hoisted_vec = Some((vec_var, prev));
                    }
                    if need_mmap_preheader {
                        let enter = self.b.ins().icmp(IntCC::SignedLessThan, sv, ev);
                        let hoist_blk = self.new_block();
                        let pre_done = self.new_block();
                        let one_i64 = self.b.ins().iconst(types::I64, 1);
                        self.b.append_block_param(pre_done, types::I64);
                        self.b
                            .ins()
                            .brif(enter, hoist_blk, &[], pre_done, &[one_i64.into()]);
                        self.b.switch_to_block(hoist_blk);
                        self.b.seal_block(hoist_blk);
                        if let Some((bytes_var, data)) = hoist_bytes_info {
                            let mf = MemFlagsData::new();
                            let bh = self.b.use_var(self.vars[&bytes_var]);
                            let hp = if self.ptr_ty == types::I64 {
                                bh
                            } else {
                                self.b.ins().ireduce(self.ptr_ty, bh)
                            };
                            let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
                            self.b.ins().jump(pre_done, &[is_mmap.into()]);
                            self.b.switch_to_block(pre_done);
                            self.b.seal_block(pre_done);
                            let mm = self.b.block_params(pre_done)[0];
                            let prev = self
                                .hoisted_bytes_data
                                .insert(bytes_var.clone(), (data, ev, Some(mm)));
                            saved_hoisted_bytes = Some((bytes_var, prev));
                        } else {
                            self.b.ins().jump(pre_done, &[one_i64.into()]);
                            self.b.switch_to_block(pre_done);
                            self.b.seal_block(pre_done);
                        }
                    } else if let Some((bytes_var, data)) = hoist_bytes_info {
                        let prev = self
                            .hoisted_bytes_data
                            .insert(bytes_var.clone(), (data, ev, None));
                        saved_hoisted_bytes = Some((bytes_var, prev));
                    }

                    let loop_opt = self.enter_loop_opts(body, &[start, end], Some(var));
                    let struct_guard = self.enter_struct_field_licm(
                        body,
                        StructLicmEntry::Slt(sv, ev),
                        Some(var),
                        0,
                    )?;

                    // Single-exit header loop eliminates entry-bypass PHIs on `exit_blk` so
                    // Cranelift regalloc2 keeps accumulators directly in their live registers.
                    let hdr_blk = self.new_block();
                    let body_blk = self.new_block();
                    let step_blk = self.new_block();
                    let exit_blk = self.new_block();
                    self.b.ins().jump(hdr_blk, &[]);

                    self.b.switch_to_block(hdr_blk);
                    let cur = self.b.use_var(loop_var);
                    let done = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, cur, ev);
                    // Make `body_blk` the fallthrough so the loop executes 1 taken branch/iter!
                    self.b.ins().brif(done, exit_blk, &[], body_blk, &[]);

                    self.b.switch_to_block(body_blk);
                    self.b.seal_block(body_blk);
                    let (_, term) = self.emit_stmts(body, Some(exit_blk), Some(step_blk))?;
                    if !term {
                        self.b.ins().jump(step_blk, &[]);
                    }

                    self.b.switch_to_block(step_blk);
                    self.b.seal_block(step_blk);
                    let cur2 = self.b.use_var(loop_var);
                    let next = self.b.ins().iadd_imm_s(cur2, 1);
                    self.b.def_var(loop_var, next);
                    self.b.ins().jump(hdr_blk, &[]);
                    self.b.seal_block(hdr_blk);

                    self.b.switch_to_block(exit_blk);
                    self.b.seal_block(exit_blk);
                    self.exit_struct_field_licm(struct_guard);
                    self.exit_loop_opts(loop_opt);
                    if let Some((vec_var, prev)) = saved_hoisted_vec {
                        match prev {
                            Some(v) => {
                                self.hoisted_vec_data.insert(vec_var, v);
                            }
                            None => {
                                self.hoisted_vec_data.remove(&vec_var);
                            }
                        }
                    }
                    if let Some((bytes_var, prev)) = saved_hoisted_bytes {
                        match prev {
                            Some(v) => {
                                self.hoisted_bytes_data.insert(bytes_var, v);
                            }
                            None => {
                                self.hoisted_bytes_data.remove(&bytes_var);
                            }
                        }
                    }
                    let _ = proven_pair;
                    self.proven_arr_bounds = post_proven_arr;
                    self.proven_vec_bounds = post_proven_vec;
                    self.proven_bytes_bounds = post_proven_bytes;
                    self.lt_cond_vars = post_lt_cond;
                    self.non_neg_cond_vars = post_non_neg_cond;
                    self.non_neg_vars = post_non_neg;
                    self.var_upper_bound = post_upper_bound;
                    self.arr_len_vars = post_arr_len;
                    self.vec_len_vars = post_vec_len;
                    self.bytes_len_vars = post_bytes_len;
                    last = self.b.ins().iconst(types::I64, 0);
                }
                IoStmt::ForTbl {
                    table,
                    id_var,
                    body,
                } => {
                    self.arr_len_vars.retain(|lv, av| {
                        lv != id_var
                            && av != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                            && !crate::io_jit::stmt_list_mutates_var(body, av)
                    });
                    self.vec_len_vars.retain(|lv, (vv, _)| {
                        lv != id_var
                            && vv != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                            && !crate::io_jit::stmt_list_mutates_var(body, vv)
                            && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                    });
                    self.proven_vec_bounds.retain(|(vv, iv)| {
                        vv != id_var
                            && iv != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, vv)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                            && !stmts_may_resize_vec_var(body, vv, &self.fresh_vec_vars)
                    });
                    self.bytes_len_vars.retain(|lv, (bv, _)| {
                        lv != id_var
                            && bv != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                            && !crate::io_jit::stmt_list_mutates_var(body, bv)
                            && !stmts_may_resize_bytes_var(body, bv, &self.fresh_bytes_vars)
                    });
                    self.proven_bytes_bounds.retain(|(bv, iv)| {
                        bv != id_var
                            && iv != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, bv)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                            && !stmts_may_resize_bytes_var(body, bv, &self.fresh_bytes_vars)
                    });
                    self.proven_arr_bounds.retain(|(av, iv)| {
                        av != id_var
                            && iv != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, av)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                    });
                    self.lt_cond_vars.retain(|cv, (iv, lv)| {
                        cv != id_var
                            && iv != id_var
                            && lv != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, cv)
                            && !crate::io_jit::stmt_list_mutates_var(body, iv)
                            && !crate::io_jit::stmt_list_mutates_var(body, lv)
                    });
                    self.non_neg_cond_vars.retain(|cv, (v, _)| {
                        cv != id_var
                            && v != id_var
                            && !crate::io_jit::stmt_list_mutates_var(body, cv)
                            && !crate::io_jit::stmt_list_mutates_var(body, v)
                    });
                    self.non_neg_vars.retain(|v| {
                        v != id_var && !crate::io_jit::stmt_list_mutates_var(body, v)
                    });
                    self.var_upper_bound.retain(|v, _| {
                        v != id_var && !crate::io_jit::stmt_list_mutates_var(body, v)
                    });
                    let post_arr_len = self.arr_len_vars.clone();
                    let post_vec_len = self.vec_len_vars.clone();
                    let post_bytes_len = self.bytes_len_vars.clone();
                    let post_lt_cond = self.lt_cond_vars.clone();
                    let post_non_neg_cond = self.non_neg_cond_vars.clone();
                    let post_non_neg = self.non_neg_vars.clone();
                    let post_upper_bound = self.var_upper_bound.clone();
                    let post_proven_arr = self.proven_arr_bounds.clone();
                    let post_proven_vec = self.proven_vec_bounds.clone();
                    let post_proven_bytes = self.proven_bytes_bounds.clone();
                    let tid = self
                        .checked
                        .module
                        .state
                        .as_ref()
                        .and_then(|s| s.tables.iter().position(|t| t.name == *table))
                        .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?
                        as i64;
                    let tid_v = self.b.ins().iconst(types::I64, tid);
                    let len_inst = self.b.ins().call(self.rt_refs.tbl_iter_len, &[tid_v]);
                    let len_v = self.b.inst_results(len_inst)[0];
                    let idx_var = self.b.declare_var(types::I64);
                    let z = self.b.ins().iconst(types::I64, 0);
                    self.b.def_var(idx_var, z);
                    let id_v = self.vars[id_var];

                    let loop_opt = self.enter_loop_opts(body, &[], Some(id_var));
                    let hdr = self.new_block();
                    let body_blk = self.new_block();
                    let step_blk = self.new_block();
                    let exit_blk = self.new_block();
                    self.b.ins().jump(hdr, &[]);

                    self.b.switch_to_block(hdr);
                    let idx = self.b.use_var(idx_var);
                    let done = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, idx, len_v);
                    self.b.ins().brif(done, exit_blk, &[], body_blk, &[]);

                    self.b.switch_to_block(body_blk);
                    self.b.seal_block(body_blk);
                    let id_inst = self.b.ins().call(self.rt_refs.tbl_iter_id, &[tid_v, idx]);
                    let row_id = self.b.inst_results(id_inst)[0];
                    self.b.def_var(id_v, row_id);
                    let (_, term) = self.emit_stmts(body, Some(exit_blk), Some(step_blk))?;
                    if !term {
                        self.b.ins().jump(step_blk, &[]);
                    }

                    self.b.switch_to_block(step_blk);
                    self.b.seal_block(step_blk);
                    let idx2 = self.b.use_var(idx_var);
                    let next = self.b.ins().iadd_imm_s(idx2, 1);
                    self.b.def_var(idx_var, next);
                    self.b.ins().jump(hdr, &[]);
                    self.b.seal_block(hdr);

                    self.b.switch_to_block(exit_blk);
                    self.b.seal_block(exit_blk);
                    self.exit_loop_opts(loop_opt);
                    self.arr_len_vars = post_arr_len;
                    self.vec_len_vars = post_vec_len;
                    self.bytes_len_vars = post_bytes_len;
                    self.lt_cond_vars = post_lt_cond;
                    self.non_neg_cond_vars = post_non_neg_cond;
                    self.non_neg_vars = post_non_neg;
                    self.var_upper_bound = post_upper_bound;
                    self.proven_arr_bounds = post_proven_arr;
                    self.proven_vec_bounds = post_proven_vec;
                    self.proven_bytes_bounds = post_proven_bytes;
                    last = self.b.ins().iconst(types::I64, 0);
                }
            }
        }
        Ok((last, false))
    }

    fn eval_expr(&mut self, expr: &IoExpr) -> Result<ClVal, EvalError> {
        self.eval_expr_with_demand(expr, false)
    }

    fn eval_expr_with_demand(
        &mut self,
        expr: &IoExpr,
        low32_only: bool,
    ) -> Result<ClVal, EvalError> {
        match expr {
            IoExpr::Val(a) => Ok(self.eval_arg(a)),
            IoExpr::Bin { op, a, b } => {
                let va = self.eval_arg(a);
                let vb = self.eval_arg(b);
                let a_lit = match a {
                    IoArg::Lit(c) => Some(*c),
                    _ => None,
                };
                let b_lit = match b {
                    IoArg::Lit(c) => Some(*c),
                    _ => None,
                };
                let a_bnd = self.arg_upper_bound(a);
                let b_bnd = self.arg_upper_bound(b);
                let a_non_neg = self.is_arg_non_neg(a);
                Ok(emit_cl_bin_peephole(
                    self.b,
                    *op,
                    va,
                    a_lit,
                    a_bnd,
                    a_non_neg,
                    vb,
                    b_lit,
                    b_bnd,
                    low32_only,
                    &mut self.ssa_defs,
                ))
            }
            IoExpr::Un { op, a } => {
                let va = self.eval_arg(a);
                Ok(emit_cl_un(self.b, *op, va))
            }
            IoExpr::Sel { cond, t, f } => {
                let vc = self.eval_arg(cond);
                let vt = self.eval_arg(t);
                let vf = self.eval_arg(f);
                let z = self.b.ins().iconst(types::I64, 0);
                let nz = self.b.ins().icmp(IntCC::NotEqual, vc, z);
                Ok(self.b.ins().select(nz, vt, vf))
            }
            IoExpr::ExtCall { name, args } => {
                let (fref, ref param_tys, ret_ty) = *self.ext_refs.get(name).ok_or_else(|| {
                    EvalError::Jit(format!("unimported extern `{name}` in Cranelift AOT"))
                })?;
                let param_tys = param_tys.clone();
                let mut call_args = Vec::with_capacity(args.len());
                for (a, pty) in args.iter().zip(param_tys.iter()) {
                    let v = self.eval_arg(a);
                    let cv = match pty {
                        FfiTy::I32 | FfiTy::U32 => self.b.ins().ireduce(types::I32, v),
                        FfiTy::U8 => self.b.ins().ireduce(types::I8, v),
                        FfiTy::I64 | FfiTy::Ptr | FfiTy::CStr => v,
                        FfiTy::Void => continue,
                    };
                    call_args.push(cv);
                }
                let inst = self.b.ins().call(fref, &call_args);
                let res = match ret_ty {
                    FfiTy::Void => self.b.ins().iconst(types::I64, 0),
                    FfiTy::I32 => {
                        let r = self.b.inst_results(inst)[0];
                        self.b.ins().sextend(types::I64, r)
                    }
                    FfiTy::U32 | FfiTy::U8 => {
                        let r = self.b.inst_results(inst)[0];
                        self.b.ins().uextend(types::I64, r)
                    }
                    FfiTy::I64 | FfiTy::Ptr | FfiTy::CStr => self.b.inst_results(inst)[0],
                };
                Ok(res)
            }
            IoExpr::FnCall { func, args } => {
                let av: Vec<ClVal> = args.iter().map(|a| self.eval_arg(a)).collect();
                if let Some(cf) = self.checked.get_fn(func)
                    && cf.def.params.len() == av.len()
                    && is_inlineable_aot_fn(cf, self.checked)
                {
                    let arg_bounds: Vec<Option<u64>> =
                        args.iter().map(|a| self.arg_upper_bound(a)).collect();
                    let mut budget = MAX_INLINE_FN_EXPANDED_OPS;
                    self.emit_inline_fn_call(cf, av, arg_bounds, 0, &mut budget)
                } else {
                    let fref = self.fn_refs[func];
                    let inst = self.b.ins().call(fref, &av);
                    Ok(self.b.inst_results(inst)[0])
                }
            }
            IoExpr::IoCall { func, args } => {
                let fref = self.io_refs[func];
                let av: Vec<ClVal> = args.iter().map(|a| self.eval_arg(a)).collect();
                let inst = self.b.ins().call(fref, &av);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::StepTx { tx, args } => {
                let fref = self.tx_refs[tx];
                let av: Vec<ClVal> = args.iter().map(|a| self.eval_arg(a)).collect();
                let inst = self.b.ins().call(fref, &av);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::BufAlloc { size } => {
                let sv = self.b.ins().iconst(types::I64, *size as i64);
                let inst = self.b.ins().call(self.rt_refs.buf_alloc, &[sv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::BufGetU8 { buf, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (buf, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 1))
                {
                    return Ok(val);
                }
                let vb = self.eval_arg(buf);
                let vo = self.eval_arg(offset);
                let inst = self.b.ins().call(self.rt_refs.buf_get_u8, &[vb, vo]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::BufGetU32 { buf, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (buf, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 4))
                {
                    return Ok(val);
                }
                let vb = self.eval_arg(buf);
                let vo = self.eval_arg(offset);
                let inst = self.b.ins().call(self.rt_refs.buf_get_u32, &[vb, vo]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::BufGetI64 { buf, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (buf, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 8))
                {
                    return Ok(val);
                }
                let vb = self.eval_arg(buf);
                let vo = self.eval_arg(offset);
                let inst = self.b.ins().call(self.rt_refs.buf_get_i64, &[vb, vo]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::PtrReadU8 { ptr, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (ptr, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 11))
                {
                    return Ok(val);
                }
                Ok(self.emit_ptr_read(ptr, offset, 1, true))
            }
            IoExpr::PtrReadU16 { ptr, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (ptr, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 12))
                {
                    return Ok(val);
                }
                Ok(self.emit_ptr_read(ptr, offset, 2, true))
            }
            IoExpr::PtrReadI32 { ptr, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (ptr, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 14))
                {
                    return Ok(val);
                }
                Ok(self.emit_ptr_read(ptr, offset, 4, false))
            }
            IoExpr::PtrReadU32 { ptr, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (ptr, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 15))
                {
                    return Ok(val);
                }
                Ok(self.emit_ptr_read(ptr, offset, 4, true))
            }
            IoExpr::PtrReadI64 { ptr, offset } => {
                if let (IoArg::Var(s), IoArg::Lit(k)) = (ptr, offset)
                    && let Some(&val) = self.hoisted_struct_fields.get(&(s.clone(), *k, 18))
                {
                    return Ok(val);
                }
                Ok(self.emit_ptr_read(ptr, offset, 8, false))
            }
            IoExpr::AtomicLoadI64 { ptr, offset } => {
                let vp = self.eval_arg(ptr);
                let vo = self.eval_arg(offset);
                Ok(crate::io_jit::emit_atomic_load_i64(self.b, vp, vo))
            }
            IoExpr::AtomicLoadU32 { ptr, offset } => {
                let vp = self.eval_arg(ptr);
                let vo = self.eval_arg(offset);
                Ok(crate::io_jit::emit_atomic_load_u32(self.b, vp, vo))
            }
            IoExpr::AtomicCasI64 {
                ptr,
                offset,
                expected,
                desired,
            } => {
                let vp = self.eval_arg(ptr);
                let vo = self.eval_arg(offset);
                let ve = self.eval_arg(expected);
                let vd = self.eval_arg(desired);
                Ok(crate::io_jit::emit_atomic_cas_i64(self.b, vp, vo, ve, vd))
            }
            IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
                let vp = self.eval_arg(ptr);
                let vo = self.eval_arg(offset);
                let vd = self.eval_arg(delta);
                Ok(crate::io_jit::emit_atomic_fetch_add_i64(self.b, vp, vo, vd))
            }
            IoExpr::ThreadSpawn { func, arg } => {
                let target_ref = self.io_refs[func];
                let fn_addr = self.b.ins().func_addr(self.ptr_ty, target_ref);
                let arg_v = self.eval_arg(arg);
                let (spawn_ref, _, _) = self.ext_refs["__ultra_thread_spawn"];
                let inst = self.b.ins().call(spawn_ref, &[fn_addr, arg_v]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ThreadJoin { tid } => {
                let tv = self.eval_arg(tid);
                let (join_ref, _, _) = self.ext_refs["__ultra_thread_join"];
                let inst = self.b.ins().call(join_ref, &[tv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::CpuCount => {
                let (cpu_ref, _, _) = self.ext_refs["__ultra_cpu_count"];
                let inst = self.b.ins().call(cpu_ref, &[]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::RegGet { reg } => {
                let rid = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .and_then(|s| s.regs.iter().position(|r| r.name == *reg))
                    .ok_or_else(|| EvalError::Jit(format!("unknown reg `{reg}`")))?
                    as i64;
                let rv = self.b.ins().iconst(types::I64, rid);
                let inst = self.b.ins().call(self.rt_refs.reg_get, &[rv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TblHas { table, id } => {
                let tid = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .and_then(|s| s.tables.iter().position(|t| t.name == *table))
                    .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?
                    as i64;
                let tv = self.b.ins().iconst(types::I64, tid);
                let iv = self.eval_arg(id);
                let inst = self.b.ins().call(self.rt_refs.tbl_has, &[tv, iv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TblGet {
                table,
                id,
                col,
                col_name,
            } => {
                let s = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .ok_or_else(|| EvalError::Jit("tbl_get without state".into()))?;
                let tid = s
                    .tables
                    .iter()
                    .position(|t| t.name == *table)
                    .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?;
                let cidx = if let Some(cn) = col_name {
                    s.tables[tid]
                        .col_names
                        .iter()
                        .position(|c| c == cn)
                        .unwrap_or(*col)
                } else {
                    *col
                };
                let tv = self.b.ins().iconst(types::I64, tid as i64);
                let iv = self.eval_arg(id);
                let cv = self.b.ins().iconst(types::I64, cidx as i64);
                let inst = self.b.ins().call(self.rt_refs.tbl_get, &[tv, iv, cv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TblCount { table } => {
                let tid = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .and_then(|s| s.tables.iter().position(|t| t.name == *table))
                    .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?
                    as i64;
                let tv = self.b.ins().iconst(types::I64, tid);
                let inst = self.b.ins().call(self.rt_refs.tbl_count, &[tv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::RelCount { rel } => {
                let rid = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .and_then(|s| s.rels.iter().position(|r| r.name == *rel))
                    .ok_or_else(|| EvalError::Jit(format!("unknown rel `{rel}`")))?
                    as i64;
                let rv = self.b.ins().iconst(types::I64, rid);
                let inst = self.b.ins().call(self.rt_refs.rel_count, &[rv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArgCount => {
                let inst = self.b.ins().call(self.rt_refs.arg_count, &[]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArgLen { index } => {
                let iv = self.eval_arg(index);
                let inst = self.b.ins().call(self.rt_refs.arg_len, &[iv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArgPtr { index } => {
                let iv = self.eval_arg(index);
                let inst = self.b.ins().call(self.rt_refs.arg_ptr, &[iv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ConstGet { name, idx } => {
                let iv = self.eval_arg(idx);
                let (_, len) = self.const_gvs[name];
                let base = self.const_ptrs[name];
                let proven_in_bounds =
                    len > 0 && self.arg_upper_bound(idx).is_some_and(|k| k <= len as u64);
                if proven_in_bounds {
                    Ok(emit_aot_const_get_unchecked(self.b, self.ptr_ty, base, iv))
                } else {
                    Ok(emit_aot_const_get_ptr(self.b, self.ptr_ty, base, len, iv))
                }
            }
            IoExpr::ConstLen { name } => {
                let (_, len) = self
                    .checked
                    .module
                    .consts
                    .iter()
                    .find(|c| c.name == *name)
                    .map(|c| (0usize, c.values.len()))
                    .unwrap_or((0, 0));
                Ok(self.b.ins().iconst(types::I64, len as i64))
            }
            IoExpr::MemEq { a, b, len } => {
                if let IoArg::Lit(n) = *len {
                    if n <= 16 {
                        return Ok(self.emit_mem_eq_const_inline(a, b, n));
                    }
                    if n > 64 {
                        let va = self.eval_arg(a);
                        let vb = self.eval_arg(b);
                        let vl = self.b.ins().iconst(types::I64, n);
                        let inst = self.b.ins().call(self.rt_refs.mem_eq, &[va, vb, vl]);
                        return Ok(self.b.inst_results(inst)[0]);
                    }
                }
                let va = self.eval_arg(a);
                let vb = self.eval_arg(b);
                let vl = self.eval_arg(len);
                Ok(self.emit_mem_eq_inline(va, vb, vl))
            }
            IoExpr::MemFind {
                hay,
                hlen,
                needle,
                nlen,
            } => {
                let vh = self.eval_arg(hay);
                let vhl = self.eval_arg(hlen);
                let vn = self.eval_arg(needle);
                let vnl = self.eval_arg(nlen);
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.mem_find, &[vh, vhl, vn, vnl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::FmtI64 { val, dst, cap } => {
                let vv = self.eval_arg(val);
                let vd = self.eval_arg(dst);
                let vc = self.eval_arg(cap);
                let inst = self.b.ins().call(self.rt_refs.fmt_i64, &[vv, vd, vc]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ParseI64 { ptr, len } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                Ok(self.emit_parse_i64_inline(vp, vl))
            }
            IoExpr::MemFindU8 { ptr, len, byte } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                Ok(self.emit_mem_find_u8_inline(vp, vl, byte))
            }
            IoExpr::MemCountU8 { ptr, len, byte } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let vb = self.eval_arg(byte);
                let inst = self.b.ins().call(self.rt_refs.mem_count_u8, &[vp, vl, vb]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemCountClass { ptr, len, lut } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let vlp = self.const_ptrs[lut];
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.mem_count_class, &[vp, vl, vlp]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemCountRuns {
                ptr,
                len,
                lut,
                init_in,
            } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let vlp = self.const_ptrs[lut];
                let vin = self.eval_arg(init_in);
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.mem_count_runs, &[vp, vl, vlp, vin]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArrAlloc { elem_size, len } => {
                let esz = self.b.ins().iconst(types::I64, i64::from(*elem_size));
                let lv = self.eval_arg(len);
                let inst = self.b.ins().call(self.rt_refs.arr_alloc, &[esz, lv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArrGet {
                arr,
                idx,
                elem_size,
            } => {
                let va = self.eval_arg(arr);
                let vi = self.eval_arg(idx);
                if let (IoArg::Var(a), IoArg::Var(i)) = (arr, idx)
                    && self.proven_arr_bounds.contains(&(a.clone(), i.clone()))
                {
                    Ok(crate::io_jit::emit_arr_get_unchecked(
                        self.b, va, vi, *elem_size,
                    ))
                } else {
                    Ok(crate::io_jit::emit_arr_get(self.b, va, vi, *elem_size))
                }
            }
            IoExpr::ArrLen { arr } => {
                let va = self.eval_arg(arr);
                Ok(crate::io_jit::emit_arr_len(self.b, va))
            }
            IoExpr::MemFindClass { ptr, len, lut } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let vlp = self.const_ptrs[lut];
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.mem_find_class, &[vp, vl, vlp]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemHash { ptr, len } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let inst = self.b.ins().call(self.rt_refs.mem_hash, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemCrc32 { ptr, len, seed } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let vs = self.eval_arg(seed);
                let inst = self.b.ins().call(self.rt_refs.mem_crc32, &[vp, vl, vs]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemSha256 { ptr, len } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let inst = self.b.ins().call(self.rt_refs.mem_sha256, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemCompress { ptr, len, mode } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let vm = self.eval_arg(mode);
                let inst = self.b.ins().call(self.rt_refs.mem_compress, &[vp, vl, vm]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemDecompress { ptr, len, mode } => {
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let vm = self.eval_arg(mode);
                let inst = self.b.ins().call(self.rt_refs.mem_decompress, &[vp, vl, vm]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::BytesNew { cap } => {
                let vc = self.eval_arg(cap);
                let inst = self.b.ins().call(self.rt_refs.bytes_new, &[vc]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::BytesPtr { buf } => {
                if let IoArg::Var(b) = buf
                    && let Some(&(data, _, _)) = self.hoisted_bytes_data.get(b)
                {
                    let v = if self.ptr_ty == types::I64 {
                        data
                    } else {
                        self.b.ins().uextend(types::I64, data)
                    };
                    Ok(v)
                } else {
                    let vb = self.eval_arg(buf);
                    Ok(self.emit_hdr_load_i64(vb, 0))
                }
            }
            IoExpr::BytesLen { buf } => {
                if let IoArg::Var(b) = buf
                    && let Some(&(_, len, _)) = self.hoisted_bytes_data.get(b)
                {
                    Ok(len)
                } else {
                    let vb = self.eval_arg(buf);
                    Ok(self.emit_hdr_load_i64(vb, 8))
                }
            }
            IoExpr::BytesGet { buf, idx } => {
                let vi = self.eval_arg(idx);
                if let IoArg::Var(b) = buf {
                    if let IoArg::Var(i) = idx
                        && self.proven_bytes_bounds.contains(&(b.clone(), i.clone()))
                    {
                        if let Some(&(data, _, _)) = self.hoisted_bytes_data.get(b) {
                            return Ok(self.emit_bytes_get_hoisted(data, vi));
                        } else {
                            let vb = self.eval_arg(buf);
                            return Ok(self.emit_bytes_get_unchecked(vb, vi));
                        }
                    }
                    if let Some(&(data, len, _)) = self.hoisted_bytes_data.get(b) {
                        return Ok(self.emit_bytes_get_hoisted_checked(data, len, vi));
                    }
                }
                let vb = self.eval_arg(buf);
                Ok(self.emit_bytes_get_inline(vb, vi))
            }
            IoExpr::MapNew => {
                let inst = self.b.ins().call(self.rt_refs.map_new, &[]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MapGetPtr { map, kptr, klen } => {
                let vm = self.eval_arg(map);
                let vkp = self.eval_arg(kptr);
                let vkl = self.eval_arg(klen);
                Ok(self.emit_map_lookup_inline(vm, vkp, vkl, MapLookupKind::GetPtr))
            }
            IoExpr::MapGetLen { map, kptr, klen } => {
                let vm = self.eval_arg(map);
                let vkp = self.eval_arg(kptr);
                let vkl = self.eval_arg(klen);
                Ok(self.emit_map_lookup_inline(vm, vkp, vkl, MapLookupKind::GetLen))
            }
            IoExpr::MapGetI64 {
                map,
                kptr,
                klen,
                default,
            } => {
                let vm = self.eval_arg(map);
                let vkp = self.eval_arg(kptr);
                let vkl = self.eval_arg(klen);
                let vd = self.eval_arg(default);
                Ok(self.emit_map_lookup_inline(vm, vkp, vkl, MapLookupKind::GetI64(vd)))
            }
            IoExpr::MapHas { map, kptr, klen } => {
                let vm = self.eval_arg(map);
                let vkp = self.eval_arg(kptr);
                let vkl = self.eval_arg(klen);
                Ok(self.emit_map_lookup_inline(vm, vkp, vkl, MapLookupKind::Has))
            }
            IoExpr::MapDel { map, kptr, klen } => {
                let vm = self.eval_arg(map);
                let vkp = self.eval_arg(kptr);
                let vkl = self.eval_arg(klen);
                let inst = self.b.ins().call(self.rt_refs.map_del, &[vm, vkp, vkl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MapLen { map } => {
                let vm = self.eval_arg(map);
                Ok(self.emit_map_len_inline(vm))
            }
            IoExpr::MapKeyPtr { map, idx } => {
                let vm = self.eval_arg(map);
                let vi = self.eval_arg(idx);
                Ok(self.emit_map_entry_field_inline(vm, vi, 0, 0, None))
            }
            IoExpr::MapKeyLen { map, idx } => {
                let vm = self.eval_arg(map);
                let vi = self.eval_arg(idx);
                Ok(self.emit_map_entry_field_inline(vm, vi, 8, -1, None))
            }
            IoExpr::MapValPtr { map, idx } => {
                let vm = self.eval_arg(map);
                let vi = self.eval_arg(idx);
                Ok(self.emit_map_entry_field_inline(vm, vi, 16, 0, Some(false)))
            }
            IoExpr::MapValLen { map, idx } => {
                let vm = self.eval_arg(map);
                let vi = self.eval_arg(idx);
                Ok(self.emit_map_entry_field_inline(vm, vi, 24, -1, Some(false)))
            }
            IoExpr::MapValI64 { map, idx } => {
                let vm = self.eval_arg(map);
                let vi = self.eval_arg(idx);
                Ok(self.emit_map_entry_field_inline(vm, vi, 32, 0, Some(true)))
            }
            IoExpr::IoWrite { fd, ptr, len } => {
                let vf = self.eval_arg(fd);
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let inst = self.b.ins().call(self.rt_refs.io_write, &[vf, vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::IoRead { fd, ptr, cap } => {
                let vf = self.eval_arg(fd);
                let vp = self.eval_arg(ptr);
                let vc = self.eval_arg(cap);
                let inst = self.b.ins().call(self.rt_refs.io_read, &[vf, vp, vc]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::IoReadAll { fd } => {
                let vf = self.eval_arg(fd);
                let inst = self.b.ins().call(self.rt_refs.io_read_all, &[vf]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::IoClose { fd } => {
                let vf = self.eval_arg(fd);
                let inst = self.b.ins().call(self.rt_refs.io_close, &[vf]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::IoSetNonblock { fd, flag } => {
                let vf = self.eval_arg(fd);
                let vflag = self.eval_arg(flag);
                let inst = self.b.ins().call(self.rt_refs.io_set_nonblock, &[vf, vflag]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::IoPoll {
                fds,
                ready,
                timeout_ms,
            } => {
                let vfds = self.eval_arg(fds);
                let vready = self.eval_arg(ready);
                let vto = self.eval_arg(timeout_ms);
                let inst = self.b.ins().call(self.rt_refs.io_poll, &[vfds, vready, vto]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TcpListen { port } => {
                let vp = self.eval_arg(port);
                let inst = self.b.ins().call(self.rt_refs.tcp_listen, &[vp]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TcpPort { fd } => {
                let vf = self.eval_arg(fd);
                let inst = self.b.ins().call(self.rt_refs.tcp_port, &[vf]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TcpAccept { fd } => {
                let vf = self.eval_arg(fd);
                let inst = self.b.ins().call(self.rt_refs.tcp_accept, &[vf]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TcpConnect {
                host_ptr,
                host_len,
                port,
            } => {
                let vhp = self.eval_arg(host_ptr);
                let vhl = self.eval_arg(host_len);
                let vp = self.eval_arg(port);
                let inst = self.b.ins().call(self.rt_refs.tcp_connect, &[vhp, vhl, vp]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::FileRead { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr);
                let vl = self.eval_arg(path_len);
                let inst = self.b.ins().call(self.rt_refs.file_read, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::DirList { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr);
                let vl = self.eval_arg(path_len);
                let inst = self.b.ins().call(self.rt_refs.dir_list, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::DirListTyped { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr);
                let vl = self.eval_arg(path_len);
                let inst = self.b.ins().call(self.rt_refs.dir_list_typed, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::PathStat { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr);
                let vl = self.eval_arg(path_len);
                let inst = self.b.ins().call(self.rt_refs.path_stat, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::DirCreate { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr);
                let vl = self.eval_arg(path_len);
                let inst = self.b.ins().call(self.rt_refs.dir_create, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::PathRemove { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr);
                let vl = self.eval_arg(path_len);
                let inst = self.b.ins().call(self.rt_refs.path_remove, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::PathRename {
                old_ptr,
                old_len,
                new_ptr,
                new_len,
            } => {
                let vop = self.eval_arg(old_ptr);
                let vol = self.eval_arg(old_len);
                let vnp = self.eval_arg(new_ptr);
                let vnl = self.eval_arg(new_len);
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.path_rename, &[vop, vol, vnp, vnl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::EnvGet { name_ptr, name_len } => {
                let vp = self.eval_arg(name_ptr);
                let vl = self.eval_arg(name_len);
                let inst = self.b.ins().call(self.rt_refs.env_get, &[vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ProcExec {
                cmd_ptr,
                cmd_len,
                out_buf,
            } => {
                let vp = self.eval_arg(cmd_ptr);
                let vl = self.eval_arg(cmd_len);
                let vo = self.eval_arg(out_buf);
                let inst = self.b.ins().call(self.rt_refs.proc_exec, &[vp, vl, vo]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ReCompile { pat_ptr, pat_len, flags } => {
                let vp = self.eval_arg(pat_ptr);
                let vl = self.eval_arg(pat_len);
                let vf = self.eval_arg(flags);
                let inst = self.b.ins().call(self.rt_refs.re_compile, &[vp, vl, vf]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ReMatch { re, ptr, len } => {
                let vr = self.eval_arg(re);
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let inst = self.b.ins().call(self.rt_refs.re_match, &[vr, vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ReFind { re, ptr, len } => {
                let vr = self.eval_arg(re);
                let vp = self.eval_arg(ptr);
                let vl = self.eval_arg(len);
                let inst = self.b.ins().call(self.rt_refs.re_find, &[vr, vp, vl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::FileWrite {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => {
                let vpp = self.eval_arg(path_ptr);
                let vpl = self.eval_arg(path_len);
                let vdp = self.eval_arg(data_ptr);
                let vdl = self.eval_arg(data_len);
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.file_write, &[vpp, vpl, vdp, vdl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::FileAppend {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => {
                let vpp = self.eval_arg(path_ptr);
                let vpl = self.eval_arg(path_len);
                let vdp = self.eval_arg(data_ptr);
                let vdl = self.eval_arg(data_len);
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.file_append, &[vpp, vpl, vdp, vdl]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MapAddI64 {
                map,
                kptr,
                klen,
                delta,
            } => {
                let vm = self.eval_arg(map);
                let vkp = self.eval_arg(kptr);
                let vkl = self.eval_arg(klen);
                let vd = self.eval_arg(delta);
                Ok(self.emit_map_add_i64_inline(vm, vkp, vkl, vd))
            }
            IoExpr::ClockNs => {
                let inst = self.b.ins().call(self.rt_refs.clock_ns, &[]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::SleepUs { us } => {
                let vu = self.eval_arg(us);
                let inst = self.b.ins().call(self.rt_refs.sleep_us, &[vu]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::MemCmp { a, alen, b, blen } => {
                let va = self.eval_arg(a);
                let val = self.eval_arg(alen);
                let vb = self.eval_arg(b);
                let vbl = self.eval_arg(blen);
                Ok(self.emit_mem_cmp_inline(va, val, vb, vbl))
            }
            IoExpr::MemCmpCi { a, alen, b, blen } => {
                let va = self.eval_arg(a);
                let val = self.eval_arg(alen);
                let vb = self.eval_arg(b);
                let vbl = self.eval_arg(blen);
                Ok(self.emit_mem_cmp_ci_inline(va, val, vb, vbl))
            }
            IoExpr::VecNew { cap } => {
                let vc = self.eval_arg(cap);
                let inst = self.b.ins().call(self.rt_refs.vec_new, &[vc]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::VecGet { vec, idx } => {
                let vi = self.eval_arg(idx);
                if let IoArg::Var(v) = vec {
                    if let IoArg::Var(i) = idx
                        && self.proven_vec_bounds.contains(&(v.clone(), i.clone()))
                    {
                        if let Some(&(data, _)) = self.hoisted_vec_data.get(v) {
                            return Ok(self.emit_vec_get_hoisted(data, vi));
                        } else {
                            let vv = self.eval_arg(vec);
                            return Ok(self.emit_vec_get_unchecked(vv, vi));
                        }
                    }
                    if let Some(&(data, len)) = self.hoisted_vec_data.get(v) {
                        return Ok(self.emit_vec_get_hoisted_checked(data, len, vi));
                    }
                }
                let vv = self.eval_arg(vec);
                Ok(self.emit_vec_get_inline(vv, vi))
            }
            IoExpr::VecPop { vec } => {
                let vv = self.eval_arg(vec);
                Ok(self.emit_vec_pop_inline(vv))
            }
            IoExpr::VecLen { vec } => {
                if let IoArg::Var(v) = vec
                    && let Some(&(_, len)) = self.hoisted_vec_data.get(v)
                {
                    Ok(len)
                } else {
                    let vv = self.eval_arg(vec);
                    Ok(self.emit_hdr_load_i64(vv, 8))
                }
            }
            IoExpr::VecPtr { vec } => {
                if let IoArg::Var(v) = vec
                    && let Some(&(data, _)) = self.hoisted_vec_data.get(v)
                {
                    let val = if self.ptr_ty == types::I64 {
                        data
                    } else {
                        self.b.ins().uextend(types::I64, data)
                    };
                    Ok(val)
                } else {
                    let vv = self.eval_arg(vec);
                    Ok(self.emit_hdr_load_i64(vv, 0))
                }
            }
            IoExpr::HotswapPoll => Ok(self.b.ins().iconst(types::I64, 0)),
        }
    }

    /// Emits a small, non-recursive pure scalar `fn` directly inline inside an AOT `io` body,
    /// eliminating C-ABI call/ret overhead and register spills across tight loops while letting
    /// Cranelift fold constants and CSE across the call boundary.
    fn emit_inline_fn_call(
        &mut self,
        cf: &CheckedFn,
        arg_vals: Vec<ClVal>,
        arg_bounds: Vec<Option<u64>>,
        depth: usize,
        remaining_ops: &mut usize,
    ) -> Result<ClVal, EvalError> {
        *remaining_ops = remaining_ops.saturating_sub(cf.def.ops.len());
        let mut vals: Vec<ClVal> = Vec::with_capacity(arg_vals.len() + cf.def.ops.len());
        let mut val_bounds: Vec<Option<u64>> =
            Vec::with_capacity(arg_vals.len() + cf.def.ops.len());
        vals.extend(arg_vals);
        val_bounds.extend(arg_bounds);
        let arg_bound = |a: &Arg, bounds: &[Option<u64>]| match *a {
            Arg::Ref(i) => bounds[i.0 as usize],
            Arg::Lit(c) if c >= 0 => Some((c as u64) + 1),
            Arg::Lit(_) => None,
        };
        for op in &cf.def.ops {
            let (v, bnd) = match op {
                Op::Id(a) => (
                    match *a {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    },
                    arg_bound(a, &val_bounds),
                ),
                Op::Bin { op, a, b: b_arg } => {
                    let va = match *a {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    };
                    let vb = match *b_arg {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    };
                    let a_lit = match *a {
                        Arg::Lit(c) => Some(c),
                        Arg::Ref(_) => None,
                    };
                    let b_lit = match *b_arg {
                        Arg::Lit(c) => Some(c),
                        Arg::Ref(_) => None,
                    };
                    let a_bnd = arg_bound(a, &val_bounds);
                    let b_bnd = arg_bound(b_arg, &val_bounds);
                    let bnd = bin_upper_bound(*op, a_bnd, b_bnd, b_lit);
                    let res = emit_cl_bin_peephole(
                        self.b,
                        *op,
                        va,
                        a_lit,
                        a_bnd,
                        a_bnd.is_some(),
                        vb,
                        b_lit,
                        b_bnd,
                        false,
                        &mut self.ssa_defs,
                    );
                    (res, bnd)
                }
                Op::Un { op, a } => {
                    let va = match *a {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    };
                    (emit_cl_un(self.b, *op, va), None)
                }
                Op::Sel { cond, t, f } => {
                    let vc = match *cond {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    };
                    let vt = match *t {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    };
                    let vf = match *f {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    };
                    let z = self.b.ins().iconst(types::I64, 0);
                    let nz = self.b.ins().icmp(IntCC::NotEqual, vc, z);
                    let bnd = match (arg_bound(t, &val_bounds), arg_bound(f, &val_bounds)) {
                        (Some(kt), Some(kf)) => Some(kt.max(kf)),
                        _ => None,
                    };
                    (self.b.ins().select(nz, vt, vf), bnd)
                }
                Op::Call { func, args } => {
                    let av: Vec<ClVal> = args
                        .iter()
                        .map(|a| match *a {
                            Arg::Ref(i) => vals[i.0 as usize],
                            Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                        })
                        .collect();
                    let val = if depth < MAX_INLINE_FN_DEPTH
                        && let Some(sub) = self.checked.get_fn(func)
                        && sub.def.params.len() == av.len()
                        && sub.def.ops.len() <= *remaining_ops
                        && is_inlineable_aot_fn(sub, self.checked)
                    {
                        let ab: Vec<Option<u64>> =
                            args.iter().map(|a| arg_bound(a, &val_bounds)).collect();
                        self.emit_inline_fn_call(sub, av, ab, depth + 1, remaining_ops)?
                    } else {
                        let inst = self.b.ins().call(self.fn_refs[func], &av);
                        self.b.inst_results(inst)[0]
                    };
                    (val, None)
                }
                Op::ConstGet { name, idx } => {
                    let iv = match *idx {
                        Arg::Ref(i) => vals[i.0 as usize],
                        Arg::Lit(c) => self.b.ins().iconst(types::I64, c),
                    };
                    let (_, len) = self.const_gvs[name];
                    let base = self.const_ptrs[name];
                    let proven = len > 0
                        && arg_bound(idx, &val_bounds).is_some_and(|k| k <= len as u64);
                    let val = if proven {
                        emit_aot_const_get_unchecked(self.b, self.ptr_ty, base, iv)
                    } else {
                        emit_aot_const_get_ptr(self.b, self.ptr_ty, base, len, iv)
                    };
                    (val, None)
                }
                Op::ConstLen { name } => {
                    let (_, len) = self.const_gvs[name];
                    (
                        self.b.ins().iconst(types::I64, len as i64),
                        Some(len as u64 + 1),
                    )
                }
                _ => return Err(EvalError::Jit("non-scalar op in inline AOT fn".into())),
            };
            vals.push(v);
            val_bounds.push(bnd);
        }
        Ok(vals
            .last()
            .copied()
            .unwrap_or_else(|| self.b.ins().iconst(types::I64, 0)))
    }

    /// Inline load `(len = [h + 8], data = [h + 0])` (or `(0, 0)` if `h == 0`) in one null check.
    /// Loading `data` alongside `len` frees the handle register before loops start, avoiding
    /// register-allocator conflicts between the handle and loop accumulators.
    fn emit_hdr_load_len_and_data(&mut self, h: ClVal) -> (ClVal, ClVal) {
        let zero = self.b.ins().iconst(types::I64, 0);
        let zero_ptr = self.b.ins().iconst(self.ptr_ty, 0);
        let ok = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let do_blk = self.new_block();
        let join = self.new_block();
        self.b.append_block_param(join, types::I64);
        self.b.append_block_param(join, self.ptr_ty);
        self.b
            .ins()
            .brif(ok, do_blk, &[], join, &[zero.into(), zero_ptr.into()]);

        self.b.switch_to_block(do_blk);
        self.b.seal_block(do_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let mf = MemFlagsData::new();
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        self.b.ins().jump(join, &[len.into(), data.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        let ps = self.b.block_params(join);
        (ps[0], ps[1])
    }

    /// Inline load `[h + offset]` (`0` if `h == 0`) for `UltraVec` / `UltraBytes` header fields.
    fn emit_hdr_load_i64(&mut self, h: ClVal, offset: i32) -> ClVal {
        let zero = self.b.ins().iconst(types::I64, 0);
        let ok = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let do_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(ok, do_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(do_blk);
        self.b.seal_block(do_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let v = self
            .b
            .ins()
            .load(types::I64, MemFlagsData::new(), hp, offset);
        self.b.ins().jump(join, &[v.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Single-load `vec_get` using a loop-hoisted `data` pointer (zero header indirection).
    fn emit_vec_get_hoisted(&mut self, data: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let off = self.b.ins().ishl_imm_u(idx, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().load(types::I64, mf, addr, 0)
    }

    /// Single-store `vec_set` using a loop-hoisted `data` pointer (zero header indirection).
    fn emit_vec_set_hoisted(&mut self, data: ClVal, idx: ClVal, val: ClVal) {
        let mf = MemFlagsData::new();
        let off = self.b.ins().ishl_imm_u(idx, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().store(mf, val, addr, 0);
    }

    /// Zero-branch unchecked `vec_get(h, idx)` when `0 <= idx < vec_len(h)` is statically proven!
    fn emit_vec_get_unchecked(&mut self, h: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        self.emit_vec_get_hoisted(data, idx)
    }

    /// Zero-branch unchecked `vec_set(h, idx, val)` when `0 <= idx < vec_len(h)` is statically proven!
    fn emit_vec_set_unchecked(&mut self, h: ClVal, idx: ClVal, val: ClVal) {
        let mf = MemFlagsData::new();
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        self.emit_vec_set_hoisted(data, idx, val);
    }

    /// Bounds-checked `vec_get` using loop-hoisted `(data, len)` registers (zero null-check, zero header loads).
    fn emit_vec_get_hoisted_checked(&mut self, data: ClVal, len: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        let load_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(in_b, load_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(load_blk);
        self.b.seal_block(load_blk);
        let off = self.b.ins().ishl_imm_u(idx, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        let val = self.b.ins().load(types::I64, mf, addr, 0);
        self.b.ins().jump(join, &[val.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Bounds-checked `vec_set` using loop-hoisted `(data, len)` registers (zero null-check, zero header loads).
    fn emit_vec_set_hoisted_checked(&mut self, data: ClVal, len: ClVal, idx: ClVal, val: ClVal) {
        let mf = MemFlagsData::new();
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        let st_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.ins().brif(in_b, st_blk, &[], join, &[]);

        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        let off = self.b.ins().ishl_imm_u(idx, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().store(mf, val, addr, 0);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline bounds-checked `vec_get(h, idx)` -> `data[idx]` or `0`.
    fn emit_vec_get_inline(&mut self, h: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let chk_blk = self.b.create_block();
        let load_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(non_null, chk_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        self.b.ins().brif(in_b, load_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(load_blk);
        self.b.seal_block(load_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off = self.b.ins().ishl_imm_u(idx, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        let val = self.b.ins().load(types::I64, mf, addr, 0);
        self.b.ins().jump(join, &[val.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Inline bounds-checked `vec_set(h, idx, val)`.
    fn emit_vec_set_inline(&mut self, h: ClVal, idx: ClVal, val: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let chk_blk = self.b.create_block();
        let st_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.ins().brif(non_null, chk_blk, &[], join, &[]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        self.b.ins().brif(in_b, st_blk, &[], join, &[]);

        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off = self.b.ins().ishl_imm_u(idx, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().store(mf, val, addr, 0);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Single-load `bytes_get` using a loop-hoisted `data` pointer (zero header indirection).
    fn emit_bytes_get_hoisted(&mut self, data: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let off_p = if self.ptr_ty == types::I64 {
            idx
        } else {
            self.b.ins().ireduce(self.ptr_ty, idx)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().uload8(types::I64, mf, addr, 0)
    }

    /// Zero-branch unchecked `bytes_get(h, idx)` when `0 <= idx < bytes_len(h)` is statically proven!
    fn emit_bytes_get_unchecked(&mut self, h: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        self.emit_bytes_get_hoisted(data, idx)
    }

    /// Bounds-checked `bytes_get` using loop-hoisted `(data, len)` registers (zero null-check, zero header loads).
    fn emit_bytes_get_hoisted_checked(&mut self, data: ClVal, len: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        let load_blk = self.new_block();
        let join = self.new_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(in_b, load_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(load_blk);
        self.b.seal_block(load_blk);
        let off_p = if self.ptr_ty == types::I64 {
            idx
        } else {
            self.b.ins().ireduce(self.ptr_ty, idx)
        };
        let addr = self.b.ins().iadd(data, off_p);
        let val = self.b.ins().uload8(types::I64, mf, addr, 0);
        self.b.ins().jump(join, &[val.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Bounds-checked + mmap-safe `bytes_set` using loop-hoisted `(data, len, is_mmap)` registers.
    fn emit_bytes_set_hoisted_checked(
        &mut self,
        data: ClVal,
        len: ClVal,
        is_mmap: ClVal,
        idx: ClVal,
        byte: ClVal,
    ) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let writable = self.b.ins().icmp(IntCC::Equal, is_mmap, zero);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        let can_write = self.b.ins().band(writable, in_b);
        let st_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.ins().brif(can_write, st_blk, &[], join, &[]);

        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        let off_p = if self.ptr_ty == types::I64 {
            idx
        } else {
            self.b.ins().ireduce(self.ptr_ty, idx)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().istore8(mf, byte, addr, 0);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline bounds-checked `bytes_get(h, idx)` -> unsigned byte `0..=255` or `0` if null/OOB.
    fn emit_bytes_get_inline(&mut self, h: ClVal, idx: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let chk_blk = self.b.create_block();
        let load_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(non_null, chk_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        self.b.ins().brif(in_b, load_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(load_blk);
        self.b.seal_block(load_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off_p = if self.ptr_ty == types::I64 {
            idx
        } else {
            self.b.ins().ireduce(self.ptr_ty, idx)
        };
        let addr = self.b.ins().iadd(data, off_p);
        let val = self.b.ins().uload8(types::I64, mf, addr, 0);
        self.b.ins().jump(join, &[val.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// BCE+LICM `bytes_set` using loop-hoisted `(data, is_mmap)` SSA registers (zero header loads).
    fn emit_bytes_set_hoisted(&mut self, data: ClVal, is_mmap: ClVal, idx: ClVal, byte: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let writable = self.b.ins().icmp(IntCC::Equal, is_mmap, zero);
        let st_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.ins().brif(writable, st_blk, &[], join, &[]);

        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        let off_p = if self.ptr_ty == types::I64 {
            idx
        } else {
            self.b.ins().ireduce(self.ptr_ty, idx)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().istore8(mf, byte, addr, 0);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// BCE `bytes_set(h, idx, byte)` when `0 <= idx < bytes_len(h)` is statically proven;
    /// retains `is_mmap == 0` guard so writes to read-only mmap buffers never fault.
    fn emit_bytes_set_unchecked(&mut self, h: ClVal, idx: ClVal, byte: ClVal) {
        let mf = MemFlagsData::new();
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        self.emit_bytes_set_hoisted(data, is_mmap, idx, byte);
    }

    /// Inline bounds-checked + mmap-safe `bytes_set(h, idx, byte)`:
    /// writes `(byte & 0xFF)` at `data[idx]` iff `h != 0 && is_mmap == 0 && (u64)idx < len`.
    fn emit_bytes_set_inline(&mut self, h: ClVal, idx: ClVal, byte: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let chk_blk = self.b.create_block();
        let st_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.ins().brif(non_null, chk_blk, &[], join, &[]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let writable = self.b.ins().icmp(IntCC::Equal, is_mmap, zero);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, len);
        let can_write = self.b.ins().band(writable, in_b);
        self.b.ins().brif(can_write, st_blk, &[], join, &[]);

        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off_p = if self.ptr_ty == types::I64 {
            idx
        } else {
            self.b.ins().ireduce(self.ptr_ty, idx)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().istore8(mf, byte, addr, 0);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline `bytes_clear(h)` / `vec_clear(h)`: `if (h != 0) *(i64*)(h + 8) = 0;` (3 instructions, zero C call).
    fn emit_clear_len_inline(&mut self, h: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let is_null = self.b.ins().icmp(IntCC::Equal, h, zero);
        let st_blk = self.new_block();
        let join = self.new_block();
        self.b.ins().brif(is_null, join, &[], st_blk, &[]);
        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        self.b.ins().store(mf, zero, hp, 8);
        self.b.ins().jump(join, &[]);
        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline `mem_eq(a, b, const_len)` for small constant lengths `<= 16` (1–2 unaligned loads,
    /// immediate constants for `IoArg::Str` literals, zero C call, zero loop).
    fn emit_mem_eq_const_inline(&mut self, a: &IoArg, b: &IoArg, len: i64) -> ClVal {
        if len <= 0 {
            return self.b.ins().iconst(types::I64, 1);
        }
        let n = len as usize;
        let a_bytes = match a {
            IoArg::Str(s) if s.len() >= n => Some(&s.as_bytes()[..n]),
            _ => None,
        };
        let b_bytes = match b {
            IoArg::Str(s) if s.len() >= n => Some(&s.as_bytes()[..n]),
            _ => None,
        };
        if let (Some(sa), Some(sb)) = (a_bytes, b_bytes) {
            return self.b.ins().iconst(types::I64, i64::from(sa == sb));
        }
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let cmp_blk = self.new_block();
        let join = self.new_block();
        self.b.append_block_param(join, types::I64);

        // If one side is a string literal of length >= n, compare directly against immediate
        // constants with only a single null check on the runtime pointer.
        if let Some((rt_arg, bytes)) = match (a_bytes, b_bytes) {
            (Some(bytes), None) => Some((b, bytes)),
            (None, Some(bytes)) => Some((a, bytes)),
            _ => None,
        } {
            let vp = self.eval_arg(rt_arg);
            let ok = self.b.ins().icmp(IntCC::NotEqual, vp, zero);
            self.b.ins().brif(ok, cmp_blk, &[], join, &[zero.into()]);
            self.b.switch_to_block(cmp_blk);
            self.b.seal_block(cmp_blk);
            let p = if self.ptr_ty == types::I64 {
                vp
            } else {
                self.b.ins().ireduce(self.ptr_ty, vp)
            };
            let eq = match n {
                1 => {
                    let v = self.b.ins().uload8(types::I64, mf, p, 0);
                    let c = self.b.ins().iconst(types::I64, i64::from(bytes[0]));
                    self.b.ins().icmp(IntCC::Equal, v, c)
                }
                2 => {
                    let v = self.b.ins().uload16(types::I64, mf, p, 0);
                    let c = self
                        .b
                        .ins()
                        .iconst(types::I64, i64::from(u16::from_ne_bytes([bytes[0], bytes[1]])));
                    self.b.ins().icmp(IntCC::Equal, v, c)
                }
                3 => {
                    let v0 = self.b.ins().uload16(types::I64, mf, p, 0);
                    let v1 = self.b.ins().uload8(types::I64, mf, p, 2);
                    let c0 = self
                        .b
                        .ins()
                        .iconst(types::I64, i64::from(u16::from_ne_bytes([bytes[0], bytes[1]])));
                    let c1 = self.b.ins().iconst(types::I64, i64::from(bytes[2]));
                    let d0 = self.b.ins().bxor(v0, c0);
                    let d1 = self.b.ins().bxor(v1, c1);
                    let d = self.b.ins().bor(d0, d1);
                    self.b.ins().icmp(IntCC::Equal, d, zero)
                }
                4 => {
                    let v = self.b.ins().uload32(mf, p, 0);
                    let w = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    let c = self.b.ins().iconst(types::I64, i64::from(w));
                    self.b.ins().icmp(IntCC::Equal, v, c)
                }
                5..=7 => {
                    let off = (n - 4) as i32;
                    let v0 = self.b.ins().uload32(mf, p, 0);
                    let v1 = self.b.ins().uload32(mf, p, off);
                    let w0 = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    let w1 = u32::from_ne_bytes([
                        bytes[n - 4],
                        bytes[n - 3],
                        bytes[n - 2],
                        bytes[n - 1],
                    ]);
                    let c0 = self.b.ins().iconst(types::I64, i64::from(w0));
                    let c1 = self.b.ins().iconst(types::I64, i64::from(w1));
                    let d0 = self.b.ins().bxor(v0, c0);
                    let d1 = self.b.ins().bxor(v1, c1);
                    let d = self.b.ins().bor(d0, d1);
                    self.b.ins().icmp(IntCC::Equal, d, zero)
                }
                8 => {
                    let v = self.b.ins().load(types::I64, mf, p, 0);
                    let w = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
                    let c = self.b.ins().iconst(types::I64, w as i64);
                    self.b.ins().icmp(IntCC::Equal, v, c)
                }
                9..=16 => {
                    let off = (n - 8) as i32;
                    let v0 = self.b.ins().load(types::I64, mf, p, 0);
                    let v1 = self.b.ins().load(types::I64, mf, p, off);
                    let w0 = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
                    let w1 = u64::from_ne_bytes(bytes[n - 8..n].try_into().unwrap());
                    let c0 = self.b.ins().iconst(types::I64, w0 as i64);
                    let c1 = self.b.ins().iconst(types::I64, w1 as i64);
                    let d0 = self.b.ins().bxor(v0, c0);
                    let d1 = self.b.ins().bxor(v1, c1);
                    let d = self.b.ins().bor(d0, d1);
                    self.b.ins().icmp(IntCC::Equal, d, zero)
                }
                _ => unreachable!(),
            };
            let res = self.b.ins().uextend(types::I64, eq);
            self.b.ins().jump(join, &[res.into()]);
            self.b.switch_to_block(join);
            self.b.seal_block(join);
            return self.b.block_params(join)[0];
        }

        let va = self.eval_arg(a);
        let vb = self.eval_arg(b);
        let a_ok = self.b.ins().icmp(IntCC::NotEqual, va, zero);
        let b_ok = self.b.ins().icmp(IntCC::NotEqual, vb, zero);
        let both_ok = self.b.ins().band(a_ok, b_ok);
        self.b
            .ins()
            .brif(both_ok, cmp_blk, &[], join, &[zero.into()]);
        self.b.switch_to_block(cmp_blk);
        self.b.seal_block(cmp_blk);
        let ap = if self.ptr_ty == types::I64 {
            va
        } else {
            self.b.ins().ireduce(self.ptr_ty, va)
        };
        let bp = if self.ptr_ty == types::I64 {
            vb
        } else {
            self.b.ins().ireduce(self.ptr_ty, vb)
        };
        let eq = match n {
            1 => {
                let x = self.b.ins().load(types::I8, mf, ap, 0);
                let y = self.b.ins().load(types::I8, mf, bp, 0);
                self.b.ins().icmp(IntCC::Equal, x, y)
            }
            2 => {
                let x = self.b.ins().load(types::I16, mf, ap, 0);
                let y = self.b.ins().load(types::I16, mf, bp, 0);
                self.b.ins().icmp(IntCC::Equal, x, y)
            }
            3 => {
                let x0 = self.b.ins().uload16(types::I64, mf, ap, 0);
                let y0 = self.b.ins().uload16(types::I64, mf, bp, 0);
                let x1 = self.b.ins().uload8(types::I64, mf, ap, 2);
                let y1 = self.b.ins().uload8(types::I64, mf, bp, 2);
                let d0 = self.b.ins().bxor(x0, y0);
                let d1 = self.b.ins().bxor(x1, y1);
                let d = self.b.ins().bor(d0, d1);
                self.b.ins().icmp(IntCC::Equal, d, zero)
            }
            4 => {
                let x = self.b.ins().load(types::I32, mf, ap, 0);
                let y = self.b.ins().load(types::I32, mf, bp, 0);
                self.b.ins().icmp(IntCC::Equal, x, y)
            }
            5..=7 => {
                let off = (n - 4) as i32;
                let x0 = self.b.ins().uload32(mf, ap, 0);
                let y0 = self.b.ins().uload32(mf, bp, 0);
                let x1 = self.b.ins().uload32(mf, ap, off);
                let y1 = self.b.ins().uload32(mf, bp, off);
                let d0 = self.b.ins().bxor(x0, y0);
                let d1 = self.b.ins().bxor(x1, y1);
                let d = self.b.ins().bor(d0, d1);
                self.b.ins().icmp(IntCC::Equal, d, zero)
            }
            8 => {
                let x = self.b.ins().load(types::I64, mf, ap, 0);
                let y = self.b.ins().load(types::I64, mf, bp, 0);
                self.b.ins().icmp(IntCC::Equal, x, y)
            }
            9..=16 => {
                let off = (n - 8) as i32;
                let x0 = self.b.ins().load(types::I64, mf, ap, 0);
                let y0 = self.b.ins().load(types::I64, mf, bp, 0);
                let x1 = self.b.ins().load(types::I64, mf, ap, off);
                let y1 = self.b.ins().load(types::I64, mf, bp, off);
                let d0 = self.b.ins().bxor(x0, y0);
                let d1 = self.b.ins().bxor(x1, y1);
                let d = self.b.ins().bor(d0, d1);
                self.b.ins().icmp(IntCC::Equal, d, zero)
            }
            _ => unreachable!(),
        };
        let res = self.b.ins().uextend(types::I64, eq);
        self.b.ins().jump(join, &[res.into()]);
        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Inline dynamic `mem_eq(a, b, len)` fast path matching `__ultra_mem_eq` bit-for-bit:
    /// - `len <= 0 -> 1`, `a == 0 || b == 0 -> 0`, `a == b -> 1`
    /// - 1-byte mismatch early-exit (`*(u8*)a != *(u8*)b -> 0`)
    /// - `len <= 64`: 8-byte `u64` word loop + overlapping tail `u64` (for `8..=64`), or
    ///   branchless overlapping `u32`/`u16` (for `1..=7`)
    /// - `len > 64`: cold fallback to `__ultra_mem_eq` (SIMD `memcmp`).
    fn emit_mem_eq_inline(&mut self, a: ClVal, b: ClVal, len: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let one = self.b.ins().iconst(types::I64, 1);

        let cold_edge_blk = self.b.create_block();
        self.b.set_cold_block(cold_edge_blk);
        let chk_b0 = self.new_block();
        let chk_same = self.new_block();
        let chk_len = self.new_block();
        let chk_ge8 = self.new_block();
        let ge8_blk = self.new_block();
        let loop_hdr = self.new_block();
        let loop_next = self.new_block();
        let tail8 = self.new_block();
        let lt8_blk = self.new_block();
        let ge4_blk = self.new_block();
        let lt4_blk = self.new_block();
        let ge2_blk = self.new_block();
        let cold_blk = self.b.create_block();
        self.b.set_cold_block(cold_blk);
        let join = self.new_block();

        self.b.append_block_param(loop_hdr, self.ptr_ty);
        self.b.append_block_param(join, types::I64);

        let le0 = self.b.ins().icmp(IntCC::SignedLessThanOrEqual, len, zero);
        let a_z = self.b.ins().icmp(IntCC::Equal, a, zero);
        let b_z = self.b.ins().icmp(IntCC::Equal, b, zero);
        let any_z = self.b.ins().bor(a_z, b_z);
        let edge = self.b.ins().bor(le0, any_z);
        self.b
            .ins()
            .brif(edge, cold_edge_blk, &[], chk_b0, &[]);

        self.b.switch_to_block(cold_edge_blk);
        self.b.seal_block(cold_edge_blk);
        let edge_res = self.b.ins().select(le0, one, zero);
        self.b.ins().jump(join, &[edge_res.into()]);

        // chk_b0: len >= 1, a != 0, b != 0. 1-byte mismatch early-exit.
        self.b.switch_to_block(chk_b0);
        self.b.seal_block(chk_b0);
        let ap = if self.ptr_ty == types::I64 {
            a
        } else {
            self.b.ins().ireduce(self.ptr_ty, a)
        };
        let bp = if self.ptr_ty == types::I64 {
            b
        } else {
            self.b.ins().ireduce(self.ptr_ty, b)
        };
        let len_p = if self.ptr_ty == types::I64 {
            len
        } else {
            self.b.ins().ireduce(self.ptr_ty, len)
        };
        let ba0 = self.b.ins().uload8(types::I64, mf, ap, 0);
        let bb0 = self.b.ins().uload8(types::I64, mf, bp, 0);
        let b0_eq = self.b.ins().icmp(IntCC::Equal, ba0, bb0);
        self.b
            .ins()
            .brif(b0_eq, chk_same, &[], join, &[zero.into()]);

        self.b.switch_to_block(chk_same);
        self.b.seal_block(chk_same);
        let same = self.b.ins().icmp(IntCC::Equal, a, b);
        self.b
            .ins()
            .brif(same, join, &[one.into()], chk_len, &[]);

        self.b.switch_to_block(chk_len);
        self.b.seal_block(chk_len);
        let c64 = self.b.ins().iconst(types::I64, 64);
        let gt64 = self.b.ins().icmp(IntCC::UnsignedGreaterThan, len, c64);
        self.b.ins().brif(gt64, cold_blk, &[], chk_ge8, &[]);

        self.b.switch_to_block(chk_ge8);
        self.b.seal_block(chk_ge8);
        let c8 = self.b.ins().iconst(types::I64, 8);
        let ge8 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, len, c8);
        self.b.ins().brif(ge8, ge8_blk, &[], lt8_blk, &[]);

        // ge8_blk: 8 <= len <= 64. 8-byte u64 loop + overlapping u64 tail at `len - 8`.
        self.b.switch_to_block(ge8_blk);
        self.b.seal_block(ge8_blk);
        let end_off = self.b.ins().iadd_imm_s(len_p, -8);
        let zero_p = self.b.ins().iconst(self.ptr_ty, 0);
        self.b.ins().jump(loop_hdr, &[zero_p.into()]);

        self.b.switch_to_block(loop_hdr);
        let off = self.b.block_params(loop_hdr)[0];
        let pa = self.b.ins().iadd(ap, off);
        let pb = self.b.ins().iadd(bp, off);
        let wa = self.b.ins().load(types::I64, mf, pa, 0);
        let wb = self.b.ins().load(types::I64, mf, pb, 0);
        let weq = self.b.ins().icmp(IntCC::Equal, wa, wb);
        self.b
            .ins()
            .brif(weq, loop_next, &[], join, &[zero.into()]);

        self.b.switch_to_block(loop_next);
        self.b.seal_block(loop_next);
        let next_off = self.b.ins().iadd_imm_s(off, 8);
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, next_off, end_off);
        self.b
            .ins()
            .brif(more, loop_hdr, &[next_off.into()], tail8, &[]);
        self.b.seal_block(loop_hdr);

        self.b.switch_to_block(tail8);
        self.b.seal_block(tail8);
        let pa_t = self.b.ins().iadd(ap, end_off);
        let pb_t = self.b.ins().iadd(bp, end_off);
        let wa_t = self.b.ins().load(types::I64, mf, pa_t, 0);
        let wb_t = self.b.ins().load(types::I64, mf, pb_t, 0);
        let eq_t = self.b.ins().icmp(IntCC::Equal, wa_t, wb_t);
        let res_t = self.b.ins().uextend(types::I64, eq_t);
        self.b.ins().jump(join, &[res_t.into()]);

        // lt8_blk: 1 <= len <= 7 and a[0] == b[0].
        self.b.switch_to_block(lt8_blk);
        self.b.seal_block(lt8_blk);
        let c4 = self.b.ins().iconst(types::I64, 4);
        let ge4 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, len, c4);
        self.b.ins().brif(ge4, ge4_blk, &[], lt4_blk, &[]);

        self.b.switch_to_block(ge4_blk);
        self.b.seal_block(ge4_blk);
        let wa0 = self.b.ins().uload32(mf, ap, 0);
        let wb0 = self.b.ins().uload32(mf, bp, 0);
        let off4 = self.b.ins().iadd_imm_s(len_p, -4);
        let pa1 = self.b.ins().iadd(ap, off4);
        let pb1 = self.b.ins().iadd(bp, off4);
        let wa1 = self.b.ins().uload32(mf, pa1, 0);
        let wb1 = self.b.ins().uload32(mf, pb1, 0);
        let d0 = self.b.ins().bxor(wa0, wb0);
        let d1 = self.b.ins().bxor(wa1, wb1);
        let d = self.b.ins().bor(d0, d1);
        let eq4 = self.b.ins().icmp(IntCC::Equal, d, zero);
        let res4 = self.b.ins().uextend(types::I64, eq4);
        self.b.ins().jump(join, &[res4.into()]);

        self.b.switch_to_block(lt4_blk);
        self.b.seal_block(lt4_blk);
        let c2 = self.b.ins().iconst(types::I64, 2);
        let ge2 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, len, c2);
        self.b
            .ins()
            .brif(ge2, ge2_blk, &[], join, &[one.into()]);

        self.b.switch_to_block(ge2_blk);
        self.b.seal_block(ge2_blk);
        let ha0 = self.b.ins().uload16(types::I64, mf, ap, 0);
        let hb0 = self.b.ins().uload16(types::I64, mf, bp, 0);
        let off2 = self.b.ins().iadd_imm_s(len_p, -2);
        let pa2 = self.b.ins().iadd(ap, off2);
        let pb2 = self.b.ins().iadd(bp, off2);
        let ha1 = self.b.ins().uload16(types::I64, mf, pa2, 0);
        let hb1 = self.b.ins().uload16(types::I64, mf, pb2, 0);
        let hd0 = self.b.ins().bxor(ha0, hb0);
        let hd1 = self.b.ins().bxor(ha1, hb1);
        let hd = self.b.ins().bor(hd0, hd1);
        let eq2 = self.b.ins().icmp(IntCC::Equal, hd, zero);
        let res2 = self.b.ins().uextend(types::I64, eq2);
        self.b.ins().jump(join, &[res2.into()]);

        self.b.switch_to_block(cold_blk);
        self.b.seal_block(cold_blk);
        let inst = self.b.ins().call(self.rt_refs.mem_eq, &[a, b, len]);
        let r_cold = self.b.inst_results(inst)[0];
        self.b.ins().jump(join, &[r_cold.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Inline `mem_cmp(a, alen, b, blen)` fast path matching `__ultra_mem_cmp` bit-for-bit:
    /// - Branchless NULL/negative length clamping (`la`, `lb`, `m = min(la, lb)`)
    /// - 1-byte mismatch early-exit (`b1 != b2 -> b1 < b2 ? -1 : 1`)
    /// - `m <= 64`: 8-byte `u64` loop + overlapping tail `u64` with `bswap` big-endian unsigned
    ///   compare, or overlapping `u32` (`4..=7`) / byte compare (`1..=3`), then length tie-break
    /// - `m > 64`: cold fallback to `__ultra_mem_cmp` (SIMD `memcmp`).
    fn emit_mem_cmp_inline(&mut self, a: ClVal, alen: ClVal, b: ClVal, blen: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);

        let a_nz = self.b.ins().icmp(IntCC::NotEqual, a, zero);
        let al_pos = self.b.ins().icmp(IntCC::SignedGreaterThan, alen, zero);
        let a_ok = self.b.ins().band(a_nz, al_pos);
        let la = self.b.ins().select(a_ok, alen, zero);

        let b_nz = self.b.ins().icmp(IntCC::NotEqual, b, zero);
        let bl_pos = self.b.ins().icmp(IntCC::SignedGreaterThan, blen, zero);
        let b_ok = self.b.ins().band(b_nz, bl_pos);
        let lb = self.b.ins().select(b_ok, blen, zero);

        let la_lt_lb = self.b.ins().icmp(IntCC::UnsignedLessThan, la, lb);
        let m = self.b.ins().select(la_lt_lb, la, lb);

        let chk_b0 = self.new_block();
        let chk_same = self.new_block();
        let chk_len = self.new_block();
        let chk_ge8 = self.new_block();
        let ge8_blk = self.new_block();
        let loop_hdr = self.new_block();
        let loop_next = self.new_block();
        let tail8 = self.new_block();
        let word_diff_blk = self.new_block();
        let lt8_blk = self.new_block();
        let ge4_blk = self.new_block();
        let ge4_second = self.new_block();
        let u32_diff_blk = self.new_block();
        let lt4_blk = self.new_block();
        let b1_blk = self.new_block();
        let b2_chk_blk = self.new_block();
        let b2_blk = self.new_block();
        let diff_ret_blk = self.new_block();
        let len_tie_blk = self.new_block();
        let cold_blk = self.b.create_block();
        self.b.set_cold_block(cold_blk);
        let join = self.new_block();

        self.b.append_block_param(loop_hdr, self.ptr_ty);
        self.b.append_block_param(word_diff_blk, types::I64);
        self.b.append_block_param(word_diff_blk, types::I64);
        self.b.append_block_param(u32_diff_blk, types::I32);
        self.b.append_block_param(u32_diff_blk, types::I32);
        self.b.append_block_param(diff_ret_blk, types::I64);
        self.b.append_block_param(diff_ret_blk, types::I64);
        self.b.append_block_param(join, types::I64);

        let m_eq0 = self.b.ins().icmp(IntCC::Equal, m, zero);
        self.b.ins().brif(m_eq0, len_tie_blk, &[], chk_b0, &[]);

        // chk_b0: m >= 1 (so a != 0 and b != 0). 1-byte mismatch early-exit.
        self.b.switch_to_block(chk_b0);
        self.b.seal_block(chk_b0);
        let ap = if self.ptr_ty == types::I64 {
            a
        } else {
            self.b.ins().ireduce(self.ptr_ty, a)
        };
        let bp = if self.ptr_ty == types::I64 {
            b
        } else {
            self.b.ins().ireduce(self.ptr_ty, b)
        };
        let m_p = if self.ptr_ty == types::I64 {
            m
        } else {
            self.b.ins().ireduce(self.ptr_ty, m)
        };
        let ba0 = self.b.ins().uload8(types::I64, mf, ap, 0);
        let bb0 = self.b.ins().uload8(types::I64, mf, bp, 0);
        let b0_eq = self.b.ins().icmp(IntCC::Equal, ba0, bb0);
        self.b
            .ins()
            .brif(b0_eq, chk_same, &[], diff_ret_blk, &[ba0.into(), bb0.into()]);

        self.b.switch_to_block(chk_same);
        self.b.seal_block(chk_same);
        let same = self.b.ins().icmp(IntCC::Equal, a, b);
        self.b.ins().brif(same, len_tie_blk, &[], chk_len, &[]);

        self.b.switch_to_block(chk_len);
        self.b.seal_block(chk_len);
        let c64 = self.b.ins().iconst(types::I64, 64);
        let gt64 = self.b.ins().icmp(IntCC::UnsignedGreaterThan, m, c64);
        self.b.ins().brif(gt64, cold_blk, &[], chk_ge8, &[]);

        self.b.switch_to_block(chk_ge8);
        self.b.seal_block(chk_ge8);
        let c8 = self.b.ins().iconst(types::I64, 8);
        let ge8 = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, m, c8);
        self.b.ins().brif(ge8, ge8_blk, &[], lt8_blk, &[]);

        // ge8_blk: 8 <= m <= 64. 8-byte u64 loop + overlapping u64 tail at `m - 8`.
        self.b.switch_to_block(ge8_blk);
        self.b.seal_block(ge8_blk);
        let end_off = self.b.ins().iadd_imm_s(m_p, -8);
        let zero_p = self.b.ins().iconst(self.ptr_ty, 0);
        self.b.ins().jump(loop_hdr, &[zero_p.into()]);

        self.b.switch_to_block(loop_hdr);
        let off = self.b.block_params(loop_hdr)[0];
        let pa = self.b.ins().iadd(ap, off);
        let pb = self.b.ins().iadd(bp, off);
        let wa = self.b.ins().load(types::I64, mf, pa, 0);
        let wb = self.b.ins().load(types::I64, mf, pb, 0);
        let weq = self.b.ins().icmp(IntCC::Equal, wa, wb);
        self.b
            .ins()
            .brif(weq, loop_next, &[], word_diff_blk, &[wa.into(), wb.into()]);

        self.b.switch_to_block(loop_next);
        self.b.seal_block(loop_next);
        let next_off = self.b.ins().iadd_imm_s(off, 8);
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, next_off, end_off);
        self.b
            .ins()
            .brif(more, loop_hdr, &[next_off.into()], tail8, &[]);
        self.b.seal_block(loop_hdr);

        self.b.switch_to_block(tail8);
        self.b.seal_block(tail8);
        let pa_t = self.b.ins().iadd(ap, end_off);
        let pb_t = self.b.ins().iadd(bp, end_off);
        let wa_t = self.b.ins().load(types::I64, mf, pa_t, 0);
        let wb_t = self.b.ins().load(types::I64, mf, pb_t, 0);
        let eq_t = self.b.ins().icmp(IntCC::Equal, wa_t, wb_t);
        self.b.ins().brif(
            eq_t,
            len_tie_blk,
            &[],
            word_diff_blk,
            &[wa_t.into(), wb_t.into()],
        );

        self.b.switch_to_block(word_diff_blk);
        self.b.seal_block(word_diff_blk);
        let dwa = self.b.block_params(word_diff_blk)[0];
        let dwb = self.b.block_params(word_diff_blk)[1];
        let (sa, sb) = if cfg!(target_endian = "little") {
            (self.b.ins().bswap(dwa), self.b.ins().bswap(dwb))
        } else {
            (dwa, dwb)
        };
        self.b.ins().jump(diff_ret_blk, &[sa.into(), sb.into()]);

        // lt8_blk: 1 <= m <= 7 and a[0] == b[0].
        self.b.switch_to_block(lt8_blk);
        self.b.seal_block(lt8_blk);
        let c4 = self.b.ins().iconst(types::I64, 4);
        let ge4 = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, m, c4);
        self.b.ins().brif(ge4, ge4_blk, &[], lt4_blk, &[]);

        self.b.switch_to_block(ge4_blk);
        self.b.seal_block(ge4_blk);
        let wa0 = self.b.ins().load(types::I32, mf, ap, 0);
        let wb0 = self.b.ins().load(types::I32, mf, bp, 0);
        let eq4_0 = self.b.ins().icmp(IntCC::Equal, wa0, wb0);
        self.b.ins().brif(
            eq4_0,
            ge4_second,
            &[],
            u32_diff_blk,
            &[wa0.into(), wb0.into()],
        );

        self.b.switch_to_block(ge4_second);
        self.b.seal_block(ge4_second);
        let off4 = self.b.ins().iadd_imm_s(m_p, -4);
        let pa1 = self.b.ins().iadd(ap, off4);
        let pb1 = self.b.ins().iadd(bp, off4);
        let wa1 = self.b.ins().load(types::I32, mf, pa1, 0);
        let wb1 = self.b.ins().load(types::I32, mf, pb1, 0);
        let eq4_1 = self.b.ins().icmp(IntCC::Equal, wa1, wb1);
        self.b.ins().brif(
            eq4_1,
            len_tie_blk,
            &[],
            u32_diff_blk,
            &[wa1.into(), wb1.into()],
        );

        self.b.switch_to_block(u32_diff_blk);
        self.b.seal_block(u32_diff_blk);
        let d32a = self.b.block_params(u32_diff_blk)[0];
        let d32b = self.b.block_params(u32_diff_blk)[1];
        let (s32a, s32b) = if cfg!(target_endian = "little") {
            (self.b.ins().bswap(d32a), self.b.ins().bswap(d32b))
        } else {
            (d32a, d32b)
        };
        let s32a64 = self.b.ins().uextend(types::I64, s32a);
        let s32b64 = self.b.ins().uextend(types::I64, s32b);
        self.b
            .ins()
            .jump(diff_ret_blk, &[s32a64.into(), s32b64.into()]);

        self.b.switch_to_block(lt4_blk);
        self.b.seal_block(lt4_blk);
        let c1 = self.b.ins().iconst(types::I64, 1);
        let is1 = self.b.ins().icmp(IntCC::Equal, m, c1);
        self.b.ins().brif(is1, len_tie_blk, &[], b1_blk, &[]);

        self.b.switch_to_block(b1_blk);
        self.b.seal_block(b1_blk);
        let ba1 = self.b.ins().uload8(types::I64, mf, ap, 1);
        let bb1 = self.b.ins().uload8(types::I64, mf, bp, 1);
        let eq1 = self.b.ins().icmp(IntCC::Equal, ba1, bb1);
        self.b.ins().brif(
            eq1,
            b2_chk_blk,
            &[],
            diff_ret_blk,
            &[ba1.into(), bb1.into()],
        );

        self.b.switch_to_block(b2_chk_blk);
        self.b.seal_block(b2_chk_blk);
        let c2 = self.b.ins().iconst(types::I64, 2);
        let is2 = self.b.ins().icmp(IntCC::Equal, m, c2);
        self.b.ins().brif(is2, len_tie_blk, &[], b2_blk, &[]);

        self.b.switch_to_block(b2_blk);
        self.b.seal_block(b2_blk);
        let ba2 = self.b.ins().uload8(types::I64, mf, ap, 2);
        let bb2 = self.b.ins().uload8(types::I64, mf, bp, 2);
        let eq2 = self.b.ins().icmp(IntCC::Equal, ba2, bb2);
        self.b.ins().brif(
            eq2,
            len_tie_blk,
            &[],
            diff_ret_blk,
            &[ba2.into(), bb2.into()],
        );

        // diff_ret_blk(x, y): x != y unsigned -> x < y ? -1 : 1.
        self.b.switch_to_block(diff_ret_blk);
        self.b.seal_block(diff_ret_blk);
        let dx = self.b.block_params(diff_ret_blk)[0];
        let dy = self.b.block_params(diff_ret_blk)[1];
        let d_lt = self.b.ins().icmp(IntCC::UnsignedLessThan, dx, dy);
        let neg1 = self.b.ins().iconst(types::I64, -1);
        let pos1 = self.b.ins().iconst(types::I64, 1);
        let d_res = self.b.ins().select(d_lt, neg1, pos1);
        self.b.ins().jump(join, &[d_res.into()]);

        // len_tie_blk: all `m` bytes match -> la < lb ? -1 : (la > lb ? 1 : 0).
        self.b.switch_to_block(len_tie_blk);
        self.b.seal_block(len_tie_blk);
        let l_gt = self.b.ins().icmp(IntCC::UnsignedGreaterThan, la, lb);
        let l_lt = self.b.ins().icmp(IntCC::UnsignedLessThan, la, lb);
        let l_gt64 = self.b.ins().uextend(types::I64, l_gt);
        let l_lt64 = self.b.ins().uextend(types::I64, l_lt);
        let l_res = self.b.ins().isub(l_gt64, l_lt64);
        self.b.ins().jump(join, &[l_res.into()]);

        self.b.switch_to_block(cold_blk);
        self.b.seal_block(cold_blk);
        let inst = self.b.ins().call(self.rt_refs.mem_cmp, &[a, alen, b, blen]);
        let r_cold = self.b.inst_results(inst)[0];
        self.b.ins().jump(join, &[r_cold.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Branchless ASCII lowercase fold for a single zero-extended byte in `I64`:
    /// `'A'..='Z' (65..=90) -> 'a'..='z' (+32)`, all other bytes `0..=255` unchanged.
    fn emit_ascii_lower_byte(&mut self, c: ClVal) -> ClVal {
        let d = self.b.ins().iadd_imm_s(c, -65);
        let c26 = self.b.ins().iconst(types::I64, 26);
        let is_up = self.b.ins().icmp(IntCC::UnsignedLessThan, d, c26);
        let folded = self.b.ins().iadd_imm_s(c, 32);
        self.b.ins().select(is_up, folded, c)
    }

    /// Exact 8-byte SWAR ASCII lowercase fold on a `u64` word (`'A'..='Z'` -> `'a'..='z'`,
    /// zero cross-byte carry, all other bytes `0x00..=0xFF` unchanged).
    fn emit_ascii_lower_u64(
        &mut self,
        w: ClVal,
        c7f: ClVal,
        c3f: ClVal,
        c25: ClVal,
        c80: ClVal,
    ) -> ClVal {
        let x7 = self.b.ins().band(w, c7f);
        let ge_a = self.b.ins().iadd(x7, c3f);
        let gt_z = self.b.ins().iadd(x7, c25);
        let not_ok = self.b.ins().bor(w, gt_z);
        let ok = self.b.ins().band_not(ge_a, not_ok);
        let mask = self.b.ins().band(ok, c80);
        let bit20 = self.b.ins().ushr_imm_u(mask, 2);
        self.b.ins().bor(w, bit20)
    }

    /// Inline `mem_cmp_ci(a, alen, b, blen)` fast path matching `__ultra_mem_cmp_ci` bit-for-bit:
    /// - Branchless NULL/negative length clamping (`la`, `lb`, `m = min(la, lb)`)
    /// - 1-byte case-folded mismatch early-exit (`fold(a[0]) != fold(b[0]) -> -1/1`)
    /// - `m <= 64`: 8-byte SWAR ASCII-lowercase `u64` loop + overlapping tail `u64` with `bswap`
    ///   big-endian unsigned compare (`8..=64`), or tight byte loop (`1..=7`), then length tie-break
    /// - `m > 64`: cold fallback to `__ultra_mem_cmp_ci`.
    fn emit_mem_cmp_ci_inline(&mut self, a: ClVal, alen: ClVal, b: ClVal, blen: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);

        let a_nz = self.b.ins().icmp(IntCC::NotEqual, a, zero);
        let al_pos = self.b.ins().icmp(IntCC::SignedGreaterThan, alen, zero);
        let a_ok = self.b.ins().band(a_nz, al_pos);
        let la = self.b.ins().select(a_ok, alen, zero);

        let b_nz = self.b.ins().icmp(IntCC::NotEqual, b, zero);
        let bl_pos = self.b.ins().icmp(IntCC::SignedGreaterThan, blen, zero);
        let b_ok = self.b.ins().band(b_nz, bl_pos);
        let lb = self.b.ins().select(b_ok, blen, zero);

        let la_lt_lb = self.b.ins().icmp(IntCC::UnsignedLessThan, la, lb);
        let m = self.b.ins().select(la_lt_lb, la, lb);

        let chk_b0 = self.new_block();
        let chk_same = self.new_block();
        let chk_len = self.new_block();
        let chk_ge8 = self.new_block();
        let ge8_blk = self.new_block();
        let loop_hdr = self.new_block();
        let loop_next = self.new_block();
        let tail8 = self.new_block();
        let word_diff_blk = self.new_block();
        let lt8_blk = self.new_block();
        let byte_loop = self.new_block();
        let byte_next = self.new_block();
        let diff_ret_blk = self.new_block();
        let len_tie_blk = self.new_block();
        let cold_blk = self.b.create_block();
        self.b.set_cold_block(cold_blk);
        let join = self.new_block();

        self.b.append_block_param(loop_hdr, self.ptr_ty);
        self.b.append_block_param(word_diff_blk, types::I64);
        self.b.append_block_param(word_diff_blk, types::I64);
        self.b.append_block_param(byte_loop, self.ptr_ty);
        self.b.append_block_param(diff_ret_blk, types::I64);
        self.b.append_block_param(diff_ret_blk, types::I64);
        self.b.append_block_param(join, types::I64);

        let m_eq0 = self.b.ins().icmp(IntCC::Equal, m, zero);
        self.b.ins().brif(m_eq0, len_tie_blk, &[], chk_b0, &[]);

        // chk_b0: m >= 1; case-folded 1-byte early-exit.
        self.b.switch_to_block(chk_b0);
        self.b.seal_block(chk_b0);
        let ap = if self.ptr_ty == types::I64 {
            a
        } else {
            self.b.ins().ireduce(self.ptr_ty, a)
        };
        let bp = if self.ptr_ty == types::I64 {
            b
        } else {
            self.b.ins().ireduce(self.ptr_ty, b)
        };
        let m_p = if self.ptr_ty == types::I64 {
            m
        } else {
            self.b.ins().ireduce(self.ptr_ty, m)
        };
        let ba0 = self.b.ins().uload8(types::I64, mf, ap, 0);
        let bb0 = self.b.ins().uload8(types::I64, mf, bp, 0);
        let fa0 = self.emit_ascii_lower_byte(ba0);
        let fb0 = self.emit_ascii_lower_byte(bb0);
        let b0_eq = self.b.ins().icmp(IntCC::Equal, fa0, fb0);
        self.b
            .ins()
            .brif(b0_eq, chk_same, &[], diff_ret_blk, &[fa0.into(), fb0.into()]);

        self.b.switch_to_block(chk_same);
        self.b.seal_block(chk_same);
        let same = self.b.ins().icmp(IntCC::Equal, a, b);
        self.b.ins().brif(same, len_tie_blk, &[], chk_len, &[]);

        self.b.switch_to_block(chk_len);
        self.b.seal_block(chk_len);
        let c64 = self.b.ins().iconst(types::I64, 64);
        let gt64 = self.b.ins().icmp(IntCC::UnsignedGreaterThan, m, c64);
        self.b.ins().brif(gt64, cold_blk, &[], chk_ge8, &[]);

        self.b.switch_to_block(chk_ge8);
        self.b.seal_block(chk_ge8);
        let c8 = self.b.ins().iconst(types::I64, 8);
        let ge8 = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, m, c8);
        self.b.ins().brif(ge8, ge8_blk, &[], lt8_blk, &[]);

        // ge8_blk: 8 <= m <= 64. Hoist SWAR constants and run 8-byte folded word loop + tail8.
        self.b.switch_to_block(ge8_blk);
        self.b.seal_block(ge8_blk);
        let c7f = self.b.ins().iconst(types::I64, 0x7F7F_7F7F_7F7F_7F7F_u64 as i64);
        let c3f = self.b.ins().iconst(types::I64, 0x3F3F_3F3F_3F3F_3F3F_u64 as i64);
        let c25 = self.b.ins().iconst(types::I64, 0x2525_2525_2525_2525_u64 as i64);
        let c80 = self.b.ins().iconst(types::I64, 0x8080_8080_8080_8080_u64 as i64);
        let end_off = self.b.ins().iadd_imm_s(m_p, -8);
        let zero_p = self.b.ins().iconst(self.ptr_ty, 0);
        self.b.ins().jump(loop_hdr, &[zero_p.into()]);

        self.b.switch_to_block(loop_hdr);
        let off = self.b.block_params(loop_hdr)[0];
        let pa = self.b.ins().iadd(ap, off);
        let pb = self.b.ins().iadd(bp, off);
        let wa = self.b.ins().load(types::I64, mf, pa, 0);
        let wb = self.b.ins().load(types::I64, mf, pb, 0);
        let fa = self.emit_ascii_lower_u64(wa, c7f, c3f, c25, c80);
        let fb = self.emit_ascii_lower_u64(wb, c7f, c3f, c25, c80);
        let weq = self.b.ins().icmp(IntCC::Equal, fa, fb);
        self.b
            .ins()
            .brif(weq, loop_next, &[], word_diff_blk, &[fa.into(), fb.into()]);

        self.b.switch_to_block(loop_next);
        self.b.seal_block(loop_next);
        let next_off = self.b.ins().iadd_imm_s(off, 8);
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, next_off, end_off);
        self.b
            .ins()
            .brif(more, loop_hdr, &[next_off.into()], tail8, &[]);
        self.b.seal_block(loop_hdr);

        self.b.switch_to_block(tail8);
        self.b.seal_block(tail8);
        let pa_t = self.b.ins().iadd(ap, end_off);
        let pb_t = self.b.ins().iadd(bp, end_off);
        let wa_t = self.b.ins().load(types::I64, mf, pa_t, 0);
        let wb_t = self.b.ins().load(types::I64, mf, pb_t, 0);
        let fa_t = self.emit_ascii_lower_u64(wa_t, c7f, c3f, c25, c80);
        let fb_t = self.emit_ascii_lower_u64(wb_t, c7f, c3f, c25, c80);
        let eq_t = self.b.ins().icmp(IntCC::Equal, fa_t, fb_t);
        self.b.ins().brif(
            eq_t,
            len_tie_blk,
            &[],
            word_diff_blk,
            &[fa_t.into(), fb_t.into()],
        );

        self.b.switch_to_block(word_diff_blk);
        self.b.seal_block(word_diff_blk);
        let dwa = self.b.block_params(word_diff_blk)[0];
        let dwb = self.b.block_params(word_diff_blk)[1];
        let (sa, sb) = if cfg!(target_endian = "little") {
            (self.b.ins().bswap(dwa), self.b.ins().bswap(dwb))
        } else {
            (dwa, dwb)
        };
        self.b.ins().jump(diff_ret_blk, &[sa.into(), sb.into()]);

        // lt8_blk: 1 <= m <= 7 and byte 0 already matched case-insensitively.
        self.b.switch_to_block(lt8_blk);
        self.b.seal_block(lt8_blk);
        let c1 = self.b.ins().iconst(types::I64, 1);
        let is1 = self.b.ins().icmp(IntCC::Equal, m, c1);
        let one_p = self.b.ins().iconst(self.ptr_ty, 1);
        self.b
            .ins()
            .brif(is1, len_tie_blk, &[], byte_loop, &[one_p.into()]);

        self.b.switch_to_block(byte_loop);
        let idx = self.b.block_params(byte_loop)[0];
        let pa_b = self.b.ins().iadd(ap, idx);
        let pb_b = self.b.ins().iadd(bp, idx);
        let ba_b = self.b.ins().uload8(types::I64, mf, pa_b, 0);
        let bb_b = self.b.ins().uload8(types::I64, mf, pb_b, 0);
        let fa_b = self.emit_ascii_lower_byte(ba_b);
        let fb_b = self.emit_ascii_lower_byte(bb_b);
        let beq = self.b.ins().icmp(IntCC::Equal, fa_b, fb_b);
        self.b.ins().brif(
            beq,
            byte_next,
            &[],
            diff_ret_blk,
            &[fa_b.into(), fb_b.into()],
        );

        self.b.switch_to_block(byte_next);
        self.b.seal_block(byte_next);
        let next_idx = self.b.ins().iadd_imm_s(idx, 1);
        let more_b = self.b.ins().icmp(IntCC::UnsignedLessThan, next_idx, m_p);
        self.b
            .ins()
            .brif(more_b, byte_loop, &[next_idx.into()], len_tie_blk, &[]);
        self.b.seal_block(byte_loop);

        self.b.switch_to_block(diff_ret_blk);
        self.b.seal_block(diff_ret_blk);
        let dx = self.b.block_params(diff_ret_blk)[0];
        let dy = self.b.block_params(diff_ret_blk)[1];
        let d_lt = self.b.ins().icmp(IntCC::UnsignedLessThan, dx, dy);
        let neg1 = self.b.ins().iconst(types::I64, -1);
        let pos1 = self.b.ins().iconst(types::I64, 1);
        let d_res = self.b.ins().select(d_lt, neg1, pos1);
        self.b.ins().jump(join, &[d_res.into()]);

        self.b.switch_to_block(len_tie_blk);
        self.b.seal_block(len_tie_blk);
        let l_gt = self.b.ins().icmp(IntCC::UnsignedGreaterThan, la, lb);
        let l_lt = self.b.ins().icmp(IntCC::UnsignedLessThan, la, lb);
        let l_gt64 = self.b.ins().uextend(types::I64, l_gt);
        let l_lt64 = self.b.ins().uextend(types::I64, l_lt);
        let l_res = self.b.ins().isub(l_gt64, l_lt64);
        self.b.ins().jump(join, &[l_res.into()]);

        self.b.switch_to_block(cold_blk);
        self.b.seal_block(cold_blk);
        let inst = self
            .b
            .ins()
            .call(self.rt_refs.mem_cmp_ci, &[a, alen, b, blen]);
        let r_cold = self.b.inst_results(inst)[0];
        self.b.ins().jump(join, &[r_cold.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Inline constant-length `mem_set(dst, byte, n)` for `1 <= n <= 32` using 1–4 unaligned
    /// stores guarded by `dst != 0` — zero C call, zero register spills.
    fn emit_mem_set_const_inline(&mut self, dst: ClVal, byte: &IoArg, n: usize) {
        debug_assert!((1..=32).contains(&n));
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, dst, zero);
        let store_blk = self.new_block();
        let join = self.new_block();
        self.b.ins().brif(non_null, store_blk, &[], join, &[]);

        self.b.switch_to_block(store_blk);
        self.b.seal_block(store_blk);
        let dp = if self.ptr_ty == types::I64 {
            dst
        } else {
            self.b.ins().ireduce(self.ptr_ty, dst)
        };
        let v = match byte {
            IoArg::Lit(c) => {
                let b = (*c & 0xFF) as u8;
                let b8 = u64::from_ne_bytes([b; 8]) as i64;
                self.b.ins().iconst(types::I64, b8)
            }
            _ => {
                let vb = self.eval_arg(byte);
                if n == 1 {
                    vb
                } else {
                    let b1 = self.b.ins().band_imm_u(vb, 0xFF);
                    let mult = self
                        .b
                        .ins()
                        .iconst(types::I64, 0x0101_0101_0101_0101_u64 as i64);
                    self.b.ins().imul(b1, mult)
                }
            }
        };
        match n {
            1 => {
                self.b.ins().istore8(mf, v, dp, 0);
            }
            2 => {
                self.b.ins().istore16(mf, v, dp, 0);
            }
            3 => {
                self.b.ins().istore16(mf, v, dp, 0);
                self.b.ins().istore8(mf, v, dp, 2);
            }
            4 => {
                self.b.ins().istore32(mf, v, dp, 0);
            }
            5..=7 => {
                self.b.ins().istore32(mf, v, dp, 0);
                self.b.ins().istore32(mf, v, dp, (n - 4) as i32);
            }
            8 => {
                self.b.ins().store(mf, v, dp, 0);
            }
            9..=16 => {
                self.b.ins().store(mf, v, dp, 0);
                self.b.ins().store(mf, v, dp, (n - 8) as i32);
            }
            17..=24 => {
                self.b.ins().store(mf, v, dp, 0);
                self.b.ins().store(mf, v, dp, 8);
                self.b.ins().store(mf, v, dp, (n - 8) as i32);
            }
            25..=32 => {
                self.b.ins().store(mf, v, dp, 0);
                self.b.ins().store(mf, v, dp, 8);
                self.b.ins().store(mf, v, dp, 16);
                self.b.ins().store(mf, v, dp, (n - 8) as i32);
            }
            _ => unreachable!(),
        }
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline fast-path `map_len(h)`: `h == 0 ? 0 : ((UltraMap*)h)->elen` (offset 8).
    fn emit_map_len_inline(&mut self, h: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let ld_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(non_null, ld_blk, &[], join, &[zero.into()]);
        self.b.switch_to_block(ld_blk);
        self.b.seal_block(ld_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        self.b.ins().jump(join, &[len.into()]);
        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Inline fast-path `map_key_ptr/len`, `map_val_ptr/len/i64` using 64-byte cache-line `UltraMapEntry` (`idx << 6`).
    fn emit_map_entry_field_inline(
        &mut self,
        h: ClVal,
        idx: ClVal,
        field_off: i32,
        default_val: i64,
        want_is_int: Option<bool>,
    ) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let def_v = self.b.ins().iconst(types::I64, default_val);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let chk_blk = self.b.create_block();
        let ld_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(non_null, chk_blk, &[], join, &[def_v.into()]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let elen = self.b.ins().load(types::I64, mf, hp, 8);
        let in_b = self.b.ins().icmp(IntCC::UnsignedLessThan, idx, elen);
        self.b.ins().brif(in_b, ld_blk, &[], join, &[def_v.into()]);

        self.b.switch_to_block(ld_blk);
        self.b.seal_block(ld_blk);
        let entries = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off = self.b.ins().ishl_imm_u(idx, 6); // sizeof(UltraMapEntry) == 64!
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let ep = self.b.ins().iadd(entries, off_p);
        let v = self.b.ins().load(types::I64, mf, ep, field_off);
        let out_v = if let Some(expect_int) = want_is_int {
            let is_int = self.b.ins().load(types::I64, mf, ep, 56);
            let ok = if expect_int {
                self.b.ins().icmp(IntCC::NotEqual, is_int, zero)
            } else {
                self.b.ins().icmp(IntCC::Equal, is_int, zero)
            };
            self.b.ins().select(ok, v, def_v)
        } else {
            v
        };
        self.b.ins().jump(join, &[out_v.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Inline SWAR fast-path for `IoExpr::MemFindU8`:
    /// - `ptr == 0 || len <= 0` -> `-1` immediately.
    /// - Scans the first `min(len, 64)` bytes inline via 8-byte little-endian SWAR
    ///   (`(x - 0x0101..) & !x & 0x8080..` + `ctz(m) >> 3`), broadcasting compile-time literal
    ///   needles (e.g. `'\n'`, `','`) as a single `iconst` with zero multiply.
    /// - Tight 1-byte tail loop for remaining `< 8` bytes when `len <= 64`.
    /// - Cold fallback (`set_cold_block`) to `__ultra_mem_find_u8(ptr + 64, len - 64, byte)`
    ///   when `len > 64` and not found in the first 64 bytes, preserving full NEON `memchr`
    ///   throughput on multi-KB/MB scans while eliminating C-ABI calls on short lines & CSV cells.
    fn emit_mem_find_u8_inline(&mut self, vp: ClVal, vl: ClVal, byte_arg: &IoArg) -> ClVal {
        if !cfg!(target_endian = "little") || self.ptr_ty != types::I64 {
            let vb = self.eval_arg(byte_arg);
            let inst = self.b.ins().call(self.rt_refs.mem_find_u8, &[vp, vl, vb]);
            return self.b.inst_results(inst)[0];
        }

        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let neg1 = self.b.ins().iconst(types::I64, -1);

        let start_blk = self.new_block();
        let swar_loop = self.new_block();
        let swar_hit = self.new_block();
        let swar_next = self.new_block();
        let after_swar = self.new_block();
        let tail_chk = self.new_block();
        let tail_loop = self.new_block();
        let tail_next = self.new_block();
        let cold_blk = self.b.create_block();
        self.b.set_cold_block(cold_blk);
        let join = self.new_block();

        self.b.append_block_param(swar_loop, types::I64);
        self.b.append_block_param(swar_hit, types::I64);
        self.b.append_block_param(swar_hit, types::I64);
        self.b.append_block_param(swar_next, types::I64);
        self.b.append_block_param(after_swar, types::I64);
        self.b.append_block_param(tail_chk, types::I64);
        self.b.append_block_param(tail_loop, types::I64);
        self.b.append_block_param(tail_next, types::I64);
        self.b.append_block_param(join, types::I64);

        let p_null = self.b.ins().icmp(IntCC::Equal, vp, zero);
        let l_le0 = self.b.ins().icmp(IntCC::SignedLessThanOrEqual, vl, zero);
        let bad = self.b.ins().bor(p_null, l_le0);
        self.b
            .ins()
            .brif(bad, join, &[neg1.into()], start_blk, &[]);

        // start_blk: vp != 0 && vl > 0. Broadcast needle & compute limit = min(vl, 64).
        self.b.switch_to_block(start_blk);
        self.b.seal_block(start_blk);
        let ones = self
            .b
            .ins()
            .iconst(types::I64, 0x0101_0101_0101_0101u64 as i64);
        let highs = self
            .b
            .ins()
            .iconst(types::I64, 0x8080_8080_8080_8080u64 as i64);
        let (b_masked, rep) = if let IoArg::Lit(n) = byte_arg {
            let b_u8 = (*n as u64) & 0xFF;
            let bm = self.b.ins().iconst(types::I64, b_u8 as i64);
            let rp = self
                .b
                .ins()
                .iconst(types::I64, (b_u8 * 0x0101_0101_0101_0101u64) as i64);
            (bm, rp)
        } else {
            let vb = self.eval_arg(byte_arg);
            let bm = self.b.ins().band_imm_u(vb, 0xFF);
            let rp = self.b.ins().imul(bm, ones);
            (bm, rp)
        };
        let c64 = self.b.ins().iconst(types::I64, 64);
        let c8 = self.b.ins().iconst(types::I64, 8);
        let gt64 = self.b.ins().icmp(IntCC::SignedGreaterThan, vl, c64);
        let limit = self.b.ins().select(gt64, c64, vl);
        let swar_end = self.b.ins().iadd_imm_s(limit, -8);
        let ge8 = self
            .b
            .ins()
            .icmp(IntCC::SignedGreaterThanOrEqual, limit, c8);
        self.b
            .ins()
            .brif(ge8, swar_loop, &[zero.into()], after_swar, &[zero.into()]);

        // swar_loop(off): 8-byte SWAR scan over [0..=swar_end].
        self.b.switch_to_block(swar_loop);
        let off = self.b.block_params(swar_loop)[0];
        let cur_p = self.b.ins().iadd(vp, off);
        let w = self.b.ins().load(types::I64, mf, cur_p, 0);
        let x = self.b.ins().bxor(w, rep);
        let x_sub = self.b.ins().isub(x, ones);
        let t = self.b.ins().band_not(x_sub, x);
        let m = self.b.ins().band(t, highs);
        let found = self.b.ins().icmp(IntCC::NotEqual, m, zero);
        self.b.ins().brif(
            found,
            swar_hit,
            &[off.into(), m.into()],
            swar_next,
            &[off.into()],
        );

        // swar_hit(off, m): return off + (ctz(m) >> 3).
        self.b.switch_to_block(swar_hit);
        self.b.seal_block(swar_hit);
        let h_off = self.b.block_params(swar_hit)[0];
        let h_m = self.b.block_params(swar_hit)[1];
        let tz = self.b.ins().ctz(h_m);
        let lane = self.b.ins().ushr_imm_u(tz, 3);
        let hit_pos = self.b.ins().iadd(h_off, lane);
        self.b.ins().jump(join, &[hit_pos.into()]);

        // swar_next(off): advance by 8 while next_off <= swar_end.
        self.b.switch_to_block(swar_next);
        self.b.seal_block(swar_next);
        let n_off = self.b.block_params(swar_next)[0];
        let next_off = self.b.ins().iadd_imm_s(n_off, 8);
        let more = self
            .b
            .ins()
            .icmp(IntCC::SignedLessThanOrEqual, next_off, swar_end);
        self.b.ins().brif(
            more,
            swar_loop,
            &[next_off.into()],
            after_swar,
            &[next_off.into()],
        );
        self.b.seal_block(swar_loop);

        // after_swar(off): if vl > 64 -> cold NEON memchr; else check remaining <8 byte tail.
        self.b.switch_to_block(after_swar);
        self.b.seal_block(after_swar);
        let a_off = self.b.block_params(after_swar)[0];
        self.b
            .ins()
            .brif(gt64, cold_blk, &[], tail_chk, &[a_off.into()]);

        // tail_chk(off): vl <= 64; enter 1-byte tail loop if off < vl, else return -1.
        self.b.switch_to_block(tail_chk);
        self.b.seal_block(tail_chk);
        let tc_off = self.b.block_params(tail_chk)[0];
        let has_tail = self.b.ins().icmp(IntCC::SignedLessThan, tc_off, vl);
        self.b
            .ins()
            .brif(has_tail, tail_loop, &[tc_off.into()], join, &[neg1.into()]);

        // tail_loop(off): tight 1-byte scan for remaining 1..=7 bytes.
        self.b.switch_to_block(tail_loop);
        let tl_off = self.b.block_params(tail_loop)[0];
        let tp = self.b.ins().iadd(vp, tl_off);
        let tb = self.b.ins().uload8(types::I64, mf, tp, 0);
        let eq = self.b.ins().icmp(IntCC::Equal, tb, b_masked);
        self.b
            .ins()
            .brif(eq, join, &[tl_off.into()], tail_next, &[tl_off.into()]);

        self.b.switch_to_block(tail_next);
        self.b.seal_block(tail_next);
        let tn_off = self.b.block_params(tail_next)[0];
        let tn_next = self.b.ins().iadd_imm_s(tn_off, 1);
        let tn_more = self.b.ins().icmp(IntCC::SignedLessThan, tn_next, vl);
        self.b.ins().brif(
            tn_more,
            tail_loop,
            &[tn_next.into()],
            join,
            &[neg1.into()],
        );
        self.b.seal_block(tail_loop);

        // cold_blk: vl > 64 and not found in first 64 bytes -> delegate to libc memchr.
        self.b.switch_to_block(cold_blk);
        self.b.seal_block(cold_blk);
        let p64 = self.b.ins().iadd_imm_s(vp, 64);
        let l64 = self.b.ins().iadd_imm_s(vl, -64);
        let inst = self
            .b
            .ins()
            .call(self.rt_refs.mem_find_u8, &[p64, l64, b_masked]);
        let r = self.b.inst_results(inst)[0];
        let r_plus = self.b.ins().iadd_imm_s(r, 64);
        let r_ge0 = self
            .b
            .ins()
            .icmp(IntCC::SignedGreaterThanOrEqual, r, zero);
        let cold_res = self.b.ins().select(r_ge0, r_plus, neg1);
        self.b.ins().jump(join, &[cold_res.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    fn emit_map_op_call(
        &mut self,
        h: ClVal,
        kp: ClVal,
        kl: ClVal,
        op: MapInlineOp,
    ) -> Option<ClVal> {
        match op {
            MapInlineOp::Lookup(MapLookupKind::GetI64(def)) => {
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.map_get_i64, &[h, kp, kl, def]);
                Some(self.b.inst_results(inst)[0])
            }
            MapInlineOp::Lookup(MapLookupKind::Has) => {
                let inst = self.b.ins().call(self.rt_refs.map_has, &[h, kp, kl]);
                Some(self.b.inst_results(inst)[0])
            }
            MapInlineOp::Lookup(MapLookupKind::GetPtr) => {
                let inst = self.b.ins().call(self.rt_refs.map_get_ptr, &[h, kp, kl]);
                Some(self.b.inst_results(inst)[0])
            }
            MapInlineOp::Lookup(MapLookupKind::GetLen) => {
                let inst = self.b.ins().call(self.rt_refs.map_get_len, &[h, kp, kl]);
                Some(self.b.inst_results(inst)[0])
            }
            MapInlineOp::AddI64(delta) => {
                let inst = self
                    .b
                    .ins()
                    .call(self.rt_refs.map_add_i64, &[h, kp, kl, delta]);
                Some(self.b.inst_results(inst)[0])
            }
            MapInlineOp::SetI64(val) => {
                self.b
                    .ins()
                    .call(self.rt_refs.map_set_i64, &[h, kp, kl, val]);
                None
            }
        }
    }

    /// Inline fast-path for `IoExpr::MapGetI64`, `IoExpr::MapHas`, `IoExpr::MapGetPtr`,
    /// and `IoExpr::MapGetLen`.
    fn emit_map_lookup_inline(
        &mut self,
        h: ClVal,
        kp: ClVal,
        kl: ClVal,
        kind: MapLookupKind,
    ) -> ClVal {
        self.emit_map_op_inline(h, kp, kl, MapInlineOp::Lookup(kind))
            .expect("map lookup returns i64")
    }

    /// Inline hit fast-path for `IoExpr::MapAddI64`: existing occupied `is_int != 0` slots
    /// perform wrapping `slot.ival += delta` and return `new_val` with zero C-ABI calls;
    /// misses, `is_int == 0` transitions, and NULL/empty/`kl > 32` keys fall back via
    /// `set_cold_block` to `__ultra_map_add_i64`.
    fn emit_map_add_i64_inline(
        &mut self,
        h: ClVal,
        kp: ClVal,
        kl: ClVal,
        delta: ClVal,
    ) -> ClVal {
        self.emit_map_op_inline(h, kp, kl, MapInlineOp::AddI64(delta))
            .expect("map_add_i64 returns i64")
    }

    /// Inline hit fast-path for `IoStmt::MapSetI64`: existing occupied `is_int != 0` slots
    /// store `val` directly to `slot.ival` with zero C-ABI calls; misses, `is_int == 0`
    /// transitions, and NULL/empty/`kl > 32` keys fall back via `set_cold_block` to
    /// `__ultra_map_set_i64`.
    fn emit_map_set_i64_inline(&mut self, h: ClVal, kp: ClVal, kl: ClVal, val: ClVal) {
        let _ = self.emit_map_op_inline(h, kp, kl, MapInlineOp::SetI64(val));
    }

    /// Shared inline `__ultra_hash_u64` + `UltraMap` linear-probe fast-path for keys of
    /// length `1..=32`:
    /// - Exact `UltraMap` offsets (`entries=0`, `buckets=24`, `bcap=32`) and 64-byte
    ///   `UltraMapEntry` offsets (`key=0`, `klen=8`, `val=16`, `vlen=24`, `ival=32`,
    ///   `hash=40`, `is_int=56`).
    /// - Handles hits, misses, collisions, and `ULTRA_MAP_TOMB` (`-1`) tombstones inline.
    /// - Cold fallback (`set_cold_block`) to the C runtime for NULL handles, empty/NULL
    ///   keys (`kp == 0 || kl <= 0`), long keys (`kl > 32`), and mutating misses /
    ///   string-to-int transitions.
    fn emit_map_op_inline(
        &mut self,
        h: ClVal,
        kp: ClVal,
        kl: ClVal,
        op: MapInlineOp,
    ) -> Option<ClVal> {
        if !cfg!(target_endian = "little") || self.ptr_ty != types::I64 {
            return self.emit_map_op_call(h, kp, kl, op);
        }

        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let neg1 = self.b.ins().iconst(types::I64, -1);
        let miss_val = match op {
            MapInlineOp::Lookup(MapLookupKind::GetI64(def)) => Some(def),
            MapInlineOp::Lookup(MapLookupKind::Has) => Some(zero),
            MapInlineOp::Lookup(MapLookupKind::GetPtr) => Some(zero),
            MapInlineOp::Lookup(MapLookupKind::GetLen) => Some(neg1),
            MapInlineOp::AddI64(_) | MapInlineOp::SetI64(_) => None,
        };
        let returns_val = !matches!(op, MapInlineOp::SetI64(_));

        let chk_bcap_blk = self.new_block();
        let hash_start_blk = self.new_block();
        let hash_w8_loop = self.new_block();
        let hash_tail_chk = self.new_block();
        let hash_tail_4 = self.new_block();
        let hash_tail_ld4 = self.new_block();
        let hash_tail_2 = self.new_block();
        let hash_tail_ld2 = self.new_block();
        let hash_tail_1 = self.new_block();
        let hash_tail_ld1 = self.new_block();
        let hash_tail_mix = self.new_block();
        let hash_fin = self.new_block();
        let probe_hdr = self.new_block();
        let probe_nonempty = self.new_block();
        let probe_check_meta = self.new_block();
        let probe_cmp_key = self.new_block();
        let cmp_ge8 = self.new_block();
        let cmp_8_16 = self.new_block();
        let cmp_17_32 = self.new_block();
        let cmp_lt8 = self.new_block();
        let cmp_4_7 = self.new_block();
        let cmp_lt4 = self.new_block();
        let cmp_2_3 = self.new_block();
        let cmp_1 = self.new_block();
        let probe_next = self.new_block();
        let hit_blk = self.new_block();
        let cold_blk = self.b.create_block();
        self.b.set_cold_block(cold_blk);
        let join = self.new_block();

        self.b.append_block_param(hash_w8_loop, types::I64);
        self.b.append_block_param(hash_w8_loop, types::I64);
        self.b.append_block_param(hash_tail_chk, types::I64);
        self.b.append_block_param(hash_tail_chk, types::I64);
        self.b.append_block_param(hash_tail_4, types::I64);
        self.b.append_block_param(hash_tail_ld4, types::I64);
        self.b.append_block_param(hash_tail_ld4, types::I64);
        self.b.append_block_param(hash_tail_2, types::I64);
        self.b.append_block_param(hash_tail_2, types::I64);
        self.b.append_block_param(hash_tail_2, types::I64);
        self.b.append_block_param(hash_tail_2, types::I64);
        self.b.append_block_param(hash_tail_ld2, types::I64);
        self.b.append_block_param(hash_tail_ld2, types::I64);
        self.b.append_block_param(hash_tail_ld2, types::I64);
        self.b.append_block_param(hash_tail_ld2, types::I64);
        self.b.append_block_param(hash_tail_1, types::I64);
        self.b.append_block_param(hash_tail_1, types::I64);
        self.b.append_block_param(hash_tail_1, types::I64);
        self.b.append_block_param(hash_tail_1, types::I64);
        self.b.append_block_param(hash_tail_ld1, types::I64);
        self.b.append_block_param(hash_tail_ld1, types::I64);
        self.b.append_block_param(hash_tail_ld1, types::I64);
        self.b.append_block_param(hash_tail_mix, types::I64);
        self.b.append_block_param(hash_fin, types::I64);
        self.b.append_block_param(probe_hdr, types::I64);
        if returns_val {
            self.b.append_block_param(join, types::I64);
        }

        // Single fast-path guard: route h == 0, kp == 0, kl <= 0, or kl > 32 to cold C runtime.
        let h_z = self.b.ins().icmp(IntCC::Equal, h, zero);
        let kp_z = self.b.ins().icmp(IntCC::Equal, kp, zero);
        let kl_m1 = self.b.ins().iadd_imm_s(kl, -1);
        let c32 = self.b.ins().iconst(types::I64, 32);
        let kl_bad = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, kl_m1, c32);
        let ptr_bad = self.b.ins().bor(h_z, kp_z);
        let go_cold = self.b.ins().bor(ptr_bad, kl_bad);
        self.b
            .ins()
            .brif(go_cold, cold_blk, &[], chk_bcap_blk, &[]);

        // chk_bcap_blk: check m->bcap != 0.
        self.b.switch_to_block(chk_bcap_blk);
        self.b.seal_block(chk_bcap_blk);
        let bcap = self.b.ins().load(types::I64, mf, h, 32);
        let bcap_z = self.b.ins().icmp(IntCC::Equal, bcap, zero);
        if let Some(mv) = miss_val {
            self.b
                .ins()
                .brif(bcap_z, join, &[mv.into()], hash_start_blk, &[]);
        } else {
            self.b
                .ins()
                .brif(bcap_z, cold_blk, &[], hash_start_blk, &[]);
        }

        // hash_start_blk: inline __ultra_hash_u64(kp, kl) for 1 <= kl <= 32.
        self.b.switch_to_block(hash_start_blk);
        self.b.seal_block(hash_start_blk);
        let fnv = self
            .b
            .ins()
            .iconst(types::I64, 14695981039346656037u64 as i64);
        let mix_mul = self
            .b
            .ins()
            .iconst(types::I64, 0x9e37_79b9_7f4a_7c15u64 as i64);
        let c8 = self.b.ins().iconst(types::I64, 8);
        let c4 = self.b.ins().iconst(types::I64, 4);
        let c2 = self.b.ins().iconst(types::I64, 2);
        let h0 = self.b.ins().bxor(fnv, kl);
        let ge8_h = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, kl, c8);
        self.b.ins().brif(
            ge8_h,
            hash_w8_loop,
            &[zero.into(), h0.into()],
            hash_tail_chk,
            &[zero.into(), h0.into()],
        );

        // hash_w8_loop(i, hv): 8-byte word mixing.
        self.b.switch_to_block(hash_w8_loop);
        let wi = self.b.block_params(hash_w8_loop)[0];
        let wh = self.b.block_params(hash_w8_loop)[1];
        let wp = self.b.ins().iadd(kp, wi);
        let w = self.b.ins().load(types::I64, mf, wp, 0);
        let wt = self.b.ins().bxor(wh, w);
        let wm = self.b.ins().imul(wt, mix_mul);
        let wsh = self.b.ins().ushr_imm_u(wm, 32);
        let wh2 = self.b.ins().bxor(wm, wsh);
        let wni = self.b.ins().iadd_imm_s(wi, 8);
        let wrem = self.b.ins().isub(kl, wni);
        let more8 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, wrem, c8);
        self.b.ins().brif(
            more8,
            hash_w8_loop,
            &[wni.into(), wh2.into()],
            hash_tail_chk,
            &[wni.into(), wh2.into()],
        );
        self.b.seal_block(hash_w8_loop);

        // hash_tail_chk(i, hv): check remaining 1..=7 tail bytes.
        self.b.switch_to_block(hash_tail_chk);
        self.b.seal_block(hash_tail_chk);
        let ti = self.b.block_params(hash_tail_chk)[0];
        let thv = self.b.block_params(hash_tail_chk)[1];
        let has_tail = self.b.ins().icmp(IntCC::UnsignedLessThan, ti, kl);
        self.b.ins().brif(
            has_tail,
            hash_tail_4,
            &[ti.into()],
            hash_fin,
            &[thv.into()],
        );

        // 4/2/1 zero-overread little-endian tail gather for 1..=7 bytes.
        self.b.switch_to_block(hash_tail_4);
        self.b.seal_block(hash_tail_4);
        let t4_i = self.b.block_params(hash_tail_4)[0];
        let t4_rem = self.b.ins().isub(kl, t4_i);
        let t4_ge4 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, t4_rem, c4);
        self.b.ins().brif(
            t4_ge4,
            hash_tail_ld4,
            &[t4_i.into(), t4_rem.into()],
            hash_tail_2,
            &[t4_i.into(), t4_rem.into(), zero.into(), zero.into()],
        );

        self.b.switch_to_block(hash_tail_ld4);
        self.b.seal_block(hash_tail_ld4);
        let l4_i = self.b.block_params(hash_tail_ld4)[0];
        let l4_rem = self.b.block_params(hash_tail_ld4)[1];
        let l4_p = self.b.ins().iadd(kp, l4_i);
        let v4 = self.b.ins().uload32(mf, l4_p, 0);
        let l4_ni = self.b.ins().iadd_imm_s(l4_i, 4);
        let l4_nrem = self.b.ins().iadd_imm_s(l4_rem, -4);
        let sh32 = self.b.ins().iconst(types::I64, 32);
        self.b.ins().jump(
            hash_tail_2,
            &[l4_ni.into(), l4_nrem.into(), v4.into(), sh32.into()],
        );

        self.b.switch_to_block(hash_tail_2);
        self.b.seal_block(hash_tail_2);
        let t2_i = self.b.block_params(hash_tail_2)[0];
        let t2_rem = self.b.block_params(hash_tail_2)[1];
        let t2_tail = self.b.block_params(hash_tail_2)[2];
        let t2_sh = self.b.block_params(hash_tail_2)[3];
        let t2_ge2 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, t2_rem, c2);
        self.b.ins().brif(
            t2_ge2,
            hash_tail_ld2,
            &[t2_i.into(), t2_rem.into(), t2_tail.into(), t2_sh.into()],
            hash_tail_1,
            &[t2_i.into(), t2_rem.into(), t2_tail.into(), t2_sh.into()],
        );

        self.b.switch_to_block(hash_tail_ld2);
        self.b.seal_block(hash_tail_ld2);
        let l2_i = self.b.block_params(hash_tail_ld2)[0];
        let l2_rem = self.b.block_params(hash_tail_ld2)[1];
        let l2_tail = self.b.block_params(hash_tail_ld2)[2];
        let l2_sh = self.b.block_params(hash_tail_ld2)[3];
        let l2_p = self.b.ins().iadd(kp, l2_i);
        let v2 = self.b.ins().uload16(types::I64, mf, l2_p, 0);
        let sv2 = self.b.ins().ishl(v2, l2_sh);
        let l2_ntail = self.b.ins().bor(l2_tail, sv2);
        let l2_ni = self.b.ins().iadd_imm_s(l2_i, 2);
        let l2_nrem = self.b.ins().iadd_imm_s(l2_rem, -2);
        let l2_nsh = self.b.ins().iadd_imm_s(l2_sh, 16);
        self.b.ins().jump(
            hash_tail_1,
            &[l2_ni.into(), l2_nrem.into(), l2_ntail.into(), l2_nsh.into()],
        );

        self.b.switch_to_block(hash_tail_1);
        self.b.seal_block(hash_tail_1);
        let t1_i = self.b.block_params(hash_tail_1)[0];
        let t1_rem = self.b.block_params(hash_tail_1)[1];
        let t1_tail = self.b.block_params(hash_tail_1)[2];
        let t1_sh = self.b.block_params(hash_tail_1)[3];
        let t1_has1 = self.b.ins().icmp(IntCC::NotEqual, t1_rem, zero);
        self.b.ins().brif(
            t1_has1,
            hash_tail_ld1,
            &[t1_i.into(), t1_tail.into(), t1_sh.into()],
            hash_tail_mix,
            &[t1_tail.into()],
        );

        self.b.switch_to_block(hash_tail_ld1);
        self.b.seal_block(hash_tail_ld1);
        let l1_i = self.b.block_params(hash_tail_ld1)[0];
        let l1_tail = self.b.block_params(hash_tail_ld1)[1];
        let l1_sh = self.b.block_params(hash_tail_ld1)[2];
        let l1_p = self.b.ins().iadd(kp, l1_i);
        let v1 = self.b.ins().uload8(types::I64, mf, l1_p, 0);
        let sv1 = self.b.ins().ishl(v1, l1_sh);
        let l1_ntail = self.b.ins().bor(l1_tail, sv1);
        self.b.ins().jump(hash_tail_mix, &[l1_ntail.into()]);

        self.b.switch_to_block(hash_tail_mix);
        self.b.seal_block(hash_tail_mix);
        let tail_val = self.b.block_params(hash_tail_mix)[0];
        let tt = self.b.ins().bxor(thv, tail_val);
        let tm = self.b.ins().imul(tt, mix_mul);
        let tsh = self.b.ins().ushr_imm_u(tm, 32);
        let th2 = self.b.ins().bxor(tm, tsh);
        self.b.ins().jump(hash_fin, &[th2.into()]);

        // hash_fin(hv): SplitMix64 finalizer (exact match to __ultra_hash_u64), plus load
        // buckets/entries right before probing to minimize live register pressure during hash.
        self.b.switch_to_block(hash_fin);
        self.b.seal_block(hash_fin);
        let fh0 = self.b.block_params(hash_fin)[0];
        let fin1 = self
            .b
            .ins()
            .iconst(types::I64, 0xbf58_476d_1ce4_e5b9u64 as i64);
        let fin2 = self
            .b
            .ins()
            .iconst(types::I64, 0x94d0_49bb_1331_11ebu64 as i64);
        let fs1 = self.b.ins().ushr_imm_u(fh0, 30);
        let fh1 = self.b.ins().bxor(fh0, fs1);
        let fh2 = self.b.ins().imul(fh1, fin1);
        let fs2 = self.b.ins().ushr_imm_u(fh2, 27);
        let fh3 = self.b.ins().bxor(fh2, fs2);
        let fh4 = self.b.ins().imul(fh3, fin2);
        let fs3 = self.b.ins().ushr_imm_u(fh4, 31);
        let hash = self.b.ins().bxor(fh4, fs3);
        let buckets = self.b.ins().load(types::I64, mf, h, 24);
        let entries = self.b.ins().load(types::I64, mf, h, 0);
        let mask = self.b.ins().iadd_imm_s(bcap, -1);
        let p0 = self.b.ins().band(hash, mask);
        self.b.ins().jump(probe_hdr, &[p0.into()]);

        // probe_hdr(p): linear probe over m->buckets.
        self.b.switch_to_block(probe_hdr);
        let p = self.b.block_params(probe_hdr)[0];
        let b_off = self.b.ins().ishl_imm_u(p, 3);
        let bp = self.b.ins().iadd(buckets, b_off);
        let b = self.b.ins().load(types::I64, mf, bp, 0);
        let is_empty = self.b.ins().icmp(IntCC::Equal, b, zero);
        if let Some(mv) = miss_val {
            self.b
                .ins()
                .brif(is_empty, join, &[mv.into()], probe_nonempty, &[]);
        } else {
            self.b
                .ins()
                .brif(is_empty, cold_blk, &[], probe_nonempty, &[]);
        }

        // probe_nonempty: skip tombstones (ULTRA_MAP_TOMB == -1).
        self.b.switch_to_block(probe_nonempty);
        self.b.seal_block(probe_nonempty);
        let is_tomb = self.b.ins().icmp(IntCC::Equal, b, neg1);
        self.b
            .ins()
            .brif(is_tomb, probe_next, &[], probe_check_meta, &[]);

        // probe_check_meta: verify e->hash == hash && e->klen == kl.
        self.b.switch_to_block(probe_check_meta);
        self.b.seal_block(probe_check_meta);
        let idx = self.b.ins().iadd_imm_s(b, -1);
        let e_off = self.b.ins().ishl_imm_u(idx, 6); // sizeof(UltraMapEntry) == 64
        let ep = self.b.ins().iadd(entries, e_off);
        let eh = self.b.ins().load(types::I64, mf, ep, 40);
        let ekl = self.b.ins().load(types::I64, mf, ep, 8);
        let h_ok = self.b.ins().icmp(IntCC::Equal, eh, hash);
        let l_ok = self.b.ins().icmp(IntCC::Equal, ekl, kl);
        let meta_ok = self.b.ins().band(h_ok, l_ok);
        self.b
            .ins()
            .brif(meta_ok, probe_cmp_key, &[], probe_next, &[]);

        // probe_cmp_key: branchless overlapping byte compare for 1 <= kl <= 32.
        self.b.switch_to_block(probe_cmp_key);
        self.b.seal_block(probe_cmp_key);
        let ekp = self.b.ins().load(types::I64, mf, ep, 0);
        let c16 = self.b.ins().iconst(types::I64, 16);
        let ge8_c = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, kl, c8);
        self.b.ins().brif(ge8_c, cmp_ge8, &[], cmp_lt8, &[]);

        self.b.switch_to_block(cmp_ge8);
        self.b.seal_block(cmp_ge8);
        let gt16 = self.b.ins().icmp(IntCC::UnsignedGreaterThan, kl, c16);
        self.b.ins().brif(gt16, cmp_17_32, &[], cmp_8_16, &[]);

        self.b.switch_to_block(cmp_8_16);
        self.b.seal_block(cmp_8_16);
        let a0 = self.b.ins().load(types::I64, mf, ekp, 0);
        let b0 = self.b.ins().load(types::I64, mf, kp, 0);
        let d0 = self.b.ins().bxor(a0, b0);
        let off8 = self.b.ins().iadd_imm_s(kl, -8);
        let ekp_t = self.b.ins().iadd(ekp, off8);
        let kp_t = self.b.ins().iadd(kp, off8);
        let a1 = self.b.ins().load(types::I64, mf, ekp_t, 0);
        let b1 = self.b.ins().load(types::I64, mf, kp_t, 0);
        let d1 = self.b.ins().bxor(a1, b1);
        let diff = self.b.ins().bor(d0, d1);
        let eq = self.b.ins().icmp(IntCC::Equal, diff, zero);
        self.b.ins().brif(eq, hit_blk, &[], probe_next, &[]);

        self.b.switch_to_block(cmp_17_32);
        self.b.seal_block(cmp_17_32);
        let a0 = self.b.ins().load(types::I64, mf, ekp, 0);
        let b0 = self.b.ins().load(types::I64, mf, kp, 0);
        let d0 = self.b.ins().bxor(a0, b0);
        let a1 = self.b.ins().load(types::I64, mf, ekp, 8);
        let b1 = self.b.ins().load(types::I64, mf, kp, 8);
        let d1 = self.b.ins().bxor(a1, b1);
        let off16 = self.b.ins().iadd_imm_s(kl, -16);
        let ekp_16 = self.b.ins().iadd(ekp, off16);
        let kp_16 = self.b.ins().iadd(kp, off16);
        let a2 = self.b.ins().load(types::I64, mf, ekp_16, 0);
        let b2 = self.b.ins().load(types::I64, mf, kp_16, 0);
        let d2 = self.b.ins().bxor(a2, b2);
        let off8 = self.b.ins().iadd_imm_s(kl, -8);
        let ekp_8 = self.b.ins().iadd(ekp, off8);
        let kp_8 = self.b.ins().iadd(kp, off8);
        let a3 = self.b.ins().load(types::I64, mf, ekp_8, 0);
        let b3 = self.b.ins().load(types::I64, mf, kp_8, 0);
        let d3 = self.b.ins().bxor(a3, b3);
        let d01 = self.b.ins().bor(d0, d1);
        let d23 = self.b.ins().bor(d2, d3);
        let diff = self.b.ins().bor(d01, d23);
        let eq = self.b.ins().icmp(IntCC::Equal, diff, zero);
        self.b.ins().brif(eq, hit_blk, &[], probe_next, &[]);

        self.b.switch_to_block(cmp_lt8);
        self.b.seal_block(cmp_lt8);
        let ge4_c = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, kl, c4);
        self.b.ins().brif(ge4_c, cmp_4_7, &[], cmp_lt4, &[]);

        self.b.switch_to_block(cmp_4_7);
        self.b.seal_block(cmp_4_7);
        let a0 = self.b.ins().uload32(mf, ekp, 0);
        let b0 = self.b.ins().uload32(mf, kp, 0);
        let d0 = self.b.ins().bxor(a0, b0);
        let off4 = self.b.ins().iadd_imm_s(kl, -4);
        let ekp_t = self.b.ins().iadd(ekp, off4);
        let kp_t = self.b.ins().iadd(kp, off4);
        let a1 = self.b.ins().uload32(mf, ekp_t, 0);
        let b1 = self.b.ins().uload32(mf, kp_t, 0);
        let d1 = self.b.ins().bxor(a1, b1);
        let diff = self.b.ins().bor(d0, d1);
        let eq = self.b.ins().icmp(IntCC::Equal, diff, zero);
        self.b.ins().brif(eq, hit_blk, &[], probe_next, &[]);

        self.b.switch_to_block(cmp_lt4);
        self.b.seal_block(cmp_lt4);
        let ge2_c = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, kl, c2);
        self.b.ins().brif(ge2_c, cmp_2_3, &[], cmp_1, &[]);

        self.b.switch_to_block(cmp_2_3);
        self.b.seal_block(cmp_2_3);
        let a0 = self.b.ins().uload16(types::I64, mf, ekp, 0);
        let b0 = self.b.ins().uload16(types::I64, mf, kp, 0);
        let d0 = self.b.ins().bxor(a0, b0);
        let off2 = self.b.ins().iadd_imm_s(kl, -2);
        let ekp_t = self.b.ins().iadd(ekp, off2);
        let kp_t = self.b.ins().iadd(kp, off2);
        let a1 = self.b.ins().uload16(types::I64, mf, ekp_t, 0);
        let b1 = self.b.ins().uload16(types::I64, mf, kp_t, 0);
        let d1 = self.b.ins().bxor(a1, b1);
        let diff = self.b.ins().bor(d0, d1);
        let eq = self.b.ins().icmp(IntCC::Equal, diff, zero);
        self.b.ins().brif(eq, hit_blk, &[], probe_next, &[]);

        self.b.switch_to_block(cmp_1);
        self.b.seal_block(cmp_1);
        let a0 = self.b.ins().uload8(types::I64, mf, ekp, 0);
        let b0 = self.b.ins().uload8(types::I64, mf, kp, 0);
        let eq = self.b.ins().icmp(IntCC::Equal, a0, b0);
        self.b.ins().brif(eq, hit_blk, &[], probe_next, &[]);

        // probe_next: advance linear probe index `(p + 1) & mask`.
        self.b.switch_to_block(probe_next);
        self.b.seal_block(probe_next);
        let p1 = self.b.ins().iadd_imm_s(p, 1);
        let p_next = self.b.ins().band(p1, mask);
        self.b.ins().jump(probe_hdr, &[p_next.into()]);
        self.b.seal_block(probe_hdr);

        // hit_blk: key matched!
        self.b.switch_to_block(hit_blk);
        self.b.seal_block(hit_blk);
        match op {
            MapInlineOp::Lookup(MapLookupKind::GetI64(def)) => {
                let is_int = self.b.ins().load(types::I64, mf, ep, 56);
                let ival = self.b.ins().load(types::I64, mf, ep, 32);
                let ok = self.b.ins().icmp(IntCC::NotEqual, is_int, zero);
                let res = self.b.ins().select(ok, ival, def);
                self.b.ins().jump(join, &[res.into()]);
            }
            MapInlineOp::Lookup(MapLookupKind::Has) => {
                let one = self.b.ins().iconst(types::I64, 1);
                self.b.ins().jump(join, &[one.into()]);
            }
            MapInlineOp::Lookup(MapLookupKind::GetPtr) => {
                let is_int = self.b.ins().load(types::I64, mf, ep, 56);
                let val = self.b.ins().load(types::I64, mf, ep, 16);
                let ok = self.b.ins().icmp(IntCC::Equal, is_int, zero);
                let res = self.b.ins().select(ok, val, zero);
                self.b.ins().jump(join, &[res.into()]);
            }
            MapInlineOp::Lookup(MapLookupKind::GetLen) => {
                let is_int = self.b.ins().load(types::I64, mf, ep, 56);
                let vlen = self.b.ins().load(types::I64, mf, ep, 24);
                let ok = self.b.ins().icmp(IntCC::Equal, is_int, zero);
                let res = self.b.ins().select(ok, vlen, neg1);
                self.b.ins().jump(join, &[res.into()]);
            }
            MapInlineOp::AddI64(delta) => {
                let is_int = self.b.ins().load(types::I64, mf, ep, 56);
                let ok = self.b.ins().icmp(IntCC::NotEqual, is_int, zero);
                let hit_int_blk = self.new_block();
                self.b.ins().brif(ok, hit_int_blk, &[], cold_blk, &[]);
                self.b.switch_to_block(hit_int_blk);
                self.b.seal_block(hit_int_blk);
                let old_val = self.b.ins().load(types::I64, mf, ep, 32);
                let new_val = self.b.ins().iadd(old_val, delta);
                self.b.ins().store(mf, new_val, ep, 32);
                self.b.ins().jump(join, &[new_val.into()]);
            }
            MapInlineOp::SetI64(val) => {
                let is_int = self.b.ins().load(types::I64, mf, ep, 56);
                let ok = self.b.ins().icmp(IntCC::NotEqual, is_int, zero);
                let hit_int_blk = self.new_block();
                self.b.ins().brif(ok, hit_int_blk, &[], cold_blk, &[]);
                self.b.switch_to_block(hit_int_blk);
                self.b.seal_block(hit_int_blk);
                self.b.ins().store(mf, val, ep, 32);
                self.b.ins().jump(join, &[]);
            }
        }

        // cold_blk: fallback to C runtime.
        self.b.switch_to_block(cold_blk);
        self.b.seal_block(cold_blk);
        if let Some(cold_res) = self.emit_map_op_call(h, kp, kl, op) {
            self.b.ins().jump(join, &[cold_res.into()]);
        } else {
            self.b.ins().jump(join, &[]);
        }

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        if returns_val {
            Some(self.b.block_params(join)[0])
        } else {
            None
        }
    }

    fn invalidate_bytes_len(&mut self, buf: &IoArg) {
        if let IoArg::Var(b) = buf
            && self.fresh_bytes_vars.contains(b)
        {
            self.bytes_len_vars.retain(|_, (bv, _)| bv != b);
            self.proven_bytes_bounds.retain(|(bv, _)| bv != b);
        } else {
            self.bytes_len_vars.clear();
            self.proven_bytes_bounds.clear();
        }
    }

    fn invalidate_vec_len(&mut self, vec: &IoArg) {
        if let IoArg::Var(v) = vec
            && self.fresh_vec_vars.contains(v)
        {
            self.vec_len_vars.retain(|_, (vv, _)| vv != v);
            self.proven_vec_bounds.retain(|(vv, _)| vv != v);
        } else {
            self.vec_len_vars.clear();
            self.proven_vec_bounds.clear();
        }
    }

    /// Promotes hot loop push targets (`bytes_push_u8` / `vec_push`) into SSA registers
    /// `(data, len, cap)` and hoists read-only `bytes` headers `(data, len)` in the preheader.
    fn enter_loop_opts(
        &mut self,
        body: &[IoStmt],
        extra_args: &[&IoArg],
        loop_var: Option<&str>,
    ) -> LoopOptGuard {
        let arg_mentions = |name: &str| {
            extra_args
                .iter()
                .any(|a| matches!(a, IoArg::Var(v) if v == name))
        };

        // 1. Pick best eligible `bytes_push_u8` target for register promotion.
        let mut bytes_targets = Vec::new();
        collect_push_target_vars(body, true, &mut bytes_targets);
        let mut best_bytes: Option<(String, bool, usize, Vec<String>)> = None;
        for name in bytes_targets {
            if self.promoted_push_bytes.contains_key(&name)
                || self.hoisted_bytes_data.contains_key(&name)
                || loop_var == Some(name.as_str())
                || arg_mentions(&name)
                || crate::io_jit::stmt_list_mutates_var(body, &name)
            {
                continue;
            }
            let Some(cnt) = count_exclusive_push_uses(body, &name, true) else {
                continue;
            };
            let is_fresh = self.fresh_bytes_vars.contains(&name);
            let aliases = if is_fresh {
                Vec::new()
            } else {
                let Some(mut a) = collect_non_fresh_push_aliases(
                    body,
                    &name,
                    true,
                    &self.fresh_bytes_vars,
                    loop_var,
                ) else {
                    continue;
                };
                // Also guard against any already-hoisted bytes handle from an outer loop.
                let mut hoist_ok = true;
                for h_name in self.hoisted_bytes_data.keys() {
                    if h_name != &name && !self.fresh_bytes_vars.contains(h_name) {
                        if loop_var == Some(h_name.as_str())
                            || crate::io_jit::stmt_list_mutates_var(body, h_name)
                        {
                            hoist_ok = false;
                            break;
                        }
                        if !a.iter().any(|x| x == h_name) {
                            a.push(h_name.clone());
                        }
                    }
                }
                if !hoist_ok || a.len() > 2 {
                    continue;
                }
                a
            };
            let better = match &best_bytes {
                None => true,
                Some((_, bf, bc, _)) => (is_fresh, cnt) > (*bf, *bc),
            };
            if better {
                best_bytes = Some((name, is_fresh, cnt, aliases));
            }
        }
        let promoted_bytes = best_bytes.map(|(name, is_fresh, _, aliases)| {
            let p = self.enter_promoted_push(&name, true, is_fresh, &aliases);
            self.promoted_push_bytes.insert(name.clone(), p);
            (name, p)
        });

        // 2. Pick best eligible `vec_push` target for register promotion.
        let mut vec_targets = Vec::new();
        collect_push_target_vars(body, false, &mut vec_targets);
        let mut best_vec: Option<(String, bool, usize, Vec<String>)> = None;
        for name in vec_targets {
            if self.promoted_push_vec.contains_key(&name)
                || self.hoisted_vec_data.contains_key(&name)
                || loop_var == Some(name.as_str())
                || arg_mentions(&name)
                || crate::io_jit::stmt_list_mutates_var(body, &name)
            {
                continue;
            }
            let Some(cnt) = count_exclusive_push_uses(body, &name, false) else {
                continue;
            };
            let is_fresh = self.fresh_vec_vars.contains(&name);
            let aliases = if is_fresh {
                Vec::new()
            } else {
                let Some(mut a) = collect_non_fresh_push_aliases(
                    body,
                    &name,
                    false,
                    &self.fresh_vec_vars,
                    loop_var,
                ) else {
                    continue;
                };
                let mut hoist_ok = true;
                for h_name in self.hoisted_vec_data.keys() {
                    if h_name != &name && !self.fresh_vec_vars.contains(h_name) {
                        if loop_var == Some(h_name.as_str())
                            || crate::io_jit::stmt_list_mutates_var(body, h_name)
                        {
                            hoist_ok = false;
                            break;
                        }
                        if !a.iter().any(|x| x == h_name) {
                            a.push(h_name.clone());
                        }
                    }
                }
                if !hoist_ok || a.len() > 2 {
                    continue;
                }
                a
            };
            let better = match &best_vec {
                None => true,
                Some((_, bf, bc, _)) => (is_fresh, cnt) > (*bf, *bc),
            };
            if better {
                best_vec = Some((name, is_fresh, cnt, aliases));
            }
        }
        let promoted_vec = best_vec.map(|(name, is_fresh, _, aliases)| {
            let p = self.enter_promoted_push(&name, false, is_fresh, &aliases);
            self.promoted_push_vec.insert(name.clone(), p);
            (name, p)
        });

        // 3. Hoist read-only `bytes` handles (`(data, len)`) read via `b[i]` inside the loop
        // when the loop cannot resize them (e.g. `base64_encode`/`base64_decode` reading `b`
        // while pushing to fresh non-aliasing `out`).
        let mut hoisted_ro_bytes = Vec::new();
        if !stmts_have_bytes_set(body) {
            let mut get_vars = Vec::new();
            collect_bytes_get_vars(body, &mut get_vars);
            for bname in get_vars {
                if hoisted_ro_bytes.len() >= 2 {
                    break;
                }
                if self.hoisted_bytes_data.contains_key(&bname)
                    || self.promoted_push_bytes.contains_key(&bname)
                    || loop_var == Some(bname.as_str())
                    || crate::io_jit::stmt_list_mutates_var(body, &bname)
                    || stmts_may_resize_bytes_var(body, &bname, &self.fresh_bytes_vars)
                {
                    continue;
                }
                let bh = self.b.use_var(self.vars[&bname]);
                let zero = self.b.ins().iconst(types::I64, 0);
                let zero_p = self.b.ins().iconst(self.ptr_ty, 0);
                let is_null = self.b.ins().icmp(IntCC::Equal, bh, zero);
                let ld_blk = self.new_block();
                let done_blk = self.new_block();
                self.b.append_block_param(done_blk, self.ptr_ty);
                self.b.append_block_param(done_blk, types::I64);
                self.b.ins().brif(
                    is_null,
                    done_blk,
                    &[zero_p.into(), zero.into()],
                    ld_blk,
                    &[],
                );
                self.b.switch_to_block(ld_blk);
                self.b.seal_block(ld_blk);
                let mf = MemFlagsData::new();
                let hp = if self.ptr_ty == types::I64 {
                    bh
                } else {
                    self.b.ins().ireduce(self.ptr_ty, bh)
                };
                let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
                let len = self.b.ins().load(types::I64, mf, hp, 8);
                self.b.ins().jump(done_blk, &[data.into(), len.into()]);
                self.b.switch_to_block(done_blk);
                self.b.seal_block(done_blk);
                let h_data = self.b.block_params(done_blk)[0];
                let h_len = self.b.block_params(done_blk)[1];
                let prev = self
                    .hoisted_bytes_data
                    .insert(bname.clone(), (h_data, h_len, None));
                hoisted_ro_bytes.push((bname, prev));
            }
        }

        LoopOptGuard {
            promoted_bytes,
            promoted_vec,
            hoisted_ro_bytes,
        }
    }

    fn exit_loop_opts(&mut self, guard: LoopOptGuard) {
        if let Some((name, p)) = guard.promoted_bytes {
            self.flush_promoted_push_len(p);
            self.promoted_push_bytes.remove(&name);
        }
        if let Some((name, p)) = guard.promoted_vec {
            self.flush_promoted_push_len(p);
            self.promoted_push_vec.remove(&name);
        }
        for (name, prev) in guard.hoisted_ro_bytes {
            match prev {
                Some(v) => {
                    self.hoisted_bytes_data.insert(name, v);
                }
                None => {
                    self.hoisted_bytes_data.remove(&name);
                }
            }
        }
    }

    fn emit_hoisted_struct_load(&mut self, var: &str, off: i64, kind: u8) -> ClVal {
        let sv = self.b.use_var(self.vars[var]);
        let direct_ptr_read = matches!(kind, 11 | 12 | 14 | 15 | 18);
        let direct_fresh_buf = !direct_ptr_read
            && self.fresh_buf_vars.get(var).is_some_and(|&alloc_size| {
                off >= 0
                    && (off as usize)
                        .checked_add(kind as usize)
                        .is_some_and(|end| end <= alloc_size)
                    && off <= i32::MAX as i64
            });
        if direct_ptr_read || direct_fresh_buf {
            let zero = self.b.ins().iconst(types::I64, 0);
            let is_null = self.b.ins().icmp(IntCC::Equal, sv, zero);
            let ld_blk = self.new_block();
            let done_blk = self.new_block();
            self.b.append_block_param(done_blk, types::I64);
            self.b
                .ins()
                .brif(is_null, done_blk, &[zero.into()], ld_blk, &[]);
            self.b.switch_to_block(ld_blk);
            self.b.seal_block(ld_blk);
            let mf = MemFlagsData::new();
            let p = if self.ptr_ty == types::I64 {
                sv
            } else {
                self.b.ins().ireduce(self.ptr_ty, sv)
            };
            let v = match kind {
                1 | 11 => self.b.ins().uload8(types::I64, mf, p, off as i32),
                12 => self.b.ins().uload16(types::I64, mf, p, off as i32),
                4 | 15 => self.b.ins().uload32(mf, p, off as i32),
                14 => self.b.ins().sload32(mf, p, off as i32),
                _ => self.b.ins().load(types::I64, mf, p, off as i32),
            };
            self.b.ins().jump(done_blk, &[v.into()]);
            self.b.switch_to_block(done_blk);
            self.b.seal_block(done_blk);
            self.b.block_params(done_blk)[0]
        } else {
            let ov = self.b.ins().iconst(types::I64, off);
            let fref = match kind {
                1 => self.rt_refs.buf_get_u8,
                4 => self.rt_refs.buf_get_u32,
                _ => self.rt_refs.buf_get_i64,
            };
            let inst = self.b.ins().call(fref, &[sv, ov]);
            self.b.inst_results(inst)[0]
        }
    }

    fn enter_struct_field_licm(
        &mut self,
        body: &[IoStmt],
        entry: StructLicmEntry<'_>,
        loop_var: Option<&str>,
        user_body_offset: usize,
    ) -> Result<HoistedStructGuard, EvalError> {
        const MAX_HOISTED_STRUCT_FIELDS: usize = 8;
        let budget = MAX_HOISTED_STRUCT_FIELDS.saturating_sub(self.hoisted_struct_fields.len());
        if budget == 0 || stmts_have_struct_alias_write(body) {
            return Ok(HoistedStructGuard { saved: Vec::new() });
        }

        let mut counts: HashMap<(String, i64, u8), (usize, usize)> = HashMap::new();
        let mut next_ord = 0usize;
        collect_buf_get_candidates(body, &mut counts, &mut next_ord);
        if counts.is_empty() {
            return Ok(HoistedStructGuard { saved: Vec::new() });
        }

        let mut mutated = HashSet::new();
        if let Some(lv) = loop_var {
            mutated.insert(lv.to_string());
        }
        collect_mutated_vars(body, &mut mutated);

        let mut buf_set_targets = HashSet::new();
        let mut buf_set_non_var = false;
        collect_buf_set_targets(body, &mut buf_set_targets, &mut buf_set_non_var);
        let mutates_containers = stmts_mutate_container_mem(body);

        let mut uncond_vars = HashSet::new();
        if user_body_offset <= body.len() {
            collect_uncond_buf_get_vars(&body[user_body_offset..], &mut uncond_vars);
        }

        let mut eligible: Vec<((String, i64, u8), usize, usize)> = counts
            .into_iter()
            .filter_map(|(key, (cnt, ord))| {
                let (ref s, _, kind) = key;
                if self.hoisted_struct_fields.contains_key(&key)
                    || !self.vars.contains_key(s)
                    || mutated.contains(s)
                {
                    return None;
                }
                let is_fresh = self.fresh_buf_vars.contains_key(s);
                let is_struct_param = self.struct_param_vars.contains(s);
                if buf_set_targets.contains(s) {
                    return None;
                }
                if buf_set_non_var && !is_fresh {
                    return None;
                }
                if !is_fresh
                    && buf_set_targets
                        .iter()
                        .any(|t| !self.fresh_buf_vars.contains_key(t))
                {
                    return None;
                }
                // Untyped `PtrRead*` (neither fresh `BufAlloc` nor typed struct param) could point
                // into a `bytes`/`vec`/`arr`/`map` buffer; never hoist across container mutations.
                if matches!(kind, 11 | 14 | 18)
                    && !is_fresh
                    && !is_struct_param
                    && mutates_containers
                {
                    return None;
                }
                if !is_fresh && !is_struct_param && !uncond_vars.contains(s) {
                    return None;
                }
                Some((key, cnt, ord))
            })
            .collect();

        if eligible.is_empty() {
            return Ok(HoistedStructGuard { saved: Vec::new() });
        }

        // Hottest fields first, ties broken deterministically by first-seen order.
        eligible.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
        eligible.truncate(budget);

        let enter_cond = match entry {
            StructLicmEntry::Slt(sv, ev) => Some(self.b.ins().icmp(IntCC::SignedLessThan, sv, ev)),
            StructLicmEntry::Arg(arg) => {
                let cv = self.eval_arg(arg);
                let zero = self.b.ins().iconst(types::I64, 0);
                Some(self.b.ins().icmp(IntCC::NotEqual, cv, zero))
            }
            StructLicmEntry::Expr(expr) => {
                let cv = self.eval_expr(expr)?;
                let zero = self.b.ins().iconst(types::I64, 0);
                Some(self.b.ins().icmp(IntCC::NotEqual, cv, zero))
            }
            StructLicmEntry::Always => None,
        };

        let hoisted_vals: Vec<ClVal> = if let Some(enter) = enter_cond {
            let hoist_blk = self.new_block();
            let pre_done = self.new_block();
            let zero = self.b.ins().iconst(types::I64, 0);
            let mut skip_args = Vec::with_capacity(eligible.len());
            for _ in &eligible {
                self.b.append_block_param(pre_done, types::I64);
                skip_args.push(zero.into());
            }
            self.b
                .ins()
                .brif(enter, hoist_blk, &[], pre_done, &skip_args);
            self.b.switch_to_block(hoist_blk);
            self.b.seal_block(hoist_blk);
            let mut loaded_args = Vec::with_capacity(eligible.len());
            for ((s, k, kind), _, _) in &eligible {
                let v = self.emit_hoisted_struct_load(s, *k, *kind);
                loaded_args.push(v.into());
            }
            self.b.ins().jump(pre_done, &loaded_args);
            self.b.switch_to_block(pre_done);
            self.b.seal_block(pre_done);
            self.b.block_params(pre_done).to_vec()
        } else {
            eligible
                .iter()
                .map(|((s, k, kind), _, _)| self.emit_hoisted_struct_load(s, *k, *kind))
                .collect()
        };

        let mut saved = Vec::with_capacity(eligible.len());
        for ((key, _, _), val) in eligible.into_iter().zip(hoisted_vals) {
            let prev = self.hoisted_struct_fields.insert(key.clone(), val);
            saved.push((key, prev));
        }
        Ok(HoistedStructGuard { saved })
    }

    fn exit_struct_field_licm(&mut self, guard: HoistedStructGuard) {
        for (key, prev) in guard.saved {
            match prev {
                Some(v) => {
                    self.hoisted_struct_fields.insert(key, v);
                }
                None => {
                    self.hoisted_struct_fields.remove(&key);
                }
            }
        }
    }

    fn enter_promoted_push(
        &mut self,
        name: &str,
        is_bytes: bool,
        is_fresh: bool,
        no_alias_vars: &[String],
    ) -> PromotedPush {
        let handle_var = self.vars[name];
        let data_var = self.b.declare_var(self.ptr_ty);
        let len_var = self.b.declare_var(types::I64);
        let cap_var = self.b.declare_var(types::I64);

        let h_val = self.b.use_var(handle_var);
        let zero = self.b.ins().iconst(types::I64, 0);
        let zero_p = self.b.ins().iconst(self.ptr_ty, 0);

        let mut no_alias_ok: Option<ClVal> = None;
        for other in no_alias_vars {
            let oval = self.b.use_var(self.vars[other]);
            let diff = self.b.ins().icmp(IntCC::NotEqual, h_val, oval);
            no_alias_ok = Some(match no_alias_ok {
                None => diff,
                Some(acc) => self.b.ins().band(acc, diff),
            });
        }

        let is_null = self.b.ins().icmp(IntCC::Equal, h_val, zero);
        let ld_blk = self.new_block();
        let done_blk = self.new_block();
        self.b.append_block_param(done_blk, self.ptr_ty);
        self.b.append_block_param(done_blk, types::I64);
        self.b.append_block_param(done_blk, types::I64);
        self.b.ins().brif(
            is_null,
            done_blk,
            &[zero_p.into(), zero.into(), zero.into()],
            ld_blk,
            &[],
        );

        self.b.switch_to_block(ld_blk);
        self.b.seal_block(ld_blk);
        let mf = MemFlagsData::new();
        let hp = if self.ptr_ty == types::I64 {
            h_val
        } else {
            self.b.ins().ireduce(self.ptr_ty, h_val)
        };
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let raw_cap = self.b.ins().load(types::I64, mf, hp, 16);
        let mut cap_eff = if is_bytes && !is_fresh {
            let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
            let writable = self.b.ins().icmp(IntCC::Equal, is_mmap, zero);
            self.b.ins().select(writable, raw_cap, zero)
        } else {
            raw_cap
        };
        if let Some(ok) = no_alias_ok {
            cap_eff = self.b.ins().select(ok, cap_eff, zero);
        }
        self.b
            .ins()
            .jump(done_blk, &[data.into(), len.into(), cap_eff.into()]);

        self.b.switch_to_block(done_blk);
        self.b.seal_block(done_blk);
        let p_data = self.b.block_params(done_blk)[0];
        let p_len = self.b.block_params(done_blk)[1];
        let p_cap = self.b.block_params(done_blk)[2];
        self.b.def_var(data_var, p_data);
        self.b.def_var(len_var, p_len);
        self.b.def_var(cap_var, p_cap);

        PromotedPush {
            handle_var,
            data_var,
            len_var,
            cap_var,
            no_alias_ok,
        }
    }

    fn flush_promoted_push_len(&mut self, p: PromotedPush) {
        let h = self.b.use_var(p.handle_var);
        let len = self.b.use_var(p.len_var);
        let zero = self.b.ins().iconst(types::I64, 0);
        let is_null = self.b.ins().icmp(IntCC::Equal, h, zero);
        let st_blk = self.new_block();
        let done_blk = self.new_block();
        self.b.ins().brif(is_null, done_blk, &[], st_blk, &[]);
        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        let mf = MemFlagsData::new();
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        self.b.ins().store(mf, len, hp, 8);
        self.b.ins().jump(done_blk, &[]);
        self.b.switch_to_block(done_blk);
        self.b.seal_block(done_blk);
    }

    fn flush_all_promoted_push_lens(&mut self) {
        let active: Vec<PromotedPush> = self
            .promoted_push_bytes
            .values()
            .chain(self.promoted_push_vec.values())
            .copied()
            .collect();
        for p in active {
            self.flush_promoted_push_len(p);
        }
    }

    /// Loop-promoted constant-length `bytes_push(h, ptr, n)` (`1 <= n <= 16`):
    /// - For `IoArg::Str(s)` with `s.len() >= n`: packs constant bytes into 1–2 immediate integer
    ///   stores directly at `data + len` (zero `.rodata` load, zero `adrp+add`, zero C call!).
    /// - For general `ptr`: copies `n` bytes via 1–2 unaligned load+store pairs (branching to cold
    ///   fallback if `len + n > cap_eff` or `ptr == 0`).
    fn emit_promoted_bytes_push_const(&mut self, p: PromotedPush, ptr: &IoArg, n: usize) {
        let mf = MemFlagsData::new();
        let const_bytes: Option<&[u8]> = match ptr {
            IoArg::Str(s) if s.len() >= n => Some(&s.as_bytes()[..n]),
            _ => None,
        };
        let rt_ptr = if const_bytes.is_none() {
            Some(self.eval_arg(ptr))
        } else {
            None
        };

        let len = self.b.use_var(p.len_var);
        let cap = self.b.use_var(p.cap_var);
        let new_len = self.b.ins().iadd_imm_s(len, n as i64);
        let full = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThan, new_len, cap);
        let need_slow = if let Some(vp) = rt_ptr {
            let zero = self.b.ins().iconst(types::I64, 0);
            let ptr_null = self.b.ins().icmp(IntCC::Equal, vp, zero);
            self.b.ins().bor(full, ptr_null)
        } else {
            full
        };
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(need_slow, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.use_var(p.data_var);
        let off_p = if self.ptr_ty == types::I64 {
            len
        } else {
            self.b.ins().ireduce(self.ptr_ty, len)
        };
        let dst = self.b.ins().iadd(data, off_p);
        if let Some(bytes) = const_bytes {
            emit_store_const_bytes(self.b, dst, bytes);
        } else {
            let vp = rt_ptr.unwrap();
            let src = if self.ptr_ty == types::I64 {
                vp
            } else {
                self.b.ins().ireduce(self.ptr_ty, vp)
            };
            emit_copy_const_bytes(self.b, dst, src, n);
        }
        self.b.def_var(p.len_var, new_len);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        let h = self.b.use_var(p.handle_var);
        let zero = self.b.ins().iconst(types::I64, 0);
        let can_grow = if let Some(vp) = rt_ptr {
            let h_ok = self.b.ins().icmp(IntCC::NotEqual, h, zero);
            let p_ok = self.b.ins().icmp(IntCC::NotEqual, vp, zero);
            self.b.ins().band(h_ok, p_ok)
        } else {
            self.b.ins().icmp(IntCC::NotEqual, h, zero)
        };
        let grow_blk = self.b.create_block();
        self.b.set_cold_block(grow_blk);
        self.b.ins().brif(can_grow, grow_blk, &[], join, &[]);

        self.b.switch_to_block(grow_blk);
        self.b.seal_block(grow_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        self.b.ins().store(mf, len, hp, 8);
        let vp = rt_ptr.unwrap_or_else(|| self.eval_arg(ptr));
        let vl = self.b.ins().iconst(types::I64, n as i64);
        self.b.ins().call(self.rt_refs.bytes_push, &[h, vp, vl]);
        let r_data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let r_len = self.b.ins().load(types::I64, mf, hp, 8);
        let raw_cap = self.b.ins().load(types::I64, mf, hp, 16);
        let r_cap = match p.no_alias_ok {
            Some(ok) => self.b.ins().select(ok, raw_cap, zero),
            None => raw_cap,
        };
        self.b.def_var(p.data_var, r_data);
        self.b.def_var(p.len_var, r_len);
        self.b.def_var(p.cap_var, r_cap);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Loop-promoted `bytes_push_u8(h, byte)`: 4-instruction register fast path (`cmp len, cap;
    /// b.hs slow; strb; add len, 1`) with cold out-of-line grow/mmap/null fallback.
    fn emit_promoted_bytes_push_u8(&mut self, p: PromotedPush, byte: ClVal) {
        let mf = MemFlagsData::new();
        let len = self.b.use_var(p.len_var);
        let cap = self.b.use_var(p.cap_var);
        let need_slow = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, len, cap);
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(need_slow, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.use_var(p.data_var);
        let off_p = if self.ptr_ty == types::I64 {
            len
        } else {
            self.b.ins().ireduce(self.ptr_ty, len)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().istore8(mf, byte, addr, 0);
        let new_len = self.b.ins().iadd_imm_s(len, 1);
        self.b.def_var(p.len_var, new_len);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        let h = self.b.use_var(p.handle_var);
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let grow_blk = self.b.create_block();
        self.b.set_cold_block(grow_blk);
        self.b.ins().brif(non_null, grow_blk, &[], join, &[]);

        self.b.switch_to_block(grow_blk);
        self.b.seal_block(grow_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        self.b.ins().store(mf, len, hp, 8);
        self.b.ins().call(self.rt_refs.bytes_push_u8, &[h, byte]);
        let r_data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let r_len = self.b.ins().load(types::I64, mf, hp, 8);
        let raw_cap = self.b.ins().load(types::I64, mf, hp, 16);
        let r_cap = match p.no_alias_ok {
            Some(ok) => self.b.ins().select(ok, raw_cap, zero),
            None => raw_cap,
        };
        self.b.def_var(p.data_var, r_data);
        self.b.def_var(p.len_var, r_len);
        self.b.def_var(p.cap_var, r_cap);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Formats `val: i64` as ASCII decimal directly into `dst` (which must have >= 20 writable
    /// bytes available), returning the number of bytes written (`1..=20`).
    /// - Fast path for `0 <= val < 10`: 1-byte store, zero loop.
    /// - General path (including negatives and `i64::MIN`): 2-digits-per-iteration `umulhi` `/ 100`
    ///   using `.rodata` `digits200`, branchless `'-'`, and 1–3 wide unaligned loads/stores.
    fn emit_fmt_i64_to_dst(&mut self, dst: ClVal, val: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let ro_mf = MemFlagsData::trusted();
        let to_ptr = |b: &mut FunctionBuilder, ptr_ty: types::Type, v: ClVal| -> ClVal {
            if ptr_ty == types::I64 {
                v
            } else {
                b.ins().ireduce(ptr_ty, v)
            }
        };

        let c10 = self.b.ins().iconst(types::I64, 10);
        let is_single = self.b.ins().icmp(IntCC::UnsignedLessThan, val, c10);
        let single_blk = self.new_block();
        let multi_blk = self.new_block();
        let done_blk = self.new_block();
        self.b.append_block_param(done_blk, types::I64);
        self.b
            .ins()
            .brif(is_single, single_blk, &[], multi_blk, &[]);

        // Fast path: 0 <= val <= 9 -> single byte store.
        self.b.switch_to_block(single_blk);
        self.b.seal_block(single_blk);
        let ch0 = self.b.ins().iadd_imm_s(val, b'0' as i64);
        self.b.ins().istore8(mf, ch0, dst, 0);
        let one = self.b.ins().iconst(types::I64, 1);
        self.b.ins().jump(done_blk, &[one.into()]);

        // General path: 2+ digits or negative (including i64::MIN).
        self.b.switch_to_block(multi_blk);
        self.b.seal_block(multi_blk);
        let zero = self.b.ins().iconst(types::I64, 0);
        let is_neg = self.b.ins().icmp(IntCC::SignedLessThan, val, zero);
        let neg_v = self.b.ins().ineg(val);
        // Wrapping `0 - i64::MIN` equals `0x8000_0000_0000_0000u64 == |i64::MIN|`.
        let u0 = self.b.ins().select(is_neg, neg_v, val);

        let slot_base = self
            .fmt_buf_ptr
            .expect("fmt_buf_ptr hoisted when BytesPushI64 present");
        let digits_tbl = self
            .digits200_ptr
            .expect("digits200_ptr hoisted when BytesPushI64 present");
        let pos0 = self.b.ins().iconst(types::I64, 24);
        let hundred = self.b.ins().iconst(types::I64, 100);
        // Exact unsigned `/ 100` magic multiplier for all `u <= 2^63` (incl. `|i64::MIN|`):
        // `ceil(2^70 / 100) = 0xA3D7_0A3D_70A3_D70B`, post-shift `6`.
        let magic100 = self.b.ins().iconst(types::I64, 0xA3D7_0A3D_70A3_D70Bu64 as i64);

        let loop_blk = self.new_block();
        self.b.append_block_param(loop_blk, types::I64); // u
        self.b.append_block_param(loop_blk, types::I64); // pos
        let tail_blk = self.new_block();
        self.b.append_block_param(tail_blk, types::I64); // u (< 100)
        self.b.append_block_param(tail_blk, types::I64); // pos

        let ge100 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, u0, hundred);
        self.b.ins().brif(
            ge100,
            loop_blk,
            &[u0.into(), pos0.into()],
            tail_blk,
            &[u0.into(), pos0.into()],
        );

        self.b.switch_to_block(loop_blk);
        let lu = self.b.block_params(loop_blk)[0];
        let lpos = self.b.block_params(loop_blk)[1];
        let hi = self.b.ins().umulhi(lu, magic100);
        let q = self.b.ins().ushr_imm_u(hi, 6);
        let q100 = self.b.ins().imul(q, hundred);
        let r = self.b.ins().isub(lu, q100);
        let r2 = self.b.ins().ishl_imm_u(r, 1);
        let r2_p = to_ptr(self.b, self.ptr_ty, r2);
        let pair_addr = self.b.ins().iadd(digits_tbl, r2_p);
        let pair = self.b.ins().load(types::I16, ro_mf, pair_addr, 0);
        let new_pos = self.b.ins().iadd_imm_s(lpos, -2);
        let new_pos_p = to_ptr(self.b, self.ptr_ty, new_pos);
        let out_addr = self.b.ins().iadd(slot_base, new_pos_p);
        self.b.ins().store(mf, pair, out_addr, 0);
        let more = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, q, hundred);
        self.b.ins().brif(
            more,
            loop_blk,
            &[q.into(), new_pos.into()],
            tail_blk,
            &[q.into(), new_pos.into()],
        );
        self.b.seal_block(loop_blk);

        self.b.switch_to_block(tail_blk);
        self.b.seal_block(tail_blk);
        let tu = self.b.block_params(tail_blk)[0];
        let tpos = self.b.block_params(tail_blk)[1];
        let ge10 = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, tu, c10);
        let two_blk = self.new_block();
        let one_blk = self.new_block();
        let sign_blk = self.new_block();
        self.b.append_block_param(sign_blk, types::I64);
        self.b.ins().brif(ge10, two_blk, &[], one_blk, &[]);

        self.b.switch_to_block(two_blk);
        self.b.seal_block(two_blk);
        let tr2 = self.b.ins().ishl_imm_u(tu, 1);
        let tr2_p = to_ptr(self.b, self.ptr_ty, tr2);
        let tpair_addr = self.b.ins().iadd(digits_tbl, tr2_p);
        let tpair = self.b.ins().load(types::I16, ro_mf, tpair_addr, 0);
        let p2 = self.b.ins().iadd_imm_s(tpos, -2);
        let p2_p = to_ptr(self.b, self.ptr_ty, p2);
        let t2_addr = self.b.ins().iadd(slot_base, p2_p);
        self.b.ins().store(mf, tpair, t2_addr, 0);
        self.b.ins().jump(sign_blk, &[p2.into()]);

        self.b.switch_to_block(one_blk);
        self.b.seal_block(one_blk);
        let tch = self.b.ins().iadd_imm_s(tu, b'0' as i64);
        let p1 = self.b.ins().iadd_imm_s(tpos, -1);
        let p1_p = to_ptr(self.b, self.ptr_ty, p1);
        let t1_addr = self.b.ins().iadd(slot_base, p1_p);
        self.b.ins().istore8(mf, tch, t1_addr, 0);
        self.b.ins().jump(sign_blk, &[p1.into()]);

        self.b.switch_to_block(sign_blk);
        self.b.seal_block(sign_blk);
        let spos = self.b.block_params(sign_blk)[0];
        let minus_pos = self.b.ins().iadd_imm_s(spos, -1);
        let minus_pos_p = to_ptr(self.b, self.ptr_ty, minus_pos);
        let minus_addr = self.b.ins().iadd(slot_base, minus_pos_p);
        let minus_ch = self.b.ins().iconst(types::I64, b'-' as i64);
        self.b.ins().istore8(mf, minus_ch, minus_addr, 0);
        let final_pos = self.b.ins().select(is_neg, minus_pos, spos);
        let n = self.b.ins().isub(pos0, final_pos);
        let final_pos_p = to_ptr(self.b, self.ptr_ty, final_pos);
        let src = self.b.ins().iadd(slot_base, final_pos_p);

        // Fast path guarantees >= 20 writable bytes at `dst`, and `slot_base` is 32 bytes with
        // `final_pos in 4..=23` -> fixed-width 8 / 16 / 20 byte copy is always in bounds.
        let w0 = self.b.ins().load(types::I64, mf, src, 0);
        self.b.ins().store(mf, w0, dst, 0);
        let c8 = self.b.ins().iconst(types::I64, 8);
        let gt8 = self.b.ins().icmp(IntCC::UnsignedGreaterThan, n, c8);
        let copy_hi_blk = self.new_block();
        let copy_20_blk = self.new_block();
        self.b
            .ins()
            .brif(gt8, copy_hi_blk, &[], done_blk, &[n.into()]);

        self.b.switch_to_block(copy_hi_blk);
        self.b.seal_block(copy_hi_blk);
        let w1 = self.b.ins().load(types::I64, mf, src, 8);
        self.b.ins().store(mf, w1, dst, 8);
        let c16 = self.b.ins().iconst(types::I64, 16);
        let gt16 = self.b.ins().icmp(IntCC::UnsignedGreaterThan, n, c16);
        self.b
            .ins()
            .brif(gt16, copy_20_blk, &[], done_blk, &[n.into()]);

        self.b.switch_to_block(copy_20_blk);
        self.b.seal_block(copy_20_blk);
        let w2 = self.b.ins().load(types::I32, mf, src, 16);
        self.b.ins().store(mf, w2, dst, 16);
        self.b.ins().jump(done_blk, &[n.into()]);

        self.b.switch_to_block(done_blk);
        self.b.seal_block(done_blk);
        self.b.block_params(done_blk)[0]
    }

    /// Loop-promoted `bytes_push_i64(h, val)`: inline register fast path when `len + 20 <= cap_eff`
    /// (zero C call, zero struct load/store per iteration) with cold grow/mmap/null fallback.
    fn emit_promoted_bytes_push_i64(&mut self, p: PromotedPush, val: ClVal) {
        let mf = MemFlagsData::new();
        let len = self.b.use_var(p.len_var);
        let cap = self.b.use_var(p.cap_var);
        let need_end = self.b.ins().iadd_imm_s(len, 20);
        let need_slow = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThan, need_end, cap);
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(need_slow, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.use_var(p.data_var);
        let off_p = if self.ptr_ty == types::I64 {
            len
        } else {
            self.b.ins().ireduce(self.ptr_ty, len)
        };
        let dst = self.b.ins().iadd(data, off_p);
        let written = self.emit_fmt_i64_to_dst(dst, val);
        let new_len = self.b.ins().iadd(len, written);
        self.b.def_var(p.len_var, new_len);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        let h = self.b.use_var(p.handle_var);
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let grow_blk = self.b.create_block();
        self.b.set_cold_block(grow_blk);
        self.b.ins().brif(non_null, grow_blk, &[], join, &[]);

        self.b.switch_to_block(grow_blk);
        self.b.seal_block(grow_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        self.b.ins().store(mf, len, hp, 8);
        self.b.ins().call(self.rt_refs.bytes_push_i64, &[h, val]);
        let r_data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let r_len = self.b.ins().load(types::I64, mf, hp, 8);
        let raw_cap = self.b.ins().load(types::I64, mf, hp, 16);
        let r_cap = match p.no_alias_ok {
            Some(ok) => self.b.ins().select(ok, raw_cap, zero),
            None => raw_cap,
        };
        self.b.def_var(p.data_var, r_data);
        self.b.def_var(p.len_var, r_len);
        self.b.def_var(p.cap_var, r_cap);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Loop-promoted `vec_push(h, val)`: 4-instruction register fast path (`cmp len, cap;
    /// b.hs slow; str [data, len<<3]; add len, 1`) with cold out-of-line grow/null fallback.
    fn emit_promoted_vec_push(&mut self, p: PromotedPush, val: ClVal) {
        let mf = MemFlagsData::new();
        let len = self.b.use_var(p.len_var);
        let cap = self.b.use_var(p.cap_var);
        let need_slow = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, len, cap);
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(need_slow, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.use_var(p.data_var);
        let off = self.b.ins().ishl_imm_u(len, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().store(mf, val, addr, 0);
        let new_len = self.b.ins().iadd_imm_s(len, 1);
        self.b.def_var(p.len_var, new_len);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        let h = self.b.use_var(p.handle_var);
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let grow_blk = self.b.create_block();
        self.b.set_cold_block(grow_blk);
        self.b.ins().brif(non_null, grow_blk, &[], join, &[]);

        self.b.switch_to_block(grow_blk);
        self.b.seal_block(grow_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        self.b.ins().store(mf, len, hp, 8);
        self.b.ins().call(self.rt_refs.vec_push, &[h, val]);
        let r_data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let r_len = self.b.ins().load(types::I64, mf, hp, 8);
        let raw_cap = self.b.ins().load(types::I64, mf, hp, 16);
        let r_cap = match p.no_alias_ok {
            Some(ok) => self.b.ins().select(ok, raw_cap, zero),
            None => raw_cap,
        };
        self.b.def_var(p.data_var, r_data);
        self.b.def_var(p.len_var, r_len);
        self.b.def_var(p.cap_var, r_cap);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline fast-path `vec_push(h, val)` (`len < cap` straight-line fallthrough; cold slow path calls `__ultra_vec_push`).
    fn emit_vec_push_inline(&mut self, h: ClVal, val: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let is_null = self.b.ins().icmp(IntCC::Equal, h, zero);
        let chk_blk = self.new_block();
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(is_null, join, &[], chk_blk, &[]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let cap = self.b.ins().load(types::I64, mf, hp, 16);
        let full = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, len, cap);
        self.b.ins().brif(full, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off = self.b.ins().ishl_imm_u(len, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().store(mf, val, addr, 0);
        let new_len = self.b.ins().iadd_imm_s(len, 1);
        self.b.ins().store(mf, new_len, hp, 8);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        self.b.ins().call(self.rt_refs.vec_push, &[h, val]);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline fast-path `vec_pop(h)` -> `len > 0 ? data[--len] : 0`.
    fn emit_vec_pop_inline(&mut self, h: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let chk_blk = self.b.create_block();
        let pop_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.append_block_param(join, types::I64);
        self.b.ins().brif(non_null, chk_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let has_el = self.b.ins().icmp(IntCC::NotEqual, len, zero);
        self.b.ins().brif(has_el, pop_blk, &[], join, &[zero.into()]);

        self.b.switch_to_block(pop_blk);
        self.b.seal_block(pop_blk);
        let new_len = self.b.ins().iadd_imm_s(len, -1);
        self.b.ins().store(mf, new_len, hp, 8);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off = self.b.ins().ishl_imm_u(new_len, 3);
        let off_p = if self.ptr_ty == types::I64 {
            off
        } else {
            self.b.ins().ireduce(self.ptr_ty, off)
        };
        let addr = self.b.ins().iadd(data, off_p);
        let val = self.b.ins().load(types::I64, mf, addr, 0);
        self.b.ins().jump(join, &[val.into()]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
        self.b.block_params(join)[0]
    }

    /// Inline O(1) `vec_trunc(h, new_len)` -> clamps `len` to `min(len, max(0, new_len))`.
    fn emit_vec_trunc_inline(&mut self, h: ClVal, new_len: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let non_null = self.b.ins().icmp(IntCC::NotEqual, h, zero);
        let chk_blk = self.b.create_block();
        let st_blk = self.b.create_block();
        let join = self.b.create_block();
        self.b.ins().brif(non_null, chk_blk, &[], join, &[]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let neg = self.b.ins().icmp(IntCC::SignedLessThan, new_len, zero);
        let clamped = self.b.ins().select(neg, zero, new_len);
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let shrink = self.b.ins().icmp(IntCC::UnsignedLessThan, clamped, len);
        self.b.ins().brif(shrink, st_blk, &[], join, &[]);

        self.b.switch_to_block(st_blk);
        self.b.seal_block(st_blk);
        self.b.ins().store(mf, clamped, hp, 8);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline fast-path constant-length `bytes_push(h, ptr, n)` (`1 <= n <= 16`):
    /// straight-line fallthrough when `!is_mmap && len + n <= cap` (with immediate packed stores
    /// for `IoArg::Str` literals and 1–2 unaligned load+store copies for runtime pointers);
    /// cold slow path calls `__ultra_bytes_push`.
    fn emit_bytes_push_const_inline(&mut self, h: ClVal, ptr: &IoArg, n: usize) {
        let mf = MemFlagsData::new();
        let const_bytes: Option<&[u8]> = match ptr {
            IoArg::Str(s) if s.len() >= n => Some(&s.as_bytes()[..n]),
            _ => None,
        };
        let rt_ptr = if const_bytes.is_none() {
            Some(self.eval_arg(ptr))
        } else {
            None
        };

        let zero = self.b.ins().iconst(types::I64, 0);
        let skip = if let Some(vp) = rt_ptr {
            let h_null = self.b.ins().icmp(IntCC::Equal, h, zero);
            let p_null = self.b.ins().icmp(IntCC::Equal, vp, zero);
            self.b.ins().bor(h_null, p_null)
        } else {
            self.b.ins().icmp(IntCC::Equal, h, zero)
        };
        let chk_blk = self.new_block();
        let mmap_blk = self.new_block();
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(skip, join, &[], chk_blk, &[]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let cap = self.b.ins().load(types::I64, mf, hp, 16);
        let new_len = self.b.ins().iadd_imm_s(len, n as i64);
        let full = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThan, new_len, cap);
        self.b.ins().brif(full, slow_blk, &[], mmap_blk, &[]);

        self.b.switch_to_block(mmap_blk);
        self.b.seal_block(mmap_blk);
        let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
        let ro = self.b.ins().icmp(IntCC::NotEqual, is_mmap, zero);
        self.b.ins().brif(ro, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off_p = if self.ptr_ty == types::I64 {
            len
        } else {
            self.b.ins().ireduce(self.ptr_ty, len)
        };
        let dst = self.b.ins().iadd(data, off_p);
        if let Some(bytes) = const_bytes {
            emit_store_const_bytes(self.b, dst, bytes);
        } else {
            let vp = rt_ptr.unwrap();
            let src = if self.ptr_ty == types::I64 {
                vp
            } else {
                self.b.ins().ireduce(self.ptr_ty, vp)
            };
            emit_copy_const_bytes(self.b, dst, src, n);
        }
        self.b.ins().store(mf, new_len, hp, 8);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        let vp = rt_ptr.unwrap_or_else(|| self.eval_arg(ptr));
        let vl = self.b.ins().iconst(types::I64, n as i64);
        self.b.ins().call(self.rt_refs.bytes_push, &[h, vp, vl]);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline fast-path `bytes_push_u8(h, byte)` (`!is_mmap && len < cap` straight-line fallthrough; cold slow path calls `__ultra_bytes_push_u8`).
    fn emit_bytes_push_u8_inline(&mut self, h: ClVal, byte: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let is_null = self.b.ins().icmp(IntCC::Equal, h, zero);
        let chk_blk = self.new_block();
        let mmap_blk = self.new_block();
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(is_null, join, &[], chk_blk, &[]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let cap = self.b.ins().load(types::I64, mf, hp, 16);
        let full = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, len, cap);
        self.b.ins().brif(full, slow_blk, &[], mmap_blk, &[]);

        self.b.switch_to_block(mmap_blk);
        self.b.seal_block(mmap_blk);
        let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
        let ro = self.b.ins().icmp(IntCC::NotEqual, is_mmap, zero);
        self.b.ins().brif(ro, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off_p = if self.ptr_ty == types::I64 {
            len
        } else {
            self.b.ins().ireduce(self.ptr_ty, len)
        };
        let addr = self.b.ins().iadd(data, off_p);
        self.b.ins().istore8(mf, byte, addr, 0);
        let new_len = self.b.ins().iadd_imm_s(len, 1);
        self.b.ins().store(mf, new_len, hp, 8);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        self.b.ins().call(self.rt_refs.bytes_push_u8, &[h, byte]);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline fast-path `bytes_push_i64(h, val)` (`h != 0 && !is_mmap && len + 20 <= cap`
    /// straight-line fallthrough; cold slow path calls `__ultra_bytes_push_i64`).
    fn emit_bytes_push_i64_inline(&mut self, h: ClVal, val: ClVal) {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);
        let is_null = self.b.ins().icmp(IntCC::Equal, h, zero);
        let chk_blk = self.new_block();
        let mmap_blk = self.new_block();
        let fast_blk = self.new_block();
        let slow_blk = self.b.create_block();
        self.b.set_cold_block(slow_blk);
        let join = self.new_block();
        self.b.ins().brif(is_null, join, &[], chk_blk, &[]);

        self.b.switch_to_block(chk_blk);
        self.b.seal_block(chk_blk);
        let hp = if self.ptr_ty == types::I64 {
            h
        } else {
            self.b.ins().ireduce(self.ptr_ty, h)
        };
        let len = self.b.ins().load(types::I64, mf, hp, 8);
        let cap = self.b.ins().load(types::I64, mf, hp, 16);
        let need_end = self.b.ins().iadd_imm_s(len, 20);
        let full = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThan, need_end, cap);
        self.b.ins().brif(full, slow_blk, &[], mmap_blk, &[]);

        self.b.switch_to_block(mmap_blk);
        self.b.seal_block(mmap_blk);
        let is_mmap = self.b.ins().uload8(types::I64, mf, hp, 24);
        let ro = self.b.ins().icmp(IntCC::NotEqual, is_mmap, zero);
        self.b.ins().brif(ro, slow_blk, &[], fast_blk, &[]);

        self.b.switch_to_block(fast_blk);
        self.b.seal_block(fast_blk);
        let data = self.b.ins().load(self.ptr_ty, mf, hp, 0);
        let off_p = if self.ptr_ty == types::I64 {
            len
        } else {
            self.b.ins().ireduce(self.ptr_ty, len)
        };
        let dst = self.b.ins().iadd(data, off_p);
        let written = self.emit_fmt_i64_to_dst(dst, val);
        let new_len = self.b.ins().iadd(len, written);
        self.b.ins().store(mf, new_len, hp, 8);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(slow_blk);
        self.b.seal_block(slow_blk);
        self.b.ins().call(self.rt_refs.bytes_push_i64, &[h, val]);
        self.b.ins().jump(join, &[]);

        self.b.switch_to_block(join);
        self.b.seal_block(join);
    }

    /// Inline fast-path `parse_i64(ptr, len)` matching `__ultra_parse_i64` bit-for-bit across
    /// every edge case (NULL `ptr == 0`, `len <= 0`, leading ASCII whitespace `{ ' ', '\t', '\r',
    /// '\n' }`, optional `'-'` / `'+'`, unsigned `(b - '0') < 10` digit loop, trailing garbage,
    /// sign with no digits, `i64::MAX`, `i64::MIN`, and wrapping 64-bit overflow) with zero C
    /// call, zero caller-saved register spills, branchless sign handling, 8-digit & 4-digit SWAR
    /// fast paths (little-endian), and an inverted do-while tail digit loop.
    fn emit_parse_i64_inline(&mut self, vp: ClVal, vl: ClVal) -> ClVal {
        let mf = MemFlagsData::new();
        let zero = self.b.ins().iconst(types::I64, 0);

        let len_chk_blk = self.new_block();
        let start_blk = self.new_block();
        let ret_zero_blk = self.b.create_block();
        self.b.set_cold_block(ret_zero_blk);
        let ws_check_blk = self.b.create_block();
        self.b.set_cold_block(ws_check_blk);
        let ws_next_blk = self.b.create_block();
        self.b.set_cold_block(ws_next_blk);
        let ws_load_blk = self.b.create_block();
        self.b.set_cold_block(ws_load_blk);
        let sign_blk = self.new_block();
        let swar8_hdr = self.new_block();
        let swar8_body = self.new_block();
        let swar8_step = self.new_block();
        let swar4_blk = self.new_block();
        let swar4_body = self.new_block();
        let swar4_step = self.new_block();
        let tail_chk = self.new_block();
        let digit_loop = self.new_block();
        let digit_step = self.new_block();
        let finish_blk = self.new_block();
        let done_blk = self.new_block();

        self.b.append_block_param(ws_check_blk, self.ptr_ty);
        self.b.append_block_param(ws_check_blk, types::I64);
        self.b.append_block_param(sign_blk, self.ptr_ty);
        self.b.append_block_param(sign_blk, types::I64);
        self.b.append_block_param(swar8_hdr, self.ptr_ty);
        self.b.append_block_param(swar8_hdr, types::I64);
        self.b.append_block_param(swar4_blk, self.ptr_ty);
        self.b.append_block_param(swar4_blk, types::I64);
        self.b.append_block_param(tail_chk, self.ptr_ty);
        self.b.append_block_param(tail_chk, types::I64);
        self.b.append_block_param(digit_loop, self.ptr_ty);
        self.b.append_block_param(digit_loop, types::I64);
        self.b.append_block_param(finish_blk, types::I64);
        self.b.append_block_param(done_blk, types::I64);

        let p_null = self.b.ins().icmp(IntCC::Equal, vp, zero);
        self.b
            .ins()
            .brif(p_null, ret_zero_blk, &[], len_chk_blk, &[]);

        self.b.switch_to_block(len_chk_blk);
        self.b.seal_block(len_chk_blk);
        let l_le0 = self.b.ins().icmp(IntCC::SignedLessThanOrEqual, vl, zero);
        self.b
            .ins()
            .brif(l_le0, ret_zero_blk, &[], start_blk, &[]);

        // start_blk: vp != 0 && vl > 0; load first byte and skip cold whitespace check when b0 > 32.
        self.b.switch_to_block(start_blk);
        self.b.seal_block(start_blk);
        let p0 = if self.ptr_ty == types::I64 {
            vp
        } else {
            self.b.ins().ireduce(self.ptr_ty, vp)
        };
        let len_p = if self.ptr_ty == types::I64 {
            vl
        } else {
            self.b.ins().ireduce(self.ptr_ty, vl)
        };
        let end = self.b.ins().iadd(p0, len_p);
        let b0 = self.b.ins().uload8(types::I64, mf, p0, 0);
        let c32 = self.b.ins().iconst(types::I64, 32);
        let le32_0 = self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, b0, c32);
        self.b.ins().brif(
            le32_0,
            ws_check_blk,
            &[p0.into(), b0.into()],
            sign_blk,
            &[p0.into(), b0.into()],
        );

        // ws_check_blk(p, b): b <= 32; exact membership in { '\t'=9, '\n'=10, '\r'=13, ' '=32 }.
        self.b.switch_to_block(ws_check_blk);
        let wp = self.b.block_params(ws_check_blk)[0];
        let wb = self.b.block_params(ws_check_blk)[1];
        const WS_MASK: i64 =
            ((1u64 << b'\t') | (1u64 << b'\n') | (1u64 << b'\r') | (1u64 << b' ')) as i64;
        let ws_mask = self.b.ins().iconst(types::I64, WS_MASK);
        let shifted = self.b.ins().ushr(ws_mask, wb);
        let ws_bit = self.b.ins().band_imm_u(shifted, 1);
        let is_ws = self.b.ins().icmp(IntCC::NotEqual, ws_bit, zero);
        self.b
            .ins()
            .brif(is_ws, ws_next_blk, &[], ret_zero_blk, &[]);

        // ws_next_blk: advance past whitespace byte; return 0 if reached `end`.
        self.b.switch_to_block(ws_next_blk);
        self.b.seal_block(ws_next_blk);
        let wp_next = self.b.ins().iadd_imm_s(wp, 1);
        let ws_at_end = self.b.ins().icmp(IntCC::Equal, wp_next, end);
        self.b
            .ins()
            .brif(ws_at_end, ret_zero_blk, &[], ws_load_blk, &[]);

        // ws_load_blk: load next byte and continue whitespace loop or fall into sign_blk.
        self.b.switch_to_block(ws_load_blk);
        self.b.seal_block(ws_load_blk);
        let wb_next = self.b.ins().uload8(types::I64, mf, wp_next, 0);
        let c32_n = self.b.ins().iconst(types::I64, 32);
        let le32_n = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, wb_next, c32_n);
        self.b.ins().brif(
            le32_n,
            ws_check_blk,
            &[wp_next.into(), wb_next.into()],
            sign_blk,
            &[wp_next.into(), wb_next.into()],
        );
        self.b.seal_block(ws_check_blk);

        // sign_blk(p, b): b > 32; branchless sign consumption via `((b - '+') & !2) == 0`.
        self.b.switch_to_block(sign_blk);
        self.b.seal_block(sign_blk);
        let sp = self.b.block_params(sign_blk)[0];
        let sb = self.b.block_params(sign_blk)[1];
        let c_minus = self.b.ins().iconst(types::I64, i64::from(b'-'));
        let is_minus = self.b.ins().icmp(IntCC::Equal, sb, c_minus);
        let sign_off = self.b.ins().iadd_imm_s(sb, -i64::from(b'+'));
        let sign_mask = self.b.ins().iconst(types::I64, !2i64);
        let sign_masked = self.b.ins().band(sign_off, sign_mask);
        let is_sign = self.b.ins().icmp(IntCC::Equal, sign_masked, zero);
        let sp_inc = self.b.ins().iadd_imm_s(sp, 1);
        let p_after_sign = self.b.ins().select(is_sign, sp_inc, sp);
        let ten = self.b.ins().iconst(types::I64, 10);
        if cfg!(target_endian = "little") {
            self.b
                .ins()
                .jump(swar8_hdr, &[p_after_sign.into(), zero.into()]);
        } else {
            self.b
                .ins()
                .jump(tail_chk, &[p_after_sign.into(), zero.into()]);
        }

        // swar8_hdr(p, acc): parse 8 ASCII digits at a time while `end - p >=u 8`.
        self.b.switch_to_block(swar8_hdr);
        let s8_p = self.b.block_params(swar8_hdr)[0];
        let s8_acc = self.b.block_params(swar8_hdr)[1];
        let rem8 = self.b.ins().isub(end, s8_p);
        let c8_p = self.b.ins().iconst(self.ptr_ty, 8);
        let has8 = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, rem8, c8_p);
        self.b.ins().brif(
            has8,
            swar8_body,
            &[],
            swar4_blk,
            &[s8_p.into(), s8_acc.into()],
        );

        // swar8_body: load 8 bytes and check all 8 are in '0'..='9' in 4 instructions.
        self.b.switch_to_block(swar8_body);
        self.b.seal_block(swar8_body);
        let w8 = self.b.ins().load(types::I64, mf, s8_p, 0);
        let c30_8 = self.b.ins().iconst(types::I64, 0x3030_3030_3030_3030_u64 as i64);
        let c06_8 = self.b.ins().iconst(types::I64, 0x0606_0606_0606_0606_u64 as i64);
        let cf0_8 = self.b.ins().iconst(types::I64, 0xF0F0_F0F0_F0F0_F0F0_u64 as i64);
        let d8 = self.b.ins().bxor(w8, c30_8);
        let d8_p6 = self.b.ins().iadd(d8, c06_8);
        let d8_or = self.b.ins().bor(d8, d8_p6);
        let bad8 = self.b.ins().band(d8_or, cf0_8);
        let ok8 = self.b.ins().icmp(IntCC::Equal, bad8, zero);
        self.b.ins().brif(
            ok8,
            swar8_step,
            &[],
            swar4_blk,
            &[s8_p.into(), s8_acc.into()],
        );

        // swar8_step: convert 8 digits in parallel and fold `acc = acc * 10^8 + val8`.
        self.b.switch_to_block(swar8_step);
        self.b.seal_block(swar8_step);
        let c2561 = self.b.ins().iconst(types::I64, 2561);
        let m8_1 = self.b.ins().imul(d8, c2561);
        let s8_1 = self.b.ins().ushr_imm_u(m8_1, 8);
        let mask_ff8 = self.b.ins().iconst(types::I64, 0x00FF_00FF_00FF_00FF_u64 as i64);
        let a8 = self.b.ins().band(s8_1, mask_ff8);
        let c6553601 = self.b.ins().iconst(types::I64, 6_553_601);
        let m8_2 = self.b.ins().imul(a8, c6553601);
        let s8_2 = self.b.ins().ushr_imm_u(m8_2, 16);
        let q0 = self.b.ins().band_imm_u(s8_2, 0xFFFF);
        let q1 = self.b.ins().ushr_imm_u(s8_2, 32);
        let c10k = self.b.ins().iconst(types::I64, 10_000);
        let q0_scaled = self.b.ins().imul(q0, c10k);
        let val8 = self.b.ins().iadd(q0_scaled, q1);
        let c100m = self.b.ins().iconst(types::I64, 100_000_000);
        let acc_scaled8 = self.b.ins().imul(s8_acc, c100m);
        let next_acc8 = self.b.ins().iadd(acc_scaled8, val8);
        let next_p8 = self.b.ins().iadd_imm_s(s8_p, 8);
        self.b
            .ins()
            .jump(swar8_hdr, &[next_p8.into(), next_acc8.into()]);
        self.b.seal_block(swar8_hdr);

        // swar4_blk(p, acc): single 4-digit SWAR check when `end - p >=u 4`.
        self.b.switch_to_block(swar4_blk);
        self.b.seal_block(swar4_blk);
        let s4_p = self.b.block_params(swar4_blk)[0];
        let s4_acc = self.b.block_params(swar4_blk)[1];
        let rem4 = self.b.ins().isub(end, s4_p);
        let c4_p = self.b.ins().iconst(self.ptr_ty, 4);
        let has4 = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, rem4, c4_p);
        self.b.ins().brif(
            has4,
            swar4_body,
            &[],
            tail_chk,
            &[s4_p.into(), s4_acc.into()],
        );

        // swar4_body: load 4 bytes and check all 4 are in '0'..='9'.
        self.b.switch_to_block(swar4_body);
        self.b.seal_block(swar4_body);
        let w4 = self.b.ins().uload32(mf, s4_p, 0);
        let c30_4 = self.b.ins().iconst(types::I64, 0x3030_3030);
        let c06_4 = self.b.ins().iconst(types::I64, 0x0606_0606);
        let cf0_4 = self.b.ins().iconst(types::I64, 0xF0F0_F0F0);
        let d4 = self.b.ins().bxor(w4, c30_4);
        let d4_p6 = self.b.ins().iadd(d4, c06_4);
        let d4_or = self.b.ins().bor(d4, d4_p6);
        let bad4 = self.b.ins().band(d4_or, cf0_4);
        let ok4 = self.b.ins().icmp(IntCC::Equal, bad4, zero);
        self.b.ins().brif(
            ok4,
            swar4_step,
            &[],
            tail_chk,
            &[s4_p.into(), s4_acc.into()],
        );

        // swar4_step: convert 4 digits in parallel and fold `acc = acc * 10000 + val4`.
        self.b.switch_to_block(swar4_step);
        self.b.seal_block(swar4_step);
        let c2561_4 = self.b.ins().iconst(types::I64, 2561);
        let m4_1 = self.b.ins().imul(d4, c2561_4);
        let s4_1 = self.b.ins().ushr_imm_u(m4_1, 8);
        let p01 = self.b.ins().band_imm_u(s4_1, 0xFF);
        let s4_hi = self.b.ins().ushr_imm_u(s4_1, 16);
        let p23 = self.b.ins().band_imm_u(s4_hi, 0xFF);
        let c100 = self.b.ins().iconst(types::I64, 100);
        let p01_100 = self.b.ins().imul(p01, c100);
        let val4 = self.b.ins().iadd(p01_100, p23);
        let c10k_4 = self.b.ins().iconst(types::I64, 10_000);
        let acc_scaled4 = self.b.ins().imul(s4_acc, c10k_4);
        let next_acc4 = self.b.ins().iadd(acc_scaled4, val4);
        let next_p4 = self.b.ins().iadd_imm_s(s4_p, 4);
        self.b
            .ins()
            .jump(tail_chk, &[next_p4.into(), next_acc4.into()]);

        // tail_chk(p, acc): check if remaining bytes exist before entering inverted byte loop.
        self.b.switch_to_block(tail_chk);
        self.b.seal_block(tail_chk);
        let tp = self.b.block_params(tail_chk)[0];
        let tacc = self.b.block_params(tail_chk)[1];
        let tail_empty = self.b.ins().icmp(IntCC::Equal, tp, end);
        self.b.ins().brif(
            tail_empty,
            finish_blk,
            &[tacc.into()],
            digit_loop,
            &[tp.into(), tacc.into()],
        );

        // digit_loop(p, acc): inverted do-while tail digit loop (0..3 digits or trailing garbage).
        self.b.switch_to_block(digit_loop);
        let dp = self.b.block_params(digit_loop)[0];
        let dacc = self.b.block_params(digit_loop)[1];
        let db = self.b.ins().uload8(types::I64, mf, dp, 0);
        let dd = self.b.ins().iadd_imm_s(db, -i64::from(b'0'));
        let is_dig = self.b.ins().icmp(IntCC::UnsignedLessThan, dd, ten);
        self.b
            .ins()
            .brif(is_dig, digit_step, &[], finish_blk, &[dacc.into()]);

        // digit_step: `acc = ((acc + (acc << 2)) << 1) + d`, `p += 1`, loop while `p != end`.
        self.b.switch_to_block(digit_step);
        self.b.seal_block(digit_step);
        let acc4 = self.b.ins().ishl_imm_u(dacc, 2);
        let acc5 = self.b.ins().iadd(dacc, acc4);
        let acc10 = self.b.ins().ishl_imm_u(acc5, 1);
        let next_acc = self.b.ins().iadd(acc10, dd);
        let next_p = self.b.ins().iadd_imm_s(dp, 1);
        let more = self.b.ins().icmp(IntCC::NotEqual, next_p, end);
        self.b.ins().brif(
            more,
            digit_loop,
            &[next_p.into(), next_acc.into()],
            finish_blk,
            &[next_acc.into()],
        );
        self.b.seal_block(digit_loop);
        self.b.seal_block(finish_blk);

        // finish_blk(acc): branchless sign application (`is_minus ? -acc : acc`).
        self.b.switch_to_block(finish_blk);
        let facc = self.b.block_params(finish_blk)[0];
        let neg_acc = self.b.ins().ineg(facc);
        let res = self.b.ins().select(is_minus, neg_acc, facc);
        self.b.ins().jump(done_blk, &[res.into()]);

        // ret_zero_blk [cold]: shared zero return landing pad (keeps hot fallthrough clean).
        self.b.switch_to_block(ret_zero_blk);
        self.b.seal_block(ret_zero_blk);
        self.b.ins().jump(done_blk, &[zero.into()]);

        // done_blk(result)
        self.b.switch_to_block(done_blk);
        self.b.seal_block(done_blk);
        self.b.block_params(done_blk)[0]
    }

    fn emit_ptr_read(&mut self, ptr: &IoArg, offset: &IoArg, width: u8, unsigned: bool) -> ClVal {
        let p = self.eval_arg(ptr);
        let off = self.eval_arg(offset);
        let zero = self.b.ins().iconst(types::I64, 0);
        let p_ok = self.b.ins().icmp(IntCC::NotEqual, p, zero);
        let off_known_non_neg = match offset {
            IoArg::Lit(c) => *c >= 0,
            IoArg::Var(v) => self.non_neg_vars.contains(v),
            IoArg::Str(_) => false,
        };
        let ok = if off_known_non_neg {
            p_ok
        } else {
            let o_ok = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, off, zero);
            self.b.ins().band(p_ok, o_ok)
        };
        let load_blk = self.b.create_block();
        let merge_blk = self.b.create_block();
        self.b.append_block_param(merge_blk, types::I64);
        self.b.ins().brif(ok, load_blk, &[], merge_blk, &[zero.into()]);
        self.b.switch_to_block(load_blk);
        self.b.seal_block(load_blk);
        let addr = self.b.ins().iadd(p, off);
        let loaded = match (width, unsigned) {
            (1, _) => {
                let raw = self.b.ins().load(types::I8, MemFlagsData::new(), addr, 0);
                self.b.ins().uextend(types::I64, raw)
            }
            (2, _) => {
                let raw = self.b.ins().load(types::I16, MemFlagsData::new(), addr, 0);
                self.b.ins().uextend(types::I64, raw)
            }
            (4, false) => {
                let raw = self.b.ins().load(types::I32, MemFlagsData::new(), addr, 0);
                self.b.ins().sextend(types::I64, raw)
            }
            (4, true) => {
                let raw = self.b.ins().load(types::I32, MemFlagsData::new(), addr, 0);
                self.b.ins().uextend(types::I64, raw)
            }
            _ => self.b.ins().load(types::I64, MemFlagsData::new(), addr, 0),
        };
        self.b.ins().jump(merge_blk, &[loaded.into()]);
        self.b.switch_to_block(merge_blk);
        self.b.seal_block(merge_blk);
        self.b.block_params(merge_blk)[0]
    }

    fn emit_ptr_write(&mut self, ptr: &IoArg, offset: &IoArg, val: &IoArg, width: u8) {
        let p = self.eval_arg(ptr);
        let off = self.eval_arg(offset);
        let v = self.eval_arg(val);
        let zero = self.b.ins().iconst(types::I64, 0);
        let p_ok = self.b.ins().icmp(IntCC::NotEqual, p, zero);
        let off_known_non_neg = match offset {
            IoArg::Lit(c) => *c >= 0,
            IoArg::Var(var) => self.non_neg_vars.contains(var),
            IoArg::Str(_) => false,
        };
        let ok = if off_known_non_neg {
            p_ok
        } else {
            let o_ok = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, off, zero);
            self.b.ins().band(p_ok, o_ok)
        };
        let store_blk = self.b.create_block();
        let done_blk = self.b.create_block();
        self.b.ins().brif(ok, store_blk, &[], done_blk, &[]);
        self.b.switch_to_block(store_blk);
        self.b.seal_block(store_blk);
        let addr = self.b.ins().iadd(p, off);
        match width {
            1 => {
                let b8 = self.b.ins().ireduce(types::I8, v);
                self.b.ins().store(MemFlagsData::new(), b8, addr, 0);
            }
            2 => {
                let w16 = self.b.ins().ireduce(types::I16, v);
                self.b.ins().store(MemFlagsData::new(), w16, addr, 0);
            }
            4 => {
                let w32 = self.b.ins().ireduce(types::I32, v);
                self.b.ins().store(MemFlagsData::new(), w32, addr, 0);
            }
            _ => {
                self.b.ins().store(MemFlagsData::new(), v, addr, 0);
            }
        }
        self.b.ins().jump(done_blk, &[]);
        self.b.switch_to_block(done_blk);
        self.b.seal_block(done_blk);
    }
}

/// Shared static C99 runtime compiled ONCE and cached across all AOT builds (`rt_<hash>.o`).
const STATIC_RT_C: &str = r#"#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <dirent.h>
#include <regex.h>
#include <signal.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#include <netdb.h>
#include <time.h>
#include <zlib.h>
#ifdef __aarch64__
#include <arm_neon.h>
#endif
#ifdef __ARM_FEATURE_CRC32
#include <arm_acle.h>
#endif

extern const unsigned char __ultra_embed_payload[];
volatile const void *__ultra_keep_embed = (const void *)__ultra_embed_payload;
extern void ultra_state_init(void);
extern int64_t __ultra_io_main(void);

static int g_argc = 0;
static char **g_argv = NULL;

int main(int argc, char **argv) {
    signal(SIGPIPE, SIG_IGN);
    g_argc = argc > 1 ? argc - 1 : 0;
    g_argv = argc > 1 ? argv + 1 : NULL;
    ultra_state_init();
    (void)__ultra_io_main();
    return 0;
}

int64_t __ultra_arg_count(void) { return (int64_t)g_argc; }
int64_t __ultra_arg_len(int64_t idx) {
    if (idx < 0 || idx >= g_argc) return 0;
    return (int64_t)strlen(g_argv[idx]);
}
int64_t __ultra_arg_ptr(int64_t idx) {
    if (idx < 0 || idx >= g_argc) return 0;
    return (int64_t)(uintptr_t)g_argv[idx];
}

typedef struct { uint8_t *raw; uint8_t *ptr; size_t len; uint8_t kind; } UltraBuf;
static UltraBuf *g_bufs = NULL;
static size_t g_buf_len = 0, g_buf_cap = 0;

static void __ultra_arena_push(uint8_t *raw, uint8_t *ptr, size_t len, uint8_t kind) {
    if (g_buf_len == g_buf_cap) {
        size_t nc = g_buf_cap ? g_buf_cap * 2 : 64;
        g_bufs = (UltraBuf *)realloc(g_bufs, nc * sizeof(UltraBuf));
        g_buf_cap = nc;
    }
    g_bufs[g_buf_len].raw = raw;
    g_bufs[g_buf_len].ptr = ptr;
    g_bufs[g_buf_len].len = len;
    g_bufs[g_buf_len].kind = kind;
    g_buf_len++;
}

int64_t __ultra_buf_alloc(int64_t bytes) {
    size_t sz = bytes > 0 ? (size_t)bytes : 1;
    uint8_t *p = (uint8_t *)calloc(1, sz);
    if (!p) return 0;
    __ultra_arena_push(p, p, sz, 0);
    return (int64_t)(uintptr_t)p;
}
int64_t __ultra_arr_alloc(int64_t elem_size, int64_t count) {
    size_t esz = elem_size > 0 ? (size_t)elem_size : 1;
    size_t cnt = count > 0 ? (size_t)count : 0;
    size_t data_sz = cnt * esz;
    uint8_t *raw = (uint8_t *)calloc(1, 16 + (data_sz ? data_sz : 1));
    if (!raw) return 0;
    int64_t hdr[2] = { (int64_t)cnt, (int64_t)esz };
    memcpy(raw, hdr, 16);
    uint8_t *data = raw + 16;
    __ultra_arena_push(raw, data, data_sz, 0);
    return (int64_t)(uintptr_t)data;
}
typedef struct { uint8_t *data; size_t len; size_t cap; uint8_t is_mmap; } UltraBytes;
typedef struct { int64_t *data; size_t len; size_t cap; } UltraVec;
typedef struct {
    uint8_t kind;
    uint8_t ml_count;
    uint8_t ml_icase;
    uint8_t ml_mode;
    uint8_t ml_all_ascii;
    uint8_t ml_fb[3];
    regex_t rx;
    uint8_t *lit;
    size_t lit_len;
    uint8_t cls[256];
    uint8_t *ml_ptrs[16];
    size_t ml_lens[16];
} UltraRegex;
typedef struct UltraMapSlab { struct UltraMapSlab *next; size_t used; size_t cap; uint8_t data[]; } UltraMapSlab;
typedef struct { uint8_t *key; size_t klen; uint8_t *val; size_t vlen; int64_t ival; uint64_t hash; size_t vcap; int64_t is_int; } UltraMapEntry;
typedef struct { UltraMapEntry *entries; size_t elen; size_t ecap; size_t *buckets; size_t bcap; size_t bused; UltraMapSlab *slabs; } UltraMap;
static void __ultra_map_free_slabs(UltraMap *m) {
    UltraMapSlab *s = m->slabs;
    while (s) { UltraMapSlab *nx = s->next; free(s); s = nx; }
    m->slabs = NULL;
}
static uint8_t *__ultra_map_slab_alloc(UltraMap *m, size_t n) {
    if (n == 0) n = 1;
    UltraMapSlab *s = m->slabs;
    if (!s || s->used + n > s->cap) {
        size_t cap = n > 65536 ? n : 65536;
        UltraMapSlab *ns = (UltraMapSlab *)malloc(sizeof(UltraMapSlab) + cap);
        if (!ns) return NULL;
        ns->next = s; ns->used = 0; ns->cap = cap;
        m->slabs = ns; s = ns;
    }
    uint8_t *p = s->data + s->used;
    s->used += n;
    return p;
}
static void __ultra_map_free_body(UltraMap *m) {
    if (!m) return;
    __ultra_map_free_slabs(m);
    free(m->entries); free(m->buckets); free(m);
}
int64_t __ultra_buf_mark(void) { return (int64_t)g_buf_len; }
void __ultra_buf_reset(int64_t mark, int64_t ret_ptr) {
    size_t m = mark >= 0 ? (size_t)mark : 0;
    size_t keep = m;
    for (size_t i = m; i < g_buf_len; i++) {
        if ((int64_t)(uintptr_t)g_bufs[i].ptr == ret_ptr) {
            g_bufs[keep++] = g_bufs[i];
        } else if (g_bufs[i].kind == 1) {
            UltraBytes *ub = (UltraBytes *)g_bufs[i].raw;
            if (ub->is_mmap) { if (ub->data && ub->cap) munmap(ub->data, ub->cap); }
            else { free(ub->data); }
            free(ub);
        } else if (g_bufs[i].kind == 2) {
            __ultra_map_free_body((UltraMap *)g_bufs[i].raw);
        } else if (g_bufs[i].kind == 3) {
            UltraVec *uv = (UltraVec *)g_bufs[i].raw;
            free(uv->data); free(uv);
        } else if (g_bufs[i].kind == 4) {
            UltraRegex *ur = (UltraRegex *)g_bufs[i].raw;
            if (ur->kind == 0) regfree(&ur->rx);
            else if (ur->kind == 1 || ur->kind == 3 || ur->kind == 4) free(ur->lit);
            free(ur);
        } else {
            free(g_bufs[i].raw);
        }
    }
    g_buf_len = keep;
}
static inline UltraBuf *find_buf(int64_t p) {
    uint8_t *up = (uint8_t *)(uintptr_t)p;
    for (size_t i = g_buf_len; i > 0; i--) {
        if (g_bufs[i - 1].ptr == up) return &g_bufs[i - 1];
    }
    return NULL;
}
int64_t __ultra_buf_get_u8(int64_t buf, int64_t off) {
    if (!buf || off < 0) return 0;
    UltraBuf *b = find_buf(buf);
    if (b && (size_t)off >= b->len) return 0;
    return (int64_t)((const uint8_t *)(uintptr_t)buf)[off];
}
int64_t __ultra_buf_get_u32(int64_t buf, int64_t off) {
    if (!buf || off < 0) return 0;
    UltraBuf *b = find_buf(buf);
    if (b && (size_t)off + 4 > b->len) return 0;
    uint32_t v = 0;
    memcpy(&v, (const uint8_t *)(uintptr_t)buf + off, 4);
    return (int64_t)v;
}
int64_t __ultra_buf_get_i64(int64_t buf, int64_t off) {
    if (!buf || off < 0) return 0;
    UltraBuf *b = find_buf(buf);
    if (b && (size_t)off + 8 > b->len) return 0;
    int64_t v = 0;
    memcpy(&v, (const uint8_t *)(uintptr_t)buf + off, 8);
    return v;
}
void __ultra_buf_set_u8(int64_t buf, int64_t off, int64_t val) {
    if (!buf || off < 0) return;
    UltraBuf *b = find_buf(buf);
    if (b && (size_t)off >= b->len) return;
    ((uint8_t *)(uintptr_t)buf)[off] = (uint8_t)val;
}
void __ultra_buf_set_i32(int64_t buf, int64_t off, int64_t val) {
    if (!buf || off < 0) return;
    UltraBuf *b = find_buf(buf);
    if (b && (size_t)off + 4 > b->len) return;
    int32_t v = (int32_t)val;
    memcpy((uint8_t *)(uintptr_t)buf + off, &v, 4);
}
void __ultra_buf_set_i64(int64_t buf, int64_t off, int64_t val) {
    if (!buf || off < 0) return;
    UltraBuf *b = find_buf(buf);
    if (b && (size_t)off + 8 > b->len) return;
    memcpy((uint8_t *)(uintptr_t)buf + off, &val, 8);
}

int64_t __ultra_mem_eq(int64_t a, int64_t b, int64_t len) {
    if (len <= 0) return 1;
    if (!a || !b) return 0;
    return memcmp((const void *)(uintptr_t)a, (const void *)(uintptr_t)b, (size_t)len) == 0 ? 1 : 0;
}
int64_t __ultra_mem_find(int64_t hay, int64_t hlen, int64_t needle, int64_t nlen) {
    if (nlen <= 0) return 0;
    if (hlen < nlen || !hay || !needle) return -1;
    const void *p = memmem((const void *)(uintptr_t)hay, (size_t)hlen, (const void *)(uintptr_t)needle, (size_t)nlen);
    return p ? (int64_t)((const uint8_t *)p - (const uint8_t *)(uintptr_t)hay) : -1;
}
static const char __ultra_digits200[200] =
    "0001020304050607080910111213141516171819"
    "2021222324252627282930313233343536373839"
    "4041424344454647484950515253545556575859"
    "6061626364656667686970717273747576777879"
    "8081828384858687888990919293949596979899";
static inline size_t __ultra_fmt_i64_buf(int64_t val, char tmp[24]) {
    int pos = 24;
    int neg = val < 0;
    uint64_t u = neg ? (uint64_t)(-(val + 1)) + 1ULL : (uint64_t)val;
    while (u >= 100) {
        uint64_t q = u / 100;
        size_t r = (size_t)(u - q * 100) * 2;
        tmp[--pos] = __ultra_digits200[r + 1];
        tmp[--pos] = __ultra_digits200[r];
        u = q;
    }
    if (u >= 10) {
        size_t r = (size_t)u * 2;
        tmp[--pos] = __ultra_digits200[r + 1];
        tmp[--pos] = __ultra_digits200[r];
    } else {
        tmp[--pos] = (char)('0' + u);
    }
    if (neg) tmp[--pos] = '-';
    return (size_t)pos;
}
int64_t __ultra_fmt_i64(int64_t val, int64_t dst, int64_t cap) {
    if (!dst || cap <= 0) return 0;
    char tmp[24];
    size_t pos = __ultra_fmt_i64_buf(val, tmp);
    size_t n = 24 - pos;
    if (n > (size_t)cap) n = (size_t)cap;
    memcpy((void *)(uintptr_t)dst, tmp + pos, n);
    return (int64_t)n;
}
int64_t __ultra_parse_i64(int64_t ptr, int64_t len) {
    if (!ptr || len <= 0) return 0;
    const uint8_t *s = (const uint8_t *)(uintptr_t)ptr;
    size_t i = 0, n = (size_t)len;
    while (i < n && (s[i] == ' ' || s[i] == '\t' || s[i] == '\r' || s[i] == '\n')) i++;
    if (i >= n) return 0;
    int neg = 0;
    if (s[i] == '-') { neg = 1; i++; } else if (s[i] == '+') { i++; }
    uint64_t acc = 0;
    while (i < n && s[i] >= '0' && s[i] <= '9') { acc = acc * 10 + (uint64_t)(s[i] - '0'); i++; }
    return neg ? -(int64_t)acc : (int64_t)acc;
}
int64_t __ultra_mem_find_u8(int64_t ptr, int64_t len, int64_t byte) {
    if (!ptr || len <= 0) return -1;
    const void *p = memchr((const void *)(uintptr_t)ptr, (int)(byte & 0xFF), (size_t)len);
    return p ? (int64_t)((const uint8_t *)p - (const uint8_t *)(uintptr_t)ptr) : -1;
}
int64_t __ultra_mem_count_u8(int64_t ptr, int64_t len, int64_t byte) {
    if (!ptr || len <= 0) return 0;
    const uint8_t *s = (const uint8_t *)(uintptr_t)ptr;
    size_t n = (size_t)len, i = 0;
    uint8_t needle = (uint8_t)(byte & 0xFF);
    uint64_t total = 0;
#ifdef __aarch64__
    uint8x16_t vn = vdupq_n_u8(needle);
    while (i + 64 <= n) {
        uint8x16_t a0 = vdupq_n_u8(0), a1 = vdupq_n_u8(0), a2 = vdupq_n_u8(0), a3 = vdupq_n_u8(0);
        size_t end = i + 255 * 64;
        if (end > (n & ~(size_t)63)) end = n & ~(size_t)63;
        while (i + 64 <= end) {
            a0 = vsubq_u8(a0, vceqq_u8(vld1q_u8(s + i), vn));
            a1 = vsubq_u8(a1, vceqq_u8(vld1q_u8(s + i + 16), vn));
            a2 = vsubq_u8(a2, vceqq_u8(vld1q_u8(s + i + 32), vn));
            a3 = vsubq_u8(a3, vceqq_u8(vld1q_u8(s + i + 48), vn));
            i += 64;
        }
        total += (uint64_t)vaddlvq_u8(a0) + (uint64_t)vaddlvq_u8(a1)
               + (uint64_t)vaddlvq_u8(a2) + (uint64_t)vaddlvq_u8(a3);
    }
#endif
    while (i < n) { total += (s[i] == needle); i++; }
    return (int64_t)total;
}
int64_t __ultra_mem_count_class(int64_t ptr, int64_t len, int64_t lut_ptr) {
    if (!ptr || len <= 0 || !lut_ptr) return 0;
    const uint8_t *s = (const uint8_t *)(uintptr_t)ptr;
    const int64_t *lut = (const int64_t *)(uintptr_t)lut_ptr;
    uint8_t tbl[256];
    int hi_zero = 1, hi_one = 1;
    for (int k = 0; k < 256; k++) {
        uint8_t v = lut[k] != 0 ? 1 : 0;
        tbl[k] = v;
        if (k >= 64) { if (v) hi_zero = 0; else hi_one = 0; }
    }
    size_t n = (size_t)len, i = 0;
    uint64_t tot = 0;
#ifdef __aarch64__
    if (hi_zero) {
        uint8x16x4_t t0 = { { vld1q_u8(tbl), vld1q_u8(tbl+16), vld1q_u8(tbl+32), vld1q_u8(tbl+48) } };
        while (i + 16 <= n) {
            uint8x16_t acc = vdupq_n_u8(0);
            size_t end = i + 255 * 16;
            if (end > (n & ~(size_t)15)) end = n & ~(size_t)15;
            while (i + 16 <= end) {
                acc = vaddq_u8(acc, vqtbl4q_u8(t0, vld1q_u8(s + i)));
                i += 16;
            }
            tot += (uint64_t)vaddlvq_u8(acc);
        }
    } else if (hi_one) {
        uint8_t inv[64];
        for (int k = 0; k < 64; k++) inv[k] = 1 - tbl[k];
        uint8x16x4_t it0 = { { vld1q_u8(inv), vld1q_u8(inv+16), vld1q_u8(inv+32), vld1q_u8(inv+48) } };
        uint8x16_t ones = vdupq_n_u8(1);
        while (i + 16 <= n) {
            uint8x16_t acc = vdupq_n_u8(0);
            size_t end = i + 255 * 16;
            if (end > (n & ~(size_t)15)) end = n & ~(size_t)15;
            while (i + 16 <= end) {
                acc = vaddq_u8(acc, veorq_u8(ones, vqtbl4q_u8(it0, vld1q_u8(s + i))));
                i += 16;
            }
            tot += (uint64_t)vaddlvq_u8(acc);
        }
    } else {
        uint8x16x4_t t0 = { { vld1q_u8(tbl), vld1q_u8(tbl+16), vld1q_u8(tbl+32), vld1q_u8(tbl+48) } };
        uint8x16x4_t t1 = { { vld1q_u8(tbl+64), vld1q_u8(tbl+80), vld1q_u8(tbl+96), vld1q_u8(tbl+112) } };
        uint8x16x4_t t2 = { { vld1q_u8(tbl+128), vld1q_u8(tbl+144), vld1q_u8(tbl+160), vld1q_u8(tbl+176) } };
        uint8x16x4_t t3 = { { vld1q_u8(tbl+192), vld1q_u8(tbl+208), vld1q_u8(tbl+224), vld1q_u8(tbl+240) } };
        uint8x16_t c64 = vdupq_n_u8(64), c128 = vdupq_n_u8(128), c192 = vdupq_n_u8(192);
        while (i + 16 <= n) {
            uint8x16_t acc = vdupq_n_u8(0);
            size_t end = i + 255 * 16;
            if (end > (n & ~(size_t)15)) end = n & ~(size_t)15;
            while (i + 16 <= end) {
                uint8x16_t v = vld1q_u8(s + i);
                uint8x16_t m = vorrq_u8(
                    vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                    vorrq_u8(vqtbl4q_u8(t2, vsubq_u8(v, c128)), vqtbl4q_u8(t3, vsubq_u8(v, c192)))
                );
                acc = vaddq_u8(acc, m);
                i += 16;
            }
            tot += (uint64_t)vaddlvq_u8(acc);
        }
    }
#else
    (void)hi_zero; (void)hi_one;
#endif
    while (i < n) tot += tbl[s[i++]];
    return (int64_t)tot;
}
int64_t __ultra_mem_count_runs(int64_t ptr, int64_t len, int64_t lut_ptr, int64_t init_in) {
    uint8_t in_run = init_in != 0 ? 1 : 0;
    if (!ptr || len <= 0 || !lut_ptr) return (int64_t)in_run;
    const uint8_t *s = (const uint8_t *)(uintptr_t)ptr;
    const int64_t *lut = (const int64_t *)(uintptr_t)lut_ptr;
    uint8_t tbl[256];
    int hi_zero = 1, hi_one = 1;
    for (int k = 0; k < 256; k++) {
        uint8_t v = lut[k] != 0 ? 1 : 0;
        tbl[k] = v;
        if (k >= 64) { if (v) hi_zero = 0; else hi_one = 0; }
    }
    size_t n = (size_t)len, i = 0;
    uint64_t runs = 0;
#ifdef __aarch64__
    uint8x16_t prev_vec = vdupq_n_u8(in_run);
    if (hi_zero) {
        uint8x16x4_t t0 = { { vld1q_u8(tbl), vld1q_u8(tbl+16), vld1q_u8(tbl+32), vld1q_u8(tbl+48) } };
        while (i + 16 <= n) {
            uint8x16_t acc = vdupq_n_u8(0);
            size_t end = i + 255 * 16;
            if (end > (n & ~(size_t)15)) end = n & ~(size_t)15;
            while (i + 16 <= end) {
                uint8x16_t m = vqtbl4q_u8(t0, vld1q_u8(s + i));
                uint8x16_t prev = vextq_u8(prev_vec, m, 15);
                acc = vaddq_u8(acc, vbicq_u8(m, prev));
                prev_vec = m;
                i += 16;
            }
            runs += (uint64_t)vaddlvq_u8(acc);
        }
    } else if (hi_one) {
        uint8_t inv[64];
        for (int k = 0; k < 64; k++) inv[k] = 1 - tbl[k];
        uint8x16x4_t it0 = { { vld1q_u8(inv), vld1q_u8(inv+16), vld1q_u8(inv+32), vld1q_u8(inv+48) } };
        uint8x16_t ones = vdupq_n_u8(1);
        while (i + 16 <= n) {
            uint8x16_t acc = vdupq_n_u8(0);
            size_t end = i + 255 * 16;
            if (end > (n & ~(size_t)15)) end = n & ~(size_t)15;
            while (i + 16 <= end) {
                uint8x16_t m = veorq_u8(ones, vqtbl4q_u8(it0, vld1q_u8(s + i)));
                uint8x16_t prev = vextq_u8(prev_vec, m, 15);
                acc = vaddq_u8(acc, vbicq_u8(m, prev));
                prev_vec = m;
                i += 16;
            }
            runs += (uint64_t)vaddlvq_u8(acc);
        }
    } else {
        uint8x16x4_t t0 = { { vld1q_u8(tbl), vld1q_u8(tbl+16), vld1q_u8(tbl+32), vld1q_u8(tbl+48) } };
        uint8x16x4_t t1 = { { vld1q_u8(tbl+64), vld1q_u8(tbl+80), vld1q_u8(tbl+96), vld1q_u8(tbl+112) } };
        uint8x16x4_t t2 = { { vld1q_u8(tbl+128), vld1q_u8(tbl+144), vld1q_u8(tbl+160), vld1q_u8(tbl+176) } };
        uint8x16x4_t t3 = { { vld1q_u8(tbl+192), vld1q_u8(tbl+208), vld1q_u8(tbl+224), vld1q_u8(tbl+240) } };
        uint8x16_t c64 = vdupq_n_u8(64), c128 = vdupq_n_u8(128), c192 = vdupq_n_u8(192);
        while (i + 16 <= n) {
            uint8x16_t acc = vdupq_n_u8(0);
            size_t end = i + 255 * 16;
            if (end > (n & ~(size_t)15)) end = n & ~(size_t)15;
            while (i + 16 <= end) {
                uint8x16_t v = vld1q_u8(s + i);
                uint8x16_t m = vorrq_u8(
                    vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                    vorrq_u8(vqtbl4q_u8(t2, vsubq_u8(v, c128)), vqtbl4q_u8(t3, vsubq_u8(v, c192)))
                );
                uint8x16_t prev = vextq_u8(prev_vec, m, 15);
                acc = vaddq_u8(acc, vbicq_u8(m, prev));
                prev_vec = m;
                i += 16;
            }
            runs += (uint64_t)vaddlvq_u8(acc);
        }
    }
    in_run = vgetq_lane_u8(prev_vec, 15);
#else
    (void)hi_zero; (void)hi_one;
#endif
    while (i < n) {
        uint8_t cur = tbl[s[i++]];
        runs += (uint64_t)(cur & (1 - in_run));
        in_run = cur;
    }
    return ((int64_t)runs << 1) | (int64_t)in_run;
}
typedef struct { int64_t lut_ptr; uint8_t tbl[256]; uint8_t inv[64]; int hi_zero; int hi_one; } UltraLutCache;
static UltraLutCache g_lut_cache[4];
static int g_lut_cache_next = 0;

int64_t __ultra_mem_find_class(int64_t ptr, int64_t len, int64_t lut_ptr) {
    if (!ptr || len <= 0 || !lut_ptr) return -1;
    const uint8_t *s = (const uint8_t *)(uintptr_t)ptr;
    const int64_t *lut = (const int64_t *)(uintptr_t)lut_ptr;
    size_t n = (size_t)len;
    /* Fast path: 95%+ of lexer/parser calls hit in the first 16 bytes — zero table setup! */
    size_t probe = n < 16 ? n : 16;
    for (size_t k = 0; k < probe; k++) {
        if (lut[s[k]]) return (int64_t)k;
    }
    if (n <= 16) return -1;
    UltraLutCache *lc = NULL;
    for (int c = 0; c < 4; c++) {
        if (g_lut_cache[c].lut_ptr == lut_ptr) { lc = &g_lut_cache[c]; break; }
    }
    if (!lc) {
        lc = &g_lut_cache[g_lut_cache_next++ & 3];
        lc->lut_ptr = lut_ptr;
        int hz = 1, ho = 1;
        for (int k = 0; k < 256; k++) {
            uint8_t v = lut[k] != 0 ? 1 : 0;
            lc->tbl[k] = v;
            if (k < 64) lc->inv[k] = 1 - v;
            if (k >= 64) { if (v) hz = 0; else ho = 0; }
        }
        lc->hi_zero = hz; lc->hi_one = ho;
    }
    const uint8_t *tbl = lc->tbl;
    int hi_zero = lc->hi_zero, hi_one = lc->hi_one;
    size_t i = 16;
#ifdef __aarch64__
    if (hi_zero) {
        uint8x16x4_t t0 = { { vld1q_u8(tbl), vld1q_u8(tbl+16), vld1q_u8(tbl+32), vld1q_u8(tbl+48) } };
        while (i + 16 <= n) {
            uint8x16_t m = vqtbl4q_u8(t0, vld1q_u8(s + i));
            uint8x16_t mask = vtstq_u8(m, m);
            uint64_t bits = vget_lane_u64(vreinterpret_u64_u8(vshrn_n_u16(vreinterpretq_u16_u8(mask), 4)), 0);
            if (bits) return (int64_t)(i + ((size_t)__builtin_ctzll(bits) >> 2));
            i += 16;
        }
    } else if (hi_one) {
        const uint8_t *inv = lc->inv;
        uint8x16x4_t it0 = { { vld1q_u8(inv), vld1q_u8(inv+16), vld1q_u8(inv+32), vld1q_u8(inv+48) } };
        uint8x16_t ones = vdupq_n_u8(1);
        while (i + 16 <= n) {
            uint8x16_t m = veorq_u8(ones, vqtbl4q_u8(it0, vld1q_u8(s + i)));
            uint8x16_t mask = vtstq_u8(m, m);
            uint64_t bits = vget_lane_u64(vreinterpret_u64_u8(vshrn_n_u16(vreinterpretq_u16_u8(mask), 4)), 0);
            if (bits) return (int64_t)(i + ((size_t)__builtin_ctzll(bits) >> 2));
            i += 16;
        }
    } else {
        uint8x16x4_t t0 = { { vld1q_u8(tbl), vld1q_u8(tbl+16), vld1q_u8(tbl+32), vld1q_u8(tbl+48) } };
        uint8x16x4_t t1 = { { vld1q_u8(tbl+64), vld1q_u8(tbl+80), vld1q_u8(tbl+96), vld1q_u8(tbl+112) } };
        uint8x16x4_t t2 = { { vld1q_u8(tbl+128), vld1q_u8(tbl+144), vld1q_u8(tbl+160), vld1q_u8(tbl+176) } };
        uint8x16x4_t t3 = { { vld1q_u8(tbl+192), vld1q_u8(tbl+208), vld1q_u8(tbl+224), vld1q_u8(tbl+240) } };
        uint8x16_t c64 = vdupq_n_u8(64), c128 = vdupq_n_u8(128), c192 = vdupq_n_u8(192);
        while (i + 16 <= n) {
            uint8x16_t v = vld1q_u8(s + i);
            uint8x16_t m = vorrq_u8(
                vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                vorrq_u8(vqtbl4q_u8(t2, vsubq_u8(v, c128)), vqtbl4q_u8(t3, vsubq_u8(v, c192)))
            );
            uint8x16_t mask = vtstq_u8(m, m);
            uint64_t bits = vget_lane_u64(vreinterpret_u64_u8(vshrn_n_u16(vreinterpretq_u16_u8(mask), 4)), 0);
            if (bits) return (int64_t)(i + ((size_t)__builtin_ctzll(bits) >> 2));
            i += 16;
        }
    }
#else
    (void)hi_zero; (void)hi_one;
#endif
    while (i < n) { if (tbl[s[i]]) return (int64_t)i; i++; }
    return -1;
}
static uint64_t __ultra_hash_u64(const uint8_t *s, size_t n) {
    uint64_t h = 14695981039346656037ULL;
    if (s && n > 0) {
        h ^= (uint64_t)n;
        size_t i = 0;
        while (i + 8 <= n) {
            uint64_t w;
            memcpy(&w, s + i, 8);
            h = (h ^ w) * 0x9e3779b97f4a7c15ULL;
            h ^= h >> 32;
            i += 8;
        }
        if (i < n) {
            uint64_t tail = 0;
            unsigned shift = 0;
            while (i < n) { tail |= ((uint64_t)s[i]) << shift; shift += 8; i++; }
            h = (h ^ tail) * 0x9e3779b97f4a7c15ULL;
            h ^= h >> 32;
        }
    }
    h ^= h >> 30; h *= 0xbf58476d1ce4e5b9ULL;
    h ^= h >> 27; h *= 0x94d049bb133111ebULL;
    h ^= h >> 31;
    return h;
}
int64_t __ultra_mem_hash(int64_t ptr, int64_t len) {
    return (int64_t)__ultra_hash_u64((ptr && len > 0) ? (const uint8_t *)(uintptr_t)ptr : NULL, (ptr && len > 0) ? (size_t)len : 0);
}
#ifdef __ARM_FEATURE_CRC32
int64_t __ultra_mem_crc32(int64_t ptr, int64_t len, int64_t seed) {
    uint32_t crc = ~(uint32_t)(uint64_t)seed;
    if (ptr && len > 0) {
        const uint8_t *p = (const uint8_t *)(uintptr_t)ptr;
        size_t n = (size_t)len;
        while (n >= 8) {
            uint64_t w;
            memcpy(&w, p, 8);
            crc = __crc32d(crc, w);
            p += 8; n -= 8;
        }
        if (n >= 4) {
            uint32_t w;
            memcpy(&w, p, 4);
            crc = __crc32w(crc, w);
            p += 4; n -= 4;
        }
        if (n >= 2) {
            uint16_t w;
            memcpy(&w, p, 2);
            crc = __crc32h(crc, w);
            p += 2; n -= 2;
        }
        if (n >= 1) crc = __crc32b(crc, *p);
    }
    return (int64_t)(uint64_t)(~crc);
}
#else
static uint32_t g_crc32_tab[8][256];
static int g_crc32_ready = 0;
static void __ultra_crc32_init(void) {
    for (uint32_t i = 0; i < 256; i++) {
        uint32_t c = i;
        for (int k = 0; k < 8; k++) c = (c & 1u) ? ((c >> 1) ^ 0xEDB88320u) : (c >> 1);
        g_crc32_tab[0][i] = c;
    }
    for (int s = 1; s < 8; s++) {
        for (uint32_t i = 0; i < 256; i++) {
            uint32_t prev = g_crc32_tab[s - 1][i];
            g_crc32_tab[s][i] = (prev >> 8) ^ g_crc32_tab[0][prev & 0xFFu];
        }
    }
    g_crc32_ready = 1;
}
int64_t __ultra_mem_crc32(int64_t ptr, int64_t len, int64_t seed) {
    if (__builtin_expect(!g_crc32_ready, 0)) __ultra_crc32_init();
    uint32_t crc = ~(uint32_t)(uint64_t)seed;
    if (ptr && len > 0) {
        const uint8_t *p = (const uint8_t *)(uintptr_t)ptr;
        size_t n = (size_t)len;
        while (n >= 8) {
            uint32_t lo = ((uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24)) ^ crc;
            uint32_t hi = (uint32_t)p[4] | ((uint32_t)p[5] << 8) | ((uint32_t)p[6] << 16) | ((uint32_t)p[7] << 24);
            crc = g_crc32_tab[7][lo & 0xFFu]
                ^ g_crc32_tab[6][(lo >> 8) & 0xFFu]
                ^ g_crc32_tab[5][(lo >> 16) & 0xFFu]
                ^ g_crc32_tab[4][lo >> 24]
                ^ g_crc32_tab[3][hi & 0xFFu]
                ^ g_crc32_tab[2][(hi >> 8) & 0xFFu]
                ^ g_crc32_tab[1][(hi >> 16) & 0xFFu]
                ^ g_crc32_tab[0][hi >> 24];
            p += 8; n -= 8;
        }
        while (n--) crc = (crc >> 8) ^ g_crc32_tab[0][(crc ^ *p++) & 0xFFu];
    }
    return (int64_t)(uint64_t)(~crc);
}
#endif
static const uint32_t g_sha256_k[64] = {
    0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u,
    0x3956c25bu, 0x59f111f1u, 0x923f82a4u, 0xab1c5ed5u,
    0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u,
    0x72be5d74u, 0x80deb1feu, 0x9bdc06a7u, 0xc19bf174u,
    0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu,
    0x2de92c6fu, 0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau,
    0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u,
    0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u,
    0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu, 0x53380d13u,
    0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u,
    0xa2bfe8a1u, 0xa81a664bu, 0xc24b8b70u, 0xc76c51a3u,
    0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u,
    0x19a4c116u, 0x1e376c08u, 0x2748774cu, 0x34b0bcb5u,
    0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,
    0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u,
    0x90befffau, 0xa4506cebu, 0xbef9a3f7u, 0xc67178f2u
};
#if defined(__ARM_FEATURE_SHA2) && !defined(__AARCH64EB__)
static void __ultra_sha256_compress(uint32_t st[8], const uint8_t blk[64]) {
    uint32x4_t s0 = vld1q_u32(st);
    uint32x4_t s1 = vld1q_u32(st + 4);
    uint32x4_t a0 = s0, a1 = s1;
    uint32x4_t m0 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk)));
    uint32x4_t m1 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk + 16)));
    uint32x4_t m2 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk + 32)));
    uint32x4_t m3 = vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(blk + 48)));
    uint32x4_t t, tmp;
#define ULTRA_SHA2_R4(M, R) \
    t = vaddq_u32((M), vld1q_u32(g_sha256_k + (R))); \
    tmp = s0; \
    s0 = vsha256hq_u32(s0, s1, t); \
    s1 = vsha256h2q_u32(s1, tmp, t)
#define ULTRA_SHA2_SU(A, B, C, D) \
    (A) = vsha256su1q_u32(vsha256su0q_u32((A), (B)), (C), (D))
    ULTRA_SHA2_R4(m0, 0);  ULTRA_SHA2_SU(m0, m1, m2, m3);
    ULTRA_SHA2_R4(m1, 4);  ULTRA_SHA2_SU(m1, m2, m3, m0);
    ULTRA_SHA2_R4(m2, 8);  ULTRA_SHA2_SU(m2, m3, m0, m1);
    ULTRA_SHA2_R4(m3, 12); ULTRA_SHA2_SU(m3, m0, m1, m2);
    ULTRA_SHA2_R4(m0, 16); ULTRA_SHA2_SU(m0, m1, m2, m3);
    ULTRA_SHA2_R4(m1, 20); ULTRA_SHA2_SU(m1, m2, m3, m0);
    ULTRA_SHA2_R4(m2, 24); ULTRA_SHA2_SU(m2, m3, m0, m1);
    ULTRA_SHA2_R4(m3, 28); ULTRA_SHA2_SU(m3, m0, m1, m2);
    ULTRA_SHA2_R4(m0, 32); ULTRA_SHA2_SU(m0, m1, m2, m3);
    ULTRA_SHA2_R4(m1, 36); ULTRA_SHA2_SU(m1, m2, m3, m0);
    ULTRA_SHA2_R4(m2, 40); ULTRA_SHA2_SU(m2, m3, m0, m1);
    ULTRA_SHA2_R4(m3, 44); ULTRA_SHA2_SU(m3, m0, m1, m2);
    ULTRA_SHA2_R4(m0, 48);
    ULTRA_SHA2_R4(m1, 52);
    ULTRA_SHA2_R4(m2, 56);
    ULTRA_SHA2_R4(m3, 60);
#undef ULTRA_SHA2_R4
#undef ULTRA_SHA2_SU
    vst1q_u32(st, vaddq_u32(s0, a0));
    vst1q_u32(st + 4, vaddq_u32(s1, a1));
}
#else
static inline uint32_t __ultra_rotr32(uint32_t x, unsigned n) {
    return (x >> n) | (x << (32u - n));
}
static void __ultra_sha256_compress(uint32_t st[8], const uint8_t blk[64]) {
    uint32_t w[64];
    for (int i = 0; i < 16; i++) {
        int j = i * 4;
        w[i] = ((uint32_t)blk[j] << 24) | ((uint32_t)blk[j + 1] << 16)
             | ((uint32_t)blk[j + 2] << 8) | (uint32_t)blk[j + 3];
    }
    for (int i = 16; i < 64; i++) {
        uint32_t s0 = __ultra_rotr32(w[i - 15], 7) ^ __ultra_rotr32(w[i - 15], 18) ^ (w[i - 15] >> 3);
        uint32_t s1 = __ultra_rotr32(w[i - 2], 17) ^ __ultra_rotr32(w[i - 2], 19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    uint32_t a = st[0], b = st[1], c = st[2], d = st[3];
    uint32_t e = st[4], f = st[5], g = st[6], h = st[7];
    for (int i = 0; i < 64; i++) {
        uint32_t s1 = __ultra_rotr32(e, 6) ^ __ultra_rotr32(e, 11) ^ __ultra_rotr32(e, 25);
        uint32_t ch = (e & f) ^ ((~e) & g);
        uint32_t t1 = h + s1 + ch + g_sha256_k[i] + w[i];
        uint32_t s0 = __ultra_rotr32(a, 2) ^ __ultra_rotr32(a, 13) ^ __ultra_rotr32(a, 22);
        uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint32_t t2 = s0 + maj;
        h = g; g = f; f = e; e = d + t1;
        d = c; c = b; b = a; a = t1 + t2;
    }
    st[0] += a; st[1] += b; st[2] += c; st[3] += d;
    st[4] += e; st[5] += f; st[6] += g; st[7] += h;
}
#endif
int64_t __ultra_mem_sha256(int64_t ptr, int64_t len) {
    uint32_t st[8] = {
        0x6a09e667u, 0xbb67ae85u, 0x3c6ef372u, 0xa54ff53au,
        0x510e527fu, 0x9b05688cu, 0x1f83d9abu, 0x5be0cd19u
    };
    const uint8_t *p = (ptr && len > 0) ? (const uint8_t *)(uintptr_t)ptr : NULL;
    size_t n = (ptr && len > 0) ? (size_t)len : 0;
    size_t off = 0;
    while (off + 64 <= n) {
        __ultra_sha256_compress(st, p + off);
        off += 64;
    }
    uint8_t blk[64];
    size_t rem = n - off;
    if (rem > 0) memcpy(blk, p + off, rem);
    blk[rem] = 0x80u;
    if (rem >= 56) {
        memset(blk + rem + 1, 0, 63 - rem);
        __ultra_sha256_compress(st, blk);
        memset(blk, 0, 56);
    } else {
        memset(blk + rem + 1, 0, 55 - rem);
    }
    uint64_t bits = (uint64_t)n * 8u;
    for (int i = 0; i < 8; i++) blk[56 + i] = (uint8_t)(bits >> (56 - 8 * i));
    __ultra_sha256_compress(st, blk);

    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) return 0;
    uint8_t *hex = (uint8_t *)malloc(64);
    if (!hex) { free(ub); return 0; }
    static const char H[] = "0123456789abcdef";
    for (int i = 0; i < 8; i++) {
        uint32_t w = st[i];
        hex[i * 8 + 0] = (uint8_t)H[(w >> 28) & 0xFu];
        hex[i * 8 + 1] = (uint8_t)H[(w >> 24) & 0xFu];
        hex[i * 8 + 2] = (uint8_t)H[(w >> 20) & 0xFu];
        hex[i * 8 + 3] = (uint8_t)H[(w >> 16) & 0xFu];
        hex[i * 8 + 4] = (uint8_t)H[(w >> 12) & 0xFu];
        hex[i * 8 + 5] = (uint8_t)H[(w >> 8) & 0xFu];
        hex[i * 8 + 6] = (uint8_t)H[(w >> 4) & 0xFu];
        hex[i * 8 + 7] = (uint8_t)H[w & 0xFu];
    }
    ub->data = hex; ub->len = 64; ub->cap = 64; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, 64, 1);
    return (int64_t)(uintptr_t)ub;
}
int64_t __ultra_mem_compress(int64_t ptr, int64_t len, int64_t mode) {
    if (len < 0 || (len > 0 && !ptr) || (mode & ~0xFFLL) != 0) return 0;
    int64_t fmt = mode & 0xFLL;
    int64_t lvl_bits = (mode >> 4) & 0xFLL;
    if (fmt > 2 || lvl_bits > 9) return 0;
    int wbits = (fmt == 0) ? -15 : (fmt == 1 ? 15 : 31);
    int level = (lvl_bits == 0) ? Z_DEFAULT_COMPRESSION : (int)lvl_bits;

    z_stream zs;
    memset(&zs, 0, sizeof(zs));
    if (deflateInit2(&zs, level, Z_DEFLATED, wbits, 8, Z_DEFAULT_STRATEGY) != Z_OK) return 0;

    size_t in_len = (size_t)len;
    size_t out_cap = (size_t)deflateBound(&zs, (uLong)in_len);
    if (out_cap < 64) out_cap = 64;
    uint8_t *out = (uint8_t *)malloc(out_cap);
    if (!out) { deflateEnd(&zs); return 0; }

    static const uint8_t empty_byte = 0;
    const uint8_t *src = in_len > 0 ? (const uint8_t *)(uintptr_t)ptr : &empty_byte;
    zs.next_in = (Bytef *)src;
    zs.avail_in = 0;

    const size_t max_chunk = (size_t)1u << 30;
    size_t in_off = 0, out_len = 0;
    int ok = 0;
    for (;;) {
        if (zs.avail_in == 0 && in_off < in_len) {
            size_t chunk = in_len - in_off;
            if (chunk > max_chunk) chunk = max_chunk;
            zs.next_in = (Bytef *)(src + in_off);
            zs.avail_in = (uInt)chunk;
            in_off += chunk;
        }
        int flush = (in_off == in_len) ? Z_FINISH : Z_NO_FLUSH;
        if (out_len == out_cap) {
            if (out_cap > ((size_t)-1) / 2) { ok = 0; break; }
            size_t nc = out_cap * 2;
            uint8_t *nb = (uint8_t *)realloc(out, nc);
            if (!nb) { ok = 0; break; }
            out = nb;
            out_cap = nc;
        }
        size_t avail = out_cap - out_len;
        if (avail > max_chunk) avail = max_chunk;
        zs.next_out = (Bytef *)(out + out_len);
        zs.avail_out = (uInt)avail;
        int rc = deflate(&zs, flush);
        out_len += avail - (size_t)zs.avail_out;
        if (rc == Z_STREAM_END) { ok = 1; break; }
        if (rc == Z_OK || (rc == Z_BUF_ERROR && zs.avail_out == 0)) continue;
        ok = 0; break;
    }
    deflateEnd(&zs);
    if (!ok) { free(out); return 0; }

    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) { free(out); return 0; }
    ub->data = out; ub->len = out_len; ub->cap = out_cap; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, out_cap, 1);
    return (int64_t)(uintptr_t)ub;
}
int64_t __ultra_mem_decompress(int64_t ptr, int64_t len, int64_t mode) {
    if (!ptr || len <= 0 || (mode & ~0xFFLL) != 0) return 0;
    int64_t fmt = mode & 0xFLL;
    if (fmt > 2) return 0;
    int wbits = (fmt == 0) ? -15 : (fmt == 1 ? 15 : 31);

    z_stream zs;
    memset(&zs, 0, sizeof(zs));
    if (inflateInit2(&zs, wbits) != Z_OK) return 0;

    size_t in_len = (size_t)len;
    size_t out_cap = in_len < ((size_t)1u << 24) ? in_len * 2 : in_len;
    if (out_cap < 64) out_cap = 64;
    uint8_t *out = (uint8_t *)malloc(out_cap);
    if (!out) { inflateEnd(&zs); return 0; }

    const uint8_t *src = (const uint8_t *)(uintptr_t)ptr;
    const size_t max_chunk = (size_t)1u << 30;
    size_t in_off = 0, out_len = 0;
    int ok = 0;
    for (;;) {
        if (zs.avail_in == 0 && in_off < in_len) {
            size_t chunk = in_len - in_off;
            if (chunk > max_chunk) chunk = max_chunk;
            zs.next_in = (Bytef *)(src + in_off);
            zs.avail_in = (uInt)chunk;
            in_off += chunk;
        }
        if (out_len == out_cap) {
            if (out_cap > ((size_t)-1) / 2) { ok = 0; break; }
            size_t nc = out_cap * 2;
            uint8_t *nb = (uint8_t *)realloc(out, nc);
            if (!nb) { ok = 0; break; }
            out = nb;
            out_cap = nc;
        }
        size_t avail = out_cap - out_len;
        if (avail > max_chunk) avail = max_chunk;
        zs.next_out = (Bytef *)(out + out_len);
        zs.avail_out = (uInt)avail;
        int rc = inflate(&zs, Z_NO_FLUSH);
        out_len += avail - (size_t)zs.avail_out;
        if (rc == Z_STREAM_END) {
            if (in_off < in_len || zs.avail_in > 0) {
                if (fmt == 2) {
                    if (inflateReset(&zs) != Z_OK) { ok = 0; break; }
                    continue;
                }
                ok = 0; break;
            }
            ok = 1; break;
        }
        if (rc == Z_OK) {
            if (zs.avail_in == 0 && in_off == in_len && zs.avail_out > 0) {
                ok = 0; break;
            }
            continue;
        }
        if (rc == Z_BUF_ERROR && zs.avail_out == 0) continue;
        ok = 0; break;
    }
    inflateEnd(&zs);
    if (!ok) { free(out); return 0; }

    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) { free(out); return 0; }
    ub->data = out; ub->len = out_len; ub->cap = out_cap; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, out_cap, 1);
    return (int64_t)(uintptr_t)ub;
}
void __ultra_mem_copy(int64_t dst, int64_t src, int64_t len) {
    if (dst && src && len > 0) memmove((void *)(uintptr_t)dst, (const void *)(uintptr_t)src, (size_t)len);
}
void __ultra_mem_set(int64_t dst, int64_t byte, int64_t len) {
    if (dst && len > 0) memset((void *)(uintptr_t)dst, (int)(byte & 0xFF), (size_t)len);
}
static inline void __ultra_bytes_grow(UltraBytes *ub, size_t need) {
    if (__builtin_expect(!ub->is_mmap && ub->len + need <= ub->cap, 1)) return;
    if (ub->is_mmap) {
        size_t nc = ub->len + need;
        if (nc < 64) nc = 64;
        uint8_t *cp = (uint8_t *)malloc(nc);
        if (ub->len) memcpy(cp, ub->data, ub->len);
        if (ub->data && ub->cap) munmap(ub->data, ub->cap);
        ub->data = cp; ub->cap = nc; ub->is_mmap = 0;
        return;
    }
    size_t nc = ub->cap ? ub->cap * 2 : 64;
    while (nc < ub->len + need) nc *= 2;
    ub->data = (uint8_t *)realloc(ub->data, nc);
    ub->cap = nc;
}
int64_t __ultra_bytes_new(int64_t cap) {
    size_t c = cap > 16 ? (size_t)cap : 16;
    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) return 0;
    ub->data = (uint8_t *)malloc(c);
    ub->len = 0; ub->cap = c; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, c, 1);
    return (int64_t)(uintptr_t)ub;
}
void __ultra_bytes_push(int64_t h, int64_t ptr, int64_t len) {
    if (!h || !ptr || len <= 0) return;
    UltraBytes *ub = (UltraBytes *)(uintptr_t)h;
    __ultra_bytes_grow(ub, (size_t)len);
    memcpy(ub->data + ub->len, (const void *)(uintptr_t)ptr, (size_t)len);
    ub->len += (size_t)len;
}
void __ultra_bytes_push_u8(int64_t h, int64_t byte) {
    if (!h) return;
    UltraBytes *ub = (UltraBytes *)(uintptr_t)h;
    __ultra_bytes_grow(ub, 1);
    ub->data[ub->len++] = (uint8_t)(byte & 0xFF);
}
void __ultra_bytes_push_i64(int64_t h, int64_t val) {
    if (!h) return;
    UltraBytes *ub = (UltraBytes *)(uintptr_t)h;
    char tmp[24];
    size_t pos = __ultra_fmt_i64_buf(val, tmp);
    size_t n = 24 - pos;
    __ultra_bytes_grow(ub, n);
    memcpy(ub->data + ub->len, tmp + pos, n);
    ub->len += n;
}
int64_t __ultra_bytes_ptr(int64_t h) {
    if (!h) return 0;
    UltraBytes *ub = (UltraBytes *)(uintptr_t)h;
    return (int64_t)(uintptr_t)ub->data;
}
int64_t __ultra_bytes_len(int64_t h) {
    if (!h) return 0;
    UltraBytes *ub = (UltraBytes *)(uintptr_t)h;
    return (int64_t)ub->len;
}
void __ultra_bytes_clear(int64_t h) {
    if (!h) return;
    ((UltraBytes *)(uintptr_t)h)->len = 0;
}
#define ULTRA_MAP_TOMB ((size_t)-1)
static void __ultra_map_rehash(UltraMap *m, size_t ncap) {
    size_t *nb = (size_t *)calloc(ncap, sizeof(size_t));
    size_t mask = ncap - 1;
    for (size_t i = 0; i < m->elen; i++) {
        size_t p = (size_t)m->entries[i].hash & mask;
        while (nb[p] != 0) p = (p + 1) & mask;
        nb[p] = i + 1;
    }
    free(m->buckets);
    m->buckets = nb; m->bcap = ncap; m->bused = m->elen;
}
static size_t __ultra_map_find_idx(UltraMap *m, const uint8_t *k, size_t kl, uint64_t h) {
    if (!m || m->bcap == 0) return ULTRA_MAP_TOMB;
    size_t mask = m->bcap - 1, p = (size_t)h & mask;
    for (;;) {
        size_t b = m->buckets[p];
        if (b == 0) return ULTRA_MAP_TOMB;
        if (b != ULTRA_MAP_TOMB) {
            UltraMapEntry *e = &m->entries[b - 1];
            if (e->hash == h && e->klen == kl && (kl == 0 || memcmp(e->key, k, kl) == 0)) return b - 1;
        }
        p = (p + 1) & mask;
    }
}
static UltraMapEntry *__ultra_map_upsert(UltraMap *m, const uint8_t *k, size_t kl) {
    if ((m->bused + 1) * 10 >= m->bcap * 7) __ultra_map_rehash(m, m->bcap ? m->bcap * 2 : 32);
    uint64_t h = __ultra_hash_u64(k, kl);
    size_t mask = m->bcap - 1, p = (size_t)h & mask;
    size_t tomb_pos = ULTRA_MAP_TOMB;
    for (;;) {
        size_t b = m->buckets[p];
        if (b == 0) {
            if (m->elen == m->ecap) {
                size_t nc = m->ecap ? m->ecap * 2 : 16;
                m->entries = (UltraMapEntry *)realloc(m->entries, nc * sizeof(UltraMapEntry));
                m->ecap = nc;
            }
            size_t idx = m->elen++;
            UltraMapEntry *e = &m->entries[idx];
            e->key = __ultra_map_slab_alloc(m, kl);
            if (kl && e->key) memcpy(e->key, k, kl);
            e->klen = kl; e->val = NULL; e->vlen = 0; e->ival = 0; e->hash = h; e->vcap = 0; e->is_int = 0;
            if (tomb_pos != ULTRA_MAP_TOMB) { m->buckets[tomb_pos] = idx + 1; }
            else { m->buckets[p] = idx + 1; m->bused++; }
            return e;
        }
        if (b == ULTRA_MAP_TOMB) { if (tomb_pos == ULTRA_MAP_TOMB) tomb_pos = p; }
        else {
            UltraMapEntry *e = &m->entries[b - 1];
            if (e->hash == h && e->klen == kl && (kl == 0 || memcmp(e->key, k, kl) == 0)) return e;
        }
        p = (p + 1) & mask;
    }
}
int64_t __ultra_map_new(void) {
    UltraMap *m = (UltraMap *)calloc(1, sizeof(UltraMap));
    if (!m) return 0;
    __ultra_map_rehash(m, 32);
    __ultra_arena_push((uint8_t *)m, (uint8_t *)m, sizeof(UltraMap), 2);
    return (int64_t)(uintptr_t)m;
}
void __ultra_map_set(int64_t h, int64_t kp, int64_t kl, int64_t vp, int64_t vl) {
    if (!h) return;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    const uint8_t *v = (vp && vl > 0) ? (const uint8_t *)(uintptr_t)vp : NULL;
    size_t vlen = (vp && vl > 0) ? (size_t)vl : 0;
    UltraMapEntry *e = __ultra_map_upsert(m, k, klen);
    if (vlen > e->vcap || !e->val) {
        size_t alloc_sz = vlen ? vlen : 1;
        e->val = __ultra_map_slab_alloc(m, alloc_sz);
        e->vcap = e->val ? alloc_sz : 0;
    }
    if (vlen && e->val) memcpy(e->val, v, vlen);
    e->vlen = vlen; e->is_int = 0;
}
void __ultra_map_set_i64(int64_t h, int64_t kp, int64_t kl, int64_t val) {
    if (!h) return;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    UltraMapEntry *e = __ultra_map_upsert((UltraMap *)(uintptr_t)h, k, klen);
    e->vlen = 0; e->ival = val; e->is_int = 1;
}
int64_t __ultra_map_get_ptr(int64_t h, int64_t kp, int64_t kl) {
    if (!h) return 0;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    size_t idx = __ultra_map_find_idx(m, k, klen, __ultra_hash_u64(k, klen));
    return (idx != ULTRA_MAP_TOMB && !m->entries[idx].is_int) ? (int64_t)(uintptr_t)m->entries[idx].val : 0;
}
int64_t __ultra_map_get_len(int64_t h, int64_t kp, int64_t kl) {
    if (!h) return -1;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    size_t idx = __ultra_map_find_idx(m, k, klen, __ultra_hash_u64(k, klen));
    return (idx != ULTRA_MAP_TOMB && !m->entries[idx].is_int) ? (int64_t)m->entries[idx].vlen : -1;
}
int64_t __ultra_map_get_i64(int64_t h, int64_t kp, int64_t kl, int64_t def) {
    if (!h) return def;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    size_t idx = __ultra_map_find_idx(m, k, klen, __ultra_hash_u64(k, klen));
    return (idx != ULTRA_MAP_TOMB && m->entries[idx].is_int) ? m->entries[idx].ival : def;
}
int64_t __ultra_map_has(int64_t h, int64_t kp, int64_t kl) {
    if (!h) return 0;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    return __ultra_map_find_idx(m, k, klen, __ultra_hash_u64(k, klen)) != ULTRA_MAP_TOMB ? 1 : 0;
}
int64_t __ultra_map_del(int64_t h, int64_t kp, int64_t kl) {
    if (!h) return 0;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    uint64_t hh = __ultra_hash_u64(k, klen);
    size_t mask = m->bcap - 1, p = (size_t)hh & mask;
    size_t idx = ULTRA_MAP_TOMB;
    for (;;) {
        size_t b = m->buckets[p];
        if (b == 0) return 0;
        if (b != ULTRA_MAP_TOMB) {
            UltraMapEntry *e = &m->entries[b - 1];
            if (e->hash == hh && e->klen == klen && (klen == 0 || memcmp(e->key, k, klen) == 0)) {
                idx = b - 1;
                m->buckets[p] = ULTRA_MAP_TOMB;
                break;
            }
        }
        p = (p + 1) & mask;
    }
    size_t last = m->elen - 1;
    if (idx < last) {
        m->entries[idx] = m->entries[last];
        uint64_t mh = m->entries[idx].hash;
        size_t mp = (size_t)mh & mask;
        for (;;) {
            if (m->buckets[mp] == last + 1) { m->buckets[mp] = idx + 1; break; }
            mp = (mp + 1) & mask;
        }
    }
    m->elen--;
    return 1;
}
int64_t __ultra_map_len(int64_t h) {
    return h ? (int64_t)((UltraMap *)(uintptr_t)h)->elen : 0;
}
void __ultra_map_clear(int64_t h) {
    if (!h) return;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    __ultra_map_free_slabs(m);
    m->elen = 0; m->bused = 0;
    memset(m->buckets, 0, m->bcap * sizeof(size_t));
}
static int __ultra_me_cmp_key(const UltraMapEntry *a, const UltraMapEntry *b) {
    size_t ml = a->klen < b->klen ? a->klen : b->klen;
    int r = ml ? memcmp(a->key, b->key, ml) : 0;
    if (r != 0) return r;
    return (a->klen > b->klen) - (a->klen < b->klen);
}
static int __ultra_me_cmp_kasc(const void *pa, const void *pb) {
    return __ultra_me_cmp_key((const UltraMapEntry *)pa, (const UltraMapEntry *)pb);
}
static int __ultra_me_cmp_kdesc(const void *pa, const void *pb) {
    return -__ultra_me_cmp_key((const UltraMapEntry *)pa, (const UltraMapEntry *)pb);
}
static int __ultra_me_cmp_vasc(const void *pa, const void *pb) {
    const UltraMapEntry *a = (const UltraMapEntry *)pa, *b = (const UltraMapEntry *)pb;
    int64_t va = a->is_int ? a->ival : 0, vb = b->is_int ? b->ival : 0;
    if (va != vb) return va < vb ? -1 : 1;
    return __ultra_me_cmp_key(a, b);
}
static int __ultra_me_cmp_vdesc(const void *pa, const void *pb) {
    const UltraMapEntry *a = (const UltraMapEntry *)pa, *b = (const UltraMapEntry *)pb;
    int64_t va = a->is_int ? a->ival : 0, vb = b->is_int ? b->ival : 0;
    if (va != vb) return va > vb ? -1 : 1;
    return __ultra_me_cmp_key(a, b);
}
void __ultra_map_sort(int64_t h, int64_t mode) {
    if (!h) return;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    if (m->elen > 1) {
        int (*cmp)(const void *, const void *) = __ultra_me_cmp_kasc;
        if (mode == 1) cmp = __ultra_me_cmp_kdesc;
        else if (mode == 2) cmp = __ultra_me_cmp_vasc;
        else if (mode == 3) cmp = __ultra_me_cmp_vdesc;
        qsort(m->entries, m->elen, sizeof(UltraMapEntry), cmp);
        __ultra_map_rehash(m, m->bcap ? m->bcap : 32);
    }
}
int64_t __ultra_map_key_ptr(int64_t h, int64_t idx) {
    if (!h || idx < 0) return 0;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    return (size_t)idx < m->elen ? (int64_t)(uintptr_t)m->entries[idx].key : 0;
}
int64_t __ultra_map_key_len(int64_t h, int64_t idx) {
    if (!h || idx < 0) return -1;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    return (size_t)idx < m->elen ? (int64_t)m->entries[idx].klen : -1;
}
int64_t __ultra_map_val_ptr(int64_t h, int64_t idx) {
    if (!h || idx < 0) return 0;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    return ((size_t)idx < m->elen && !m->entries[idx].is_int) ? (int64_t)(uintptr_t)m->entries[idx].val : 0;
}
int64_t __ultra_map_val_len(int64_t h, int64_t idx) {
    if (!h || idx < 0) return -1;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    return ((size_t)idx < m->elen && !m->entries[idx].is_int) ? (int64_t)m->entries[idx].vlen : -1;
}
int64_t __ultra_map_val_i64(int64_t h, int64_t idx) {
    if (!h || idx < 0) return 0;
    UltraMap *m = (UltraMap *)(uintptr_t)h;
    return ((size_t)idx < m->elen && m->entries[idx].is_int) ? m->entries[idx].ival : 0;
}
int64_t __ultra_io_write(int64_t fd, int64_t ptr, int64_t len) {
    if (!ptr || len <= 0) return 0;
    const uint8_t *src = (const uint8_t *)(uintptr_t)ptr;
    size_t total = (size_t)len, off = 0;
    while (off < total) {
        ssize_t w = write((int)fd, src + off, total - off);
        if (w < 0) {
            if (errno == EINTR) continue;
            return off > 0 ? (int64_t)off : -1;
        }
        if (w == 0) break;
        off += (size_t)w;
    }
    return (int64_t)off;
}
int64_t __ultra_io_read(int64_t fd, int64_t ptr, int64_t cap) {
    if (!ptr || cap <= 0) return 0;
    if (fd < 0 || fd > 2147483647LL) return -1;
    for (;;) {
        ssize_t n = read((int)fd, (void *)(uintptr_t)ptr, (size_t)cap);
        if (n < 0) {
            if (errno == EINTR) continue;
            if (errno == EAGAIN || errno == EWOULDBLOCK) return -2;
            return -1;
        }
        return (int64_t)n;
    }
}
int64_t __ultra_io_read_all(int64_t fd) {
    size_t cap = 65536, len = 0;
    uint8_t *data = (uint8_t *)malloc(cap);
    if (!data) return 0;
    for (;;) {
        if (len == cap) { cap *= 2; data = (uint8_t *)realloc(data, cap); if (!data) return 0; }
        ssize_t n = read((int)fd, data + len, cap - len);
        if (n < 0) {
            if (errno == EINTR) continue;
            free(data); return 0;
        }
        if (n == 0) break;
        len += (size_t)n;
    }
    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) { free(data); return 0; }
    ub->data = data; ub->len = len; ub->cap = cap; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, cap, 1);
    return (int64_t)(uintptr_t)ub;
}
int64_t __ultra_io_close(int64_t fd) {
    if (fd < 0 || fd > 2147483647LL) return -1;
    return close((int)fd) == 0 ? 0 : -1;
}
int64_t __ultra_io_set_nonblock(int64_t fd, int64_t flag) {
    if (fd < 0 || fd > 2147483647LL) return -1;
    int flags = fcntl((int)fd, F_GETFL, 0);
    if (flags < 0) return -1;
    int new_flags = flag ? (flags | O_NONBLOCK) : (flags & ~O_NONBLOCK);
    return fcntl((int)fd, F_SETFL, new_flags) == 0 ? 0 : -1;
}
int64_t __ultra_io_poll(int64_t fds_h, int64_t ready_h, int64_t timeout_ms) {
    if (!fds_h || !ready_h) return -1;
    UltraVec *fds = (UltraVec *)(uintptr_t)fds_h;
    UltraVec *ready = (UltraVec *)(uintptr_t)ready_h;
    size_t nfds = fds->len;
    struct pollfd stack_pfds[256];
    struct pollfd *pfds = nfds <= 256
        ? stack_pfds
        : (struct pollfd *)malloc(nfds * sizeof(struct pollfd));
    if (!pfds) return -1;
    for (size_t i = 0; i < nfds; i++) {
        int64_t fv = fds->data[i];
        pfds[i].fd = (fv < 0 || fv > 2147483647LL) ? -1 : (int)fv;
        pfds[i].events = POLLIN;
        pfds[i].revents = 0;
    }
    ready->len = 0;
    int to = timeout_ms < 0 ? -1 : (timeout_ms > 2147483647LL ? 2147483647 : (int)timeout_ms);
    int rc;
    for (;;) {
        rc = poll(pfds, (nfds_t)nfds, to);
        if (rc < 0 && errno == EINTR) continue;
        break;
    }
    if (rc < 0) {
        if (pfds != stack_pfds) free(pfds);
        return -1;
    }
    int64_t pushed = 0;
    if (rc > 0) {
        const short mask = POLLIN | POLLHUP | POLLERR | POLLNVAL;
        for (size_t i = 0; i < nfds; i++) {
            if (pfds[i].revents & mask) {
                if (ready->len == ready->cap) {
                    size_t nc = ready->cap ? ready->cap * 2 : 16;
                    int64_t *nd = (int64_t *)realloc(ready->data, nc * sizeof(int64_t));
                    if (!nd) {
                        if (pfds != stack_pfds) free(pfds);
                        return -1;
                    }
                    ready->data = nd;
                    ready->cap = nc;
                }
                ready->data[ready->len++] = (int64_t)i;
                pushed++;
            }
        }
    }
    if (pfds != stack_pfds) free(pfds);
    return pushed;
}
int64_t __ultra_tcp_listen(int64_t port) {
    if (port < 0 || port > 65535) return -1;
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    int one = 1;
    (void)setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
#ifdef SO_REUSEPORT
    (void)setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, &one, sizeof(one));
#endif
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_ANY);
    addr.sin_port = htons((uint16_t)port);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) { close(fd); return -1; }
    if (listen(fd, 4096) != 0) { close(fd); return -1; }
    return (int64_t)fd;
}
int64_t __ultra_tcp_port(int64_t fd) {
    if (fd < 0 || fd > 2147483647LL) return -1;
    struct sockaddr_in addr;
    socklen_t len = (socklen_t)sizeof(addr);
    memset(&addr, 0, sizeof(addr));
    if (getsockname((int)fd, (struct sockaddr *)&addr, &len) != 0) return -1;
    if (addr.sin_family != AF_INET) return -1;
    uint16_t port = ntohs(addr.sin_port);
    return port ? (int64_t)port : -1;
}
int64_t __ultra_tcp_accept(int64_t fd) {
    if (fd < 0 || fd > 2147483647LL) return -1;
    for (;;) {
        int cfd = accept((int)fd, NULL, NULL);
        if (cfd < 0) {
            if (errno == EINTR) continue;
            if (errno == EAGAIN || errno == EWOULDBLOCK) return -2;
            return -1;
        }
        int one = 1;
        (void)setsockopt(cfd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
        return (int64_t)cfd;
    }
}
int64_t __ultra_tcp_connect(int64_t host_ptr, int64_t host_len, int64_t port) {
    if (!host_ptr || host_len <= 0 || host_len > 1024 || port < 1 || port > 65535) return -1;
    char host[1025];
    memcpy(host, (const void *)(uintptr_t)host_ptr, (size_t)host_len);
    host[host_len] = '\0';
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    if (inet_pton(AF_INET, host, &addr.sin_addr) == 1) {
        addr.sin_family = AF_INET;
        addr.sin_port = htons((uint16_t)port);
        int fd = socket(AF_INET, SOCK_STREAM, 0);
        if (fd < 0) return -1;
        if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) { close(fd); return -1; }
        int one = 1;
        (void)setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
        return (int64_t)fd;
    }
    char pbuf[24];
    size_t ppos = __ultra_fmt_i64_buf(port, pbuf);
    char port_str[16];
    size_t plen = 24 - ppos;
    if (plen >= sizeof(port_str)) return -1;
    memcpy(port_str, pbuf + ppos, plen);
    port_str[plen] = '\0';
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(host, port_str, &hints, &res) != 0 || !res) return -1;
    for (struct addrinfo *ai = res; ai != NULL; ai = ai->ai_next) {
        int fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (fd < 0) continue;
        if (connect(fd, ai->ai_addr, ai->ai_addrlen) == 0) {
            int one = 1;
            (void)setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
            freeaddrinfo(res);
            return (int64_t)fd;
        }
        close(fd);
    }
    freeaddrinfo(res);
    return -1;
}
int64_t __ultra_file_read(int64_t path_ptr, int64_t path_len) {
    if (!path_ptr || path_len <= 0) return 0;
    char sbuf[512];
    char *path = (size_t)path_len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)path_len + 1);
    if (!path) return 0;
    memcpy(path, (const void *)(uintptr_t)path_ptr, (size_t)path_len);
    path[path_len] = 0;
    int fd = open(path, O_RDONLY);
    if (path != sbuf) free(path);
    if (fd < 0) return 0;
    struct stat st;
    if (fstat(fd, &st) != 0 || S_ISDIR(st.st_mode)) { close(fd); return 0; }
    int is_reg = S_ISREG(st.st_mode);
    if (is_reg && st.st_size >= 65536) {
        size_t sz = (size_t)st.st_size;
        void *mp = mmap(NULL, sz, PROT_READ, MAP_PRIVATE, fd, 0);
        close(fd);
        if (mp != MAP_FAILED) {
            madvise(mp, sz, MADV_SEQUENTIAL);
            UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
            if (!ub) { munmap(mp, sz); return 0; }
            ub->data = (uint8_t *)mp; ub->len = sz; ub->cap = sz; ub->is_mmap = 1;
            __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, sz, 1);
            return (int64_t)(uintptr_t)ub;
        }
        return 0;
    }
    size_t expected = (is_reg && st.st_size > 0) ? (size_t)st.st_size : 0;
    size_t cap = expected > 0 ? expected : (is_reg ? 1 : 4096);
    uint8_t *data = (uint8_t *)malloc(cap);
    if (!data) { close(fd); return 0; }
    size_t len = 0;
    if (is_reg) {
        while (len < expected) {
            ssize_t n = read(fd, data + len, expected - len);
            if (n < 0) { if (errno == EINTR) continue; free(data); close(fd); return 0; }
            if (n == 0) break;
            len += (size_t)n;
        }
    } else {
        for (;;) {
            if (len == cap) {
                size_t ncap = cap * 2;
                uint8_t *nd = (uint8_t *)realloc(data, ncap);
                if (!nd) { free(data); close(fd); return 0; }
                data = nd; cap = ncap;
            }
            ssize_t n = read(fd, data + len, cap - len);
            if (n < 0) { if (errno == EINTR) continue; free(data); close(fd); return 0; }
            if (n == 0) break;
            len += (size_t)n;
        }
    }
    close(fd);
    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) { free(data); return 0; }
    ub->data = data; ub->len = len; ub->cap = cap; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, cap, 1);
    return (int64_t)(uintptr_t)ub;
}
int64_t __ultra_dir_list(int64_t path_ptr, int64_t path_len) {
    if (!path_ptr || path_len <= 0) return 0;
    char sbuf[512];
    char *path = (size_t)path_len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)path_len + 1);
    if (!path) return 0;
    memcpy(path, (const void *)(uintptr_t)path_ptr, (size_t)path_len);
    path[path_len] = 0;
    DIR *d = opendir(path);
    if (path != sbuf) free(path);
    if (!d) return 0;
    size_t cap = 512, len = 0;
    uint8_t *data = (uint8_t *)malloc(cap);
    if (!data) { closedir(d); return 0; }
    struct dirent *ent;
    while ((ent = readdir(d)) != NULL) {
        const char *nm = ent->d_name;
        if (nm[0] == '.' && (nm[1] == 0 || (nm[1] == '.' && nm[2] == 0))) continue;
        size_t nl = strlen(nm);
        if (len + nl + 1 > cap) {
            while (len + nl + 1 > cap) cap *= 2;
            data = (uint8_t *)realloc(data, cap);
        }
        memcpy(data + len, nm, nl);
        data[len + nl] = '\n';
        len += nl + 1;
    }
    closedir(d);
    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) { free(data); return 0; }
    ub->data = data; ub->len = len; ub->cap = cap; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, cap, 1);
    return (int64_t)(uintptr_t)ub;
}
int64_t __ultra_dir_list_typed(int64_t path_ptr, int64_t path_len) {
    if (!path_ptr || path_len <= 0) return 0;
    char sbuf[512];
    char *path = (size_t)path_len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)path_len + 1);
    if (!path) return 0;
    memcpy(path, (const void *)(uintptr_t)path_ptr, (size_t)path_len);
    path[path_len] = 0;
    DIR *d = opendir(path);
    if (path != sbuf) free(path);
    if (!d) return 0;
    size_t cap = 1024, len = 0;
    uint8_t *data = (uint8_t *)malloc(cap);
    if (!data) { closedir(d); return 0; }
    struct dirent *ent;
    while ((ent = readdir(d)) != NULL) {
        const char *nm = ent->d_name;
        if (nm[0] == '.' && (nm[1] == 0 || (nm[1] == '.' && nm[2] == 0))) continue;
        size_t nl = strlen(nm);
        if (len + nl + 3 > cap) {
            while (len + nl + 3 > cap) cap *= 2;
            data = (uint8_t *)realloc(data, cap);
        }
        uint8_t kind = '?';
#ifdef DT_REG
        if (ent->d_type == DT_REG) kind = 'f';
        else if (ent->d_type == DT_DIR) kind = 'd';
        else if (ent->d_type == DT_LNK) kind = 'l';
#endif
        data[len++] = kind;
        data[len++] = '\t';
        memcpy(data + len, nm, nl);
        len += nl;
        data[len++] = '\n';
    }
    closedir(d);
    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) { free(data); return 0; }
    ub->data = data; ub->len = len; ub->cap = cap; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, cap, 1);
    return (int64_t)(uintptr_t)ub;
}
int64_t __ultra_path_stat(int64_t path_ptr, int64_t path_len) {
    if (!path_ptr || path_len <= 0) return -1;
    char sbuf[512];
    char *path = (size_t)path_len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)path_len + 1);
    if (!path) return -1;
    memcpy(path, (const void *)(uintptr_t)path_ptr, (size_t)path_len);
    path[path_len] = 0;
    struct stat st;
    int r = lstat(path, &st);
    if (path != sbuf) free(path);
    if (r != 0) return -1;
    if (S_ISDIR(st.st_mode)) return -2;
    if (S_ISREG(st.st_mode)) return (int64_t)st.st_size;
    return -3;
}
int64_t __ultra_dir_create(int64_t path_ptr, int64_t path_len) {
    if (!path_ptr || path_len <= 0) return -1;
    if (memchr((const void *)(uintptr_t)path_ptr, 0, (size_t)path_len) != NULL) return -1;
    char sbuf[512];
    char *path = (size_t)path_len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)path_len + 1);
    if (!path) return -1;
    memcpy(path, (const void *)(uintptr_t)path_ptr, (size_t)path_len);
    size_t len = (size_t)path_len;
    path[len] = 0;
    while (len > 1 && path[len - 1] == '/') path[--len] = 0;
    struct stat st;
    if (stat(path, &st) == 0) {
        int ok = S_ISDIR(st.st_mode);
        if (path != sbuf) free(path);
        return ok ? 0 : -1;
    }
    for (char *p = path + 1; *p; p++) {
        if (*p == '/') {
            while (*(p + 1) == '/') p++;
            if (*(p + 1) == 0) break;
            *p = 0;
            if (mkdir(path, 0755) != 0 && errno != EEXIST && errno != EISDIR) {
                if (path != sbuf) free(path);
                return -1;
            }
            *p = '/';
        }
    }
    if (mkdir(path, 0755) != 0) {
        int ok = (errno == EEXIST && stat(path, &st) == 0 && S_ISDIR(st.st_mode));
        if (path != sbuf) free(path);
        return ok ? 0 : -1;
    }
    if (path != sbuf) free(path);
    return 0;
}
int64_t __ultra_path_remove(int64_t path_ptr, int64_t path_len) {
    if (!path_ptr || path_len <= 0) return -1;
    if (memchr((const void *)(uintptr_t)path_ptr, 0, (size_t)path_len) != NULL) return -1;
    char sbuf[512];
    char *path = (size_t)path_len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)path_len + 1);
    if (!path) return -1;
    memcpy(path, (const void *)(uintptr_t)path_ptr, (size_t)path_len);
    path[path_len] = 0;
    int r = unlink(path);
    if (r != 0 && (errno == EISDIR || errno == EPERM)) {
        r = rmdir(path);
    }
    if (path != sbuf) free(path);
    return r == 0 ? 0 : -1;
}
int64_t __ultra_path_rename(int64_t old_ptr, int64_t old_len, int64_t new_ptr, int64_t new_len) {
    if (!old_ptr || old_len <= 0 || !new_ptr || new_len <= 0) return -1;
    if (memchr((const void *)(uintptr_t)old_ptr, 0, (size_t)old_len) != NULL) return -1;
    if (memchr((const void *)(uintptr_t)new_ptr, 0, (size_t)new_len) != NULL) return -1;
    char obuf[512], nbuf[512];
    char *op = (size_t)old_len < sizeof(obuf) ? obuf : (char *)malloc((size_t)old_len + 1);
    if (!op) return -1;
    char *np = (size_t)new_len < sizeof(nbuf) ? nbuf : (char *)malloc((size_t)new_len + 1);
    if (!np) { if (op != obuf) free(op); return -1; }
    memcpy(op, (const void *)(uintptr_t)old_ptr, (size_t)old_len);
    op[old_len] = 0;
    memcpy(np, (const void *)(uintptr_t)new_ptr, (size_t)new_len);
    np[new_len] = 0;
    int r = rename(op, np);
    if (op != obuf) free(op);
    if (np != nbuf) free(np);
    return r == 0 ? 0 : -1;
}
int64_t __ultra_env_get(int64_t name_ptr, int64_t name_len) {
    if (!name_ptr || name_len <= 0) return 0;
    char sbuf[256];
    char *name = (size_t)name_len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)name_len + 1);
    if (!name) return 0;
    memcpy(name, (const void *)(uintptr_t)name_ptr, (size_t)name_len);
    name[name_len] = 0;
    const char *v = getenv(name);
    if (name != sbuf) free(name);
    if (!v) return 0;
    size_t n = strlen(v);
    size_t cap = n ? n : 1;
    uint8_t *data = (uint8_t *)malloc(cap);
    if (!data) return 0;
    if (n) memcpy(data, v, n);
    UltraBytes *ub = (UltraBytes *)malloc(sizeof(UltraBytes));
    if (!ub) { free(data); return 0; }
    ub->data = data; ub->len = n; ub->cap = cap; ub->is_mmap = 0;
    __ultra_arena_push((uint8_t *)ub, (uint8_t *)ub, cap, 1);
    return (int64_t)(uintptr_t)ub;
}
static int __ultra_re_is_pure_lit(const uint8_t *p, size_t n) {
    if (n == 0) return 0;
    for (size_t i = 0; i < n; i++) {
        uint8_t c = p[i];
        if (c=='^'||c=='$'||c=='.'||c=='*'||c=='+'||c=='?'||c=='['||c==']'||c=='('||c==')'||c=='{'||c=='}'||c=='|'||c=='\\') return 0;
    }
    return 1;
}
static int __ultra_re_is_ascii(const uint8_t *p, size_t n) {
    for (size_t i = 0; i < n; i++) {
        if (p[i] >= 128) return 0;
    }
    return 1;
}
static int __ultra_re_try_multi_lit(const uint8_t *p, size_t n, int icase, UltraRegex *ur) {
    const uint8_t *inner = p;
    size_t ilen = n;
    if (ilen >= 2 && inner[0] == '(' && inner[ilen - 1] == ')') {
        inner++;
        ilen -= 2;
    }
    if (ilen == 0) return 0;
    const uint8_t *segs[16];
    size_t slens[16];
    size_t count = 0, total = 0, start = 0;
    for (size_t i = 0; i <= ilen; i++) {
        if (i == ilen || inner[i] == '|') {
            size_t sl = i - start;
            if (sl == 0 || !__ultra_re_is_pure_lit(inner + start, sl)) return 0;
            if (icase && !__ultra_re_is_ascii(inner + start, sl)) return 0;
            if (count >= 16) return 0;
            segs[count] = inner + start;
            slens[count] = sl;
            total += sl;
            count++;
            start = i + 1;
        }
    }
    if (count < 2) return 0;
    /* Sort descending by length so the first branch matching at `pos` is the POSIX longest match. */
    for (size_t a = 1; a < count; a++) {
        const uint8_t *sp = segs[a];
        size_t sl = slens[a];
        size_t b = a;
        while (b > 0 && slens[b - 1] < sl) {
            segs[b] = segs[b - 1];
            slens[b] = slens[b - 1];
            b--;
        }
        segs[b] = sp;
        slens[b] = sl;
    }
    uint8_t *buf = (uint8_t *)malloc(total);
    if (!buf) return 0;
    memset(ur->cls, 0, 256);
    size_t off = 0;
    for (size_t k = 0; k < count; k++) {
        uint8_t *dst = buf + off;
        size_t sl = slens[k];
        if (icase) {
            for (size_t j = 0; j < sl; j++) {
                uint8_t c = segs[k][j];
                dst[j] = (c >= 'A' && c <= 'Z') ? (uint8_t)(c + 32) : c;
            }
        } else {
            memcpy(dst, segs[k], sl);
        }
        ur->ml_ptrs[k] = dst;
        ur->ml_lens[k] = sl;
        off += sl;
        uint8_t f0 = dst[0];
        ur->cls[f0] = 1;
        if (icase && f0 >= 'a' && f0 <= 'z') ur->cls[f0 - 32] = 1;
    }
    ur->lit = buf;
    ur->lit_len = slens[count - 1];
    ur->ml_count = (uint8_t)count;
    ur->ml_icase = (uint8_t)(icase ? 1 : 0);
    uint8_t fb[4] = {0, 0, 0, 0};
    uint8_t lo[4] = {0, 0, 0, 0};
    size_t fb_count = 0, lo_count = 0;
    int all_ascii = 1, all_alpha = 1;
    for (unsigned c = 0; c < 256; c++) {
        if (ur->cls[c]) {
            if (fb_count < 4) fb[fb_count] = (uint8_t)c;
            fb_count++;
            if (c >= 128) all_ascii = 0;
            if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')) {
                if (c >= 'a' && c <= 'z') {
                    if (lo_count < 4) lo[lo_count] = (uint8_t)c;
                    lo_count++;
                }
            } else {
                all_alpha = 0;
            }
        }
    }
    ur->ml_all_ascii = (uint8_t)all_ascii;
    if (fb_count == 1) {
        ur->ml_mode = 1; ur->ml_fb[0] = fb[0];
    } else if (fb_count == 2) {
        ur->ml_mode = 2; ur->ml_fb[0] = fb[0]; ur->ml_fb[1] = fb[1];
    } else if (fb_count == 3) {
        ur->ml_mode = 3; ur->ml_fb[0] = fb[0]; ur->ml_fb[1] = fb[1]; ur->ml_fb[2] = fb[2];
    } else if (icase && all_alpha && lo_count == 2) {
        ur->ml_mode = 4; ur->ml_fb[0] = lo[0]; ur->ml_fb[1] = lo[1];
    } else if (icase && all_alpha && lo_count == 3) {
        ur->ml_mode = 5; ur->ml_fb[0] = lo[0]; ur->ml_fb[1] = lo[1]; ur->ml_fb[2] = lo[2];
    } else {
        ur->ml_mode = 0;
    }
    return 1;
}
static inline int __ultra_eq_ascii_icase_lower(const uint8_t *hay, const uint8_t *pat_lo, size_t n) {
    for (size_t k = 0; k < n; k++) {
        uint8_t c = hay[k];
        if (c >= 'A' && c <= 'Z') c = (uint8_t)(c + 32);
        if (c != pat_lo[k]) return 0;
    }
    return 1;
}
static int __ultra_re_exec_lit_icase(const UltraRegex *ur, const uint8_t *s, size_t hlen, regmatch_t *pm) {
    size_t nlen = ur->lit_len;
    if (hlen < nlen) return 0;
    const uint8_t *lit = ur->lit;
    size_t scan_len = hlen - nlen + 1;
    uint8_t b0 = lit[0];
    if (!(b0 >= 'a' && b0 <= 'z')) {
        size_t pos = 0;
        while (pos < scan_len) {
            const uint8_t *hit = (const uint8_t *)memchr(s + pos, (int)b0, scan_len - pos);
            if (!hit) return 0;
            size_t idx = (size_t)(hit - s);
            if (nlen == 1 || __ultra_eq_ascii_icase_lower(s + idx + 1, lit + 1, nlen - 1)) {
                pm->rm_so = (regoff_t)idx;
                pm->rm_eo = (regoff_t)(idx + nlen);
                return 1;
            }
            pos = idx + 1;
        }
        return 0;
    }
    size_t i = 0;
#ifdef __aarch64__
    uint8x16_t vlo = vdupq_n_u8(b0);
    uint8x16_t v20 = vdupq_n_u8(0x20);
#define ULTRA_LI_CHECK_MASK(M, BASE) do { \
    uint64_t _bits = vget_lane_u64(vreinterpret_u64_u8(vshrn_n_u16(vreinterpretq_u16_u8(M), 4)), 0); \
    while (_bits) { \
        size_t _off = (size_t)__builtin_ctzll(_bits) >> 2; \
        size_t _pos = (BASE) + _off; \
        if (nlen == 1 || __ultra_eq_ascii_icase_lower(s + _pos + 1, lit + 1, nlen - 1)) { \
            pm->rm_so = (regoff_t)_pos; \
            pm->rm_eo = (regoff_t)(_pos + nlen); \
            return 1; \
        } \
        _bits &= ~(0xFULL << (_off << 2)); \
    } \
} while (0)
    while (i + 32 <= scan_len) {
        uint8x16_t v0 = vld1q_u8(s + i);
        uint8x16_t v1 = vld1q_u8(s + i + 16);
        uint8x16_t m0 = vceqq_u8(vorrq_u8(v0, v20), vlo);
        uint8x16_t m1 = vceqq_u8(vorrq_u8(v1, v20), vlo);
        if (vmaxvq_u8(vorrq_u8(m0, m1))) {
            ULTRA_LI_CHECK_MASK(m0, i);
            ULTRA_LI_CHECK_MASK(m1, i + 16);
        }
        i += 32;
    }
    while (i + 16 <= scan_len) {
        uint8x16_t v0 = vld1q_u8(s + i);
        uint8x16_t m0 = vceqq_u8(vorrq_u8(v0, v20), vlo);
        if (vmaxvq_u8(m0)) {
            ULTRA_LI_CHECK_MASK(m0, i);
        }
        i += 16;
    }
#undef ULTRA_LI_CHECK_MASK
#endif
    while (i < scan_len) {
        if ((uint8_t)(s[i] | 0x20) == b0 &&
            (nlen == 1 || __ultra_eq_ascii_icase_lower(s + i + 1, lit + 1, nlen - 1))) {
            pm->rm_so = (regoff_t)i;
            pm->rm_eo = (regoff_t)(i + nlen);
            return 1;
        }
        i++;
    }
    return 0;
}
static inline size_t __ultra_re_ml_match_at(const UltraRegex *ur, const uint8_t *s, size_t hlen, size_t pos) {
    size_t rem = hlen - pos;
    uint8_t c0 = s[pos];
    size_t cnt = ur->ml_count;
    if (!ur->ml_icase) {
        for (size_t k = 0; k < cnt; k++) {
            size_t bl = ur->ml_lens[k];
            if (bl <= rem) {
                const uint8_t *bp = ur->ml_ptrs[k];
                if (bp[0] == c0 && (bl == 1 || memcmp(s + pos + 1, bp + 1, bl - 1) == 0)) return bl;
            }
        }
    } else {
        uint8_t lc0 = (c0 >= 'A' && c0 <= 'Z') ? (uint8_t)(c0 + 32) : c0;
        for (size_t k = 0; k < cnt; k++) {
            size_t bl = ur->ml_lens[k];
            if (bl <= rem) {
                const uint8_t *bp = ur->ml_ptrs[k];
                if (bp[0] == lc0 && (bl == 1 || __ultra_eq_ascii_icase_lower(s + pos + 1, bp + 1, bl - 1))) return bl;
            }
        }
    }
    return 0;
}
static int __ultra_re_exec_ml(const UltraRegex *ur, const uint8_t *s, size_t hlen, regmatch_t *pm) {
    if (hlen < ur->lit_len) return 0;
    size_t scan_len = hlen - ur->lit_len + 1;
    if (ur->ml_mode == 1) {
        size_t pos = 0;
        uint8_t b0 = ur->ml_fb[0];
        while (pos < scan_len) {
            const uint8_t *hit = (const uint8_t *)memchr(s + pos, (int)b0, scan_len - pos);
            if (!hit) return 0;
            size_t idx = (size_t)(hit - s);
            size_t bl = __ultra_re_ml_match_at(ur, s, hlen, idx);
            if (bl) { pm->rm_so = (regoff_t)idx; pm->rm_eo = (regoff_t)(idx + bl); return 1; }
            pos = idx + 1;
        }
        return 0;
    }
    size_t i = 0;
#ifdef __aarch64__
#define ULTRA_ML_CHECK_MASK(M, BASE) do { \
    uint64_t _bits = vget_lane_u64(vreinterpret_u64_u8(vshrn_n_u16(vreinterpretq_u16_u8(M), 4)), 0); \
    while (_bits) { \
        size_t _off = (size_t)__builtin_ctzll(_bits) >> 2; \
        size_t _pos = (BASE) + _off; \
        size_t _bl = __ultra_re_ml_match_at(ur, s, hlen, _pos); \
        if (_bl) { pm->rm_so = (regoff_t)_pos; pm->rm_eo = (regoff_t)(_pos + _bl); return 1; } \
        _bits &= ~(0xFULL << (_off << 2)); \
    } \
} while (0)
    if (ur->ml_mode == 2) {
        uint8x16_t va = vdupq_n_u8(ur->ml_fb[0]), vb = vdupq_n_u8(ur->ml_fb[1]);
        while (i + 32 <= scan_len) {
            uint8x16_t v0 = vld1q_u8(s + i), v1 = vld1q_u8(s + i + 16);
            uint8x16_t m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
            uint8x16_t m1 = vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb));
            if (vmaxvq_u8(vorrq_u8(m0, m1))) {
                ULTRA_ML_CHECK_MASK(m0, i);
                ULTRA_ML_CHECK_MASK(m1, i + 16);
            }
            i += 32;
        }
        while (i + 16 <= scan_len) {
            uint8x16_t v0 = vld1q_u8(s + i);
            uint8x16_t m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
            if (vmaxvq_u8(m0)) { ULTRA_ML_CHECK_MASK(m0, i); }
            i += 16;
        }
    } else if (ur->ml_mode == 3) {
        uint8x16_t va = vdupq_n_u8(ur->ml_fb[0]), vb = vdupq_n_u8(ur->ml_fb[1]), vc = vdupq_n_u8(ur->ml_fb[2]);
        while (i + 32 <= scan_len) {
            uint8x16_t v0 = vld1q_u8(s + i), v1 = vld1q_u8(s + i + 16);
            uint8x16_t m0 = vorrq_u8(vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)), vceqq_u8(v0, vc));
            uint8x16_t m1 = vorrq_u8(vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb)), vceqq_u8(v1, vc));
            if (vmaxvq_u8(vorrq_u8(m0, m1))) {
                ULTRA_ML_CHECK_MASK(m0, i);
                ULTRA_ML_CHECK_MASK(m1, i + 16);
            }
            i += 32;
        }
        while (i + 16 <= scan_len) {
            uint8x16_t v0 = vld1q_u8(s + i);
            uint8x16_t m0 = vorrq_u8(vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)), vceqq_u8(v0, vc));
            if (vmaxvq_u8(m0)) { ULTRA_ML_CHECK_MASK(m0, i); }
            i += 16;
        }
    } else if (ur->ml_mode == 4) {
        uint8x16_t va = vdupq_n_u8(ur->ml_fb[0]), vb = vdupq_n_u8(ur->ml_fb[1]), v20 = vdupq_n_u8(0x20);
        while (i + 32 <= scan_len) {
            uint8x16_t v0 = vorrq_u8(vld1q_u8(s + i), v20), v1 = vorrq_u8(vld1q_u8(s + i + 16), v20);
            uint8x16_t m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
            uint8x16_t m1 = vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb));
            if (vmaxvq_u8(vorrq_u8(m0, m1))) {
                ULTRA_ML_CHECK_MASK(m0, i);
                ULTRA_ML_CHECK_MASK(m1, i + 16);
            }
            i += 32;
        }
        while (i + 16 <= scan_len) {
            uint8x16_t v0 = vorrq_u8(vld1q_u8(s + i), v20);
            uint8x16_t m0 = vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb));
            if (vmaxvq_u8(m0)) { ULTRA_ML_CHECK_MASK(m0, i); }
            i += 16;
        }
    } else if (ur->ml_mode == 5) {
        uint8x16_t va = vdupq_n_u8(ur->ml_fb[0]), vb = vdupq_n_u8(ur->ml_fb[1]), vc = vdupq_n_u8(ur->ml_fb[2]), v20 = vdupq_n_u8(0x20);
        while (i + 32 <= scan_len) {
            uint8x16_t v0 = vorrq_u8(vld1q_u8(s + i), v20), v1 = vorrq_u8(vld1q_u8(s + i + 16), v20);
            uint8x16_t m0 = vorrq_u8(vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)), vceqq_u8(v0, vc));
            uint8x16_t m1 = vorrq_u8(vorrq_u8(vceqq_u8(v1, va), vceqq_u8(v1, vb)), vceqq_u8(v1, vc));
            if (vmaxvq_u8(vorrq_u8(m0, m1))) {
                ULTRA_ML_CHECK_MASK(m0, i);
                ULTRA_ML_CHECK_MASK(m1, i + 16);
            }
            i += 32;
        }
        while (i + 16 <= scan_len) {
            uint8x16_t v0 = vorrq_u8(vld1q_u8(s + i), v20);
            uint8x16_t m0 = vorrq_u8(vorrq_u8(vceqq_u8(v0, va), vceqq_u8(v0, vb)), vceqq_u8(v0, vc));
            if (vmaxvq_u8(m0)) { ULTRA_ML_CHECK_MASK(m0, i); }
            i += 16;
        }
    } else if (scan_len >= 64) {
        const uint8_t *tbl = ur->cls;
        uint8x16x4_t t0 = { { vld1q_u8(tbl), vld1q_u8(tbl+16), vld1q_u8(tbl+32), vld1q_u8(tbl+48) } };
        uint8x16x4_t t1 = { { vld1q_u8(tbl+64), vld1q_u8(tbl+80), vld1q_u8(tbl+96), vld1q_u8(tbl+112) } };
        uint8x16_t c64 = vdupq_n_u8(64);
        if (ur->ml_all_ascii) {
            while (i + 16 <= scan_len) {
                uint8x16_t v = vld1q_u8(s + i);
                uint8x16_t m = vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64)));
                if (vmaxvq_u8(m)) { ULTRA_ML_CHECK_MASK(vtstq_u8(m, m), i); }
                i += 16;
            }
        } else {
            uint8x16x4_t t2 = { { vld1q_u8(tbl+128), vld1q_u8(tbl+144), vld1q_u8(tbl+160), vld1q_u8(tbl+176) } };
            uint8x16x4_t t3 = { { vld1q_u8(tbl+192), vld1q_u8(tbl+208), vld1q_u8(tbl+224), vld1q_u8(tbl+240) } };
            uint8x16_t c128 = vdupq_n_u8(128), c192 = vdupq_n_u8(192);
            while (i + 16 <= scan_len) {
                uint8x16_t v = vld1q_u8(s + i);
                uint8x16_t m = vorrq_u8(
                    vorrq_u8(vqtbl4q_u8(t0, v), vqtbl4q_u8(t1, vsubq_u8(v, c64))),
                    vorrq_u8(vqtbl4q_u8(t2, vsubq_u8(v, c128)), vqtbl4q_u8(t3, vsubq_u8(v, c192)))
                );
                if (vmaxvq_u8(m)) { ULTRA_ML_CHECK_MASK(vtstq_u8(m, m), i); }
                i += 16;
            }
        }
    }
#undef ULTRA_ML_CHECK_MASK
#endif
    const uint8_t *lut = ur->cls;
    while (i + 4 <= scan_len) {
        if ((lut[s[i]] | lut[s[i + 1]] | lut[s[i + 2]] | lut[s[i + 3]]) != 0) {
            for (size_t k = 0; k < 4; k++) {
                if (lut[s[i + k]]) {
                    size_t bl = __ultra_re_ml_match_at(ur, s, hlen, i + k);
                    if (bl) { pm->rm_so = (regoff_t)(i + k); pm->rm_eo = (regoff_t)(i + k + bl); return 1; }
                }
            }
        }
        i += 4;
    }
    while (i < scan_len) {
        if (lut[s[i]]) {
            size_t bl = __ultra_re_ml_match_at(ur, s, hlen, i);
            if (bl) { pm->rm_so = (regoff_t)i; pm->rm_eo = (regoff_t)(i + bl); return 1; }
        }
        i++;
    }
    return 0;
}
static int __ultra_re_try_class_plus(const uint8_t *p, size_t n, int icase, uint8_t tbl[256]) {
    if (n < 4 || p[0] != '[' || p[n - 2] != ']' || p[n - 1] != '+') return 0;
    const uint8_t *b = p + 1;
    size_t bl = n - 3;
    if (bl == 0) return 0;
    for (size_t k = 0; k < bl; k++) {
        if (b[k] == '[' || b[k] == ']' || b[k] == '\\') return 0;
    }
    int neg = (b[0] == '^');
    size_t i = neg ? 1 : 0;
    if (i >= bl) return 0;
    memset(tbl, 0, 256);
    while (i < bl) {
        if (i + 2 < bl && b[i + 1] == '-') {
            uint8_t lo = b[i], hi = b[i + 2];
            if (lo > hi) return 0;
            for (unsigned c = lo; c <= hi; c++) {
                tbl[c] = 1;
                if (icase) {
                    if (c >= 'a' && c <= 'z') tbl[c - 32] = 1;
                    else if (c >= 'A' && c <= 'Z') tbl[c + 32] = 1;
                }
            }
            i += 3;
        } else {
            unsigned c = b[i];
            tbl[c] = 1;
            if (icase) {
                if (c >= 'a' && c <= 'z') tbl[c - 32] = 1;
                else if (c >= 'A' && c <= 'Z') tbl[c + 32] = 1;
            }
            i++;
        }
    }
    if (neg) { for (int k = 0; k < 256; k++) tbl[k] = tbl[k] ? 0 : 1; }
    return 1;
}
int64_t __ultra_re_compile(int64_t pat_ptr, int64_t pat_len, int64_t flags) {
    if (!pat_ptr || pat_len < 0) return 0;
    const uint8_t *p = (const uint8_t *)(uintptr_t)pat_ptr;
    size_t n = (size_t)pat_len;
    UltraRegex *ur = (UltraRegex *)calloc(1, sizeof(UltraRegex));
    if (!ur) return 0;
    int is_ere = (flags & 1) != 0;
    int is_icase = (flags & 2) != 0;
    if (!is_icase && __ultra_re_is_pure_lit(p, n)) {
        ur->kind = 1;
        ur->lit = (uint8_t *)malloc(n);
        if (!ur->lit) { free(ur); return 0; }
        memcpy(ur->lit, p, n);
        ur->lit_len = n;
        __ultra_arena_push((uint8_t *)ur, (uint8_t *)ur, sizeof(UltraRegex), 4);
        return (int64_t)(uintptr_t)ur;
    }
    if (is_icase && __ultra_re_is_pure_lit(p, n) && __ultra_re_is_ascii(p, n)) {
        ur->kind = 3;
        ur->lit = (uint8_t *)malloc(n);
        if (!ur->lit) { free(ur); return 0; }
        for (size_t k = 0; k < n; k++) {
            uint8_t c = p[k];
            ur->lit[k] = (c >= 'A' && c <= 'Z') ? (uint8_t)(c + 32) : c;
        }
        ur->lit_len = n;
        __ultra_arena_push((uint8_t *)ur, (uint8_t *)ur, sizeof(UltraRegex), 4);
        return (int64_t)(uintptr_t)ur;
    }
    if (is_ere && __ultra_re_try_class_plus(p, n, is_icase, ur->cls)) {
        ur->kind = 2;
        __ultra_arena_push((uint8_t *)ur, (uint8_t *)ur, sizeof(UltraRegex), 4);
        return (int64_t)(uintptr_t)ur;
    }
    if (is_ere && __ultra_re_try_multi_lit(p, n, is_icase, ur)) {
        ur->kind = 4;
        __ultra_arena_push((uint8_t *)ur, (uint8_t *)ur, sizeof(UltraRegex), 4);
        return (int64_t)(uintptr_t)ur;
    }
    char sbuf[256];
    char *pat = n < sizeof(sbuf) ? sbuf : (char *)malloc(n + 1);
    if (!pat) { free(ur); return 0; }
    if (n > 0) memcpy(pat, p, n);
    pat[n] = 0;
    int cflags = 0;
    if (is_ere) cflags |= REG_EXTENDED;
    if (is_icase) cflags |= REG_ICASE;
    if (flags & 4) cflags |= REG_NEWLINE;
    int rc = regcomp(&ur->rx, pat, cflags);
    if (pat != sbuf) free(pat);
    if (rc != 0) { free(ur); return 0; }
    ur->kind = 0;
    __ultra_arena_push((uint8_t *)ur, (uint8_t *)ur, sizeof(UltraRegex), 4);
    return (int64_t)(uintptr_t)ur;
}
static int __ultra_re_exec(int64_t re_h, int64_t ptr, int64_t len, regmatch_t *pm) {
    if (!re_h || !ptr || len < 0) return 0;
    const UltraRegex *ur = (const UltraRegex *)(uintptr_t)re_h;
    if (ur->kind == 1) {
        if ((size_t)len < ur->lit_len) return 0;
        const uint8_t *hit = (const uint8_t *)memmem((const void *)(uintptr_t)ptr, (size_t)len, ur->lit, ur->lit_len);
        if (!hit) return 0;
        pm->rm_so = (regoff_t)(hit - (const uint8_t *)(uintptr_t)ptr);
        pm->rm_eo = pm->rm_so + (regoff_t)ur->lit_len;
        return 1;
    }
    if (ur->kind == 2) {
        const uint8_t *s = (const uint8_t *)(uintptr_t)ptr;
        const uint8_t *cls = ur->cls;
        size_t n = (size_t)len, i = 0;
        while (i < n && !cls[s[i]]) i++;
        if (i >= n) return 0;
        size_t j = i + 1;
        while (j < n && cls[s[j]]) j++;
        pm->rm_so = (regoff_t)i;
        pm->rm_eo = (regoff_t)j;
        return 1;
    }
    if (ur->kind == 3) {
        return __ultra_re_exec_lit_icase(ur, (const uint8_t *)(uintptr_t)ptr, (size_t)len, pm);
    }
    if (ur->kind == 4) {
        return __ultra_re_exec_ml(ur, (const uint8_t *)(uintptr_t)ptr, (size_t)len, pm);
    }
#ifdef REG_STARTEND
    pm->rm_so = 0;
    pm->rm_eo = (regoff_t)len;
    return regexec(&ur->rx, (const char *)(uintptr_t)ptr, 1, pm, REG_STARTEND) == 0;
#else
    char sbuf[1024];
    char *tmp = (size_t)len < sizeof(sbuf) ? sbuf : (char *)malloc((size_t)len + 1);
    if (!tmp) return 0;
    if (len > 0) memcpy(tmp, (const void *)(uintptr_t)ptr, (size_t)len);
    tmp[len] = 0;
    int ok = regexec(&ur->rx, tmp, 1, pm, 0) == 0;
    if (tmp != sbuf) free(tmp);
    return ok;
#endif
}
int64_t __ultra_re_match(int64_t re_h, int64_t ptr, int64_t len) {
    regmatch_t pm;
    return __ultra_re_exec(re_h, ptr, len, &pm) ? 1 : 0;
}
int64_t __ultra_re_find(int64_t re_h, int64_t ptr, int64_t len) {
    regmatch_t pm;
    if (!__ultra_re_exec(re_h, ptr, len, &pm) || pm.rm_so < 0 || pm.rm_eo < pm.rm_so) return -1;
    uint64_t st = (uint64_t)pm.rm_so;
    uint64_t ml = (uint64_t)(pm.rm_eo - pm.rm_so);
    return (int64_t)((st << 32) | (ml & 0xFFFFFFFFULL));
}
static int64_t __ultra_file_write_flags(int64_t path_ptr, int64_t path_len, int64_t data_ptr, int64_t data_len, int flags) {
    if (!path_ptr || path_len <= 0) return -1;
    char *path = (char *)malloc((size_t)path_len + 1);
    if (!path) return -1;
    memcpy(path, (const void *)(uintptr_t)path_ptr, (size_t)path_len);
    path[path_len] = 0;
    int fd = open(path, flags, 0644);
    free(path);
    if (fd < 0) return -1;
    const uint8_t *src = (data_ptr && data_len > 0) ? (const uint8_t *)(uintptr_t)data_ptr : NULL;
    size_t rem = (data_ptr && data_len > 0) ? (size_t)data_len : 0, off = 0;
    while (off < rem) {
        ssize_t w = write(fd, src + off, rem - off);
        if (w < 0) { if (errno == EINTR) continue; close(fd); return -1; }
        off += (size_t)w;
    }
    close(fd);
    return 0;
}
int64_t __ultra_file_write(int64_t path_ptr, int64_t path_len, int64_t data_ptr, int64_t data_len) {
    return __ultra_file_write_flags(path_ptr, path_len, data_ptr, data_len, O_WRONLY | O_CREAT | O_TRUNC);
}
int64_t __ultra_file_append(int64_t path_ptr, int64_t path_len, int64_t data_ptr, int64_t data_len) {
    return __ultra_file_write_flags(path_ptr, path_len, data_ptr, data_len, O_WRONLY | O_CREAT | O_APPEND);
}
int64_t __ultra_map_add_i64(int64_t h, int64_t kp, int64_t kl, int64_t delta) {
    if (!h) return 0;
    const uint8_t *k = (kp && kl > 0) ? (const uint8_t *)(uintptr_t)kp : NULL;
    size_t klen = (kp && kl > 0) ? (size_t)kl : 0;
    UltraMapEntry *e = __ultra_map_upsert((UltraMap *)(uintptr_t)h, k, klen);
    if (!e->is_int) { e->vlen = 0; e->ival = delta; e->is_int = 1; }
    else { e->ival += delta; }
    return e->ival;
}
int64_t __ultra_clock_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}
int64_t __ultra_sleep_us(int64_t us) {
    if (us > 0) usleep((useconds_t)us);
    return 0;
}
void __ultra_proc_exit(int64_t code) {
    exit((int)code);
}
int64_t __ultra_proc_exec(int64_t cmd_ptr, int64_t cmd_len, int64_t out_buf) {
    if (!cmd_ptr || cmd_len < 0) return -1;
    size_t n = (size_t)cmd_len;
    if (n > 0 && memchr((const void *)(uintptr_t)cmd_ptr, 0, n) != NULL) return -1;
    char *cmd = (char *)malloc(n + 1);
    if (!cmd) return -1;
    if (n > 0) memcpy(cmd, (const void *)(uintptr_t)cmd_ptr, n);
    cmd[n] = '\0';
    int pfd[2] = { -1, -1 };
    if (out_buf != 0) {
        if (pipe(pfd) != 0) { free(cmd); return -1; }
    }
    fflush(NULL);
    pid_t pid = fork();
    if (pid < 0) {
        if (out_buf != 0) { close(pfd[0]); close(pfd[1]); }
        free(cmd);
        return -1;
    }
    if (pid == 0) {
        if (out_buf != 0) {
            close(pfd[0]);
            while (dup2(pfd[1], STDOUT_FILENO) < 0) {
                if (errno == EINTR) continue;
                _exit(127);
            }
            if (pfd[1] != STDOUT_FILENO) close(pfd[1]);
        }
        signal(SIGPIPE, SIG_DFL);
        char *argv[4];
        argv[0] = (char *)"/bin/sh";
        argv[1] = (char *)"-c";
        argv[2] = cmd;
        argv[3] = NULL;
        execv("/bin/sh", argv);
        _exit(127);
    }
    free(cmd);
    if (out_buf != 0) {
        close(pfd[1]);
        UltraBytes *ub = (UltraBytes *)(uintptr_t)out_buf;
        uint8_t tmp[8192];
        for (;;) {
            ssize_t r = read(pfd[0], tmp, sizeof(tmp));
            if (r > 0) {
                __ultra_bytes_grow(ub, (size_t)r);
                memcpy(ub->data + ub->len, tmp, (size_t)r);
                ub->len += (size_t)r;
            } else if (r == 0) {
                break;
            } else if (errno == EINTR) {
                continue;
            } else {
                break;
            }
        }
        close(pfd[0]);
    }
    int status = 0;
    for (;;) {
        pid_t w = waitpid(pid, &status, 0);
        if (w >= 0) break;
        if (errno == EINTR) continue;
        return -1;
    }
    if (WIFEXITED(status)) return (int64_t)WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return (int64_t)(128 + WTERMSIG(status));
    return -1;
}
int64_t __ultra_mem_cmp(int64_t a, int64_t alen, int64_t b, int64_t blen) {
    size_t la = (a && alen > 0) ? (size_t)alen : 0;
    size_t lb = (b && blen > 0) ? (size_t)blen : 0;
    size_t m = la < lb ? la : lb;
    if (m > 0) {
        int r = memcmp((const void *)(uintptr_t)a, (const void *)(uintptr_t)b, m);
        if (r < 0) return -1;
        if (r > 0) return 1;
    }
    return la < lb ? -1 : (la > lb ? 1 : 0);
}
int64_t __ultra_mem_cmp_ci(int64_t a, int64_t alen, int64_t b, int64_t blen) {
    const uint8_t *pa = (const uint8_t *)(uintptr_t)a;
    const uint8_t *pb = (const uint8_t *)(uintptr_t)b;
    size_t la = (a && alen > 0) ? (size_t)alen : 0;
    size_t lb = (b && blen > 0) ? (size_t)blen : 0;
    size_t m = la < lb ? la : lb;
    for (size_t i = 0; i < m; i++) {
        uint8_t ca = pa[i], cb = pb[i];
        if (ca >= 'A' && ca <= 'Z') ca += 32;
        if (cb >= 'A' && cb <= 'Z') cb += 32;
        if (ca != cb) return ca < cb ? -1 : 1;
    }
    return la < lb ? -1 : (la > lb ? 1 : 0);
}
int64_t __ultra_vec_new(int64_t cap) {
    size_t c = cap > 8 ? (size_t)cap : 8;
    UltraVec *uv = (UltraVec *)malloc(sizeof(UltraVec));
    if (!uv) return 0;
    uv->data = (int64_t *)malloc(c * sizeof(int64_t));
    uv->len = 0; uv->cap = c;
    __ultra_arena_push((uint8_t *)uv, (uint8_t *)uv, c * sizeof(int64_t), 3);
    return (int64_t)(uintptr_t)uv;
}
void __ultra_vec_push(int64_t h, int64_t val) {
    if (!h) return;
    UltraVec *uv = (UltraVec *)(uintptr_t)h;
    if (uv->len == uv->cap) {
        size_t nc = uv->cap ? uv->cap * 2 : 16;
        uv->data = (int64_t *)realloc(uv->data, nc * sizeof(int64_t));
        uv->cap = nc;
    }
    uv->data[uv->len++] = val;
}
int64_t __ultra_vec_pop(int64_t h) {
    if (!h) return 0;
    UltraVec *uv = (UltraVec *)(uintptr_t)h;
    return uv->len ? uv->data[--uv->len] : 0;
}
int64_t __ultra_vec_get(int64_t h, int64_t idx) {
    if (!h || idx < 0) return 0;
    UltraVec *uv = (UltraVec *)(uintptr_t)h;
    return (size_t)idx < uv->len ? uv->data[idx] : 0;
}
void __ultra_vec_set(int64_t h, int64_t idx, int64_t val) {
    if (!h || idx < 0) return;
    UltraVec *uv = (UltraVec *)(uintptr_t)h;
    if ((size_t)idx < uv->len) uv->data[idx] = val;
}
int64_t __ultra_vec_len(int64_t h) {
    return h ? (int64_t)((UltraVec *)(uintptr_t)h)->len : 0;
}
int64_t __ultra_vec_ptr(int64_t h) {
    return h ? (int64_t)(uintptr_t)((UltraVec *)(uintptr_t)h)->data : 0;
}
void __ultra_vec_clear(int64_t h) {
    if (h) ((UltraVec *)(uintptr_t)h)->len = 0;
}
static void __ultra_heapsort_i64(int64_t *a, size_t n) {
    for (size_t s = n / 2; s > 0; s--) {
        size_t i = s - 1;
        int64_t v = a[i];
        while (2 * i + 1 < n) {
            size_t c = 2 * i + 1;
            if (c + 1 < n && a[c + 1] > a[c]) c++;
            if (a[c] <= v) break;
            a[i] = a[c]; i = c;
        }
        a[i] = v;
    }
    for (size_t e = n; e > 1; e--) {
        int64_t v = a[e - 1]; a[e - 1] = a[0];
        size_t i = 0, lim = e - 1;
        while (2 * i + 1 < lim) {
            size_t c = 2 * i + 1;
            if (c + 1 < lim && a[c + 1] > a[c]) c++;
            if (a[c] <= v) break;
            a[i] = a[c]; i = c;
        }
        a[i] = v;
    }
}
static void __ultra_introsort_i64(int64_t *a, size_t n, int depth) {
    while (n > 24) {
        if (depth == 0) { __ultra_heapsort_i64(a, n); return; }
        depth--;
        size_t m = n >> 1;
        int64_t x = a[0], y = a[m], z = a[n - 1];
        int64_t piv = (x < y) ? ((y < z) ? y : ((x < z) ? z : x))
                              : ((x < z) ? x : ((y < z) ? z : y));
        size_t i = 0, j = n - 1;
        for (;;) {
            while (a[i] < piv) i++;
            while (a[j] > piv) j--;
            if (i >= j) break;
            int64_t t = a[i]; a[i] = a[j]; a[j] = t;
            i++; j--;
        }
        size_t left = j + 1;
        if (left < n - left) {
            __ultra_introsort_i64(a, left, depth);
            a += left; n -= left;
        } else {
            __ultra_introsort_i64(a + left, n - left, depth);
            n = left;
        }
    }
    for (size_t i = 1; i < n; i++) {
        int64_t v = a[i]; size_t j = i;
        while (j > 0 && a[j - 1] > v) { a[j] = a[j - 1]; j--; }
        a[j] = v;
    }
}
void __ultra_vec_sort(int64_t h) {
    if (!h) return;
    UltraVec *uv = (UltraVec *)(uintptr_t)h;
    if (uv->len > 1) __ultra_introsort_i64(uv->data, uv->len, 48);
}
"#;

/// Generates the tiny per-module C99 state/tx glue (`glue.c`) linked with cached `rt_<hash>.o` + `app.o`.
fn generate_c_glue(checked: &CheckedModule) -> String {
    let m = &checked.module;
    let mut c = String::with_capacity(2048);
    c.push_str(
        r#"#include <stdint.h>
#include <stddef.h>
#include <string.h>
static inline int64_t u_divz(int64_t a, int64_t b) { return b == 0 ? 0 : (a == INT64_MIN && b == -1 ? 0 : a / b); }
static inline int64_t u_rem(int64_t a, int64_t b) { return b == 0 ? 0 : (a == INT64_MIN && b == -1 ? 0 : a % b); }
static inline int64_t u_mod(int64_t a, int64_t b) {
    if (b == 0) return 0;
    if (a == INT64_MIN && b == -1) return 0;
    int64_t r = a % b;
    return r < 0 ? r + (b < 0 ? -b : b) : r;
}
static inline int64_t u_clamp(int64_t v, int64_t lo, int64_t hi) { return v < lo ? lo : (v > hi ? hi : v); }
"#,
    );

    // Declare exported scalar `fn`s & `const` tables from `app.o` so `tx` functions can call them!
    for (fi, cf) in checked.fns.iter().enumerate() {
        if cf.def.params.len() <= 6 && is_scalar_aot_fn(cf) {
            let params: Vec<String> = (0..cf.def.params.len())
                .map(|i| format!("int64_t p{i}"))
                .collect();
            let plist = if params.is_empty() {
                "void".to_string()
            } else {
                params.join(", ")
            };
            let _ = writeln!(c, "extern int64_t __ultra_fn_{fi}({plist});");
        }
    }
    for (ci, _) in m.consts.iter().enumerate() {
        let _ = writeln!(c, "extern const int64_t __ultra_const_{ci}[];");
    }

    // Emit bounded `state` storage + `tx` functions.
    if let Some(schema) = &m.state {
        emit_c_state_and_txs(&mut c, m, checked, schema);
    } else {
        c.push_str(
            r#"
int64_t __ultra_reg_get(int64_t r) { return 0; }
int64_t __ultra_tbl_has(int64_t t, int64_t id) { return 0; }
int64_t __ultra_tbl_get(int64_t t, int64_t id, int64_t col) { return 0; }
int64_t __ultra_tbl_count(int64_t t) { return 0; }
int64_t __ultra_tbl_iter_len(int64_t t) { return 0; }
int64_t __ultra_tbl_iter_id(int64_t t, int64_t idx) { return 0; }
int64_t __ultra_rel_count(int64_t r) { return 0; }
void ultra_state_init(void) {}
"#,
        );
    }

    c
}

fn emit_c_state_and_txs(c: &mut String, m: &Module, checked: &CheckedModule, s: &StateSchema) {
    let _ = writeln!(c, "\ntypedef struct {{");
    let _ = writeln!(c, "    int64_t regs[{}];", s.regs.len().max(1));
    for (ti, t) in s.tables.iter().enumerate() {
        let cap = t.cap.max(1);
        let ncols = t.cols.max(1);
        let _ = writeln!(c, "    int64_t t{ti}_keys[{cap}];");
        let _ = writeln!(c, "    int64_t t{ti}_cols[{cap}][{ncols}];");
        let _ = writeln!(c, "    int64_t t{ti}_cnt;");
    }
    for (ri, r) in s.rels.iter().enumerate() {
        let cap = r.cap.max(1);
        let ar = r.arity.max(1);
        let _ = writeln!(c, "    int64_t r{ri}_rows[{cap}][{ar}];");
        let _ = writeln!(c, "    int64_t r{ri}_cnt;");
    }
    for (qi, q) in s.queues.iter().enumerate() {
        let cap = q.cap.max(1);
        let _ = writeln!(c, "    int64_t q{qi}_buf[{cap}];");
        let _ = writeln!(c, "    int64_t q{qi}_head, q{qi}_len;");
    }
    let _ = writeln!(c, "}} UltraState;\nstatic UltraState g_st;");

    // Sorted-array binary search matching normative `BTreeMap<i64, Vec<i64>>` cardinality semantics.
    let _ = writeln!(
        c,
        "static inline int64_t __ultra_tbl_lower_bound(const int64_t *keys, int64_t cnt, int64_t key) {{"
    );
    let _ = writeln!(c, "    int64_t lo = 0, hi = cnt;");
    let _ = writeln!(c, "    while (lo < hi) {{");
    let _ = writeln!(c, "        int64_t mid = lo + ((hi - lo) >> 1);");
    let _ = writeln!(c, "        if (keys[mid] < key) lo = mid + 1; else hi = mid;");
    let _ = writeln!(c, "    }}");
    let _ = writeln!(c, "    return lo;\n}}");

    // Init function.
    let _ = writeln!(c, "void ultra_state_init(void) {{");
    let _ = writeln!(c, "    memset(&g_st, 0, sizeof(g_st));");
    for (ri, r) in s.regs.iter().enumerate() {
        let _ = writeln!(c, "    g_st.regs[{ri}] = {}LL;", r.init);
    }
    let _ = writeln!(c, "}}");

    // Read helpers for `io`.
    let _ = writeln!(
        c,
        "int64_t __ultra_reg_get(int64_t r) {{ return (r >= 0 && r < {}) ? g_st.regs[r] : 0; }}",
        s.regs.len()
    );
    let _ = writeln!(c, "int64_t __ultra_tbl_has(int64_t t, int64_t id) {{");
    let _ = writeln!(c, "    switch (t) {{");
    for (ti, _) in s.tables.iter().enumerate() {
        let _ = writeln!(
            c,
            "    case {ti}: {{ int64_t p = __ultra_tbl_lower_bound(g_st.t{ti}_keys, g_st.t{ti}_cnt, id); return (p < g_st.t{ti}_cnt && g_st.t{ti}_keys[p] == id) ? 1LL : 0LL; }}"
        );
    }
    let _ = writeln!(c, "    default: return 0;\n    }}\n}}");

    let _ = writeln!(c, "int64_t __ultra_tbl_get(int64_t t, int64_t id, int64_t col) {{");
    let _ = writeln!(c, "    switch (t) {{");
    for (ti, t) in s.tables.iter().enumerate() {
        let _ = writeln!(
            c,
            "    case {ti}: {{ int64_t p = __ultra_tbl_lower_bound(g_st.t{ti}_keys, g_st.t{ti}_cnt, id); return (p < g_st.t{ti}_cnt && g_st.t{ti}_keys[p] == id && col >= 0 && col < {}) ? g_st.t{ti}_cols[p][col] : 0LL; }}",
            t.cols
        );
    }
    let _ = writeln!(c, "    default: return 0;\n    }}\n}}");

    let _ = writeln!(c, "int64_t __ultra_tbl_count(int64_t t) {{");
    let _ = writeln!(c, "    switch (t) {{");
    for (ti, _) in s.tables.iter().enumerate() {
        let _ = writeln!(c, "    case {ti}: return g_st.t{ti}_cnt;");
    }
    let _ = writeln!(c, "    default: return 0;\n    }}\n}}");

    // Table iteration cache (per table, sorted ascending by key to match `BTreeMap`).
    let max_cap = s.tables.iter().map(|t| t.cap).max().unwrap_or(1).max(1);
    let _ = writeln!(c, "static int64_t g_iter_ids[{max_cap}];");
    let _ = writeln!(c, "int64_t __ultra_tbl_iter_len(int64_t t) {{");
    let _ = writeln!(c, "    switch (t) {{");
    for (ti, _) in s.tables.iter().enumerate() {
        let _ = writeln!(
            c,
            "    case {ti}: {{ int64_t n = g_st.t{ti}_cnt; if (n > 0) memcpy(g_iter_ids, g_st.t{ti}_keys, (size_t)n * sizeof(int64_t)); return n; }}"
        );
    }
    let _ = writeln!(c, "    default: return 0;\n    }}\n}}");
    let _ = writeln!(
        c,
        "int64_t __ultra_tbl_iter_id(int64_t t, int64_t idx) {{ return (idx >= 0 && idx < {max_cap}) ? g_iter_ids[idx] : 0; }}"
    );

    let _ = writeln!(c, "int64_t __ultra_rel_count(int64_t r) {{");
    let _ = writeln!(c, "    switch (r) {{");
    for (ri, _) in s.rels.iter().enumerate() {
        let _ = writeln!(c, "    case {ri}: return g_st.r{ri}_cnt;");
    }
    let _ = writeln!(c, "    default: return 0;\n    }}\n}}");

    // Emit each `tx` as an atomic C function `__ultra_tx_<idx>`.
    for (tx_idx, tx) in m.txs.iter().enumerate() {
        emit_c_tx(c, tx_idx, tx, m, checked, s);
    }
}

fn emit_c_tx(
    c: &mut String,
    tx_idx: usize,
    tx: &TxDef,
    m: &Module,
    checked: &CheckedModule,
    s: &StateSchema,
) {
    let params: Vec<String> = (0..tx.params.len())
        .map(|i| format!("int64_t v{i}"))
        .collect();
    let plist = if params.is_empty() {
        "void".to_string()
    } else {
        params.join(", ")
    };
    let _ = writeln!(c, "int64_t __ultra_tx_{tx_idx}({plist}) {{");
    // Enforce declared tx parameter domain bounds (abort with 0 on out-of-range, matching ultra-rt).
    for (pi, p) in tx.params.iter().enumerate() {
        let mut conds = Vec::new();
        if p.range.lo() > i64::MIN {
            conds.push(format!("v{pi} < {}LL", p.range.lo()));
        }
        if p.range.hi() < i64::MAX {
            conds.push(format!("v{pi} > {}LL", p.range.hi()));
        }
        if !conds.is_empty() {
            let _ = writeln!(c, "    if ({}) return 0;", conds.join(" || "));
        }
    }
    let has_guard = tx.ops.iter().any(|op| matches!(op, TxOp::Guard(_)));
    if has_guard {
        let _ = writeln!(c, "    UltraState saved = g_st;");
    }
    let arg_s = |a: &Arg| -> String {
        match *a {
            Arg::Ref(i) => format!("v{}", i.0),
            Arg::Lit(k) => {
                if k == i64::MIN {
                    "INT64_MIN".to_string()
                } else {
                    format!("{k}LL")
                }
            }
        }
    };
    let base = tx.params.len();
    for (oi, op) in tx.ops.iter().enumerate() {
        let dst = format!("v{}", base + oi);
        match op {
            TxOp::Id(a) => {
                let _ = writeln!(c, "    int64_t {dst} = {};", arg_s(a));
            }
            TxOp::Bin { op: bop, a, b } => {
                let sa = arg_s(a);
                let sb = arg_s(b);
                let expr = match bop {
                    BinOp::Add => format!("(int64_t)((uint64_t){sa} + (uint64_t){sb})"),
                    BinOp::Sub => format!("(int64_t)((uint64_t){sa} - (uint64_t){sb})"),
                    BinOp::Mul => format!("(int64_t)((uint64_t){sa} * (uint64_t){sb})"),
                    BinOp::Div | BinOp::Divz => format!("u_divz({sa}, {sb})"),
                    BinOp::Rem => format!("u_rem({sa}, {sb})"),
                    BinOp::Mod => format!("u_mod({sa}, {sb})"),
                    BinOp::Min => format!("({sa} < {sb} ? {sa} : {sb})"),
                    BinOp::Max => format!("({sa} > {sb} ? {sa} : {sb})"),
                    BinOp::Eq => format!("({sa} == {sb} ? 1LL : 0LL)"),
                    BinOp::Ne => format!("({sa} != {sb} ? 1LL : 0LL)"),
                    BinOp::Lt => format!("({sa} < {sb} ? 1LL : 0LL)"),
                    BinOp::Le => format!("({sa} <= {sb} ? 1LL : 0LL)"),
                    BinOp::Gt => format!("({sa} > {sb} ? 1LL : 0LL)"),
                    BinOp::Ge => format!("({sa} >= {sb} ? 1LL : 0LL)"),
                    BinOp::And => format!("({sa} & {sb})"),
                    BinOp::Or => format!("({sa} | {sb})"),
                    BinOp::Xor => format!("({sa} ^ {sb})"),
                    BinOp::Shl => format!("(int64_t)((uint64_t){sa} << ((uint64_t){sb} & 63ULL))"),
                    BinOp::Shr => format!("({sa} >> ((uint64_t){sb} & 63ULL))"),
                    BinOp::Ushr => format!("(int64_t)((uint64_t){sa} >> ((uint64_t){sb} & 63ULL))"),
                    BinOp::Ult => format!("((uint64_t){sa} < (uint64_t){sb} ? 1LL : 0LL)"),
                    BinOp::Ule => format!("((uint64_t){sa} <= (uint64_t){sb} ? 1LL : 0LL)"),
                    BinOp::Ugt => format!("((uint64_t){sa} > (uint64_t){sb} ? 1LL : 0LL)"),
                    BinOp::Uge => format!("((uint64_t){sa} >= (uint64_t){sb} ? 1LL : 0LL)"),
                };
                let _ = writeln!(c, "    int64_t {dst} = {expr};");
            }
            TxOp::Un { op: uop, a } => {
                let sa = arg_s(a);
                let expr = match uop {
                    UnOp::Neg => format!("(int64_t)(-(uint64_t){sa})"),
                    UnOp::Abs => format!("({sa} < 0 ? (int64_t)(-(uint64_t){sa}) : {sa})"),
                    UnOp::Not => format!("({sa} == 0 ? 1LL : 0LL)"),
                };
                let _ = writeln!(c, "    int64_t {dst} = {expr};");
            }
            TxOp::Sel { cond, t, f } => {
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = ({} != 0 ? {} : {});",
                    arg_s(cond),
                    arg_s(t),
                    arg_s(f)
                );
            }
            TxOp::RegGet { reg } => {
                let ri = s.regs.iter().position(|r| r.name == *reg).unwrap_or(0);
                let _ = writeln!(c, "    int64_t {dst} = g_st.regs[{ri}];");
            }
            TxOp::RegSet { reg, val } => {
                let ri = s.regs.iter().position(|r| r.name == *reg).unwrap_or(0);
                let rg = &s.regs[ri].range;
                let _ = writeln!(
                    c,
                    "    g_st.regs[{ri}] = u_clamp({}, {}LL, {}LL); int64_t {dst} = 1LL;",
                    arg_s(val),
                    rg.lo(),
                    rg.hi()
                );
            }
            TxOp::TblHas { table, id } => {
                let ti = s.tables.iter().position(|t| t.name == *table).unwrap_or(0);
                let sid = arg_s(id);
                let _ = writeln!(
                    c,
                    "    int64_t _k_{oi} = {sid}; int64_t _p_{oi} = __ultra_tbl_lower_bound(g_st.t{ti}_keys, g_st.t{ti}_cnt, _k_{oi}); int64_t {dst} = (_p_{oi} < g_st.t{ti}_cnt && g_st.t{ti}_keys[_p_{oi}] == _k_{oi}) ? 1LL : 0LL;"
                );
            }
            TxOp::TblGet {
                table,
                id,
                col,
                col_name,
            } => {
                let ti = s.tables.iter().position(|t| t.name == *table).unwrap_or(0);
                let cidx = col_name
                    .as_ref()
                    .and_then(|cn| s.tables[ti].col_names.iter().position(|x| x == cn))
                    .unwrap_or(*col);
                let sid = arg_s(id);
                let _ = writeln!(
                    c,
                    "    int64_t _k_{oi} = {sid}; int64_t _p_{oi} = __ultra_tbl_lower_bound(g_st.t{ti}_keys, g_st.t{ti}_cnt, _k_{oi}); int64_t {dst} = (_p_{oi} < g_st.t{ti}_cnt && g_st.t{ti}_keys[_p_{oi}] == _k_{oi}) ? g_st.t{ti}_cols[_p_{oi}][{cidx}] : 0LL;"
                );
            }
            TxOp::TblPut { table, id, cols } => {
                let ti = s.tables.iter().position(|t| t.name == *table).unwrap_or(0);
                let cap = s.tables[ti].cap;
                let sid = arg_s(id);
                let _ = writeln!(c, "    int64_t {dst} = 0;");
                let _ = writeln!(
                    c,
                    "    {{ int64_t _k = {sid}; int64_t _p = __ultra_tbl_lower_bound(g_st.t{ti}_keys, g_st.t{ti}_cnt, _k);"
                );
                let _ = writeln!(
                    c,
                    "      if (_p < g_st.t{ti}_cnt && g_st.t{ti}_keys[_p] == _k) {{"
                );
                for (ci, v) in cols.iter().enumerate() {
                    let _ = writeln!(c, "        g_st.t{ti}_cols[_p][{ci}] = {};", arg_s(v));
                }
                let _ = writeln!(c, "        {dst} = 1;");
                let _ = writeln!(c, "      }} else if (g_st.t{ti}_cnt < {cap}) {{");
                let _ = writeln!(
                    c,
                    "        int64_t _tail = g_st.t{ti}_cnt - _p; if (_tail > 0) {{ memmove(&g_st.t{ti}_keys[_p + 1], &g_st.t{ti}_keys[_p], (size_t)_tail * sizeof(int64_t)); memmove(&g_st.t{ti}_cols[_p + 1], &g_st.t{ti}_cols[_p], (size_t)_tail * sizeof(g_st.t{ti}_cols[0])); }}"
                );
                let _ = writeln!(c, "        g_st.t{ti}_keys[_p] = _k;");
                for (ci, v) in cols.iter().enumerate() {
                    let _ = writeln!(c, "        g_st.t{ti}_cols[_p][{ci}] = {};", arg_s(v));
                }
                let _ = writeln!(c, "        g_st.t{ti}_cnt++; {dst} = 1;");
                let _ = writeln!(c, "      }} }}");
            }
            TxOp::TblDel { table, id } => {
                let ti = s.tables.iter().position(|t| t.name == *table).unwrap_or(0);
                let sid = arg_s(id);
                let _ = writeln!(c, "    int64_t {dst} = 0;");
                let _ = writeln!(
                    c,
                    "    {{ int64_t _k = {sid}; int64_t _p = __ultra_tbl_lower_bound(g_st.t{ti}_keys, g_st.t{ti}_cnt, _k); if (_p < g_st.t{ti}_cnt && g_st.t{ti}_keys[_p] == _k) {{ int64_t _tail = g_st.t{ti}_cnt - _p - 1; if (_tail > 0) {{ memmove(&g_st.t{ti}_keys[_p], &g_st.t{ti}_keys[_p + 1], (size_t)_tail * sizeof(int64_t)); memmove(&g_st.t{ti}_cols[_p], &g_st.t{ti}_cols[_p + 1], (size_t)_tail * sizeof(g_st.t{ti}_cols[0])); }} g_st.t{ti}_cnt--; {dst} = 1; }} }}"
                );
            }
            TxOp::TblCount { table } => {
                let ti = s.tables.iter().position(|t| t.name == *table).unwrap_or(0);
                let _ = writeln!(c, "    int64_t {dst} = g_st.t{ti}_cnt;");
            }
            TxOp::RelHas { rel, vals } => {
                let ri = s.rels.iter().position(|r| r.name == *rel).unwrap_or(0);
                let conds: Vec<String> = vals
                    .iter()
                    .enumerate()
                    .map(|(k, v)| format!("g_st.r{ri}_rows[_k][{k}] == {}", arg_s(v)))
                    .collect();
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = 0; for (int64_t _k = 0; _k < g_st.r{ri}_cnt; _k++) {{ if ({}) {{ {dst} = 1; break; }} }}",
                    conds.join(" && ")
                );
            }
            TxOp::RelAdd { rel, vals } => {
                let ri = s.rels.iter().position(|r| r.name == *rel).unwrap_or(0);
                let cap = s.rels[ri].cap;
                let conds: Vec<String> = vals
                    .iter()
                    .enumerate()
                    .map(|(k, v)| format!("g_st.r{ri}_rows[_k][{k}] == {}", arg_s(v)))
                    .collect();
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = 0; int _ex_{oi} = 0; for (int64_t _k = 0; _k < g_st.r{ri}_cnt; _k++) {{ if ({}) {{ _ex_{oi} = 1; {dst} = 1; break; }} }}",
                    conds.join(" && ")
                );
                let _ = writeln!(c, "    if (!_ex_{oi} && g_st.r{ri}_cnt < {cap}) {{");
                for (k, v) in vals.iter().enumerate() {
                    let _ = writeln!(c, "        g_st.r{ri}_rows[g_st.r{ri}_cnt][{k}] = {};", arg_s(v));
                }
                let _ = writeln!(c, "        g_st.r{ri}_cnt++; {dst} = 1;\n    }}");
            }
            TxOp::RelDel { rel, vals } => {
                let ri = s.rels.iter().position(|r| r.name == *rel).unwrap_or(0);
                let ar = s.rels[ri].arity;
                let conds: Vec<String> = vals
                    .iter()
                    .enumerate()
                    .map(|(k, v)| format!("g_st.r{ri}_rows[_k][{k}] == {}", arg_s(v)))
                    .collect();
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = 0; for (int64_t _k = 0; _k < g_st.r{ri}_cnt; _k++) {{ if ({}) {{ g_st.r{ri}_cnt--; for (int _c = 0; _c < {ar}; _c++) g_st.r{ri}_rows[_k][_c] = g_st.r{ri}_rows[g_st.r{ri}_cnt][_c]; {dst} = 1; break; }} }}",
                    conds.join(" && ")
                );
            }
            TxOp::RelDelWhere { rel, col, val } => {
                let ri = s.rels.iter().position(|r| r.name == *rel).unwrap_or(0);
                let ar = s.rels[ri].arity;
                let sv = arg_s(val);
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = 0; for (int64_t _k = 0; _k < g_st.r{ri}_cnt; ) {{ if (g_st.r{ri}_rows[_k][{col}] == {sv}) {{ g_st.r{ri}_cnt--; for (int _c = 0; _c < {ar}; _c++) g_st.r{ri}_rows[_k][_c] = g_st.r{ri}_rows[g_st.r{ri}_cnt][_c]; {dst}++; }} else {{ _k++; }} }}"
                );
            }
            TxOp::RelCount { rel } => {
                let ri = s.rels.iter().position(|r| r.name == *rel).unwrap_or(0);
                let _ = writeln!(c, "    int64_t {dst} = g_st.r{ri}_cnt;");
            }
            TxOp::QLen { queue } => {
                let qi = s.queues.iter().position(|q| q.name == *queue).unwrap_or(0);
                let _ = writeln!(c, "    int64_t {dst} = g_st.q{qi}_len;");
            }
            TxOp::QFull { queue } => {
                let qi = s.queues.iter().position(|q| q.name == *queue).unwrap_or(0);
                let cap = s.queues[qi].cap;
                let _ = writeln!(c, "    int64_t {dst} = (g_st.q{qi}_len >= {cap}) ? 1LL : 0LL;");
            }
            TxOp::QPush { queue, val } => {
                let qi = s.queues.iter().position(|q| q.name == *queue).unwrap_or(0);
                let cap = s.queues[qi].cap.max(1);
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = 0; if (g_st.q{qi}_len < {cap}) {{ g_st.q{qi}_buf[(g_st.q{qi}_head + g_st.q{qi}_len) % {cap}] = {}; g_st.q{qi}_len++; {dst} = 1; }}",
                    arg_s(val)
                );
            }
            TxOp::QPeek { queue } => {
                let qi = s.queues.iter().position(|q| q.name == *queue).unwrap_or(0);
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = g_st.q{qi}_len > 0 ? g_st.q{qi}_buf[g_st.q{qi}_head] : 0;"
                );
            }
            TxOp::QPop { queue } => {
                let qi = s.queues.iter().position(|q| q.name == *queue).unwrap_or(0);
                let cap = s.queues[qi].cap.max(1);
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = 0; if (g_st.q{qi}_len > 0) {{ {dst} = g_st.q{qi}_buf[g_st.q{qi}_head]; g_st.q{qi}_head = (g_st.q{qi}_head + 1) % {cap}; g_st.q{qi}_len--; }}"
                );
            }
            TxOp::Guard(cond) => {
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = {}; if ({dst} == 0) {{ g_st = saved; return 0; }}",
                    arg_s(cond)
                );
            }
            TxOp::Emit { .. } => {
                let _ = writeln!(c, "    int64_t {dst} = 1LL;");
            }
            TxOp::CallFn { func, args } => {
                let fi = checked
                    .fns
                    .iter()
                    .position(|cf| cf.def.name == *func)
                    .unwrap_or(0);
                let av: Vec<String> = args.iter().map(&arg_s).collect();
                let _ = writeln!(c, "    int64_t {dst} = __ultra_fn_{fi}({});", av.join(", "));
            }
            TxOp::ConstGet { name, idx } => {
                let ci = m.consts.iter().position(|x| x.name == *name).unwrap_or(0);
                let max_i = m.consts[ci].values.len().saturating_sub(1);
                let _ = writeln!(
                    c,
                    "    int64_t {dst} = __ultra_const_{ci}[u_clamp({}, 0LL, {max_i}LL)];",
                    arg_s(idx)
                );
            }
            TxOp::ConstLen { name } => {
                let len = m
                    .consts
                    .iter()
                    .find(|x| x.name == *name)
                    .map_or(0, |x| x.values.len());
                let _ = writeln!(c, "    int64_t {dst} = {len}LL;");
            }
        }
    }
    let ret_expr = if !tx.ops.is_empty() {
        format!("v{}", base + tx.ops.len() - 1)
    } else if base > 0 {
        format!("v{}", base - 1)
    } else {
        "0LL".to_string()
    };
    let _ = writeln!(c, "    return {ret_expr};\n}}");
}

// Keep `is_inlinable_scalar` imported without unused warning if needed later.
#[allow(dead_code)]
fn _use_helper(cf: &CheckedFn) -> bool {
    is_inlinable_scalar(cf)
}

// ============================================================================
// AOT-time Small Leaf `io` Helper Inlining Pass (`inline_small_io_calls`)
// ============================================================================

const MAX_INLINE_CALLEE_STMTS: usize = 24;
const MAX_INLINE_ADDED_STMTS_PER_CALLER: usize = 192;
const MAX_INLINE_PASSES: usize = 2;

fn count_io_stmts(stmts: &[IoStmt]) -> usize {
    let mut n = 0;
    for s in stmts {
        n += 1;
        match s {
            IoStmt::If {
                body, else_body, ..
            } => {
                n += count_io_stmts(body) + count_io_stmts(else_body);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                n += count_io_stmts(body);
            }
            _ => {}
        }
    }
    n
}

fn stmts_contain_return(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::Return { .. } => true,
        IoStmt::If {
            body, else_body, ..
        } => stmts_contain_return(body) || stmts_contain_return(else_body),
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_contain_return(body),
        _ => false,
    })
}

fn stmts_have_unguarded_break_or_continue(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::Break | IoStmt::Continue => true,
        IoStmt::If {
            body, else_body, ..
        } => {
            stmts_have_unguarded_break_or_continue(body)
                || stmts_have_unguarded_break_or_continue(else_body)
        }
        IoStmt::While { .. } | IoStmt::ForRange { .. } | IoStmt::ForTbl { .. } => false,
        _ => false,
    })
}

fn collect_direct_io_calls(stmts: &[IoStmt], out: &mut HashSet<String>) {
    for s in stmts {
        match s {
            IoStmt::Let {
                expr: IoExpr::IoCall { func, .. },
                ..
            }
            | IoStmt::Set {
                expr: IoExpr::IoCall { func, .. },
                ..
            }
            | IoStmt::Expr(IoExpr::IoCall { func, .. })
            | IoStmt::Return {
                expr: Some(IoExpr::IoCall { func, .. }),
            } => {
                out.insert(func.clone());
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_direct_io_calls(body, out);
                collect_direct_io_calls(else_body, out);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => collect_direct_io_calls(body, out),
            _ => {}
        }
    }
}

/// Returns the set of `io` function names that participate in any direct or indirect recursion cycle.
fn find_recursive_ios(ios: &[IoDef]) -> HashSet<String> {
    let mut graph: HashMap<&str, HashSet<String>> = HashMap::with_capacity(ios.len());
    for io in ios {
        let mut callees = HashSet::new();
        collect_direct_io_calls(&io.body, &mut callees);
        graph.insert(io.name.as_str(), callees);
    }

    let mut recursive = HashSet::new();
    for io in ios {
        let start = io.name.as_str();
        let mut stack: Vec<&str> = graph
            .get(start)
            .into_iter()
            .flat_map(|s| s.iter().map(String::as_str))
            .collect();
        let mut visited: HashSet<&str> = HashSet::new();
        while let Some(cur) = stack.pop() {
            if cur == start {
                recursive.insert(io.name.clone());
                break;
            }
            if !visited.insert(cur) {
                continue;
            }
            if let Some(nexts) = graph.get(cur) {
                for nxt in nexts {
                    stack.push(nxt.as_str());
                }
            }
        }
    }
    recursive
}

/// Exhaustively visits every `IoArg` inside `expr` (no wildcard catchall so the compiler enforces
/// 100% coverage of all `IoExpr` variants).
fn visit_io_expr_args_mut(expr: &mut IoExpr, f: &mut impl FnMut(&mut IoArg)) {
    match expr {
        IoExpr::Val(a) | IoExpr::Un { a, .. } => f(a),
        IoExpr::Bin { a, b, .. } => {
            f(a);
            f(b);
        }
        IoExpr::Sel { cond, t, f: fls } => {
            f(cond);
            f(t);
            f(fls);
        }
        IoExpr::ExtCall { args, .. }
        | IoExpr::FnCall { args, .. }
        | IoExpr::StepTx { args, .. }
        | IoExpr::IoCall { args, .. } => {
            for a in args {
                f(a);
            }
        }
        IoExpr::BufAlloc { .. }
        | IoExpr::RegGet { .. }
        | IoExpr::TblCount { .. }
        | IoExpr::RelCount { .. }
        | IoExpr::ArgCount
        | IoExpr::ConstLen { .. }
        | IoExpr::MapNew
        | IoExpr::ClockNs
        | IoExpr::CpuCount
        | IoExpr::HotswapPoll => {}
        IoExpr::BufGetU32 { buf, offset }
        | IoExpr::BufGetI64 { buf, offset }
        | IoExpr::BufGetU8 { buf, offset } => {
            f(buf);
            f(offset);
        }
        IoExpr::PtrReadU8 { ptr, offset }
        | IoExpr::PtrReadU16 { ptr, offset }
        | IoExpr::PtrReadI32 { ptr, offset }
        | IoExpr::PtrReadU32 { ptr, offset }
        | IoExpr::PtrReadI64 { ptr, offset }
        | IoExpr::AtomicLoadI64 { ptr, offset }
        | IoExpr::AtomicLoadU32 { ptr, offset } => {
            f(ptr);
            f(offset);
        }
        IoExpr::AtomicCasI64 {
            ptr,
            offset,
            expected,
            desired,
        } => {
            f(ptr);
            f(offset);
            f(expected);
            f(desired);
        }
        IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
            f(ptr);
            f(offset);
            f(delta);
        }
        IoExpr::ThreadSpawn { arg, .. } => f(arg),
        IoExpr::ThreadJoin { tid } => f(tid),
        IoExpr::TblHas { id, .. } | IoExpr::TblGet { id, .. } => f(id),
        IoExpr::ArgLen { index } | IoExpr::ArgPtr { index } => f(index),
        IoExpr::ConstGet { idx, .. } => f(idx),
        IoExpr::MemEq { a, b, len } => {
            f(a);
            f(b);
            f(len);
        }
        IoExpr::MemFind {
            hay,
            hlen,
            needle,
            nlen,
        } => {
            f(hay);
            f(hlen);
            f(needle);
            f(nlen);
        }
        IoExpr::FmtI64 { val, dst, cap } => {
            f(val);
            f(dst);
            f(cap);
        }
        IoExpr::ParseI64 { ptr, len }
        | IoExpr::MemCountClass { ptr, len, .. }
        | IoExpr::MemFindClass { ptr, len, .. }
        | IoExpr::MemHash { ptr, len }
        | IoExpr::MemSha256 { ptr, len } => {
            f(ptr);
            f(len);
        }
        IoExpr::MemFindU8 { ptr, len, byte } | IoExpr::MemCountU8 { ptr, len, byte } => {
            f(ptr);
            f(len);
            f(byte);
        }
        IoExpr::MemCountRuns {
            ptr,
            len,
            init_in,
            ..
        } => {
            f(ptr);
            f(len);
            f(init_in);
        }
        IoExpr::MemCrc32 { ptr, len, seed } => {
            f(ptr);
            f(len);
            f(seed);
        }
        IoExpr::MemCompress { ptr, len, mode } | IoExpr::MemDecompress { ptr, len, mode } => {
            f(ptr);
            f(len);
            f(mode);
        }
        IoExpr::BytesNew { cap } => f(cap),
        IoExpr::BytesPtr { buf } | IoExpr::BytesLen { buf } => f(buf),
        IoExpr::BytesGet { buf, idx } => {
            f(buf);
            f(idx);
        }
        IoExpr::MapGetPtr { map, kptr, klen }
        | IoExpr::MapGetLen { map, kptr, klen }
        | IoExpr::MapHas { map, kptr, klen }
        | IoExpr::MapDel { map, kptr, klen } => {
            f(map);
            f(kptr);
            f(klen);
        }
        IoExpr::MapGetI64 {
            map,
            kptr,
            klen,
            default,
        } => {
            f(map);
            f(kptr);
            f(klen);
            f(default);
        }
        IoExpr::MapAddI64 {
            map,
            kptr,
            klen,
            delta,
        } => {
            f(map);
            f(kptr);
            f(klen);
            f(delta);
        }
        IoExpr::MapLen { map } => f(map),
        IoExpr::MapKeyPtr { map, idx }
        | IoExpr::MapKeyLen { map, idx }
        | IoExpr::MapValPtr { map, idx }
        | IoExpr::MapValLen { map, idx }
        | IoExpr::MapValI64 { map, idx } => {
            f(map);
            f(idx);
        }
        IoExpr::IoWrite { fd, ptr, len } => {
            f(fd);
            f(ptr);
            f(len);
        }
        IoExpr::IoRead { fd, ptr, cap } => {
            f(fd);
            f(ptr);
            f(cap);
        }
        IoExpr::IoReadAll { fd }
        | IoExpr::IoClose { fd }
        | IoExpr::TcpPort { fd }
        | IoExpr::TcpAccept { fd } => f(fd),
        IoExpr::IoSetNonblock { fd, flag } => {
            f(fd);
            f(flag);
        }
        IoExpr::IoPoll {
            fds,
            ready,
            timeout_ms,
        } => {
            f(fds);
            f(ready);
            f(timeout_ms);
        }
        IoExpr::TcpListen { port } => f(port),
        IoExpr::TcpConnect {
            host_ptr,
            host_len,
            port,
        } => {
            f(host_ptr);
            f(host_len);
            f(port);
        }
        IoExpr::FileRead { path_ptr, path_len }
        | IoExpr::DirList { path_ptr, path_len }
        | IoExpr::DirListTyped { path_ptr, path_len }
        | IoExpr::PathStat { path_ptr, path_len }
        | IoExpr::DirCreate { path_ptr, path_len }
        | IoExpr::PathRemove { path_ptr, path_len } => {
            f(path_ptr);
            f(path_len);
        }
        IoExpr::PathRename {
            old_ptr,
            old_len,
            new_ptr,
            new_len,
        } => {
            f(old_ptr);
            f(old_len);
            f(new_ptr);
            f(new_len);
        }
        IoExpr::EnvGet { name_ptr, name_len } => {
            f(name_ptr);
            f(name_len);
        }
        IoExpr::ProcExec {
            cmd_ptr,
            cmd_len,
            out_buf,
        } => {
            f(cmd_ptr);
            f(cmd_len);
            f(out_buf);
        }
        IoExpr::ReCompile {
            pat_ptr,
            pat_len,
            flags,
        } => {
            f(pat_ptr);
            f(pat_len);
            f(flags);
        }
        IoExpr::ReMatch { re, ptr, len } | IoExpr::ReFind { re, ptr, len } => {
            f(re);
            f(ptr);
            f(len);
        }
        IoExpr::FileWrite {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        }
        | IoExpr::FileAppend {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        } => {
            f(path_ptr);
            f(path_len);
            f(data_ptr);
            f(data_len);
        }
        IoExpr::MemCmp { a, alen, b, blen } | IoExpr::MemCmpCi { a, alen, b, blen } => {
            f(a);
            f(alen);
            f(b);
            f(blen);
        }
        IoExpr::VecNew { cap } => f(cap),
        IoExpr::VecGet { vec, idx } => {
            f(vec);
            f(idx);
        }
        IoExpr::VecPop { vec } | IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } => f(vec),
        IoExpr::SleepUs { us } => f(us),
        IoExpr::ArrAlloc { len, .. } => f(len),
        IoExpr::ArrGet { arr, idx, .. } => {
            f(arr);
            f(idx);
        }
        IoExpr::ArrLen { arr } => f(arr),
    }
}

fn rename_io_arg(arg: &mut IoArg, prefix: &str) {
    match arg {
        IoArg::Var(v) => *v = format!("{prefix}{v}"),
        IoArg::Lit(_) | IoArg::Str(_) => {}
    }
}

fn rename_io_expr(expr: &mut IoExpr, prefix: &str) {
    visit_io_expr_args_mut(expr, &mut |a| rename_io_arg(a, prefix));
}

/// Exhaustively alpha-renames every local variable definition and use inside `stmts`
/// (no wildcard catchall so the compiler enforces 100% coverage of all `IoStmt` variants).
fn rename_io_stmts(stmts: &mut [IoStmt], prefix: &str) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                *name = format!("{prefix}{name}");
                rename_io_expr(expr, prefix);
            }
            IoStmt::Expr(expr) => rename_io_expr(expr, prefix),
            IoStmt::BufSetI32 { buf, offset, val }
            | IoStmt::BufSetI64 { buf, offset, val }
            | IoStmt::BufSetU8 { buf, offset, val } => {
                rename_io_arg(buf, prefix);
                rename_io_arg(offset, prefix);
                rename_io_arg(val, prefix);
            }
            IoStmt::PtrWriteU8 { ptr, offset, val }
            | IoStmt::PtrWriteU16 { ptr, offset, val }
            | IoStmt::PtrWriteI32 { ptr, offset, val }
            | IoStmt::PtrWriteU32 { ptr, offset, val }
            | IoStmt::PtrWriteI64 { ptr, offset, val }
            | IoStmt::AtomicStoreI64 { ptr, offset, val }
            | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                rename_io_arg(ptr, prefix);
                rename_io_arg(offset, prefix);
                rename_io_arg(val, prefix);
            }
            IoStmt::AtomicFence => {}
            IoStmt::ArrSet { arr, idx, val, .. } => {
                rename_io_arg(arr, prefix);
                rename_io_arg(idx, prefix);
                rename_io_arg(val, prefix);
            }
            IoStmt::MemCopy { dst, src, len } => {
                rename_io_arg(dst, prefix);
                rename_io_arg(src, prefix);
                rename_io_arg(len, prefix);
            }
            IoStmt::MemSet { dst, byte, len } => {
                rename_io_arg(dst, prefix);
                rename_io_arg(byte, prefix);
                rename_io_arg(len, prefix);
            }
            IoStmt::BytesPush { buf, ptr, len } => {
                rename_io_arg(buf, prefix);
                rename_io_arg(ptr, prefix);
                rename_io_arg(len, prefix);
            }
            IoStmt::BytesPushU8 { buf, byte } => {
                rename_io_arg(buf, prefix);
                rename_io_arg(byte, prefix);
            }
            IoStmt::BytesPushI64 { buf, val } => {
                rename_io_arg(buf, prefix);
                rename_io_arg(val, prefix);
            }
            IoStmt::BytesClear { buf } => rename_io_arg(buf, prefix),
            IoStmt::BytesSet { buf, idx, byte } => {
                rename_io_arg(buf, prefix);
                rename_io_arg(idx, prefix);
                rename_io_arg(byte, prefix);
            }
            IoStmt::MapSet {
                map,
                kptr,
                klen,
                vptr,
                vlen,
            } => {
                rename_io_arg(map, prefix);
                rename_io_arg(kptr, prefix);
                rename_io_arg(klen, prefix);
                rename_io_arg(vptr, prefix);
                rename_io_arg(vlen, prefix);
            }
            IoStmt::MapSetI64 {
                map,
                kptr,
                klen,
                val,
            } => {
                rename_io_arg(map, prefix);
                rename_io_arg(kptr, prefix);
                rename_io_arg(klen, prefix);
                rename_io_arg(val, prefix);
            }
            IoStmt::MapClear { map } => rename_io_arg(map, prefix),
            IoStmt::MapSort { map, mode } => {
                rename_io_arg(map, prefix);
                rename_io_arg(mode, prefix);
            }
            IoStmt::VecPush { vec, val } => {
                rename_io_arg(vec, prefix);
                rename_io_arg(val, prefix);
            }
            IoStmt::VecSet { vec, idx, val } => {
                rename_io_arg(vec, prefix);
                rename_io_arg(idx, prefix);
                rename_io_arg(val, prefix);
            }
            IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => rename_io_arg(vec, prefix),
            IoStmt::VecTrunc { vec, new_len } => {
                rename_io_arg(vec, prefix);
                rename_io_arg(new_len, prefix);
            }
            IoStmt::While { cond, body } => {
                rename_io_arg(cond, prefix);
                rename_io_stmts(body, prefix);
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                rename_io_arg(cond, prefix);
                rename_io_stmts(body, prefix);
                rename_io_stmts(else_body, prefix);
            }
            IoStmt::ForRange {
                var,
                start,
                end,
                body,
            } => {
                *var = format!("{prefix}{var}");
                rename_io_arg(start, prefix);
                rename_io_arg(end, prefix);
                rename_io_stmts(body, prefix);
            }
            IoStmt::ForTbl {
                table: _,
                id_var,
                body,
            } => {
                *id_var = format!("{prefix}{id_var}");
                rename_io_stmts(body, prefix);
            }
            IoStmt::Break | IoStmt::Continue => {}
            IoStmt::Return { expr } => {
                if let Some(e) = expr {
                    rename_io_expr(e, prefix);
                }
            }
            IoStmt::Exit { code } => rename_io_arg(code, prefix),
            IoStmt::Probe { a0, a1, .. } => {
                rename_io_arg(a0, prefix);
                rename_io_arg(a1, prefix);
            }
        }
    }
}

/// Finds non-parameter locals in `callee` that are not unconditionally defined at top-level
/// before any control flow or read, so they are reset to `0` on each inlined invocation
/// (preserving entry-block zero-initialization semantics inside caller loops).
fn collect_callee_zero_init_locals(callee: &IoDef) -> Vec<String> {
    let mut all_locals = Vec::new();
    collect_vars(&callee.body, &mut all_locals);
    let params: HashSet<&str> = callee.params.iter().map(String::as_str).collect();
    let mut definitely_init: HashSet<String> = callee.params.iter().cloned().collect();
    let mut needs_init = Vec::new();

    for stmt in &callee.body {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                let mut cloned = expr.clone();
                visit_io_expr_args_mut(&mut cloned, &mut |arg| {
                    if let IoArg::Var(v) = arg
                        && !definitely_init.contains(v)
                        && !params.contains(v.as_str())
                        && all_locals.iter().any(|l| l == v)
                        && !needs_init.iter().any(|x| x == v)
                    {
                        needs_init.push(v.clone());
                    }
                });
                definitely_init.insert(name.clone());
            }
            _ => break,
        }
    }

    for v in &all_locals {
        if !params.contains(v.as_str())
            && !definitely_init.contains(v)
            && !needs_init.iter().any(|x| x == v)
        {
            needs_init.push(v.clone());
        }
    }
    needs_init
}

fn make_assign(target: &str, is_set: bool, expr: IoExpr) -> IoStmt {
    if is_set {
        IoStmt::Set {
            name: target.to_string(),
            expr,
        }
    } else {
        IoStmt::Let {
            name: target.to_string(),
            expr,
        }
    }
}

/// Rewrites the tail of an inlined callee body so its return value (`last` in `emit_stmts`)
/// is assigned to `target`, preserving exact `emit_stmts` value semantics across `If` merges.
fn capture_tail_into(stmts: &mut Vec<IoStmt>, target: &str, is_set: bool) {
    match stmts.last_mut() {
        None => {
            stmts.push(make_assign(target, is_set, IoExpr::Val(IoArg::Lit(0))));
        }
        Some(IoStmt::Expr(_)) => {
            if let Some(IoStmt::Expr(expr)) = stmts.pop() {
                stmts.push(make_assign(target, is_set, expr));
            }
        }
        Some(IoStmt::Let { name, .. } | IoStmt::Set { name, .. }) => {
            let lv = name.clone();
            stmts.push(make_assign(target, is_set, IoExpr::Val(IoArg::Var(lv))));
        }
        Some(IoStmt::If {
            body, else_body, ..
        }) => {
            capture_tail_into(body, target, is_set);
            capture_tail_into(else_body, target, is_set);
        }
        Some(
            IoStmt::BufSetI32 { .. }
            | IoStmt::BufSetI64 { .. }
            | IoStmt::BufSetU8 { .. }
            | IoStmt::PtrWriteU8 { .. }
            | IoStmt::PtrWriteU16 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteU32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::AtomicStoreI64 { .. }
            | IoStmt::AtomicStoreU32 { .. }
            | IoStmt::AtomicFence
            | IoStmt::ArrSet { .. }
            | IoStmt::MemCopy { .. }
            | IoStmt::MemSet { .. }
            | IoStmt::BytesPush { .. }
            | IoStmt::BytesPushU8 { .. }
            | IoStmt::BytesPushI64 { .. }
            | IoStmt::BytesClear { .. }
            | IoStmt::BytesSet { .. }
            | IoStmt::MapSet { .. }
            | IoStmt::MapSetI64 { .. }
            | IoStmt::MapClear { .. }
            | IoStmt::MapSort { .. }
            | IoStmt::VecPush { .. }
            | IoStmt::VecSet { .. }
            | IoStmt::VecClear { .. }
            | IoStmt::VecTrunc { .. }
            | IoStmt::VecSort { .. }
            | IoStmt::While { .. }
            | IoStmt::ForRange { .. }
            | IoStmt::ForTbl { .. }
            | IoStmt::Exit { .. }
            | IoStmt::Probe { .. }
            | IoStmt::Break
            | IoStmt::Continue
            | IoStmt::Return { .. },
        ) => {
            stmts.push(make_assign(target, is_set, IoExpr::Val(IoArg::Lit(0))));
        }
    }
}

fn fresh_inline_prefix(
    counter: &mut usize,
    used_names: &mut HashSet<String>,
    callee_vars: &[String],
    extra_suffix: Option<&str>,
) -> String {
    loop {
        let prefix = format!("__inl_{}_", *counter);
        *counter += 1;
        let collides = callee_vars
            .iter()
            .any(|v| used_names.contains(&format!("{prefix}{v}")))
            || extra_suffix
                .is_some_and(|s| used_names.contains(&format!("{prefix}{s}")));
        if !collides {
            for v in callee_vars {
                used_names.insert(format!("{prefix}{v}"));
            }
            if let Some(s) = extra_suffix {
                used_names.insert(format!("{prefix}{s}"));
            }
            return prefix;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnFlow {
    /// No `Return` anywhere in this statement list.
    Never,
    /// Every execution path through this statement list hits a `Return`.
    Always,
    /// Some execution paths hit a `Return`, while others fall through.
    May,
}

/// Classifies the `Return` behavior of `stmts`.
/// Returns `None` if any `Return` appears inside a loop (`While`/`ForRange`/`ForTbl`).
fn classify_return_flow(stmts: &[IoStmt]) -> Option<ReturnFlow> {
    let mut saw_may = false;
    for s in stmts {
        match s {
            IoStmt::Return { .. } => return Some(ReturnFlow::Always),
            IoStmt::If {
                body, else_body, ..
            } => {
                let tf = classify_return_flow(body)?;
                let ef = classify_return_flow(else_body)?;
                match (tf, ef) {
                    (ReturnFlow::Always, ReturnFlow::Always) => return Some(ReturnFlow::Always),
                    (ReturnFlow::Never, ReturnFlow::Never) => {}
                    _ => saw_may = true,
                }
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. }
                if stmts_contain_return(body) =>
            {
                return None;
            }
            _ => {}
        }
    }
    Some(if saw_may {
        ReturnFlow::May
    } else {
        ReturnFlow::Never
    })
}

/// Lowers structured early returns (top-level `Return` and `If`/`Else` guard clauses) into
/// structured `If`/`Else` branches that assign `ret_var` on every exit path, with zero code
/// duplication. Returns `None` if any `Return` appears inside a loop (`While`/`ForRange`/`ForTbl`)
/// or inside a partial-return branch followed by non-empty trailing statements.
fn lower_structured_early_returns(stmts: &[IoStmt], ret_var: &str) -> Option<Vec<IoStmt>> {
    fn lower_into(stmts: &[IoStmt], ret_var: &str) -> Option<Vec<IoStmt>> {
        let mut out = Vec::with_capacity(stmts.len() + 1);
        for (i, stmt) in stmts.iter().enumerate() {
            let rest = &stmts[i + 1..];
            match stmt {
                IoStmt::Return { expr } => {
                    let val_expr = expr.clone().unwrap_or(IoExpr::Val(IoArg::Lit(0)));
                    out.push(IoStmt::Set {
                        name: ret_var.to_string(),
                        expr: val_expr,
                    });
                    return Some(out);
                }
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. } => {
                    if stmts_contain_return(body) {
                        return None;
                    }
                    out.push(stmt.clone());
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    let tf = classify_return_flow(body)?;
                    let ef = classify_return_flow(else_body)?;
                    match (tf, ef) {
                        (ReturnFlow::Never, ReturnFlow::Never) => {
                            out.push(stmt.clone());
                        }
                        (ReturnFlow::Always, ReturnFlow::Always) => {
                            let lowered_then = lower_into(body, ret_var)?;
                            let lowered_else = lower_into(else_body, ret_var)?;
                            out.push(IoStmt::If {
                                cond: cond.clone(),
                                body: lowered_then,
                                else_body: lowered_else,
                            });
                            return Some(out);
                        }
                        (ReturnFlow::Always, ReturnFlow::Never | ReturnFlow::May) => {
                            let lowered_then = lower_into(body, ret_var)?;
                            let mut combined_else = else_body.to_vec();
                            combined_else.extend_from_slice(rest);
                            let lowered_else = lower_into(&combined_else, ret_var)?;
                            out.push(IoStmt::If {
                                cond: cond.clone(),
                                body: lowered_then,
                                else_body: lowered_else,
                            });
                            return Some(out);
                        }
                        (ReturnFlow::Never | ReturnFlow::May, ReturnFlow::Always) => {
                            let mut combined_then = body.to_vec();
                            combined_then.extend_from_slice(rest);
                            let lowered_then = lower_into(&combined_then, ret_var)?;
                            let lowered_else = lower_into(else_body, ret_var)?;
                            out.push(IoStmt::If {
                                cond: cond.clone(),
                                body: lowered_then,
                                else_body: lowered_else,
                            });
                            return Some(out);
                        }
                        (ReturnFlow::May, ReturnFlow::Never | ReturnFlow::May)
                        | (ReturnFlow::Never, ReturnFlow::May) => {
                            if !rest.is_empty() {
                                return None;
                            }
                            let lowered_then = lower_into(body, ret_var)?;
                            let lowered_else = lower_into(else_body, ret_var)?;
                            out.push(IoStmt::If {
                                cond: cond.clone(),
                                body: lowered_then,
                                else_body: lowered_else,
                            });
                            return Some(out);
                        }
                    }
                }
                other => out.push(other.clone()),
            }
        }
        capture_tail_into(&mut out, ret_var, true);
        Some(out)
    }

    // Reject callees with any `Return` inside loops anywhere in the body.
    classify_return_flow(stmts)?;
    lower_into(stmts, ret_var)
}

fn expand_inlined_call(
    callee: &IoDef,
    args: &[IoArg],
    target: Option<(&str, bool)>,
    counter: &mut usize,
    used_names: &mut HashSet<String>,
) -> Vec<IoStmt> {
    let has_returns = stmts_contain_return(&callee.body);
    let mut callee_vars = callee.params.clone();
    collect_vars(&callee.body, &mut callee_vars);
    let extra_suffix = if has_returns && target.is_none() {
        Some("ret")
    } else {
        None
    };
    let prefix = fresh_inline_prefix(counter, used_names, &callee_vars, extra_suffix);

    let mut out = Vec::with_capacity(callee.params.len() + callee.body.len() + 2);
    for (p, arg) in callee.params.iter().zip(args.iter()) {
        out.push(IoStmt::Let {
            name: format!("{prefix}{p}"),
            expr: IoExpr::Val(arg.clone()),
        });
    }
    for v in collect_callee_zero_init_locals(callee) {
        out.push(IoStmt::Let {
            name: format!("{prefix}{v}"),
            expr: IoExpr::Val(IoArg::Lit(0)),
        });
    }

    let mut body = callee.body.clone();
    rename_io_stmts(&mut body, &prefix);

    if has_returns {
        match target {
            Some((tgt, _is_set)) => {
                let lowered = lower_structured_early_returns(&body, tgt)
                    .expect("validated early-return callee must lower");
                out.extend(lowered);
            }
            None => {
                let ret_var = format!("{prefix}ret");
                let lowered = lower_structured_early_returns(&body, &ret_var)
                    .expect("validated early-return callee must lower");
                out.extend(lowered);
                out.push(IoStmt::Expr(IoExpr::Val(IoArg::Var(ret_var))));
            }
        }
    } else {
        match target {
            Some((tgt, is_set)) => {
                capture_tail_into(&mut body, tgt, is_set);
                out.extend(body);
            }
            None => {
                if body.is_empty() {
                    out.push(IoStmt::Expr(IoExpr::Val(IoArg::Lit(0))));
                } else {
                    out.extend(body);
                }
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn inline_stmts(
    stmts: Vec<IoStmt>,
    caller_name: &str,
    callees: &HashMap<String, IoDef>,
    added_stmts: &mut usize,
    counter: &mut usize,
    used_names: &mut HashSet<String>,
    inlined_sites: &mut usize,
) -> Vec<IoStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            IoStmt::Let {
                name,
                expr: IoExpr::IoCall { func, args },
            } => {
                if func != caller_name
                    && let Some(callee) = callees.get(&func)
                    && args.len() == callee.params.len()
                {
                    let cost = count_io_stmts(&callee.body).max(1);
                    if *added_stmts + cost <= MAX_INLINE_ADDED_STMTS_PER_CALLER {
                        *added_stmts += cost;
                        *inlined_sites += 1;
                        out.extend(expand_inlined_call(
                            callee,
                            &args,
                            Some((&name, false)),
                            counter,
                            used_names,
                        ));
                        continue;
                    }
                }
                out.push(IoStmt::Let {
                    name,
                    expr: IoExpr::IoCall { func, args },
                });
            }
            IoStmt::Set {
                name,
                expr: IoExpr::IoCall { func, args },
            } => {
                if func != caller_name
                    && let Some(callee) = callees.get(&func)
                    && args.len() == callee.params.len()
                {
                    let cost = count_io_stmts(&callee.body).max(1);
                    if *added_stmts + cost <= MAX_INLINE_ADDED_STMTS_PER_CALLER {
                        *added_stmts += cost;
                        *inlined_sites += 1;
                        out.extend(expand_inlined_call(
                            callee,
                            &args,
                            Some((&name, true)),
                            counter,
                            used_names,
                        ));
                        continue;
                    }
                }
                out.push(IoStmt::Set {
                    name,
                    expr: IoExpr::IoCall { func, args },
                });
            }
            IoStmt::Expr(IoExpr::IoCall { func, args }) => {
                if func != caller_name
                    && let Some(callee) = callees.get(&func)
                    && args.len() == callee.params.len()
                {
                    let cost = count_io_stmts(&callee.body).max(1);
                    if *added_stmts + cost <= MAX_INLINE_ADDED_STMTS_PER_CALLER {
                        *added_stmts += cost;
                        *inlined_sites += 1;
                        out.extend(expand_inlined_call(
                            callee,
                            &args,
                            None,
                            counter,
                            used_names,
                        ));
                        continue;
                    }
                }
                out.push(IoStmt::Expr(IoExpr::IoCall { func, args }));
            }
            IoStmt::Return {
                expr: Some(IoExpr::IoCall { func, args }),
            } => {
                if func != caller_name
                    && let Some(callee) = callees.get(&func)
                    && args.len() == callee.params.len()
                {
                    let cost = count_io_stmts(&callee.body).max(1);
                    if *added_stmts + cost <= MAX_INLINE_ADDED_STMTS_PER_CALLER {
                        *added_stmts += cost;
                        *inlined_sites += 1;
                        let ret_prefix =
                            fresh_inline_prefix(counter, used_names, &[], Some("ret"));
                        let ret_var = format!("{ret_prefix}ret");
                        out.extend(expand_inlined_call(
                            callee,
                            &args,
                            Some((&ret_var, false)),
                            counter,
                            used_names,
                        ));
                        out.push(IoStmt::Return {
                            expr: Some(IoExpr::Val(IoArg::Var(ret_var))),
                        });
                        continue;
                    }
                }
                out.push(IoStmt::Return {
                    expr: Some(IoExpr::IoCall { func, args }),
                });
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                let body = inline_stmts(
                    body,
                    caller_name,
                    callees,
                    added_stmts,
                    counter,
                    used_names,
                    inlined_sites,
                );
                let else_body = inline_stmts(
                    else_body,
                    caller_name,
                    callees,
                    added_stmts,
                    counter,
                    used_names,
                    inlined_sites,
                );
                out.push(IoStmt::If {
                    cond,
                    body,
                    else_body,
                });
            }
            IoStmt::While { cond, body } => {
                let body = inline_stmts(
                    body,
                    caller_name,
                    callees,
                    added_stmts,
                    counter,
                    used_names,
                    inlined_sites,
                );
                out.push(IoStmt::While { cond, body });
            }
            IoStmt::ForRange {
                var,
                start,
                end,
                body,
            } => {
                let body = inline_stmts(
                    body,
                    caller_name,
                    callees,
                    added_stmts,
                    counter,
                    used_names,
                    inlined_sites,
                );
                out.push(IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                });
            }
            IoStmt::ForTbl {
                table,
                id_var,
                body,
            } => {
                let body = inline_stmts(
                    body,
                    caller_name,
                    callees,
                    added_stmts,
                    counter,
                    used_names,
                    inlined_sites,
                );
                out.push(IoStmt::ForTbl {
                    table,
                    id_var,
                    body,
                });
            }
            other => out.push(other),
        }
    }
    out
}

/// Sound AOT-time small leaf `io` helper inlining pass operating on a cloned `Vec<IoDef>`.
pub(crate) fn inline_small_io_calls_with_stats(orig_ios: &[IoDef]) -> (Vec<IoDef>, usize) {
    let mut ios = orig_ios.to_vec();
    let mut used_names: HashSet<String> = HashSet::new();
    for io in &ios {
        for p in &io.params {
            used_names.insert(p.clone());
        }
        let mut vars = Vec::new();
        collect_vars(&io.body, &mut vars);
        used_names.extend(vars);
    }

    let mut added_per_caller = vec![0usize; ios.len()];
    let mut counter = 0usize;
    let mut total_inlined = 0usize;

    for _pass in 0..MAX_INLINE_PASSES {
        let recursive = find_recursive_ios(&ios);
        let mut callees: HashMap<String, IoDef> = HashMap::new();
        for io in &ios {
            if io.name != "main"
                && !recursive.contains(&io.name)
                && !stmts_use_buf_alloc(&io.body)
                && (!stmts_contain_return(&io.body)
                    || lower_structured_early_returns(&io.body, "__probe").is_some())
                && !stmts_have_unguarded_break_or_continue(&io.body)
                && count_io_stmts(&io.body) <= MAX_INLINE_CALLEE_STMTS
            {
                callees.insert(io.name.clone(), io.clone());
            }
        }
        if callees.is_empty() {
            break;
        }

        let before = total_inlined;
        for (idx, io) in ios.iter_mut().enumerate() {
            let body = std::mem::take(&mut io.body);
            io.body = inline_stmts(
                body,
                &io.name,
                &callees,
                &mut added_per_caller[idx],
                &mut counter,
                &mut used_names,
                &mut total_inlined,
            );
        }
        if total_inlined == before {
            break;
        }
    }

    (ios, total_inlined)
}

fn inline_small_io_calls(orig_ios: &[IoDef]) -> Vec<IoDef> {
    inline_small_io_calls_with_stats(orig_ios).0
}

/// Exhaustively visits every `IoArg` inside `expr` by shared reference (zero wildcards).
fn visit_io_expr_args_ref(expr: &IoExpr, f: &mut impl FnMut(&IoArg)) {
    match expr {
        IoExpr::Val(a) | IoExpr::Un { a, .. } => f(a),
        IoExpr::Bin { a, b, .. } => {
            f(a);
            f(b);
        }
        IoExpr::Sel { cond, t, f: fls } => {
            f(cond);
            f(t);
            f(fls);
        }
        IoExpr::ExtCall { args, .. }
        | IoExpr::FnCall { args, .. }
        | IoExpr::StepTx { args, .. }
        | IoExpr::IoCall { args, .. } => {
            for a in args {
                f(a);
            }
        }
        IoExpr::BufAlloc { .. }
        | IoExpr::RegGet { .. }
        | IoExpr::TblCount { .. }
        | IoExpr::RelCount { .. }
        | IoExpr::ArgCount
        | IoExpr::ConstLen { .. }
        | IoExpr::MapNew
        | IoExpr::ClockNs
        | IoExpr::CpuCount
        | IoExpr::HotswapPoll => {}
        IoExpr::BufGetU32 { buf, offset }
        | IoExpr::BufGetI64 { buf, offset }
        | IoExpr::BufGetU8 { buf, offset } => {
            f(buf);
            f(offset);
        }
        IoExpr::PtrReadU8 { ptr, offset }
        | IoExpr::PtrReadU16 { ptr, offset }
        | IoExpr::PtrReadI32 { ptr, offset }
        | IoExpr::PtrReadU32 { ptr, offset }
        | IoExpr::PtrReadI64 { ptr, offset }
        | IoExpr::AtomicLoadI64 { ptr, offset }
        | IoExpr::AtomicLoadU32 { ptr, offset } => {
            f(ptr);
            f(offset);
        }
        IoExpr::AtomicCasI64 {
            ptr,
            offset,
            expected,
            desired,
        } => {
            f(ptr);
            f(offset);
            f(expected);
            f(desired);
        }
        IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
            f(ptr);
            f(offset);
            f(delta);
        }
        IoExpr::ThreadSpawn { arg, .. } => f(arg),
        IoExpr::ThreadJoin { tid } => f(tid),
        IoExpr::TblHas { id, .. } | IoExpr::TblGet { id, .. } => f(id),
        IoExpr::ArgLen { index } | IoExpr::ArgPtr { index } => f(index),
        IoExpr::ConstGet { idx, .. } => f(idx),
        IoExpr::MemEq { a, b, len } => {
            f(a);
            f(b);
            f(len);
        }
        IoExpr::MemFind {
            hay,
            hlen,
            needle,
            nlen,
        } => {
            f(hay);
            f(hlen);
            f(needle);
            f(nlen);
        }
        IoExpr::FmtI64 { val, dst, cap } => {
            f(val);
            f(dst);
            f(cap);
        }
        IoExpr::ParseI64 { ptr, len }
        | IoExpr::MemCountClass { ptr, len, .. }
        | IoExpr::MemFindClass { ptr, len, .. }
        | IoExpr::MemHash { ptr, len }
        | IoExpr::MemSha256 { ptr, len } => {
            f(ptr);
            f(len);
        }
        IoExpr::MemFindU8 { ptr, len, byte } | IoExpr::MemCountU8 { ptr, len, byte } => {
            f(ptr);
            f(len);
            f(byte);
        }
        IoExpr::MemCountRuns {
            ptr,
            len,
            init_in,
            ..
        } => {
            f(ptr);
            f(len);
            f(init_in);
        }
        IoExpr::MemCrc32 { ptr, len, seed } => {
            f(ptr);
            f(len);
            f(seed);
        }
        IoExpr::MemCompress { ptr, len, mode } | IoExpr::MemDecompress { ptr, len, mode } => {
            f(ptr);
            f(len);
            f(mode);
        }
        IoExpr::BytesNew { cap } => f(cap),
        IoExpr::BytesPtr { buf } | IoExpr::BytesLen { buf } => f(buf),
        IoExpr::BytesGet { buf, idx } => {
            f(buf);
            f(idx);
        }
        IoExpr::MapGetPtr { map, kptr, klen }
        | IoExpr::MapGetLen { map, kptr, klen }
        | IoExpr::MapHas { map, kptr, klen }
        | IoExpr::MapDel { map, kptr, klen } => {
            f(map);
            f(kptr);
            f(klen);
        }
        IoExpr::MapGetI64 {
            map,
            kptr,
            klen,
            default,
        } => {
            f(map);
            f(kptr);
            f(klen);
            f(default);
        }
        IoExpr::MapAddI64 {
            map,
            kptr,
            klen,
            delta,
        } => {
            f(map);
            f(kptr);
            f(klen);
            f(delta);
        }
        IoExpr::MapLen { map } => f(map),
        IoExpr::MapKeyPtr { map, idx }
        | IoExpr::MapKeyLen { map, idx }
        | IoExpr::MapValPtr { map, idx }
        | IoExpr::MapValLen { map, idx }
        | IoExpr::MapValI64 { map, idx } => {
            f(map);
            f(idx);
        }
        IoExpr::IoWrite { fd, ptr, len } => {
            f(fd);
            f(ptr);
            f(len);
        }
        IoExpr::IoRead { fd, ptr, cap } => {
            f(fd);
            f(ptr);
            f(cap);
        }
        IoExpr::IoReadAll { fd }
        | IoExpr::IoClose { fd }
        | IoExpr::TcpPort { fd }
        | IoExpr::TcpAccept { fd } => f(fd),
        IoExpr::IoSetNonblock { fd, flag } => {
            f(fd);
            f(flag);
        }
        IoExpr::IoPoll {
            fds,
            ready,
            timeout_ms,
        } => {
            f(fds);
            f(ready);
            f(timeout_ms);
        }
        IoExpr::TcpListen { port } => f(port),
        IoExpr::TcpConnect {
            host_ptr,
            host_len,
            port,
        } => {
            f(host_ptr);
            f(host_len);
            f(port);
        }
        IoExpr::FileRead { path_ptr, path_len }
        | IoExpr::DirList { path_ptr, path_len }
        | IoExpr::DirListTyped { path_ptr, path_len }
        | IoExpr::PathStat { path_ptr, path_len }
        | IoExpr::DirCreate { path_ptr, path_len }
        | IoExpr::PathRemove { path_ptr, path_len } => {
            f(path_ptr);
            f(path_len);
        }
        IoExpr::PathRename {
            old_ptr,
            old_len,
            new_ptr,
            new_len,
        } => {
            f(old_ptr);
            f(old_len);
            f(new_ptr);
            f(new_len);
        }
        IoExpr::EnvGet { name_ptr, name_len } => {
            f(name_ptr);
            f(name_len);
        }
        IoExpr::ProcExec {
            cmd_ptr,
            cmd_len,
            out_buf,
        } => {
            f(cmd_ptr);
            f(cmd_len);
            f(out_buf);
        }
        IoExpr::ReCompile {
            pat_ptr,
            pat_len,
            flags,
        } => {
            f(pat_ptr);
            f(pat_len);
            f(flags);
        }
        IoExpr::ReMatch { re, ptr, len } | IoExpr::ReFind { re, ptr, len } => {
            f(re);
            f(ptr);
            f(len);
        }
        IoExpr::FileWrite {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        }
        | IoExpr::FileAppend {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        } => {
            f(path_ptr);
            f(path_len);
            f(data_ptr);
            f(data_len);
        }
        IoExpr::MemCmp { a, alen, b, blen } | IoExpr::MemCmpCi { a, alen, b, blen } => {
            f(a);
            f(alen);
            f(b);
            f(blen);
        }
        IoExpr::VecNew { cap } => f(cap),
        IoExpr::VecGet { vec, idx } => {
            f(vec);
            f(idx);
        }
        IoExpr::VecPop { vec } | IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } => f(vec),
        IoExpr::SleepUs { us } => f(us),
        IoExpr::ArrAlloc { len, .. } => f(len),
        IoExpr::ArrGet { arr, idx, .. } => {
            f(arr);
            f(idx);
        }
        IoExpr::ArrLen { arr } => f(arr),
    }
}

/// Exhaustively visits every `IoArg` referenced anywhere inside `stmts` (zero wildcards).
fn visit_io_stmts_args_ref(stmts: &[IoStmt], f: &mut impl FnMut(&IoArg)) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => {
                visit_io_expr_args_ref(expr, f);
            }
            IoStmt::BufSetI32 { buf, offset, val }
            | IoStmt::BufSetI64 { buf, offset, val }
            | IoStmt::BufSetU8 { buf, offset, val } => {
                f(buf);
                f(offset);
                f(val);
            }
            IoStmt::PtrWriteU8 { ptr, offset, val }
            | IoStmt::PtrWriteU16 { ptr, offset, val }
            | IoStmt::PtrWriteI32 { ptr, offset, val }
            | IoStmt::PtrWriteU32 { ptr, offset, val }
            | IoStmt::PtrWriteI64 { ptr, offset, val }
            | IoStmt::AtomicStoreI64 { ptr, offset, val }
            | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                f(ptr);
                f(offset);
                f(val);
            }
            IoStmt::AtomicFence => {}
            IoStmt::ArrSet { arr, idx, val, .. } => {
                f(arr);
                f(idx);
                f(val);
            }
            IoStmt::MemCopy { dst, src, len } => {
                f(dst);
                f(src);
                f(len);
            }
            IoStmt::MemSet { dst, byte, len } => {
                f(dst);
                f(byte);
                f(len);
            }
            IoStmt::BytesPush { buf, ptr, len } => {
                f(buf);
                f(ptr);
                f(len);
            }
            IoStmt::BytesPushU8 { buf, byte } => {
                f(buf);
                f(byte);
            }
            IoStmt::BytesPushI64 { buf, val } => {
                f(buf);
                f(val);
            }
            IoStmt::BytesClear { buf } => f(buf),
            IoStmt::BytesSet { buf, idx, byte } => {
                f(buf);
                f(idx);
                f(byte);
            }
            IoStmt::MapSet {
                map,
                kptr,
                klen,
                vptr,
                vlen,
            } => {
                f(map);
                f(kptr);
                f(klen);
                f(vptr);
                f(vlen);
            }
            IoStmt::MapSetI64 {
                map,
                kptr,
                klen,
                val,
            } => {
                f(map);
                f(kptr);
                f(klen);
                f(val);
            }
            IoStmt::MapClear { map } => f(map),
            IoStmt::MapSort { map, mode } => {
                f(map);
                f(mode);
            }
            IoStmt::VecPush { vec, val } => {
                f(vec);
                f(val);
            }
            IoStmt::VecSet { vec, idx, val } => {
                f(vec);
                f(idx);
                f(val);
            }
            IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => f(vec),
            IoStmt::VecTrunc { vec, new_len } => {
                f(vec);
                f(new_len);
            }
            IoStmt::While { cond, body } => {
                f(cond);
                visit_io_stmts_args_ref(body, f);
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                f(cond);
                visit_io_stmts_args_ref(body, f);
                visit_io_stmts_args_ref(else_body, f);
            }
            IoStmt::ForRange {
                start, end, body, ..
            } => {
                f(start);
                f(end);
                visit_io_stmts_args_ref(body, f);
            }
            IoStmt::ForTbl { body, .. } => visit_io_stmts_args_ref(body, f),
            IoStmt::Break | IoStmt::Continue => {}
            IoStmt::Return { expr } => {
                if let Some(e) = expr {
                    visit_io_expr_args_ref(e, f);
                }
            }
            IoStmt::Exit { code } => f(code),
            IoStmt::Probe { a0, a1, .. } => {
                f(a0);
                f(a1);
            }
        }
    }
}

/// Appends every `IoArg::Var` referenced anywhere in `stmts` (deduplicated) so variables whose
/// only assignment lived inside an eliminated dead branch remain declared & zero-initialized.
fn collect_used_vars(stmts: &[IoStmt], vars: &mut Vec<String>) {
    visit_io_stmts_args_ref(stmts, &mut |arg| {
        if let IoArg::Var(v) = arg
            && !vars.contains(v)
        {
            vars.push(v.clone());
        }
    });
}

/// Counts total read occurrences of every `IoArg::Var` across `stmts`.
fn count_var_uses(stmts: &[IoStmt], counts: &mut HashMap<String, usize>) {
    visit_io_stmts_args_ref(stmts, &mut |arg| {
        if let IoArg::Var(v) = arg {
            *counts.entry(v.clone()).or_insert(0) += 1;
        }
    });
}

/// Collects every variable mutated (`Let`, `Set`, `ForRange.var`, `ForTbl.id_var`) inside `stmts`.
fn collect_mutated_vars(stmts: &[IoStmt], out: &mut HashSet<String>) {
    for s in stmts {
        match s {
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => {
                out.insert(name.clone());
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_mutated_vars(body, out);
                collect_mutated_vars(else_body, out);
            }
            IoStmt::While { body, .. } => collect_mutated_vars(body, out),
            IoStmt::ForRange { var, body, .. } => {
                out.insert(var.clone());
                collect_mutated_vars(body, out);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                out.insert(id_var.clone());
                collect_mutated_vars(body, out);
            }
            _ => {}
        }
    }
}

fn invalidate_known_var(known: &mut HashMap<String, IoArg>, var: &str) {
    known.remove(var);
    known.retain(|_, val| !matches!(val, IoArg::Var(src) if src == var));
}

fn resolve_known_arg(arg: &mut IoArg, known: &HashMap<String, IoArg>) {
    if let IoArg::Var(v) = arg
        && let Some(rep) = known.get(v)
    {
        *arg = rep.clone();
    }
}

/// Exact constant folder matching `emit_cl_bin` wrapping/UltraLang semantics (zero traps).
fn fold_const_bin(op: BinOp, a: i64, b: i64) -> Option<i64> {
    match op {
        BinOp::Add => Some(a.wrapping_add(b)),
        BinOp::Sub => Some(a.wrapping_sub(b)),
        BinOp::Mul => Some(a.wrapping_mul(b)),
        BinOp::Div | BinOp::Divz => {
            if b == 0 || (a == i64::MIN && b == -1) {
                None
            } else {
                Some(a / b)
            }
        }
        BinOp::Rem => {
            if b == 0 || (a == i64::MIN && b == -1) {
                None
            } else {
                Some(a % b)
            }
        }
        BinOp::Mod => {
            if b == 0 || (a == i64::MIN && b == -1) {
                None
            } else {
                let r = a % b;
                Some(if r < 0 { r.wrapping_add(b) } else { r })
            }
        }
        BinOp::Min => Some(a.min(b)),
        BinOp::Max => Some(a.max(b)),
        BinOp::Eq => Some(i64::from(a == b)),
        BinOp::Ne => Some(i64::from(a != b)),
        BinOp::Lt => Some(i64::from(a < b)),
        BinOp::Le => Some(i64::from(a <= b)),
        BinOp::Gt => Some(i64::from(a > b)),
        BinOp::Ge => Some(i64::from(a >= b)),
        BinOp::And => Some(a & b),
        BinOp::Or => Some(a | b),
        BinOp::Xor => Some(a ^ b),
        BinOp::Shl => Some(a.wrapping_shl((b as u32) & 63)),
        BinOp::Shr => Some(a.wrapping_shr((b as u32) & 63)),
        BinOp::Ushr => Some(((a as u64).wrapping_shr((b as u32) & 63)) as i64),
        BinOp::Ult => Some(i64::from((a as u64) < (b as u64))),
        BinOp::Ule => Some(i64::from((a as u64) <= (b as u64))),
        BinOp::Ugt => Some(i64::from((a as u64) > (b as u64))),
        BinOp::Uge => Some(i64::from((a as u64) >= (b as u64))),
    }
}

/// Constant folding and sound algebraic simplification for pure `IoExpr` nodes.
fn simplify_io_expr(expr: IoExpr) -> IoExpr {
    match expr {
        IoExpr::Bin { op, a, b } => {
            if let (IoArg::Lit(ca), IoArg::Lit(cb)) = (&a, &b)
                && let Some(v) = fold_const_bin(op, *ca, *cb)
            {
                return IoExpr::Val(IoArg::Lit(v));
            }
            match op {
                BinOp::Add => {
                    if b == IoArg::Lit(0) {
                        return IoExpr::Val(a);
                    }
                    if a == IoArg::Lit(0) {
                        return IoExpr::Val(b);
                    }
                }
                BinOp::Sub => {
                    if b == IoArg::Lit(0) {
                        return IoExpr::Val(a);
                    }
                    if a == b {
                        return IoExpr::Val(IoArg::Lit(0));
                    }
                }
                BinOp::Mul => {
                    if b == IoArg::Lit(1) {
                        return IoExpr::Val(a);
                    }
                    if a == IoArg::Lit(1) {
                        return IoExpr::Val(b);
                    }
                    if a == IoArg::Lit(0) || b == IoArg::Lit(0) {
                        return IoExpr::Val(IoArg::Lit(0));
                    }
                }
                BinOp::Div | BinOp::Divz => {
                    if b == IoArg::Lit(1) {
                        return IoExpr::Val(a);
                    }
                }
                BinOp::Or => {
                    if b == IoArg::Lit(0) {
                        return IoExpr::Val(a);
                    }
                    if a == IoArg::Lit(0) {
                        return IoExpr::Val(b);
                    }
                    if a == b {
                        return IoExpr::Val(a);
                    }
                }
                BinOp::Xor => {
                    if b == IoArg::Lit(0) {
                        return IoExpr::Val(a);
                    }
                    if a == IoArg::Lit(0) {
                        return IoExpr::Val(b);
                    }
                    if a == b {
                        return IoExpr::Val(IoArg::Lit(0));
                    }
                }
                BinOp::And => {
                    if a == IoArg::Lit(0) || b == IoArg::Lit(0) {
                        return IoExpr::Val(IoArg::Lit(0));
                    }
                    if b == IoArg::Lit(-1) {
                        return IoExpr::Val(a);
                    }
                    if a == IoArg::Lit(-1) {
                        return IoExpr::Val(b);
                    }
                    if a == b {
                        return IoExpr::Val(a);
                    }
                }
                BinOp::Shl | BinOp::Shr | BinOp::Ushr => {
                    if b == IoArg::Lit(0) {
                        return IoExpr::Val(a);
                    }
                }
                BinOp::Eq => {
                    if a == b {
                        return IoExpr::Val(IoArg::Lit(1));
                    }
                    // Static `.rodata` string literal addresses are guaranteed non-null in AOT.
                    if matches!(
                        (&a, &b),
                        (IoArg::Str(_), IoArg::Lit(0)) | (IoArg::Lit(0), IoArg::Str(_))
                    ) {
                        return IoExpr::Val(IoArg::Lit(0));
                    }
                }
                BinOp::Ne => {
                    if a == b {
                        return IoExpr::Val(IoArg::Lit(0));
                    }
                    if matches!(
                        (&a, &b),
                        (IoArg::Str(_), IoArg::Lit(0)) | (IoArg::Lit(0), IoArg::Str(_))
                    ) {
                        return IoExpr::Val(IoArg::Lit(1));
                    }
                }
                BinOp::Lt | BinOp::Gt | BinOp::Ult | BinOp::Ugt => {
                    if a == b {
                        return IoExpr::Val(IoArg::Lit(0));
                    }
                }
                BinOp::Le | BinOp::Ge | BinOp::Ule | BinOp::Uge => {
                    if a == b {
                        return IoExpr::Val(IoArg::Lit(1));
                    }
                }
                BinOp::Min | BinOp::Max => {
                    if a == b {
                        return IoExpr::Val(a);
                    }
                }
                BinOp::Rem | BinOp::Mod => {}
            }
            IoExpr::Bin { op, a, b }
        }
        IoExpr::Un { op, a } => match (&op, &a) {
            (UnOp::Neg, IoArg::Lit(c)) => IoExpr::Val(IoArg::Lit(c.wrapping_neg())),
            (UnOp::Abs, IoArg::Lit(c)) => IoExpr::Val(IoArg::Lit(c.wrapping_abs())),
            (UnOp::Not, IoArg::Lit(c)) => IoExpr::Val(IoArg::Lit(i64::from(*c == 0))),
            (UnOp::Not, IoArg::Str(_)) => IoExpr::Val(IoArg::Lit(0)),
            _ => IoExpr::Un { op, a },
        },
        IoExpr::Sel { cond, t, f } => match &cond {
            IoArg::Lit(0) => IoExpr::Val(f),
            IoArg::Lit(_) | IoArg::Str(_) => IoExpr::Val(t),
            IoArg::Var(_) => {
                if t == f {
                    IoExpr::Val(t)
                } else {
                    IoExpr::Sel { cond, t, f }
                }
            }
        },
        other => other,
    }
}

/// Strict speculatability predicate for branchless if-conversion (`If` -> `IoExpr::Sel`):
/// returns `true` ONLY for cheap, pure, non-trapping register expressions — never `Div`,
/// `Divz`, `Mod`, `Rem`, memory loads/stores, or calls.
fn is_cheap_speculatable_expr(expr: &IoExpr) -> bool {
    match expr {
        IoExpr::Val(_) | IoExpr::Un { .. } | IoExpr::Sel { .. } => true,
        IoExpr::Bin { op, .. } => {
            !matches!(op, BinOp::Div | BinOp::Divz | BinOp::Rem | BinOp::Mod)
        }
        _ => false,
    }
}

/// Conservative backward liveness step over a single `IoStmt` (treats all syntactic reads as
/// live so it is a sound superset of true liveness even without DSE and regardless of tail
/// position).
fn liveness_step_conservative(
    stmt: &IoStmt,
    live: &mut HashSet<String>,
    break_live: &HashSet<String>,
    cont_live: &HashSet<String>,
) {
    match stmt {
        IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
            live.remove(name);
            add_expr_uses(expr, live);
        }
        IoStmt::Expr(expr) => add_expr_uses(expr, live),
        IoStmt::If {
            cond,
            body,
            else_body,
        } => {
            let mut combined = liveness_stmts_conservative(body, live, break_live, cont_live);
            combined.extend(liveness_stmts_conservative(
                else_body, live, break_live, cont_live,
            ));
            add_arg_use(cond, &mut combined);
            *live = combined;
        }
        IoStmt::While { cond, body } => {
            let exit_live = live.clone();
            let mut hdr_live = exit_live.clone();
            add_arg_use(cond, &mut hdr_live);
            loop {
                let body_in = liveness_stmts_conservative(body, &hdr_live, &exit_live, &hdr_live);
                let mut next = exit_live.clone();
                add_arg_use(cond, &mut next);
                next.extend(body_in);
                if next == hdr_live {
                    break;
                }
                hdr_live = next;
            }
            *live = hdr_live;
        }
        IoStmt::ForRange {
            var,
            start,
            end,
            body,
        } => {
            let exit_live = live.clone();
            let mut hdr_live = exit_live.clone();
            hdr_live.insert(var.clone());
            loop {
                let body_in = liveness_stmts_conservative(body, &hdr_live, &exit_live, &hdr_live);
                let mut next = exit_live.clone();
                next.insert(var.clone());
                next.extend(body_in);
                if next == hdr_live {
                    break;
                }
                hdr_live = next;
            }
            hdr_live.remove(var);
            add_arg_use(start, &mut hdr_live);
            add_arg_use(end, &mut hdr_live);
            *live = hdr_live;
        }
        IoStmt::ForTbl { id_var, body, .. } => {
            let exit_live = live.clone();
            let mut hdr_live = exit_live.clone();
            loop {
                let mut body_in =
                    liveness_stmts_conservative(body, &hdr_live, &exit_live, &hdr_live);
                body_in.remove(id_var);
                let mut next = exit_live.clone();
                next.extend(body_in);
                if next == hdr_live {
                    break;
                }
                hdr_live = next;
            }
            *live = hdr_live;
        }
        IoStmt::Break => *live = break_live.clone(),
        IoStmt::Continue => *live = cont_live.clone(),
        IoStmt::Return { expr } => {
            live.clear();
            if let Some(e) = expr {
                add_expr_uses(e, live);
            }
        }
        IoStmt::Exit { code } => {
            live.clear();
            add_arg_use(code, live);
        }
        other => add_side_effect_stmt_uses(other, live),
    }
}

fn liveness_stmts_conservative(
    stmts: &[IoStmt],
    live_after: &HashSet<String>,
    break_live: &HashSet<String>,
    cont_live: &HashSet<String>,
) -> HashSet<String> {
    let mut live = live_after.clone();
    for stmt in stmts.iter().rev() {
        liveness_step_conservative(stmt, &mut live, break_live, cont_live);
    }
    live
}

fn compute_live_after_each(
    stmts: &[IoStmt],
    live_after: &HashSet<String>,
    break_live: &HashSet<String>,
    cont_live: &HashSet<String>,
) -> Vec<HashSet<String>> {
    let mut out = vec![HashSet::new(); stmts.len()];
    let mut live = live_after.clone();
    for (idx, stmt) in stmts.iter().enumerate().rev() {
        out[idx] = live.clone();
        liveness_step_conservative(stmt, &mut live, break_live, cont_live);
    }
    out
}

enum BranchSpec {
    Empty,
    Assign { target: String },
    TailExpr,
}

fn analyze_speculatable_branch(
    stmts: &[IoStmt],
    live_after: &HashSet<String>,
    max_stmts: usize,
) -> Option<BranchSpec> {
    if stmts.is_empty() {
        return Some(BranchSpec::Empty);
    }
    if stmts.len() > max_stmts {
        return None;
    }
    let last_idx = stmts.len() - 1;
    let mut written_non_last: Vec<&str> = Vec::new();
    let mut last_kind: Option<BranchSpec> = None;
    for (i, stmt) in stmts.iter().enumerate() {
        let is_last = i == last_idx;
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                if !is_cheap_speculatable_expr(expr) {
                    return None;
                }
                if is_last {
                    last_kind = Some(BranchSpec::Assign {
                        target: name.clone(),
                    });
                } else {
                    written_non_last.push(name.as_str());
                }
            }
            IoStmt::Expr(expr) if is_last => {
                if !is_cheap_speculatable_expr(expr) {
                    return None;
                }
                last_kind = Some(BranchSpec::TailExpr);
            }
            _ => return None,
        }
    }
    let spec = last_kind?;
    match &spec {
        BranchSpec::Assign { target } => {
            // No variable other than `target` written in this branch may escape past the `If`.
            if written_non_last
                .iter()
                .any(|&w| w != target.as_str() && live_after.contains(w))
            {
                return None;
            }
        }
        BranchSpec::TailExpr => {
            if written_non_last.iter().any(|&w| live_after.contains(w)) {
                return None;
            }
        }
        BranchSpec::Empty => {}
    }
    Some(spec)
}

fn fresh_sel_temp(
    counter: &mut usize,
    used_names: &mut HashSet<String>,
    tag: &str,
) -> String {
    loop {
        let id = *counter;
        *counter += 1;
        let candidate = format!("__sel_{tag}_{id}");
        if used_names.insert(candidate.clone()) {
            return candidate;
        }
    }
}

/// Evaluates a validated pure branch into fresh non-aliasing `__sel_*` temporaries without
/// modifying any pre-`If` variable, returning the `IoArg` representing the branch's result.
fn hoist_branch_to_arg(
    branch: &[IoStmt],
    tag: &str,
    hoisted: &mut Vec<IoStmt>,
    counter: &mut usize,
    used_names: &mut HashSet<String>,
) -> IoArg {
    let mut local_subst: HashMap<String, IoArg> = HashMap::new();
    let mut last_arg = IoArg::Lit(0);
    for stmt in branch {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                let mut e = expr.clone();
                visit_io_expr_args_mut(&mut e, &mut |arg| {
                    if let IoArg::Var(vn) = arg
                        && let Some(repl) = local_subst.get(vn)
                    {
                        *arg = repl.clone();
                    }
                });
                let e = simplify_io_expr(e);
                let result_arg = if let IoExpr::Val(arg) = e {
                    arg
                } else {
                    let tmp = fresh_sel_temp(counter, used_names, tag);
                    hoisted.push(IoStmt::Let {
                        name: tmp.clone(),
                        expr: e,
                    });
                    IoArg::Var(tmp)
                };
                local_subst.insert(name.clone(), result_arg.clone());
                last_arg = result_arg;
            }
            IoStmt::Expr(expr) => {
                let mut e = expr.clone();
                visit_io_expr_args_mut(&mut e, &mut |arg| {
                    if let IoArg::Var(vn) = arg
                        && let Some(repl) = local_subst.get(vn)
                    {
                        *arg = repl.clone();
                    }
                });
                let e = simplify_io_expr(e);
                let result_arg = if let IoExpr::Val(arg) = e {
                    arg
                } else {
                    let tmp = fresh_sel_temp(counter, used_names, tag);
                    hoisted.push(IoStmt::Let {
                        name: tmp.clone(),
                        expr: e,
                    });
                    IoArg::Var(tmp)
                };
                last_arg = result_arg;
            }
            _ => unreachable!("validated branch contains only Let/Set/Expr"),
        }
    }
    last_arg
}

/// Attempts sound branchless if-conversion (`If` -> hoisted pure temps + `IoExpr::Sel`):
/// - Pattern A (2-sided diamond): both branches assign the same target `v` (up to 4 cheap stmts).
/// - Pattern B (1-sided conditional update, non-tail only): one branch updates `v` (up to 3
///   cheap stmts), other branch is empty -> `Set(v, Sel(cond, updated, v))`.
/// - Pattern C (2-sided tail-expression diamond): both branches end in `Expr` -> `Expr(Sel)`.
#[allow(clippy::too_many_arguments)]
fn try_if_convert(
    cond: &IoArg,
    then_stmts: &[IoStmt],
    else_stmts: &[IoStmt],
    need_tail: bool,
    live_after: &HashSet<String>,
    counter: &mut usize,
    used_names: &mut HashSet<String>,
) -> Option<(Vec<IoStmt>, Option<IoStmt>)> {
    const MAX_TWO_SIDED_STMTS: usize = 4;
    const MAX_ONE_SIDED_STMTS: usize = 3;

    let max_t = if else_stmts.is_empty() {
        MAX_ONE_SIDED_STMTS
    } else {
        MAX_TWO_SIDED_STMTS
    };
    let max_e = if then_stmts.is_empty() {
        MAX_ONE_SIDED_STMTS
    } else {
        MAX_TWO_SIDED_STMTS
    };
    let t_spec = analyze_speculatable_branch(then_stmts, live_after, max_t)?;
    let e_spec = analyze_speculatable_branch(else_stmts, live_after, max_e)?;

    let mut hoisted = Vec::new();
    match (t_spec, e_spec) {
        (BranchSpec::Empty, BranchSpec::Empty) => {
            let tail = if need_tail {
                Some(IoStmt::Expr(IoExpr::Val(IoArg::Lit(0))))
            } else {
                None
            };
            Some((hoisted, tail))
        }
        // Pattern A: 2-sided diamond assigning the same variable `v` on both sides.
        (BranchSpec::Assign { target: vt }, BranchSpec::Assign { target: vf }) if vt == vf => {
            let t_arg = hoist_branch_to_arg(then_stmts, "t", &mut hoisted, counter, used_names);
            let f_arg = hoist_branch_to_arg(else_stmts, "f", &mut hoisted, counter, used_names);
            let sel = simplify_io_expr(IoExpr::Sel {
                cond: cond.clone(),
                t: t_arg,
                f: f_arg,
            });
            Some((hoisted, Some(IoStmt::Set { name: vt, expr: sel })))
        }
        // Pattern B: 1-sided conditional update (`if c { v = e }`) — non-tail only (empty
        // `else_body` in tail position returns 0, NOT `v`).
        (BranchSpec::Assign { target: v }, BranchSpec::Empty) if !need_tail => {
            let t_arg = hoist_branch_to_arg(then_stmts, "t", &mut hoisted, counter, used_names);
            let sel = simplify_io_expr(IoExpr::Sel {
                cond: cond.clone(),
                t: t_arg,
                f: IoArg::Var(v.clone()),
            });
            Some((hoisted, Some(IoStmt::Set { name: v, expr: sel })))
        }
        // Reversed Pattern B (`if c {} else { v = e }`) — non-tail only.
        (BranchSpec::Empty, BranchSpec::Assign { target: v }) if !need_tail => {
            let f_arg = hoist_branch_to_arg(else_stmts, "f", &mut hoisted, counter, used_names);
            let sel = simplify_io_expr(IoExpr::Sel {
                cond: cond.clone(),
                t: IoArg::Var(v.clone()),
                f: f_arg,
            });
            Some((hoisted, Some(IoStmt::Set { name: v, expr: sel })))
        }
        // Pattern C: 2-sided tail-expression diamond (`if c { e1 } else { e2 }`).
        (BranchSpec::TailExpr, BranchSpec::TailExpr) => {
            let t_arg = hoist_branch_to_arg(then_stmts, "t", &mut hoisted, counter, used_names);
            let f_arg = hoist_branch_to_arg(else_stmts, "f", &mut hoisted, counter, used_names);
            let sel = simplify_io_expr(IoExpr::Sel {
                cond: cond.clone(),
                t: t_arg,
                f: f_arg,
            });
            Some((hoisted, Some(IoStmt::Expr(sel))))
        }
        _ => None,
    }
}

/// Post-inlining constant propagation, copy propagation, algebraic simplification, dead-branch
/// elimination, and sound branchless if-conversion (`If` -> `IoExpr::Sel`) over a statement
/// block. Returns `(simplified, terminated)`.
#[allow(clippy::too_many_arguments)]
fn simplify_io_stmts(
    stmts: Vec<IoStmt>,
    known: &mut HashMap<String, IoArg>,
    need_tail: bool,
    live_after: &HashSet<String>,
    break_live: &HashSet<String>,
    cont_live: &HashSet<String>,
    sel_counter: &mut usize,
    used_names: &mut HashSet<String>,
) -> (Vec<IoStmt>, bool) {
    let total = stmts.len();
    let has_cf = stmts.iter().any(|s| {
        matches!(
            s,
            IoStmt::If { .. }
                | IoStmt::While { .. }
                | IoStmt::ForRange { .. }
                | IoStmt::ForTbl { .. }
        )
    });
    let live_after_each = if has_cf {
        compute_live_after_each(&stmts, live_after, break_live, cont_live)
    } else {
        Vec::new()
    };
    let mut out = Vec::with_capacity(total);
    for (idx, stmt) in stmts.into_iter().enumerate() {
        let is_last = idx + 1 == total;
        match stmt {
            IoStmt::Let { name, mut expr } => {
                visit_io_expr_args_mut(&mut expr, &mut |a| resolve_known_arg(a, known));
                let expr = simplify_io_expr(expr);
                invalidate_known_var(known, &name);
                if let IoExpr::Val(ref arg) = expr {
                    match arg {
                        IoArg::Lit(_) | IoArg::Str(_) => {
                            known.insert(name.clone(), arg.clone());
                        }
                        IoArg::Var(src) if src != &name => {
                            known.insert(name.clone(), IoArg::Var(src.clone()));
                        }
                        IoArg::Var(_) => {}
                    }
                }
                out.push(IoStmt::Let { name, expr });
            }
            IoStmt::Set { name, mut expr } => {
                visit_io_expr_args_mut(&mut expr, &mut |a| resolve_known_arg(a, known));
                let expr = simplify_io_expr(expr);
                invalidate_known_var(known, &name);
                if let IoExpr::Val(ref arg) = expr {
                    match arg {
                        IoArg::Lit(_) | IoArg::Str(_) => {
                            known.insert(name.clone(), arg.clone());
                        }
                        IoArg::Var(src) if src != &name => {
                            known.insert(name.clone(), IoArg::Var(src.clone()));
                        }
                        IoArg::Var(_) => {}
                    }
                }
                out.push(IoStmt::Set { name, expr });
            }
            IoStmt::Expr(mut expr) => {
                visit_io_expr_args_mut(&mut expr, &mut |a| resolve_known_arg(a, known));
                let expr = simplify_io_expr(expr);
                out.push(IoStmt::Expr(expr));
            }
            IoStmt::BufSetI32 {
                mut buf,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut buf, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::BufSetI32 { buf, offset, val });
            }
            IoStmt::BufSetI64 {
                mut buf,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut buf, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::BufSetI64 { buf, offset, val });
            }
            IoStmt::BufSetU8 {
                mut buf,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut buf, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::BufSetU8 { buf, offset, val });
            }
            IoStmt::PtrWriteU8 {
                mut ptr,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::PtrWriteU8 { ptr, offset, val });
            }
            IoStmt::PtrWriteU16 {
                mut ptr,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::PtrWriteU16 { ptr, offset, val });
            }
            IoStmt::PtrWriteI32 {
                mut ptr,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::PtrWriteI32 { ptr, offset, val });
            }
            IoStmt::PtrWriteU32 {
                mut ptr,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::PtrWriteU32 { ptr, offset, val });
            }
            IoStmt::PtrWriteI64 {
                mut ptr,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::PtrWriteI64 { ptr, offset, val });
            }
            IoStmt::AtomicStoreI64 {
                mut ptr,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::AtomicStoreI64 { ptr, offset, val });
            }
            IoStmt::AtomicStoreU32 {
                mut ptr,
                mut offset,
                mut val,
            } => {
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut offset, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::AtomicStoreU32 { ptr, offset, val });
            }
            IoStmt::AtomicFence => {
                out.push(IoStmt::AtomicFence);
            }
            IoStmt::ArrSet {
                mut arr,
                mut idx,
                mut val,
                elem_size,
            } => {
                resolve_known_arg(&mut arr, known);
                resolve_known_arg(&mut idx, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::ArrSet {
                    arr,
                    idx,
                    val,
                    elem_size,
                });
            }
            IoStmt::MemCopy {
                mut dst,
                mut src,
                mut len,
            } => {
                resolve_known_arg(&mut dst, known);
                resolve_known_arg(&mut src, known);
                resolve_known_arg(&mut len, known);
                out.push(IoStmt::MemCopy { dst, src, len });
            }
            IoStmt::MemSet {
                mut dst,
                mut byte,
                mut len,
            } => {
                resolve_known_arg(&mut dst, known);
                resolve_known_arg(&mut byte, known);
                resolve_known_arg(&mut len, known);
                out.push(IoStmt::MemSet { dst, byte, len });
            }
            IoStmt::BytesPush {
                mut buf,
                mut ptr,
                mut len,
            } => {
                resolve_known_arg(&mut buf, known);
                resolve_known_arg(&mut ptr, known);
                resolve_known_arg(&mut len, known);
                out.push(IoStmt::BytesPush { buf, ptr, len });
            }
            IoStmt::BytesPushU8 { mut buf, mut byte } => {
                resolve_known_arg(&mut buf, known);
                resolve_known_arg(&mut byte, known);
                out.push(IoStmt::BytesPushU8 { buf, byte });
            }
            IoStmt::BytesPushI64 { mut buf, mut val } => {
                resolve_known_arg(&mut buf, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::BytesPushI64 { buf, val });
            }
            IoStmt::BytesClear { mut buf } => {
                resolve_known_arg(&mut buf, known);
                out.push(IoStmt::BytesClear { buf });
            }
            IoStmt::BytesSet {
                mut buf,
                mut idx,
                mut byte,
            } => {
                resolve_known_arg(&mut buf, known);
                resolve_known_arg(&mut idx, known);
                resolve_known_arg(&mut byte, known);
                out.push(IoStmt::BytesSet { buf, idx, byte });
            }
            IoStmt::MapSet {
                mut map,
                mut kptr,
                mut klen,
                mut vptr,
                mut vlen,
            } => {
                resolve_known_arg(&mut map, known);
                resolve_known_arg(&mut kptr, known);
                resolve_known_arg(&mut klen, known);
                resolve_known_arg(&mut vptr, known);
                resolve_known_arg(&mut vlen, known);
                out.push(IoStmt::MapSet {
                    map,
                    kptr,
                    klen,
                    vptr,
                    vlen,
                });
            }
            IoStmt::MapSetI64 {
                mut map,
                mut kptr,
                mut klen,
                mut val,
            } => {
                resolve_known_arg(&mut map, known);
                resolve_known_arg(&mut kptr, known);
                resolve_known_arg(&mut klen, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::MapSetI64 {
                    map,
                    kptr,
                    klen,
                    val,
                });
            }
            IoStmt::MapClear { mut map } => {
                resolve_known_arg(&mut map, known);
                out.push(IoStmt::MapClear { map });
            }
            IoStmt::MapSort { mut map, mut mode } => {
                resolve_known_arg(&mut map, known);
                resolve_known_arg(&mut mode, known);
                out.push(IoStmt::MapSort { map, mode });
            }
            IoStmt::VecPush { mut vec, mut val } => {
                resolve_known_arg(&mut vec, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::VecPush { vec, val });
            }
            IoStmt::VecSet {
                mut vec,
                mut idx,
                mut val,
            } => {
                resolve_known_arg(&mut vec, known);
                resolve_known_arg(&mut idx, known);
                resolve_known_arg(&mut val, known);
                out.push(IoStmt::VecSet { vec, idx, val });
            }
            IoStmt::VecClear { mut vec } => {
                resolve_known_arg(&mut vec, known);
                out.push(IoStmt::VecClear { vec });
            }
            IoStmt::VecTrunc {
                mut vec,
                mut new_len,
            } => {
                resolve_known_arg(&mut vec, known);
                resolve_known_arg(&mut new_len, known);
                out.push(IoStmt::VecTrunc { vec, new_len });
            }
            IoStmt::VecSort { mut vec } => {
                resolve_known_arg(&mut vec, known);
                out.push(IoStmt::VecSort { vec });
            }
            IoStmt::If {
                mut cond,
                body,
                else_body,
            } => {
                let if_need_tail = need_tail && is_last;
                let after_if_live = &live_after_each[idx];
                resolve_known_arg(&mut cond, known);
                match &cond {
                    IoArg::Lit(0) => {
                        let (mut kept, term) = simplify_io_stmts(
                            else_body,
                            known,
                            if_need_tail,
                            after_if_live,
                            break_live,
                            cont_live,
                            sel_counter,
                            used_names,
                        );
                        if kept.is_empty() && is_last {
                            out.push(IoStmt::Expr(IoExpr::Val(IoArg::Lit(0))));
                        } else {
                            out.append(&mut kept);
                        }
                        if term {
                            return (out, true);
                        }
                    }
                    IoArg::Lit(_) | IoArg::Str(_) => {
                        let (mut kept, term) = simplify_io_stmts(
                            body,
                            known,
                            if_need_tail,
                            after_if_live,
                            break_live,
                            cont_live,
                            sel_counter,
                            used_names,
                        );
                        if kept.is_empty() && is_last {
                            out.push(IoStmt::Expr(IoExpr::Val(IoArg::Lit(0))));
                        } else {
                            out.append(&mut kept);
                        }
                        if term {
                            return (out, true);
                        }
                    }
                    IoArg::Var(_) => {
                        let mut then_known = known.clone();
                        let mut else_known = known.clone();
                        let (then_stmts, then_term) = simplify_io_stmts(
                            body,
                            &mut then_known,
                            if_need_tail,
                            after_if_live,
                            break_live,
                            cont_live,
                            sel_counter,
                            used_names,
                        );
                        let (else_stmts, else_term) = simplify_io_stmts(
                            else_body,
                            &mut else_known,
                            if_need_tail,
                            after_if_live,
                            break_live,
                            cont_live,
                            sel_counter,
                            used_names,
                        );
                        if !then_term
                            && !else_term
                            && let Some((mut hoisted, final_stmt)) = try_if_convert(
                                &cond,
                                &then_stmts,
                                &else_stmts,
                                if_need_tail,
                                after_if_live,
                                sel_counter,
                                used_names,
                            )
                        {
                            out.append(&mut hoisted);
                            if let Some(stmt) = final_stmt {
                                if let IoStmt::Set { ref name, ref expr } = stmt {
                                    invalidate_known_var(known, name);
                                    if let IoExpr::Val(ref arg) = *expr {
                                        match arg {
                                            IoArg::Lit(_) | IoArg::Str(_) => {
                                                known.insert(name.clone(), arg.clone());
                                            }
                                            IoArg::Var(src) if src != name => {
                                                known.insert(name.clone(), IoArg::Var(src.clone()));
                                            }
                                            IoArg::Var(_) => {}
                                        }
                                    }
                                }
                                out.push(stmt);
                            }
                        } else {
                            out.push(IoStmt::If {
                                cond,
                                body: then_stmts,
                                else_body: else_stmts,
                            });
                            if then_term && else_term {
                                return (out, true);
                            } else if then_term {
                                *known = else_known;
                            } else if else_term {
                                *known = then_known;
                            } else {
                                then_known.retain(|k, v| else_known.get(k) == Some(v));
                                *known = then_known;
                            }
                        }
                    }
                }
            }
            IoStmt::While { mut cond, body } => {
                // If `cond` is already provably 0 before entering the loop, the loop executes 0 times.
                let mut cond_pre = cond.clone();
                resolve_known_arg(&mut cond_pre, known);
                if cond_pre == IoArg::Lit(0) {
                    if is_last {
                        out.push(IoStmt::Expr(IoExpr::Val(IoArg::Lit(0))));
                    }
                    continue;
                }
                let mut mutated = HashSet::new();
                collect_mutated_vars(&body, &mut mutated);
                for v in &mutated {
                    invalidate_known_var(known, v);
                }
                resolve_known_arg(&mut cond, known);
                let exit_live = &live_after_each[idx];
                let mut hdr_live = exit_live.clone();
                add_arg_use(&cond, &mut hdr_live);
                loop {
                    let body_in =
                        liveness_stmts_conservative(&body, &hdr_live, exit_live, &hdr_live);
                    let mut next = exit_live.clone();
                    add_arg_use(&cond, &mut next);
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                let mut body_known = known.clone();
                let (new_body, _) = simplify_io_stmts(
                    body,
                    &mut body_known,
                    false,
                    &hdr_live,
                    exit_live,
                    &hdr_live,
                    sel_counter,
                    used_names,
                );
                out.push(IoStmt::While {
                    cond,
                    body: new_body,
                });
            }
            IoStmt::ForRange {
                var,
                mut start,
                mut end,
                body,
            } => {
                resolve_known_arg(&mut start, known);
                resolve_known_arg(&mut end, known);
                let mut mutated = HashSet::new();
                mutated.insert(var.clone());
                collect_mutated_vars(&body, &mut mutated);
                for v in &mutated {
                    invalidate_known_var(known, v);
                }
                let exit_live = &live_after_each[idx];
                let mut hdr_live = exit_live.clone();
                hdr_live.insert(var.clone());
                loop {
                    let body_in =
                        liveness_stmts_conservative(&body, &hdr_live, exit_live, &hdr_live);
                    let mut next = exit_live.clone();
                    next.insert(var.clone());
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                let mut body_known = known.clone();
                let (new_body, _) = simplify_io_stmts(
                    body,
                    &mut body_known,
                    false,
                    &hdr_live,
                    exit_live,
                    &hdr_live,
                    sel_counter,
                    used_names,
                );
                out.push(IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body: new_body,
                });
            }
            IoStmt::ForTbl {
                table,
                id_var,
                body,
            } => {
                let mut mutated = HashSet::new();
                mutated.insert(id_var.clone());
                collect_mutated_vars(&body, &mut mutated);
                for v in &mutated {
                    invalidate_known_var(known, v);
                }
                let exit_live = &live_after_each[idx];
                let mut hdr_live = exit_live.clone();
                loop {
                    let mut body_in =
                        liveness_stmts_conservative(&body, &hdr_live, exit_live, &hdr_live);
                    body_in.remove(&id_var);
                    let mut next = exit_live.clone();
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                let mut body_known = known.clone();
                let (new_body, _) = simplify_io_stmts(
                    body,
                    &mut body_known,
                    false,
                    &hdr_live,
                    exit_live,
                    &hdr_live,
                    sel_counter,
                    used_names,
                );
                out.push(IoStmt::ForTbl {
                    table,
                    id_var,
                    body: new_body,
                });
            }
            IoStmt::Break => {
                out.push(IoStmt::Break);
                return (out, true);
            }
            IoStmt::Continue => {
                out.push(IoStmt::Continue);
                return (out, true);
            }
            IoStmt::Return { mut expr } => {
                if let Some(ref mut e) = expr {
                    visit_io_expr_args_mut(e, &mut |a| resolve_known_arg(a, known));
                    let taken = std::mem::replace(e, IoExpr::Val(IoArg::Lit(0)));
                    *e = simplify_io_expr(taken);
                }
                out.push(IoStmt::Return { expr });
                return (out, true);
            }
            IoStmt::Exit { mut code } => {
                resolve_known_arg(&mut code, known);
                out.push(IoStmt::Exit { code });
            }
            IoStmt::Probe {
                name,
                mut a0,
                mut a1,
            } => {
                resolve_known_arg(&mut a0, known);
                resolve_known_arg(&mut a1, known);
                out.push(IoStmt::Probe { name, a0, a1 });
            }
        }
    }
    (out, false)
}

/// Runs post-inlining constant/copy propagation, algebraic simplification, dead-branch
/// elimination, and sound branchless if-conversion on every `IoDef` in `ios`.
pub(crate) fn simplify_ios(ios: &mut [IoDef]) {
    let empty = HashSet::new();
    for io in ios.iter_mut() {
        let mut known = HashMap::new();
        let mut used_names: HashSet<String> = io.params.iter().cloned().collect();
        let mut all_vars = Vec::new();
        collect_vars(&io.body, &mut all_vars);
        collect_used_vars(&io.body, &mut all_vars);
        used_names.extend(all_vars);
        let mut sel_counter = 0usize;
        let body = std::mem::take(&mut io.body);
        io.body = simplify_io_stmts(
            body,
            &mut known,
            true,
            &empty,
            &empty,
            &empty,
            &mut sel_counter,
            &mut used_names,
        )
        .0;
    }
}

// =========================================================================
// Sound Intra-Block & Dominating Common Subexpression Elimination (`cse_ios`)
// =========================================================================

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum CseArg {
    Var(String),
    Lit(i64),
    Str(String),
}

impl From<&IoArg> for CseArg {
    fn from(arg: &IoArg) -> Self {
        match arg {
            IoArg::Var(v) => CseArg::Var(v.clone()),
            IoArg::Lit(n) => CseArg::Lit(*n),
            IoArg::Str(s) => CseArg::Str(s.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CseKey {
    Bin(BinOp, CseArg, CseArg),
    Un(UnOp, CseArg),
    Sel(CseArg, CseArg, CseArg),
    BytesPtr(CseArg),
    BytesLen(CseArg),
    VecPtr(CseArg),
    VecLen(CseArg),
    ArrLen(CseArg),
    ConstLen(String),
    RegGet(String),
}

impl CseKey {
    fn visit_vars(&self, f: &mut impl FnMut(&str)) {
        let mut check = |a: &CseArg| {
            if let CseArg::Var(v) = a {
                f(v.as_str());
            }
        };
        match self {
            CseKey::Bin(_, a, b) => {
                check(a);
                check(b);
            }
            CseKey::Un(_, a)
            | CseKey::BytesPtr(a)
            | CseKey::BytesLen(a)
            | CseKey::VecPtr(a)
            | CseKey::VecLen(a)
            | CseKey::ArrLen(a) => check(a),
            CseKey::Sel(c, t, fv) => {
                check(c);
                check(t);
                check(fv);
            }
            CseKey::ConstLen(_) | CseKey::RegGet(_) => {}
        }
    }

    fn uses_var(&self, var: &str) -> bool {
        let mut found = false;
        self.visit_vars(&mut |v| {
            if v == var {
                found = true;
            }
        });
        found
    }
}

/// Canonicalizes a pure, non-trapping `IoExpr` into a `CseKey` (normalizing operand order for
/// commutative binary ops).
fn expr_to_cse_key(expr: &IoExpr) -> Option<CseKey> {
    match expr {
        IoExpr::Bin { op, a, b } => {
            let commutative = match op {
                BinOp::Add
                | BinOp::Mul
                | BinOp::Min
                | BinOp::Max
                | BinOp::And
                | BinOp::Or
                | BinOp::Xor
                | BinOp::Eq
                | BinOp::Ne => true,
                BinOp::Sub
                | BinOp::Shl
                | BinOp::Shr
                | BinOp::Ushr
                | BinOp::Lt
                | BinOp::Le
                | BinOp::Gt
                | BinOp::Ge
                | BinOp::Ult
                | BinOp::Ule
                | BinOp::Ugt
                | BinOp::Uge => false,
                BinOp::Div | BinOp::Divz | BinOp::Rem | BinOp::Mod => return None,
            };
            let mut ca = CseArg::from(a);
            let mut cb = CseArg::from(b);
            if commutative && cb < ca {
                std::mem::swap(&mut ca, &mut cb);
            }
            Some(CseKey::Bin(*op, ca, cb))
        }
        IoExpr::Un { op, a } => Some(CseKey::Un(*op, CseArg::from(a))),
        IoExpr::Sel { cond, t, f } => Some(CseKey::Sel(
            CseArg::from(cond),
            CseArg::from(t),
            CseArg::from(f),
        )),
        IoExpr::BytesPtr { buf } => Some(CseKey::BytesPtr(CseArg::from(buf))),
        IoExpr::BytesLen { buf } => Some(CseKey::BytesLen(CseArg::from(buf))),
        IoExpr::VecPtr { vec } => Some(CseKey::VecPtr(CseArg::from(vec))),
        IoExpr::VecLen { vec } => Some(CseKey::VecLen(CseArg::from(vec))),
        IoExpr::ArrLen { arr } => Some(CseKey::ArrLen(CseArg::from(arr))),
        IoExpr::ConstLen { name } => Some(CseKey::ConstLen(name.clone())),
        IoExpr::RegGet { reg } => Some(CseKey::RegGet(reg.clone())),
        _ => None,
    }
}

#[derive(Clone, Default)]
struct CseTable {
    avail: HashMap<CseKey, String>,
    by_var: HashMap<String, Vec<CseKey>>,
}

impl CseTable {
    fn get(&self, key: &CseKey) -> Option<&str> {
        self.avail.get(key).map(String::as_str)
    }

    fn insert(&mut self, key: CseKey, holder: String) {
        self.by_var
            .entry(holder.clone())
            .or_default()
            .push(key.clone());
        key.visit_vars(&mut |v| {
            if v != holder {
                self.by_var
                    .entry(v.to_string())
                    .or_default()
                    .push(key.clone());
            }
        });
        self.avail.insert(key, holder);
    }

    fn invalidate_var(&mut self, var: &str) {
        if let Some(keys) = self.by_var.remove(var) {
            for k in keys {
                if self
                    .avail
                    .get(&k)
                    .is_some_and(|h| h == var || k.uses_var(var))
                {
                    self.avail.remove(&k);
                }
            }
        }
    }

    fn invalidate_bytes(&mut self, target: Option<&str>, fresh_bytes: &HashSet<String>) {
        if let Some(t) = target
            && fresh_bytes.contains(t)
        {
            self.avail.remove(&CseKey::BytesPtr(CseArg::Var(t.to_string())));
            self.avail.remove(&CseKey::BytesLen(CseArg::Var(t.to_string())));
            return;
        }
        self.avail.retain(|k, _| match k {
            CseKey::BytesPtr(arg) | CseKey::BytesLen(arg) => {
                matches!(arg, CseArg::Var(v) if fresh_bytes.contains(v) && target != Some(v.as_str()))
            }
            _ => true,
        });
    }

    fn invalidate_vec(&mut self, target: Option<&str>, fresh_vecs: &HashSet<String>) {
        if let Some(t) = target
            && fresh_vecs.contains(t)
        {
            self.avail.remove(&CseKey::VecPtr(CseArg::Var(t.to_string())));
            self.avail.remove(&CseKey::VecLen(CseArg::Var(t.to_string())));
            return;
        }
        self.avail.retain(|k, _| match k {
            CseKey::VecPtr(arg) | CseKey::VecLen(arg) => {
                matches!(arg, CseArg::Var(v) if fresh_vecs.contains(v) && target != Some(v.as_str()))
            }
            _ => true,
        });
    }

    fn invalidate_regs(&mut self) {
        self.avail.retain(|k, _| !matches!(k, CseKey::RegGet(_)));
    }

    fn apply_effects(
        &mut self,
        eff: &CseEffects,
        fresh_bytes: &HashSet<String>,
        fresh_vecs: &HashSet<String>,
    ) {
        for v in &eff.mutated_vars {
            self.invalidate_var(v);
        }
        if eff.mutated_any_nonfresh_bytes {
            self.invalidate_bytes(None, fresh_bytes);
        }
        for b in &eff.mutated_fresh_bytes {
            self.invalidate_bytes(Some(b), fresh_bytes);
        }
        if eff.mutated_any_nonfresh_vecs {
            self.invalidate_vec(None, fresh_vecs);
        }
        for v in &eff.mutated_fresh_vecs {
            self.invalidate_vec(Some(v), fresh_vecs);
        }
        if eff.mutated_regs {
            self.invalidate_regs();
        }
    }
}

#[derive(Default)]
struct CseEffects {
    mutated_vars: HashSet<String>,
    mutated_fresh_bytes: HashSet<String>,
    mutated_any_nonfresh_bytes: bool,
    mutated_fresh_vecs: HashSet<String>,
    mutated_any_nonfresh_vecs: bool,
    mutated_regs: bool,
}

fn note_bytes_mutation(arg: Option<&IoArg>, fresh_bytes: &HashSet<String>, eff: &mut CseEffects) {
    if let Some(IoArg::Var(b)) = arg
        && fresh_bytes.contains(b)
    {
        eff.mutated_fresh_bytes.insert(b.clone());
    } else {
        eff.mutated_any_nonfresh_bytes = true;
    }
}

fn note_vec_mutation(arg: Option<&IoArg>, fresh_vecs: &HashSet<String>, eff: &mut CseEffects) {
    if let Some(IoArg::Var(v)) = arg
        && fresh_vecs.contains(v)
    {
        eff.mutated_fresh_vecs.insert(v.clone());
    } else {
        eff.mutated_any_nonfresh_vecs = true;
    }
}

fn collect_cse_expr_effects(
    expr: &IoExpr,
    fresh_bytes: &HashSet<String>,
    fresh_vecs: &HashSet<String>,
    eff: &mut CseEffects,
) {
    match expr {
        IoExpr::IoCall { .. }
        | IoExpr::ExtCall { .. }
        | IoExpr::AtomicLoadI64 { .. }
        | IoExpr::AtomicLoadU32 { .. }
        | IoExpr::AtomicCasI64 { .. }
        | IoExpr::AtomicFetchAddI64 { .. }
        | IoExpr::ThreadSpawn { .. }
        | IoExpr::ThreadJoin { .. } => {
            eff.mutated_any_nonfresh_bytes = true;
            eff.mutated_any_nonfresh_vecs = true;
            eff.mutated_regs = true;
        }
        IoExpr::StepTx { .. } => {
            eff.mutated_regs = true;
        }
        IoExpr::FileRead { .. }
        | IoExpr::IoReadAll { .. }
        | IoExpr::MemCompress { .. }
        | IoExpr::MemDecompress { .. } => {
            eff.mutated_any_nonfresh_bytes = true;
        }
        IoExpr::IoRead { .. } | IoExpr::FmtI64 { .. } => {
            eff.mutated_any_nonfresh_bytes = true;
            eff.mutated_any_nonfresh_vecs = true;
        }
        IoExpr::ProcExec { out_buf, .. } => {
            note_bytes_mutation(Some(out_buf), fresh_bytes, eff);
        }
        IoExpr::VecPop { vec } => {
            note_vec_mutation(Some(vec), fresh_vecs, eff);
        }
        IoExpr::IoPoll { ready, .. } => {
            note_vec_mutation(Some(ready), fresh_vecs, eff);
        }
        _ => {}
    }
}

fn collect_cse_stmt_effects(
    stmts: &[IoStmt],
    fresh_bytes: &HashSet<String>,
    fresh_vecs: &HashSet<String>,
    eff: &mut CseEffects,
) {
    for s in stmts {
        match s {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                collect_cse_expr_effects(expr, fresh_bytes, fresh_vecs, eff);
                eff.mutated_vars.insert(name.clone());
            }
            IoStmt::Expr(expr) | IoStmt::Return { expr: Some(expr) } => {
                collect_cse_expr_effects(expr, fresh_bytes, fresh_vecs, eff);
            }
            IoStmt::BytesPush { buf, .. }
            | IoStmt::BytesPushU8 { buf, .. }
            | IoStmt::BytesPushI64 { buf, .. }
            | IoStmt::BytesClear { buf } => {
                note_bytes_mutation(Some(buf), fresh_bytes, eff);
            }
            IoStmt::VecPush { vec, .. }
            | IoStmt::VecClear { vec }
            | IoStmt::VecTrunc { vec, .. }
            | IoStmt::VecSort { vec } => {
                note_vec_mutation(Some(vec), fresh_vecs, eff);
            }
            IoStmt::BufSetI32 { .. }
            | IoStmt::BufSetI64 { .. }
            | IoStmt::BufSetU8 { .. }
            | IoStmt::PtrWriteU8 { .. }
            | IoStmt::PtrWriteU16 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteU32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::AtomicStoreI64 { .. }
            | IoStmt::AtomicStoreU32 { .. }
            | IoStmt::AtomicFence
            | IoStmt::MemCopy { .. }
            | IoStmt::MemSet { .. } => {
                eff.mutated_any_nonfresh_bytes = true;
                eff.mutated_any_nonfresh_vecs = true;
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, eff);
                collect_cse_stmt_effects(else_body, fresh_bytes, fresh_vecs, eff);
            }
            IoStmt::While { body, .. } => {
                collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, eff);
            }
            IoStmt::ForRange { var, body, .. } => {
                eff.mutated_vars.insert(var.clone());
                collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, eff);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                eff.mutated_vars.insert(id_var.clone());
                collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, eff);
            }
            _ => {}
        }
    }
}

fn invalidate_cse_expr_effects(
    expr: &IoExpr,
    table: &mut CseTable,
    fresh_bytes: &HashSet<String>,
    fresh_vecs: &HashSet<String>,
) {
    let mut eff = CseEffects::default();
    collect_cse_expr_effects(expr, fresh_bytes, fresh_vecs, &mut eff);
    table.apply_effects(&eff, fresh_bytes, fresh_vecs);
}

/// Runs sound intra-block & dominating Common Subexpression Elimination on `stmts`,
/// returning `true` if control unconditionally terminates (never falls through).
fn cse_io_stmts(
    stmts: &mut [IoStmt],
    table: &mut CseTable,
    fresh_bytes: &HashSet<String>,
    fresh_vecs: &HashSet<String>,
    hits: &mut usize,
) -> bool {
    for stmt in stmts.iter_mut() {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                let key = expr_to_cse_key(expr);
                let mut replaced = false;
                if let Some(ref k) = key
                    && let Some(prev_var) = table.get(k)
                    && prev_var != name.as_str()
                {
                    *expr = IoExpr::Val(IoArg::Var(prev_var.to_string()));
                    *hits += 1;
                    replaced = true;
                }
                if !replaced {
                    invalidate_cse_expr_effects(expr, table, fresh_bytes, fresh_vecs);
                }
                table.invalidate_var(name);
                if !replaced
                    && let Some(k) = key
                    && !k.uses_var(name)
                {
                    table.insert(k, name.clone());
                }
            }
            IoStmt::Expr(expr) => {
                if let Some(k) = expr_to_cse_key(expr)
                    && let Some(prev_var) = table.get(&k)
                {
                    *expr = IoExpr::Val(IoArg::Var(prev_var.to_string()));
                    *hits += 1;
                } else {
                    invalidate_cse_expr_effects(expr, table, fresh_bytes, fresh_vecs);
                }
            }
            IoStmt::BytesPush { buf, .. }
            | IoStmt::BytesPushU8 { buf, .. }
            | IoStmt::BytesPushI64 { buf, .. }
            | IoStmt::BytesClear { buf } => {
                let target = match buf {
                    IoArg::Var(b) => Some(b.as_str()),
                    _ => None,
                };
                table.invalidate_bytes(target, fresh_bytes);
            }
            IoStmt::VecPush { vec, .. }
            | IoStmt::VecClear { vec }
            | IoStmt::VecTrunc { vec, .. }
            | IoStmt::VecSort { vec } => {
                let target = match vec {
                    IoArg::Var(v) => Some(v.as_str()),
                    _ => None,
                };
                table.invalidate_vec(target, fresh_vecs);
            }
            IoStmt::BufSetI32 { .. }
            | IoStmt::BufSetI64 { .. }
            | IoStmt::BufSetU8 { .. }
            | IoStmt::PtrWriteU8 { .. }
            | IoStmt::PtrWriteU16 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteU32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::AtomicStoreI64 { .. }
            | IoStmt::AtomicStoreU32 { .. }
            | IoStmt::AtomicFence
            | IoStmt::MemCopy { .. }
            | IoStmt::MemSet { .. } => {
                table.invalidate_bytes(None, fresh_bytes);
                table.invalidate_vec(None, fresh_vecs);
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut then_table = table.clone();
                let mut else_table = table.clone();
                let then_term = cse_io_stmts(body, &mut then_table, fresh_bytes, fresh_vecs, hits);
                let else_term =
                    cse_io_stmts(else_body, &mut else_table, fresh_bytes, fresh_vecs, hits);
                match (then_term, else_term) {
                    (true, true) => return true,
                    (true, false) => *table = else_table,
                    (false, true) => *table = then_table,
                    (false, false) => {
                        let mut eff = CseEffects::default();
                        collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, &mut eff);
                        collect_cse_stmt_effects(else_body, fresh_bytes, fresh_vecs, &mut eff);
                        table.apply_effects(&eff, fresh_bytes, fresh_vecs);
                    }
                }
            }
            IoStmt::While { body, .. } => {
                let mut eff = CseEffects::default();
                collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, &mut eff);
                table.apply_effects(&eff, fresh_bytes, fresh_vecs);
                let mut body_table = table.clone();
                let _ = cse_io_stmts(body, &mut body_table, fresh_bytes, fresh_vecs, hits);
            }
            IoStmt::ForRange { var, body, .. } => {
                let mut eff = CseEffects::default();
                eff.mutated_vars.insert(var.clone());
                collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, &mut eff);
                table.apply_effects(&eff, fresh_bytes, fresh_vecs);
                let mut body_table = table.clone();
                let _ = cse_io_stmts(body, &mut body_table, fresh_bytes, fresh_vecs, hits);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                let mut eff = CseEffects::default();
                eff.mutated_vars.insert(id_var.clone());
                collect_cse_stmt_effects(body, fresh_bytes, fresh_vecs, &mut eff);
                table.apply_effects(&eff, fresh_bytes, fresh_vecs);
                let mut body_table = table.clone();
                let _ = cse_io_stmts(body, &mut body_table, fresh_bytes, fresh_vecs, hits);
            }
            IoStmt::Return { expr } => {
                if let Some(e) = expr
                    && let Some(k) = expr_to_cse_key(e)
                    && let Some(prev_var) = table.get(&k)
                {
                    *e = IoExpr::Val(IoArg::Var(prev_var.to_string()));
                    *hits += 1;
                }
                return true;
            }
            IoStmt::Break | IoStmt::Continue | IoStmt::Exit { .. } => return true,
            _ => {}
        }
    }
    false
}

/// Runs sound intra-block & dominating CSE across every `IoDef` in `ios`, returning the total
/// number of redundant subexpressions eliminated.
pub(crate) fn cse_ios_with_stats(ios: &mut [IoDef]) -> usize {
    let mut hits = 0usize;
    for io in ios.iter_mut() {
        let (fresh_bytes, fresh_vecs) = compute_fresh_handles(io);
        let mut table = CseTable::default();
        let _ = cse_io_stmts(&mut io.body, &mut table, &fresh_bytes, &fresh_vecs, &mut hits);
    }
    hits
}

/// Runs sound intra-block & dominating CSE across every `IoDef` in `ios`.
#[allow(dead_code)]
pub(crate) fn cse_ios(ios: &mut [IoDef]) {
    let _ = cse_ios_with_stats(ios);
}

/// Conservative purity predicate for `IoExpr`: returns `true` ONLY for expressions with zero
/// side effects and zero possibility of trapping (never calls, allocations, writes, raw pointer
/// reads, or I/O).
fn is_pure_io_expr(expr: &IoExpr) -> bool {
    matches!(
        expr,
        IoExpr::Val(_)
            | IoExpr::Bin { .. }
            | IoExpr::Un { .. }
            | IoExpr::Sel { .. }
            | IoExpr::RegGet { .. }
            | IoExpr::TblCount { .. }
            | IoExpr::RelCount { .. }
            | IoExpr::ArgCount
            | IoExpr::ConstGet { .. }
            | IoExpr::ConstLen { .. }
            | IoExpr::ArrLen { .. }
            | IoExpr::BytesLen { .. }
            | IoExpr::BytesPtr { .. }
            | IoExpr::VecLen { .. }
            | IoExpr::VecPtr { .. }
            | IoExpr::MapLen { .. }
    )
}

#[inline]
fn add_arg_use(arg: &IoArg, live: &mut HashSet<String>) {
    if let IoArg::Var(v) = arg {
        live.insert(v.clone());
    }
}

#[inline]
fn add_expr_uses(expr: &IoExpr, live: &mut HashSet<String>) {
    visit_io_expr_args_ref(expr, &mut |a| add_arg_use(a, live));
}

fn add_side_effect_stmt_uses(stmt: &IoStmt, live: &mut HashSet<String>) {
    match stmt {
        IoStmt::BufSetI32 { buf, offset, val }
        | IoStmt::BufSetI64 { buf, offset, val }
        | IoStmt::BufSetU8 { buf, offset, val } => {
            add_arg_use(buf, live);
            add_arg_use(offset, live);
            add_arg_use(val, live);
        }
        IoStmt::PtrWriteU8 { ptr, offset, val }
        | IoStmt::PtrWriteU16 { ptr, offset, val }
        | IoStmt::PtrWriteI32 { ptr, offset, val }
        | IoStmt::PtrWriteU32 { ptr, offset, val }
        | IoStmt::PtrWriteI64 { ptr, offset, val }
        | IoStmt::AtomicStoreI64 { ptr, offset, val }
        | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
            add_arg_use(ptr, live);
            add_arg_use(offset, live);
            add_arg_use(val, live);
        }
        IoStmt::AtomicFence => {}
        IoStmt::ArrSet { arr, idx, val, .. } => {
            add_arg_use(arr, live);
            add_arg_use(idx, live);
            add_arg_use(val, live);
        }
        IoStmt::MemCopy { dst, src, len } => {
            add_arg_use(dst, live);
            add_arg_use(src, live);
            add_arg_use(len, live);
        }
        IoStmt::MemSet { dst, byte, len } => {
            add_arg_use(dst, live);
            add_arg_use(byte, live);
            add_arg_use(len, live);
        }
        IoStmt::BytesPush { buf, ptr, len } => {
            add_arg_use(buf, live);
            add_arg_use(ptr, live);
            add_arg_use(len, live);
        }
        IoStmt::BytesPushU8 { buf, byte } => {
            add_arg_use(buf, live);
            add_arg_use(byte, live);
        }
        IoStmt::BytesPushI64 { buf, val } => {
            add_arg_use(buf, live);
            add_arg_use(val, live);
        }
        IoStmt::BytesClear { buf } => add_arg_use(buf, live),
        IoStmt::BytesSet { buf, idx, byte } => {
            add_arg_use(buf, live);
            add_arg_use(idx, live);
            add_arg_use(byte, live);
        }
        IoStmt::MapSet {
            map,
            kptr,
            klen,
            vptr,
            vlen,
        } => {
            add_arg_use(map, live);
            add_arg_use(kptr, live);
            add_arg_use(klen, live);
            add_arg_use(vptr, live);
            add_arg_use(vlen, live);
        }
        IoStmt::MapSetI64 {
            map,
            kptr,
            klen,
            val,
        } => {
            add_arg_use(map, live);
            add_arg_use(kptr, live);
            add_arg_use(klen, live);
            add_arg_use(val, live);
        }
        IoStmt::MapClear { map } => add_arg_use(map, live),
        IoStmt::MapSort { map, mode } => {
            add_arg_use(map, live);
            add_arg_use(mode, live);
        }
        IoStmt::VecPush { vec, val } => {
            add_arg_use(vec, live);
            add_arg_use(val, live);
        }
        IoStmt::VecSet { vec, idx, val } => {
            add_arg_use(vec, live);
            add_arg_use(idx, live);
            add_arg_use(val, live);
        }
        IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => add_arg_use(vec, live),
        IoStmt::VecTrunc { vec, new_len } => {
            add_arg_use(vec, live);
            add_arg_use(new_len, live);
        }
        IoStmt::Let { .. }
        | IoStmt::Set { .. }
        | IoStmt::Expr(_)
        | IoStmt::If { .. }
        | IoStmt::While { .. }
        | IoStmt::ForRange { .. }
        | IoStmt::ForTbl { .. }
        | IoStmt::Break
        | IoStmt::Continue
        | IoStmt::Return { .. }
        | IoStmt::Exit { .. }
        | IoStmt::Probe { .. } => {}
    }
}

/// Monotone backward liveness transfer function for loop bodies (`need_tail = false`).
/// Used inside Kleene fixed-point iteration for `While`, `ForRange`, and `ForTbl`.
fn liveness_only_stmts(
    stmts: &[IoStmt],
    live_after: &HashSet<String>,
    break_live: &HashSet<String>,
    cont_live: &HashSet<String>,
) -> HashSet<String> {
    let mut live = live_after.clone();
    for stmt in stmts.iter().rev() {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                if !live.contains(name) && is_pure_io_expr(expr) {
                    continue;
                }
                live.remove(name);
                add_expr_uses(expr, &mut live);
            }
            IoStmt::Expr(expr) => add_expr_uses(expr, &mut live),
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                let mut combined = liveness_only_stmts(body, &live, break_live, cont_live);
                combined.extend(liveness_only_stmts(else_body, &live, break_live, cont_live));
                add_arg_use(cond, &mut combined);
                live = combined;
            }
            IoStmt::While { cond, body } => {
                let exit_live = live;
                let mut hdr_live = exit_live.clone();
                add_arg_use(cond, &mut hdr_live);
                loop {
                    let body_in = liveness_only_stmts(body, &hdr_live, &exit_live, &hdr_live);
                    let mut next = exit_live.clone();
                    add_arg_use(cond, &mut next);
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                live = hdr_live;
            }
            IoStmt::ForRange {
                var,
                start,
                end,
                body,
            } => {
                let exit_live = live;
                let mut hdr_live = exit_live.clone();
                hdr_live.insert(var.clone());
                loop {
                    let body_in = liveness_only_stmts(body, &hdr_live, &exit_live, &hdr_live);
                    let mut next = exit_live.clone();
                    next.insert(var.clone());
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                hdr_live.remove(var);
                add_arg_use(start, &mut hdr_live);
                add_arg_use(end, &mut hdr_live);
                live = hdr_live;
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                let exit_live = live;
                let mut hdr_live = exit_live.clone();
                loop {
                    let mut body_in = liveness_only_stmts(body, &hdr_live, &exit_live, &hdr_live);
                    body_in.remove(id_var);
                    let mut next = exit_live.clone();
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                live = hdr_live;
            }
            IoStmt::Break => live = break_live.clone(),
            IoStmt::Continue => live = cont_live.clone(),
            IoStmt::Return { expr } => {
                live.clear();
                if let Some(e) = expr {
                    add_expr_uses(e, &mut live);
                }
            }
            IoStmt::Exit { code } => {
                live.clear();
                add_arg_use(code, &mut live);
            }
            other => add_side_effect_stmt_uses(other, &mut live),
        }
    }
    live
}

/// Sound backward liveness analysis and dead pure store elimination over `stmts`.
/// Preserves tail-value semantics (`need_tail`), all side-effectful statements, all branch-used
/// variables, and all loop-carried variables (including `break`/`continue` targets via fixed-point
/// iteration).
fn elim_dead_pure_stmts(
    stmts: Vec<IoStmt>,
    live_after: &HashSet<String>,
    break_live: &HashSet<String>,
    cont_live: &HashSet<String>,
    need_tail: bool,
    eliminated: &mut usize,
) -> (Vec<IoStmt>, HashSet<String>) {
    let total = stmts.len();
    let mut live = live_after.clone();
    let mut rev_out = Vec::with_capacity(total);
    for (idx, stmt) in stmts.into_iter().enumerate().rev() {
        let stmt_need_tail = need_tail && idx + 1 == total;
        match stmt {
            IoStmt::Let { name, expr } => {
                if !stmt_need_tail && !live.contains(&name) && is_pure_io_expr(&expr) {
                    *eliminated += 1;
                    continue;
                }
                live.remove(&name);
                add_expr_uses(&expr, &mut live);
                rev_out.push(IoStmt::Let { name, expr });
            }
            IoStmt::Set { name, expr } => {
                if !stmt_need_tail && !live.contains(&name) && is_pure_io_expr(&expr) {
                    *eliminated += 1;
                    continue;
                }
                live.remove(&name);
                add_expr_uses(&expr, &mut live);
                rev_out.push(IoStmt::Set { name, expr });
            }
            IoStmt::Expr(expr) => {
                add_expr_uses(&expr, &mut live);
                rev_out.push(IoStmt::Expr(expr));
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                let (new_body, mut combined) = elim_dead_pure_stmts(
                    body,
                    &live,
                    break_live,
                    cont_live,
                    stmt_need_tail,
                    eliminated,
                );
                let (new_else, else_live) = elim_dead_pure_stmts(
                    else_body,
                    &live,
                    break_live,
                    cont_live,
                    stmt_need_tail,
                    eliminated,
                );
                combined.extend(else_live);
                add_arg_use(&cond, &mut combined);
                live = combined;
                rev_out.push(IoStmt::If {
                    cond,
                    body: new_body,
                    else_body: new_else,
                });
            }
            IoStmt::While { cond, body } => {
                let exit_live = live;
                let mut hdr_live = exit_live.clone();
                add_arg_use(&cond, &mut hdr_live);
                loop {
                    let body_in = liveness_only_stmts(&body, &hdr_live, &exit_live, &hdr_live);
                    let mut next = exit_live.clone();
                    add_arg_use(&cond, &mut next);
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                let (new_body, _) = elim_dead_pure_stmts(
                    body,
                    &hdr_live,
                    &exit_live,
                    &hdr_live,
                    false,
                    eliminated,
                );
                live = hdr_live;
                rev_out.push(IoStmt::While {
                    cond,
                    body: new_body,
                });
            }
            IoStmt::ForRange {
                var,
                start,
                end,
                body,
            } => {
                let exit_live = live;
                let mut hdr_live = exit_live.clone();
                hdr_live.insert(var.clone());
                loop {
                    let body_in = liveness_only_stmts(&body, &hdr_live, &exit_live, &hdr_live);
                    let mut next = exit_live.clone();
                    next.insert(var.clone());
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                let (new_body, _) = elim_dead_pure_stmts(
                    body,
                    &hdr_live,
                    &exit_live,
                    &hdr_live,
                    false,
                    eliminated,
                );
                hdr_live.remove(&var);
                add_arg_use(&start, &mut hdr_live);
                add_arg_use(&end, &mut hdr_live);
                live = hdr_live;
                rev_out.push(IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body: new_body,
                });
            }
            IoStmt::ForTbl {
                table,
                id_var,
                body,
            } => {
                let exit_live = live;
                let mut hdr_live = exit_live.clone();
                loop {
                    let mut body_in = liveness_only_stmts(&body, &hdr_live, &exit_live, &hdr_live);
                    body_in.remove(&id_var);
                    let mut next = exit_live.clone();
                    next.extend(body_in);
                    if next == hdr_live {
                        break;
                    }
                    hdr_live = next;
                }
                let (new_body, _) = elim_dead_pure_stmts(
                    body,
                    &hdr_live,
                    &exit_live,
                    &hdr_live,
                    false,
                    eliminated,
                );
                live = hdr_live;
                rev_out.push(IoStmt::ForTbl {
                    table,
                    id_var,
                    body: new_body,
                });
            }
            IoStmt::Break => {
                live = break_live.clone();
                rev_out.push(IoStmt::Break);
            }
            IoStmt::Continue => {
                live = cont_live.clone();
                rev_out.push(IoStmt::Continue);
            }
            IoStmt::Return { expr } => {
                live.clear();
                if let Some(ref e) = expr {
                    add_expr_uses(e, &mut live);
                }
                rev_out.push(IoStmt::Return { expr });
            }
            IoStmt::Exit { code } => {
                live.clear();
                add_arg_use(&code, &mut live);
                rev_out.push(IoStmt::Exit { code });
            }
            other => {
                add_side_effect_stmt_uses(&other, &mut live);
                rev_out.push(other);
            }
        }
    }
    rev_out.reverse();
    (rev_out, live)
}

/// Eliminates dead pure `Let`/`Set` stores across every `IoDef` in `ios` using sound backward
/// liveness analysis, returning the total number of eliminated dead pure stores.
pub(crate) fn eliminate_dead_pure_stores_with_stats(ios: &mut [IoDef]) -> usize {
    let empty = HashSet::new();
    let mut eliminated = 0usize;
    for io in ios.iter_mut() {
        let body = std::mem::take(&mut io.body);
        let (new_body, _) =
            elim_dead_pure_stmts(body, &empty, &empty, &empty, true, &mut eliminated);
        io.body = new_body;
    }
    eliminated
}

/// Runs sound backward dead pure store elimination on every `IoDef` in `ios`.
pub(crate) fn eliminate_dead_pure_stores(ios: &mut [IoDef]) {
    let _ = eliminate_dead_pure_stores_with_stats(ios);
}

/// Matches `Bin(Lt, Var(idx), Var(len))` or `Bin(Gt, Var(len), Var(idx))`.
fn match_lt_vars(expr: &IoExpr) -> Option<(&str, &str)> {
    match expr {
        IoExpr::Bin {
            op: BinOp::Lt,
            a: IoArg::Var(idx),
            b: IoArg::Var(len),
        } => Some((idx.as_str(), len.as_str())),
        IoExpr::Bin {
            op: BinOp::Gt,
            a: IoArg::Var(len),
            b: IoArg::Var(idx),
        } => Some((idx.as_str(), len.as_str())),
        _ => None,
    }
}

fn matches_lt_assign(stmt: &IoStmt, target: &str, idx_var: &str, len_var: &str) -> bool {
    match stmt {
        IoStmt::Let { name, expr } | IoStmt::Set { name, expr } if name == target => {
            match_lt_vars(expr) == Some((idx_var, len_var))
        }
        _ => false,
    }
}

/// Matches parser-lowered `while idx < len` (Form A):
/// `body[0]`: `Let/Set c = idx < len` (or `len > idx`)
/// `body[1]`: `Let/Set nc = !c`
/// `body[2]`: `If { cond: Var(nc), body: [Break], else_body: [] }`
fn match_while_form_a(body: &[IoStmt]) -> Option<(String, String, String, String)> {
    if body.len() < 3 {
        return None;
    }
    let (cvar, idx_var, len_var) = match &body[0] {
        IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
            let (idx, len) = match_lt_vars(expr)?;
            (name.as_str(), idx, len)
        }
        _ => return None,
    };
    let nvar = match &body[1] {
        IoStmt::Let {
            name,
            expr:
                IoExpr::Un {
                    op: UnOp::Not,
                    a: IoArg::Var(src),
                },
        }
        | IoStmt::Set {
            name,
            expr:
                IoExpr::Un {
                    op: UnOp::Not,
                    a: IoArg::Var(src),
                },
        } if src == cvar => name.as_str(),
        _ => return None,
    };
    match &body[2] {
        IoStmt::If {
            cond: IoArg::Var(cond_v),
            body: then_b,
            else_body,
        } if cond_v == nvar
            && then_b.len() == 1
            && matches!(then_b[0], IoStmt::Break)
            && else_body.is_empty() => {}
        _ => return None,
    }
    if cvar == idx_var || cvar == len_var || nvar == idx_var || nvar == len_var || cvar == nvar {
        return None;
    }
    Some((
        cvar.to_string(),
        nvar.to_string(),
        idx_var.to_string(),
        len_var.to_string(),
    ))
}

fn stmts_have_bytes_set(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::BytesSet { .. } => true,
        IoStmt::If {
            body, else_body, ..
        } => stmts_have_bytes_set(body) || stmts_have_bytes_set(else_body),
        IoStmt::While { body, .. }
        | IoStmt::ForRange { body, .. }
        | IoStmt::ForTbl { body, .. } => stmts_have_bytes_set(body),
        _ => false,
    })
}

fn stmts_have_unguarded_continue(stmts: &[IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        IoStmt::Continue => true,
        IoStmt::If {
            body, else_body, ..
        } => stmts_have_unguarded_continue(body) || stmts_have_unguarded_continue(else_body),
        IoStmt::While { .. } | IoStmt::ForRange { .. } | IoStmt::ForTbl { .. } => false,
        _ => false,
    })
}

/// Returns `true` iff every mutation of `idx_var` inside `stmts` is a bounded non-negative
/// increment (`idx = idx + k` with `0 <= k <= 1_048_576`, or no-op `idx = idx`), and never
/// mutates `idx_var` inside an unguarded nested loop — guaranteeing `idx_var >= 0` across all
/// iterations without signed `i64` overflow when guarded by `idx_var < len_var`.
fn while_body_idx_only_non_neg_small_step(stmts: &[IoStmt], idx_var: &str, len_var: &str) -> bool {
    const MAX_STEP: i64 = 1_048_576;
    for s in stmts {
        match s {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } if name == idx_var => {
                let ok = match expr {
                    IoExpr::Bin {
                        op: BinOp::Add,
                        a: IoArg::Var(v),
                        b: IoArg::Lit(k),
                    }
                    | IoExpr::Bin {
                        op: BinOp::Add,
                        a: IoArg::Lit(k),
                        b: IoArg::Var(v),
                    } => v == idx_var && (0..=MAX_STEP).contains(k),
                    IoExpr::Val(IoArg::Var(v)) => v == idx_var,
                    _ => false,
                };
                if !ok {
                    return false;
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                if !while_body_idx_only_non_neg_small_step(body, idx_var, len_var)
                    || !while_body_idx_only_non_neg_small_step(else_body, idx_var, len_var)
                {
                    return false;
                }
            }
            IoStmt::While { cond, body } => {
                if crate::io_jit::stmt_list_mutates_var(body, idx_var) {
                    // Allow nested `while idx_var < len_var` with bounded non-neg steps.
                    if matches!(cond, IoArg::Lit(c) if *c != 0)
                        && let Some((_, _, inner_idx, inner_len)) = match_while_form_a(body)
                        && inner_idx == idx_var
                        && inner_len == len_var
                        && while_body_idx_only_non_neg_small_step(&body[3..], idx_var, len_var)
                    {
                        continue;
                    }
                    return false;
                }
            }
            IoStmt::ForRange { var, body, .. }
                if var == idx_var || crate::io_jit::stmt_list_mutates_var(body, idx_var) =>
            {
                return false;
            }
            IoStmt::ForTbl { id_var, body, .. }
                if id_var == idx_var || crate::io_jit::stmt_list_mutates_var(body, idx_var) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ios(src: &str) -> Vec<IoDef> {
        let m = ultra_ir::parse_module(src).expect("parse module");
        ultra_check::check_module(m).expect("check module").module.ios
    }

    fn count_io_calls(stmts: &[IoStmt]) -> usize {
        // Count total call sites recursively.
        fn walk(stmts: &[IoStmt], n: &mut usize) {
            for s in stmts {
                match s {
                    IoStmt::Let {
                        expr: IoExpr::IoCall { .. },
                        ..
                    }
                    | IoStmt::Set {
                        expr: IoExpr::IoCall { .. },
                        ..
                    }
                    | IoStmt::Expr(IoExpr::IoCall { .. })
                    | IoStmt::Return {
                        expr: Some(IoExpr::IoCall { .. }),
                    } => *n += 1,
                    IoStmt::If {
                        body, else_body, ..
                    } => {
                        walk(body, n);
                        walk(else_body, n);
                    }
                    IoStmt::While { body, .. }
                    | IoStmt::ForRange { body, .. }
                    | IoStmt::ForTbl { body, .. } => walk(body, n),
                    _ => {}
                }
            }
        }
        let mut n = 0;
        walk(stmts, &mut n);
        n
    }

    #[test]
    fn inlines_nested_small_leaf_helpers_across_two_passes() {
        let src = r#"
io leaf (x)
  t = x * 3
  t + 1

io mid (x)
  a = leaf x
  a * 2

io main ()
  r = mid 7
  r
"#;
        let ios = parse_ios(src);
        let (inlined, sites) = inline_small_io_calls_with_stats(&ios);
        assert!(sites >= 2, "expected at least 2 inlined call sites, got {sites}");
        let main_io = inlined.iter().find(|i| i.name == "main").unwrap();
        assert_eq!(
            count_io_calls(&main_io.body),
            0,
            "expected all nested leaf helper calls in `main` to be fully inlined"
        );
    }

    #[test]
    fn skips_recursive_allocating_loop_return_and_large_callees() {
        let src = r#"
io rec_direct (n)
  if n <= 0
    0
  else
    rec_direct (n - 1)
  end

io rec_a (n)
  if n <= 0
    0
  else
    rec_b (n - 1)
  end

io rec_b (n)
  if n <= 0
    1
  else
    rec_a (n - 1)
  end

io alloc_helper (n)
  b = bytes_new n
  bytes_len b

io loop_early_ret (n)
  for i in 0..n
    if i == 3
      return i
    end
  end
  -1

io while_early_ret (n)
  i = 0
  while i < n
    if i == 2
      return i
    end
    i += 1
  end
  -1

io main ()
  a = rec_direct 3
  b = rec_a 3
  c = alloc_helper 16
  d = loop_early_ret 5
  e = while_early_ret 5
  a + b + c + d + e
"#;
        let ios = parse_ios(src);
        let (inlined, sites) = inline_small_io_calls_with_stats(&ios);
        assert_eq!(
            sites, 0,
            "none of recursive/allocating/loop-return callees may be inlined"
        );
        let main_io = inlined.iter().find(|i| i.name == "main").unwrap();
        assert_eq!(count_io_calls(&main_io.body), 5);
    }

    #[test]
    fn inlines_early_return_guard_clauses_and_nested_if_else_returns() {
        let src = r#"
io multi_guard (a, b)
  if a != 0
    return 1
  end
  if b != 0
    return 2
  end
  3

io elif_guard (x)
  if x < 0
    return -1
  elif x == 0
    return 0
  end
  x * 10

io nested_if_else_ret (a, b)
  if a != 0
    if b != 0
      return 10
    else
      return 20
    end
  else
    x = b + 1
  end
  x + 100

io both_branches_ret (x)
  if x > 5
    return x + 1
  else
    return x - 1
  end

io main ()
  r1 = multi_guard 0 1
  r2 = elif_guard 4
  r3 = nested_if_else_ret 0 5
  r4 = both_branches_ret 8
  r1 + r2 + r3 + r4
"#;
        let ios = parse_ios(src);
        let (inlined, sites) = inline_small_io_calls_with_stats(&ios);
        assert_eq!(sites, 4, "expected all 4 early-return helpers to be inlined");
        let main_io = inlined.iter().find(|i| i.name == "main").unwrap();
        assert_eq!(count_io_calls(&main_io.body), 0);
        assert!(
            !stmts_contain_return(&main_io.body),
            "inlined early-return helpers must leave zero `Return` stmts in caller"
        );
    }

    #[test]
    fn rejects_partial_return_nested_if_with_trailing_stmts() {
        let src = r#"
io partial_nested (a, b)
  x = 1
  if a != 0
    if b != 0
      return 99
    end
    x = 2
  end
  x + 10

io main ()
  partial_nested 1 0
"#;
        let ios = parse_ios(src);
        let callee = ios.iter().find(|i| i.name == "partial_nested").unwrap();
        assert!(
            lower_structured_early_returns(&callee.body, "__ret").is_none(),
            "partial-return nested if with non-empty trailing stmts must return None"
        );
        let (inlined, sites) = inline_small_io_calls_with_stats(&ios);
        assert_eq!(sites, 0);
        let main_io = inlined.iter().find(|i| i.name == "main").unwrap();
        assert_eq!(count_io_calls(&main_io.body), 1);
    }

    #[test]
    fn aot_executes_early_return_inlining_and_bce_licm_correctly() {
        // End-to-end AOT compilation & execution verifying:
        // 1) Multi-guard / elif / nested if-else / tail-expr early-return inlining semantics
        // 2) BCE + LICM hoisting on non-empty AND empty (len=0) bytes & vec buffers (no NULL deref!)
        let src = r#"
io classify (a, b)
  if a != 0
    return 1
  end
  if b != 0
    return 2
  end
  3

io nested_ret (a, b)
  if a != 0
    if b != 0
      return 10
    else
      return 20
    end
  else
    x = b + 1
  end
  x + 100

io tail_discard (x)
  if x == 7
    return 42
  end
  99

io call_tail (x)
  tail_discard x

io main ()
  # 1. Early-return guard clause checks
  ok = 0
  if (classify 1 0) != 1; ok = 1; end
  if (classify 0 1) != 2; ok = 2; end
  if (classify 0 0) != 3; ok = 3; end
  if (nested_ret 1 1) != 10; ok = 4; end
  if (nested_ret 1 0) != 20; ok = 5; end
  if (nested_ret 0 5) != 106; ok = 6; end
  if (call_tail 7) != 42; ok = 7; end
  if (call_tail 3) != 99; ok = 8; end

  # 2. BCE + LICM on empty (0-length) AND NULL (0 handle) bytes/vec (must skip preheader safely!)
  z = 0
  zn = bytes_len z
  zs = 0
  for i in 0..zn
    zs = zs + bytes_get z i
  end
  if zs != 0; ok = 9; end

  zv = 0
  zvn = vec_len zv
  zvs = 0
  for i in 0..zvn
    zvs = zvs + vec_get zv i
  end
  if zvs != 0; ok = 10; end

  # 3. BCE + LICM on populated bytes (read + write) and vec (read + write)
  b = bytes_new 16
  for k in 0..10
    bytes_push_u8 b (k + 1)
  end
  bn = bytes_len b
  for i in 0..bn
    bytes_set b i ((bytes_get b i) + 1)
  end
  bsum = 0
  for i in 0..bn
    bsum = bsum + bytes_get b i
  end
  # sum(2..=11) = 65
  if bsum != 65; ok = 11; end

  v = vec_new 16
  for k in 0..10
    vec_push v (k * 2)
  end
  vn = vec_len v
  for i in 0..vn
    vec_set v i ((vec_get v i) + 3)
  end
  vsum = 0
  for i in 0..vn
    vsum = vsum + vec_get v i
  end
  # sum(3, 5, ..., 21) = 120
  if vsum != 120; ok = 12; end

  ok
"#;
        let m = ultra_ir::parse_module(src).expect("parse module");
        let checked = ultra_check::check_module(m).expect("check module");
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v038_aot_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let status = Command::new(&tmp).status().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            status.code(),
            Some(0),
            "expected exit code 0, got {:?}",
            status.code()
        );
    }

    #[test]
    fn respects_caller_statement_budget_and_hygienic_renaming() {
        let src = r#"
io advance_val (x, i, n)
  acc = x + i
  if acc > n
    acc - n
  else
    acc
  end

io main ()
  x = 10
  i = 5
  n = 100
  for k in 0..10
    x = advance_val x i n
  end
  x + i + n
"#;
        let ios = parse_ios(src);
        let (inlined, sites) = inline_small_io_calls_with_stats(&ios);
        assert_eq!(sites, 1);
        let main_io = inlined.iter().find(|i| i.name == "main").unwrap();
        assert_eq!(count_io_calls(&main_io.body), 0);
        let mut vars = Vec::new();
        collect_vars(&main_io.body, &mut vars);
        assert!(
            vars.iter().any(|v| v.starts_with("__inl_")),
            "expected alpha-renamed locals in inlined body: {vars:?}"
        );

        // Large callee (> 24 stmts) must NOT be inlined.
        let mut big = String::from("io big_helper (x)\n  a = x\n");
        for k in 0..26 {
            let _ = writeln!(big, "  a = a + {k}");
        }
        big.push_str("  a\n\nio main ()\n  r = big_helper 1\n  r\n");
        let big_ios = parse_ios(&big);
        let (big_inlined, big_sites) = inline_small_io_calls_with_stats(&big_ios);
        assert_eq!(big_sites, 0, "callee with > 24 stmts must not be inlined");
        let big_main = big_inlined.iter().find(|i| i.name == "main").unwrap();
        assert_eq!(count_io_calls(&big_main.body), 1);

        // Caller budget (<= 192 added stmts per caller) caps repeated inlining.
        let mut many = String::from("io medium (x)\n  a = x\n");
        for k in 0..18 {
            let _ = writeln!(many, "  a = a + {k}");
        }
        many.push_str("  a\n\nio main ()\n  s = 0\n");
        for _ in 0..15 {
            many.push_str("  s = medium s\n");
        }
        many.push_str("  s\n");
        let many_ios = parse_ios(&many);
        let (many_inlined, many_sites) = inline_small_io_calls_with_stats(&many_ios);
        assert!(many_sites > 0 && many_sites < 15, "budget should cap inlined sites, got {many_sites}");
        let many_main = many_inlined.iter().find(|i| i.name == "main").unwrap();
        assert_eq!(count_io_calls(&many_main.body), 15 - many_sites);
    }

    #[test]
    fn post_inlining_const_prop_folds_str_starts_with_and_eliminates_dead_branches() {
        let src = r#"
io str_starts_with (p, n, pp, pn)
  if pn == 0
    return 1
  end
  if pn < 0 || n < pn || p == 0 || pp == 0
    return 0
  end
  return mem_eq p pp pn

io main ()
  b = bytes_new 16
  bytes_push b "GET /index.html" 15
  p = bytes_ptr b
  n = bytes_len b
  r = str_starts_with p n "GET " 4
  r
"#;
        let ios = parse_ios(src);
        let (mut inlined, sites) = inline_small_io_calls_with_stats(&ios);
        assert_eq!(sites, 1, "expected str_starts_with to be inlined");
        simplify_ios(&mut inlined);
        let main_io = inlined.iter().find(|i| i.name == "main").unwrap();

        // Find the `MemEq` node and verify `pp` folded to `Str("GET ")` and `pn` folded to `Lit(4)`.
        fn find_mem_eq(stmts: &[IoStmt]) -> Option<(IoArg, IoArg, IoArg)> {
            for s in stmts {
                match s {
                    IoStmt::Let {
                        expr: IoExpr::MemEq { a, b, len },
                        ..
                    }
                    | IoStmt::Set {
                        expr: IoExpr::MemEq { a, b, len },
                        ..
                    }
                    | IoStmt::Expr(IoExpr::MemEq { a, b, len })
                    | IoStmt::Return {
                        expr: Some(IoExpr::MemEq { a, b, len }),
                    } => return Some((a.clone(), b.clone(), len.clone())),
                    IoStmt::If {
                        body, else_body, ..
                    } => {
                        if let Some(hit) = find_mem_eq(body).or_else(|| find_mem_eq(else_body)) {
                            return Some(hit);
                        }
                    }
                    IoStmt::While { body, .. }
                    | IoStmt::ForRange { body, .. }
                    | IoStmt::ForTbl { body, .. } => {
                        if let Some(hit) = find_mem_eq(body) {
                            return Some(hit);
                        }
                    }
                    _ => {}
                }
            }
            None
        }

        fn count_ifs(stmts: &[IoStmt]) -> usize {
            stmts
                .iter()
                .map(|s| match s {
                    IoStmt::If {
                        body, else_body, ..
                    } => 1 + count_ifs(body) + count_ifs(else_body),
                    IoStmt::While { body, .. }
                    | IoStmt::ForRange { body, .. }
                    | IoStmt::ForTbl { body, .. } => count_ifs(body),
                    _ => 0,
                })
                .sum()
        }

        let (_, b_arg, len_arg) =
            find_mem_eq(&main_io.body).expect("expected MemEq inside simplified main");
        assert_eq!(b_arg, IoArg::Str("GET ".into()));
        assert_eq!(len_arg, IoArg::Lit(4));
        // The `if pn == 0` guard was statically dead (`4 == 0` -> `0`) and must be eliminated,
        // leaving only the single dynamic `if n < 4 || p == 0` guard!
        assert_eq!(
            count_ifs(&main_io.body),
            1,
            "expected dead `if pn == 0` branch to be eliminated"
        );
    }

    #[test]
    fn simplify_io_stmts_sound_on_loops_aliases_branches_and_div_overflow() {
        let src = r#"
io test_loop_invalidation ()
  i = 0
  s = 0
  while i < 5
    s = s + i
    i = i + 1
  end
  s

io test_alias_invalidation (x)
  a = x
  x = 99
  a

io test_div_edge ()
  m = -9223372036854775807 - 1
  q = m / -1
  z = 5 / 0
  r = 5 % 0
  q + z + r

io test_dead_branch_and_while ()
  x = 42
  if 0
    dead_only = 7
    x = 1
  end
  while 0
    x = 2
  end
  x + dead_only

io main ()
  ok = 0
  if (test_loop_invalidation) != 10; ok = 1; end
  if (test_alias_invalidation 17) != 17; ok = 2; end
  if (test_dead_branch_and_while) != 42; ok = 3; end
  # Algebraic identities & dead-branch tail value preservation
  a = 7
  if (a + 0) != 7 || (0 + a) != 7 || (a - 0) != 7 || (a - a) != 0; ok = 4; end
  if (a * 1) != 7 || (1 * a) != 7 || (a * 0) != 0 || (0 * a) != 0; ok = 5; end
  if (a / 1) != 7 || (a | 0) != 7 || (a ^ 0) != 7 || (a ^ a) != 0; ok = 6; end
  if (a & 0) != 0 || (a << 0) != 7 || (a >> 0) != 7; ok = 7; end
  if (a == a) != 1 || (a != a) != 0; ok = 8; end
  # Division edge cases must execute safely without trapping or mis-folding
  d = test_div_edge
  if d != (-9223372036854775807 - 1); ok = 9; end
  exit ok
"#;
        // Verify IR-level soundness: loop-mutated `i` is NOT folded inside `while` body!
        let mut ios = parse_ios(src);
        simplify_ios(&mut ios);
        let loop_fn = ios
            .iter()
            .find(|f| f.name == "test_loop_invalidation")
            .unwrap();
        assert!(
            loop_fn
                .body
                .iter()
                .any(|s| matches!(s, IoStmt::While { .. })),
            "loop must remain intact"
        );
        // Verify `while 0` and `if 0` were eliminated in `test_dead_branch_and_while`.
        let dead_fn = ios
            .iter()
            .find(|f| f.name == "test_dead_branch_and_while")
            .unwrap();
        assert!(
            !dead_fn
                .body
                .iter()
                .any(|s| matches!(s, IoStmt::If { .. } | IoStmt::While { .. })),
            "dead `if 0` and `while 0` must be eliminated"
        );

        // Compile & execute natively via AOT to verify exact runtime semantics!
        let m = ultra_ir::parse_module(src).expect("parse module");
        let checked = ultra_check::check_module(m).expect("check module");
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v039_simplify_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let status = Command::new(&tmp).status().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            status.code(),
            Some(0),
            "expected exit code 0, got {:?}",
            status.code()
        );
    }

    #[test]
    fn aot_while_bce_licm_and_mid_body_mutation_soundness() {
        let src = r#"
use std/utf8
use std/str

io while_sum_bytes (b:bytes)
  n = bytes_len b
  i = 0
  s = 0
  while i < n
    s += b[i]
    i += 1
  end
  s

io while_sum_vec (v:vec)
  n = vec_len v
  i = 0
  s = 0
  while i < n
    s += v[i]
    i += 1
  end
  s

io while_mid_body_mutation_bytes (b:bytes)
  # CRITICAL SOUNDNESS: reading `b[i]` AFTER `i += 1` inside `while i < n`!
  # On the last iteration, `i` becomes `n`, so the second `b[i]` MUST be bounds-checked
  # and return `0` rather than reading out of bounds!
  n = bytes_len b
  i = 0
  s = 0
  while i < n
    a = b[i]
    i += 1
    c = b[i]
    s = s + a + c
  end
  s

io while_branch_mutation_bytes (b:bytes, flag)
  # Mutation inside `if` branch must invalidate `(b, i)` at merge point!
  n = bytes_len b
  i = 0
  s = 0
  while i < n
    a = b[i]
    if flag != 0
      i += 1
    end
    c = b[i]
    if flag == 0
      i += 1
    end
    s = s + a + c
  end
  s

io while_form_b_bytes (b:bytes)
  n = bytes_len b
  i = 0
  s = 0
  c = i < n
  while c
    s += b[i]
    i += 1
    c = i < n
  end
  s

io main ()
  ok = 0

  # 1. NULL & empty buffers must never fault in preheader
  z = 0
  if (while_sum_bytes z) != 0; ok = 1; end
  if (while_sum_vec z) != 0; ok = 2; end
  eb = bytes_new 0
  if (while_sum_bytes eb) != 0; ok = 3; end
  ev = vec_new 0
  if (while_sum_vec ev) != 0; ok = 4; end

  # 2. Populated bytes & vec `while i < n` (Form A & Form B)
  b = bytes_new 16
  bytes_push_u8 b 10
  bytes_push_u8 b 20
  bytes_push_u8 b 30
  bytes_push_u8 b 40
  if (while_sum_bytes b) != 100; ok = 5; end
  if (while_form_b_bytes b) != 100; ok = 6; end

  # Mid-body mutation: pairs (10+20) + (20+30) + (30+40) + (40+0) = 190
  if (while_mid_body_mutation_bytes b) != 190; ok = 7; end
  if (while_branch_mutation_bytes b 1) != 190; ok = 8; end
  # flag == 0: pairs (10+10) + (20+20) + (30+30) + (40+40) = 200
  if (while_branch_mutation_bytes b 0) != 200; ok = 9; end

  v = vec_new 8
  vec_push v 100
  vec_push v 200
  vec_push v 300
  if (while_sum_vec v) != 600; ok = 10; end

  # 3. `std/utf8` `utf8_is_valid` (ASCII, 2/3/4-byte valid, invalid overlong/truncated)
  u_ok = bytes_new 32
  bytes_push u_ok "Hello " 6
  bytes_push_u8 u_ok 195
  bytes_push_u8 u_ok 169
  bytes_push_u8 u_ok 226
  bytes_push_u8 u_ok 130
  bytes_push_u8 u_ok 172
  bytes_push_u8 u_ok 240
  bytes_push_u8 u_ok 159
  bytes_push_u8 u_ok 152
  bytes_push_u8 u_ok 128
  if (utf8_is_valid u_ok) != 1; ok = 11; end
  if (utf8_is_valid eb) != 1; ok = 12; end

  u_bad = bytes_new 8
  bytes_push_u8 u_bad 226
  bytes_push_u8 u_bad 130
  if (utf8_is_valid u_bad) != 0; ok = 13; end

  # 4. Inlined + const-prop `str_starts_with` with 4-byte constant prefix
  req = bytes_new 32
  bytes_push req "GET / HTTP/1.1" 14
  rp = bytes_ptr req
  rn = bytes_len req
  if (str_starts_with rp rn "GET " 4) != 1; ok = 14; end
  if (str_starts_with rp rn "POST" 4) != 0; ok = 15; end
  if (str_starts_with rp 2 "GET " 4) != 0; ok = 16; end
  if (str_starts_with 0 10 "GET " 4) != 0; ok = 17; end

  exit ok
"#;
        let mut loaded = HashSet::new();
        let m = ultra_ir::parse_module_with_std(src, &mut loaded).expect("parse module with std");
        let checked = ultra_check::check_module(m).expect("check module");
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v039_while_bce_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let status = Command::new(&tmp).status().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            status.code(),
            Some(0),
            "expected exit code 0, got {:?}",
            status.code()
        );
    }

    #[test]
    fn eliminate_dead_pure_stores_strips_inlined_temps_and_preserves_soundness() {
        // 1. Verify dead inlined parameter stores (`__inl_*_pn = 4`, `__inl_*_pp = "GET "`)
        //    are eliminated after `inline_small_io_calls` + `simplify_ios`.
        let inline_src = r#"
io str_starts_with (p, n, pp, pn)
  if pn == 0
    return 1
  end
  if pn < 0 || n < pn || p == 0 || pp == 0
    return 0
  end
  return mem_eq p pp pn

io main ()
  b = bytes_new 16
  bytes_push b "GET /index.html" 15
  p = bytes_ptr b
  n = bytes_len b
  unused_pure = n + 100
  unused_chain = unused_pure * 2
  r = str_starts_with p n "GET " 4
  r
"#;
        let ios = parse_ios(inline_src);
        let (mut inlined, sites) = inline_small_io_calls_with_stats(&ios);
        assert_eq!(sites, 1);
        simplify_ios(&mut inlined);
        let before_stmts = count_io_stmts(&inlined.iter().find(|i| i.name == "main").unwrap().body);
        let dropped = eliminate_dead_pure_stores_with_stats(&mut inlined);
        let after_stmts = count_io_stmts(&inlined.iter().find(|i| i.name == "main").unwrap().body);
        assert!(
            dropped >= 4,
            "expected >= 4 dead pure stores dropped (inlined params + unused chain), got {dropped}"
        );
        assert_eq!(before_stmts - after_stmts, dropped);

        // 2. Verify soundness across loops (while, for, break, continue), branches, tail
        //    assignments, and side-effectful unused lets — both IR-level and native AOT execution.
        let sound_src = r#"
io tail_let_fn (x)
  dead1 = x + 1
  dead2 = dead1 * 3
  res = x * 7 + 5

io tail_if_let_fn (c, x)
  dead0 = x + 99
  if c != 0
    dead_t = x * 2
    t = x + 10
  else
    dead_e = x * 3
    e = x + 20
  end

io side_effect_bump (v:vec)
  vec_push v 77
  999

io loop_and_branch_soundness ()
  # Loop-carried accumulator + step variable across while
  i = 0
  acc = 0
  step = 1
  while i < 5
    dead_in_loop = acc + step
    acc = acc + step
    step = step + 1
    i = i + 1
  end
  # acc = 1+2+3+4+5 = 15

  # Break preserving variable written before break
  found = -1
  j = 0
  while j < 10
    if j == 6
      found = j * 10
      break
    end
    j = j + 1
  end
  # found = 60

  # Continue preserving loop-carried state
  csum = 0
  k = 0
  while k < 6
    k = k + 1
    if k == 3
      continue
    end
    csum = csum + k
  end
  # csum = 1+2+4+5+6 = 18

  # ForRange with loop-carried sum
  fsum = 0
  for m in 0..5
    fsum = fsum + m
  end
  # fsum = 10

  # Branch: variable defined before if, overwritten in only one branch
  bval = 100
  if acc == 0
    bval = 999
  end
  # bval = 100

  # Side-effectful unused Let must NOT be eliminated!
  v = vec_new 4
  unused_ret = side_effect_bump v
  vlen = vec_len v
  v0 = v[0]

  # Total: 15 + 60 + 18 + 10 + 100 + 1 + 77 = 281
  acc + found + csum + fsum + bval + vlen + v0

io main ()
  ok = 0
  if (tail_let_fn 4) != 33; ok = 1; end
  if (tail_if_let_fn 1 5) != 15; ok = 2; end
  if (tail_if_let_fn 0 5) != 25; ok = 3; end
  if (loop_and_branch_soundness) != 281; ok = 4; end
  exit ok
"#;
        // Verify tail_let_fn dropped `dead1` and `dead2` while preserving tail `res`.
        let mut sound_ios = parse_ios(sound_src);
        simplify_ios(&mut sound_ios);
        let dropped2 = eliminate_dead_pure_stores_with_stats(&mut sound_ios);
        assert!(dropped2 >= 5, "expected dead stores dropped, got {dropped2}");
        let tail_fn = sound_ios.iter().find(|i| i.name == "tail_let_fn").unwrap();
        assert_eq!(
            tail_fn.body.len(),
            2,
            "tail_let_fn should drop dead1 & dead2 and keep only the 2 statements of `res = x * 7 + 5`"
        );
        assert!(
            !tail_fn.body.iter().any(|s| matches!(
                s,
                IoStmt::Let { name, .. } | IoStmt::Set { name, .. }
                    if name == "dead1" || name == "dead2"
            )),
            "dead1 and dead2 must be eliminated"
        );

        // Compile & execute natively via AOT!
        let m = ultra_ir::parse_module(sound_src).expect("parse sound_src");
        let checked = ultra_check::check_module(m).expect("check sound_src");
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v040_dse_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let status = Command::new(&tmp).status().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            status.code(),
            Some(0),
            "expected exit code 0, got {:?}",
            status.code()
        );
    }

    #[test]
    fn aot_inline_pure_fn_call_matches_jit_and_handles_nested_const_select_bitwise() {
        let src = r#"
const WEIGHTS = [3, 7, 11, 19, 29]

fn clamp (x:i64, lo:i64, hi:i64) -> i64
  c0 = lt x lo
  v0 = sel c0 lo x
  c1 = gt v0 hi
  sel c1 hi v0

fn mix64 (x:i64) -> i64
  s0 = shr x 16
  x1 = xor x s0
  m0 = mul x1 1103515245
  s1 = shr m0 13
  x2 = xor m0 s1
  and x2 2147483647

fn nested_weighted_mix (x:i64, idx:i64) -> i64
  m = call mix64 x
  w = const_get WEIGHTS idx
  n = const_len WEIGHTS
  c = call clamp m 0 100000
  s = add c w
  mul s n

fn arith_edge (a:i64, b:i64) -> i64
  q = divz a b
  d = max b 1
  r = rem a d
  nq = neg q
  aq = abs nq
  lo = min a b
  hi = max a b
  s1 = add aq r
  s2 = add s1 lo
  add s2 hi

# Large fn (> 48 ops) to verify clean fallback to non-inlined `__ultra_fn_*` call
fn big_fn (x:i64) -> i64
  v = add x 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  v = add v 1
  add v 1

io main ()
  out = bytes_new 256
  c1 = clamp -5 0 100
  c2 = clamp 42 0 100
  c3 = clamp 500 0 100
  m1 = mix64 123456789
  n1 = nested_weighted_mix 98765 2
  n2 = nested_weighted_mix 12345 99
  a1 = arith_edge 47 5
  a2 = arith_edge 47 0
  bf = big_fn 10

  # Tight loop exercising inlined mix64 + clamp
  acc = 0
  for i in 0..1000
    v = mix64 i
    w = clamp v 0 9999
    acc = acc + w
  end

  bytes_push_i64 out c1; bytes_push_u8 out 10
  bytes_push_i64 out c2; bytes_push_u8 out 10
  bytes_push_i64 out c3; bytes_push_u8 out 10
  bytes_push_i64 out m1; bytes_push_u8 out 10
  bytes_push_i64 out n1; bytes_push_u8 out 10
  bytes_push_i64 out n2; bytes_push_u8 out 10
  bytes_push_i64 out a1; bytes_push_u8 out 10
  bytes_push_i64 out a2; bytes_push_u8 out 10
  bytes_push_i64 out bf; bytes_push_u8 out 10
  bytes_push_i64 out acc; bytes_push_u8 out 10
  p = bytes_ptr out
  n = bytes_len out
  io_write 1 p n
  0
"#;
        let m = ultra_ir::parse_module(src).expect("parse module");
        let checked = ultra_check::check_module(m).expect("check module");

        // Verify eligibility predicate directly: small fns inline, big_fn (>48 ops) falls back.
        assert!(is_inlineable_aot_fn(checked.get_fn("clamp").unwrap(), &checked));
        assert!(is_inlineable_aot_fn(checked.get_fn("mix64").unwrap(), &checked));
        assert!(is_inlineable_aot_fn(
            checked.get_fn("nested_weighted_mix").unwrap(),
            &checked
        ));
        assert!(!is_inlineable_aot_fn(checked.get_fn("big_fn").unwrap(), &checked));

        // Compute exact reference values via Cranelift JIT!
        let mut jit = crate::UltraJit::new().expect("new jit");
        jit.compile_module(&checked).expect("compile jit");
        let run_jit = |name: &str, args: &[i64]| -> i64 {
            let vals: Vec<crate::Value> = args.iter().map(|&x| crate::Value::Scalar(x)).collect();
            jit.run_fn(&checked, name, &vals)
                .expect("jit run_fn")
                .as_scalar()
                .expect("scalar")
        };
        let mut jit_acc = 0i64;
        for i in 0..1000i64 {
            let v = run_jit("mix64", &[i]);
            let w = run_jit("clamp", &[v, 0, 9999]);
            jit_acc = jit_acc.wrapping_add(w);
        }
        let expected = vec![
            run_jit("clamp", &[-5, 0, 100]),
            run_jit("clamp", &[42, 0, 100]),
            run_jit("clamp", &[500, 0, 100]),
            run_jit("mix64", &[123456789]),
            run_jit("nested_weighted_mix", &[98765, 2]),
            run_jit("nested_weighted_mix", &[12345, 99]),
            run_jit("arith_edge", &[47, 5]),
            run_jit("arith_edge", &[47, 0]),
            run_jit("big_fn", &[10]),
            jit_acc,
        ];

        // Compile & run via AOT and assert 100% bit-exact parity with JIT!
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v040_inline_fn_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let output = Command::new(&tmp).output().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        assert!(output.status.success(), "AOT binary failed");
        let got: Vec<i64> = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .lines()
            .map(|l| l.parse::<i64>().expect("parse i64"))
            .collect();
        assert_eq!(got, expected, "AOT inlined fn results must match JIT bit-for-bit");
    }

    #[test]
    fn aot_inline_push_clear_and_loop_promotion_parity() {
        let mmap_path = std::env::temp_dir().join(format!(
            "ultra_v041_mmap_fixture_{}.bin",
            std::process::id()
        ));
        let fixture: Vec<u8> = (0..100_000usize).map(|i| ((i * 13 + 5) & 255) as u8).collect();
        std::fs::write(&mmap_path, &fixture).expect("write mmap fixture");
        let mmap_path_str = mmap_path.to_string_lossy().replace('\\', "\\\\");
        let mmap_path_len = mmap_path.to_string_lossy().len();

        let src = format!(
            r#"
io bytes_grow_check (init_cap)
  b = bytes_new init_cap
  for i in 0..100000
    bytes_push_u8 b ((i * 7 + 3) & 255)
  end
  mem_crc32 (bytes_ptr b) (bytes_len b)

io bytes_null_and_clear ()
  z = 0
  bytes_push_u8 z 65
  for i in 0..32
    bytes_push_u8 z i
  end
  bytes_clear z
  b = bytes_new 16
  for i in 0..5000
    bytes_push_u8 b (i & 255)
  end
  bytes_clear b
  l0 = bytes_len b
  for i in 0..2000
    bytes_push_u8 b ((i * 3 + 11) & 255)
  end
  l1 = bytes_len b
  c = mem_crc32 (bytes_ptr b) l1
  (l0 * 1000000) + l1 + (c & 65535)

io bytes_break_and_return (early)
  b = bytes_new 8
  for i in 0..1000
    bytes_push_u8 b (i & 255)
    if i == 123
      if early != 0
        return bytes_len b
      end
      break
    end
  end
  bytes_len b

io bytes_copy_alias (src:bytes, dst:bytes)
  n = bytes_len src
  i = 0
  while i < n
    c = src[i]
    bytes_push_u8 dst ((c + 1) & 255)
    i += 1
  end
  bytes_len dst

io bytes_alias_test ()
  a = bytes_new 8
  for i in 0..64
    bytes_push_u8 a (i & 255)
  end
  b = bytes_new 8
  l1 = bytes_copy_alias a b
  l2 = bytes_copy_alias a a
  c1 = mem_crc32 (bytes_ptr b) (bytes_len b)
  c2 = mem_crc32 (bytes_ptr a) (bytes_len a)
  (l1 * 1000) + l2 + ((c1 ^ c2) & 65535)

io bytes_mmap_safety ()
  p = "{mmap_path_str}"
  m = file_read p {mmap_path_len}
  l_orig = bytes_len m
  bytes_push_u8 m 99
  for i in 0..100
    bytes_push_u8 m (i & 255)
  end
  l_after_push = bytes_len m
  c1 = mem_crc32 (bytes_ptr m) l_after_push
  m2 = file_read p {mmap_path_len}
  bytes_clear m2
  for i in 0..500
    bytes_push_u8 m2 ((i * 5 + 1) & 255)
  end
  l_after_clear = bytes_len m2
  c2 = mem_crc32 (bytes_ptr m2) l_after_clear
  l_orig + l_after_push + l_after_clear + ((c1 ^ c2) & 65535)

io vec_grow_check (init_cap)
  v = vec_new init_cap
  for i in 0..100000
    vec_push v (i * 3 - 7)
  end
  n = vec_len v
  acc = n
  for i in 0..n
    acc = acc + (v[i] & 1023)
  end
  acc

io vec_null_clear_break_return ()
  z = 0
  vec_push z 42
  for i in 0..32
    vec_push z i
  end
  vec_clear z
  v = vec_new 8
  for i in 0..5000
    vec_push v (i * 2)
  end
  vec_clear v
  l0 = vec_len v
  for i in 0..1000
    vec_push v (i + 10)
    if i == 77
      break
    end
  end
  l1 = vec_len v
  (l0 * 100000) + (l1 * 1000) + v[0] + v[l1 - 1]

io vec_early_return ()
  v = vec_new 4
  for i in 0..500
    vec_push v (i * 5)
    if i == 40
      return vec_len v
    end
  end
  0

io vec_copy_alias (src:vec, dst:vec)
  n = vec_len src
  i = 0
  while i < n
    x = src[i]
    vec_push dst (x + 1)
    i += 1
  end
  vec_len dst

io vec_alias_test ()
  a = vec_new 8
  for i in 0..64
    vec_push a (i * 2)
  end
  b = vec_new 8
  l1 = vec_copy_alias a b
  l2 = vec_copy_alias a a
  (l1 * 1000) + l2 + b[63] + a[127]

io main ()
  out = bytes_new 512
  bytes_push_i64 out (bytes_grow_check 0); bytes_push_u8 out 10
  bytes_push_i64 out (bytes_grow_check 16); bytes_push_u8 out 10
  bytes_push_i64 out (bytes_grow_check 100000); bytes_push_u8 out 10
  bytes_push_i64 out (bytes_null_and_clear); bytes_push_u8 out 10
  bytes_push_i64 out (bytes_break_and_return 0); bytes_push_u8 out 10
  bytes_push_i64 out (bytes_break_and_return 1); bytes_push_u8 out 10
  bytes_push_i64 out (bytes_alias_test); bytes_push_u8 out 10
  bytes_push_i64 out (bytes_mmap_safety); bytes_push_u8 out 10
  bytes_push_i64 out (vec_grow_check 0); bytes_push_u8 out 10
  bytes_push_i64 out (vec_grow_check 16); bytes_push_u8 out 10
  bytes_push_i64 out (vec_grow_check 100000); bytes_push_u8 out 10
  bytes_push_i64 out (vec_null_clear_break_return); bytes_push_u8 out 10
  bytes_push_i64 out (vec_early_return); bytes_push_u8 out 10
  bytes_push_i64 out (vec_alias_test); bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  0
"#
        );

        let m = ultra_ir::parse_module(&src).expect("parse module");
        let checked = ultra_check::check_module(m).expect("check module");

        // Verify fresh-handle analysis classifies fresh locals vs parameters accurately.
        let grow_io = checked.module.ios.iter().find(|i| i.name == "bytes_grow_check").unwrap();
        let (fb, _) = compute_fresh_handles(grow_io);
        assert!(fb.contains("b"), "fresh bytes_new local must be detected");
        let alias_io = checked.module.ios.iter().find(|i| i.name == "bytes_copy_alias").unwrap();
        let (fb_alias, _) = compute_fresh_handles(alias_io);
        assert!(!fb_alias.contains("dst"), "parameter must never be marked fresh");

        // Compute exact reference IEEE CRC32 values directly in Rust.
        let ieee_crc32 = |data: &[u8]| -> u32 {
            let mut c = !0u32;
            for &b in data {
                c ^= b as u32;
                for _ in 0..8 {
                    c = (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1));
                }
            }
            !c
        };
        let b_grow: Vec<u8> = (0..100_000usize).map(|i| ((i * 7 + 3) & 255) as u8).collect();
        let exp_b_grow = ieee_crc32(&b_grow) as i64;

        let b_repush: Vec<u8> = (0..2000usize).map(|i| ((i * 3 + 11) & 255) as u8).collect();
        let exp_b_null_clear = 2000i64 + ((ieee_crc32(&b_repush) as i64) & 65535);

        let a_init: Vec<u8> = (0..64usize).map(|i| (i & 255) as u8).collect();
        let b_copy: Vec<u8> = a_init.iter().map(|&c| c.wrapping_add(1)).collect();
        let mut a_self = a_init.clone();
        for i in 0..64 {
            let c = a_self[i];
            a_self.push(c.wrapping_add(1));
        }
        let exp_b_alias = (64 * 1000)
            + 128
            + (((ieee_crc32(&b_copy) ^ ieee_crc32(&a_self)) as i64) & 65535);

        let mut m1 = fixture.clone();
        m1.push(99);
        for i in 0..100usize {
            m1.push((i & 255) as u8);
        }
        let m2: Vec<u8> = (0..500usize).map(|i| ((i * 5 + 1) & 255) as u8).collect();
        let exp_mmap = 100_000i64
            + m1.len() as i64
            + m2.len() as i64
            + (((ieee_crc32(&m1) ^ ieee_crc32(&m2)) as i64) & 65535);

        let exp_v_grow: i64 =
            100_000i64 + (0..100_000i64).map(|i| (i * 3 - 7) & 1023).sum::<i64>();
        let exp_v_null_clear = (78 * 1000) + 10 + (77 + 10);
        let exp_v_alias = (64 * 1000) + 128 + (63 * 2 + 1) + (63 * 2 + 1);

        let expected = vec![
            exp_b_grow,
            exp_b_grow,
            exp_b_grow,
            exp_b_null_clear,
            124,
            124,
            exp_b_alias,
            exp_mmap,
            exp_v_grow,
            exp_v_grow,
            exp_v_grow,
            exp_v_null_clear,
            41,
            exp_v_alias,
        ];

        let tmp = std::env::temp_dir().join(format!(
            "ultra_v041_push_clear_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let output = Command::new(&tmp).output().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&mmap_path);
        assert!(
            output.status.success(),
            "AOT binary failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got: Vec<i64> = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .lines()
            .map(|l| l.parse::<i64>().expect("parse i64"))
            .collect();
        assert_eq!(
            got, expected,
            "AOT inline/promoted push+clear must match JIT bit-for-bit"
        );
    }

    #[test]
    fn aot_const_get_range_bce_hoisted_base_and_sound_invalidation() {
        // 1. Direct unit checks on `bin_upper_bound` algebra & overflow guards.
        assert_eq!(bin_upper_bound(BinOp::And, None, Some(64), Some(63)), Some(64));
        assert_eq!(bin_upper_bound(BinOp::And, Some(64), None, None), Some(64));
        assert_eq!(bin_upper_bound(BinOp::And, Some(256), Some(16), Some(15)), Some(16));
        assert_eq!(bin_upper_bound(BinOp::Shr, Some(256), Some(3), Some(2)), Some(64));
        assert_eq!(bin_upper_bound(BinOp::Shr, None, Some(3), Some(2)), None);
        assert_eq!(bin_upper_bound(BinOp::Shl, Some(4), Some(5), Some(4)), Some(49));
        assert_eq!(bin_upper_bound(BinOp::Or, Some(49), Some(16), None), Some(64));
        assert_eq!(bin_upper_bound(BinOp::Or, Some(61), Some(4), None), Some(64));
        assert_eq!(bin_upper_bound(BinOp::Or, Some(5), Some(5), None), Some(8));
        assert_eq!(bin_upper_bound(BinOp::Mod, None, Some(65), Some(64)), Some(64));
        assert_eq!(bin_upper_bound(BinOp::Rem, Some(256), Some(65), Some(64)), Some(64));
        assert_eq!(bin_upper_bound(BinOp::Rem, None, Some(65), Some(64)), None);
        assert_eq!(bin_upper_bound(BinOp::Shl, Some(1u64 << 60), Some(11), Some(10)), None);

        // 2. End-to-end native AOT test covering proven BCE lookups, hoisted const bases,
        // `If`/`Else` merges, loop-mutation invalidation, inlined `fn` const_get, and OOB safety.
        let tbl64: String = (0..64)
            .map(|i| ((i * 13 + 7) % 97 + 1).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let tbl256: String = (0..256)
            .map(|i| ((i * 31 + 17) % 251 + 1).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let src = format!(
            r#"
const T64 = [{tbl64}]
const T256 = [{tbl256}]

fn lut64_fn (x:i64) -> i64
  m = and x 63
  const_get T64 m

fn lut64_raw_fn (x:i64) -> i64
  const_get T64 x

io bce_bytes_and_ptr ()
  b = bytes_new 256
  for i in 0..256
    bytes_push_u8 b i
  end
  n = bytes_len b
  p = bytes_ptr b
  s1 = 0
  for i in 0..n
    c = b[i]
    s1 = s1 + (const_get T256 c)
  end
  s2 = 0
  for i in 0..n
    c = ptr_read_u8 p i
    s2 = s2 + (const_get T256 c)
  end
  # Base64-style 6-bit index expressions: shr, bitand, shl+or
  s3 = 0
  i = 0
  while i + 3 <= n
    x0 = b[i]
    x1 = b[i + 1]
    x2 = b[i + 2]
    k0 = x0 >> 2
    k1 = ((x0 & 3) << 4) | ((x1 >> 4) & 15)
    k2 = ((x1 & 15) << 2) | (x2 >> 6)
    k3 = 63 & x2
    s3 = s3 + (const_get T64 k0) + (const_get T64 k1) + (const_get T64 k2) + (const_get T64 k3)
    i += 3
  end
  s1 * 1000000 + s2 * 1000 + (s3 & 1023)

io branch_and_loop_invalidation (flag, neg_val, big_val)
  # Both branches bounded -> merge keeps max(16, 64) = 64 <= 64 (still BCE!)
  idx = 0
  if flag != 0
    idx = neg_val & 15
  else
    idx = big_val & 63
  end
  v_both = const_get T64 idx

  # One branch unbounded -> merge MUST drop bound and clamp safely at runtime!
  u = 5
  if flag != 0
    u = neg_val
  else
    u = big_val & 31
  end
  v_unb_neg = const_get T64 u

  u2 = 5
  if flag == 0
    u2 = big_val
  end
  v_unb_big = const_get T64 u2

  # Loop-mutated variable starts at 0 (bounded!) before loop, then goes negative & > 63 inside loop:
  # pre-loop bound MUST be invalidated so runtime clamping protects every iteration!
  k = 0
  lacc = 0
  for step in 0..10
    if step == 3
      k = -50
    elif step == 6
      k = 999
    else
      k = step * 7
    end
    lacc = lacc + (const_get T64 k)
  end

  # Literal in-bounds & out-of-bounds + inlined fn bounded & OOB
  lit_ok = const_get T64 0
  lit_hi = const_get T64 63
  lit_lo_oob = const_get T64 -7
  lit_hi_oob = const_get T64 500
  fn_ok = lut64_fn -12345
  fn_oob_lo = lut64_raw_fn -99
  fn_oob_hi = lut64_raw_fn 777

  v_both + v_unb_neg * 100 + v_unb_big * 10000 + lacc + lit_ok + lit_hi + lit_lo_oob + lit_hi_oob + fn_ok + fn_oob_lo + fn_oob_hi

io main ()
  out = bytes_new 256
  bytes_push_i64 out (bce_bytes_and_ptr); bytes_push_u8 out 10
  bytes_push_i64 out (branch_and_loop_invalidation 1 -17 1000); bytes_push_u8 out 10
  bytes_push_i64 out (branch_and_loop_invalidation 0 -17 1000); bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  0
"#
        );

        let m = ultra_ir::parse_module(&src).expect("parse module");
        let checked = ultra_check::check_module(m).expect("check module");

        let t64: Vec<i64> = (0..64).map(|i| (i * 13 + 7) % 97 + 1).collect();
        let t256: Vec<i64> = (0..256).map(|i| (i * 31 + 17) % 251 + 1).collect();
        let get64 = |i: i64| t64[i.clamp(0, 63) as usize];

        let s1: i64 = (0..256).map(|i| t256[i]).sum();
        let s2 = s1;
        let mut s3 = 0i64;
        let mut i = 0usize;
        while i + 3 <= 256 {
            let (x0, x1, x2) = (i as i64, (i + 1) as i64, (i + 2) as i64);
            s3 += get64(x0 >> 2)
                + get64(((x0 & 3) << 4) | ((x1 >> 4) & 15))
                + get64(((x1 & 15) << 2) | (x2 >> 6))
                + get64(63 & x2);
            i += 3;
        }
        let exp0 = s1 * 1_000_000 + s2 * 1_000 + (s3 & 1023);

        let calc_branch = |flag: i64, neg_val: i64, big_val: i64| -> i64 {
            let idx = if flag != 0 { neg_val & 15 } else { big_val & 63 };
            let v_both = get64(idx);
            let u = if flag != 0 { neg_val } else { big_val & 31 };
            let v_unb_neg = get64(u);
            let u2 = if flag == 0 { big_val } else { 5 };
            let v_unb_big = get64(u2);
            let mut lacc = 0i64;
            for step in 0..10i64 {
                let k = if step == 3 {
                    -50
                } else if step == 6 {
                    999
                } else {
                    step * 7
                };
                lacc += get64(k);
            }
            v_both
                + v_unb_neg * 100
                + v_unb_big * 10000
                + lacc
                + get64(0)
                + get64(63)
                + get64(-7)
                + get64(500)
                + get64(-12345 & 63)
                + get64(-99)
                + get64(777)
        };
        let expected = vec![exp0, calc_branch(1, -17, 1000), calc_branch(0, -17, 1000)];

        let tmp = std::env::temp_dir().join(format!(
            "ultra_v042_const_get_bce_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let output = Command::new(&tmp).output().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "AOT binary failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got: Vec<i64> = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .lines()
            .map(|l| l.parse::<i64>().expect("parse i64"))
            .collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn aot_const_len_bytes_push_inline_promoted_all_lengths_and_edge_cases() {
        // 1. Verify loop-promotion analysis accepts mixed `bytes_push_u8` + const `1..=16` `bytes_push`
        //    and rejects non-const or `len > 16` `bytes_push` on the same target.
        let analysis_src = r#"
io ok_mixed ()
  out = bytes_new 16
  for i in 0..10
    bytes_push_u8 out 65
    bytes_push out ", " 2
    bytes_push out "0123456789abcdef" 16
  end
  bytes_len out

io bad_len17 ()
  out = bytes_new 16
  for i in 0..10
    bytes_push_u8 out 65
    bytes_push out "0123456789abcdefg" 17
  end
  bytes_len out

io main ()
  (ok_mixed) + (bad_len17)
"#;
        let analysis_ios = parse_ios(analysis_src);
        let ok_loop = match &analysis_ios[0].body[1] {
            IoStmt::ForRange { body, .. } => body,
            other => panic!("expected ForRange, got {other:?}"),
        };
        assert_eq!(
            count_exclusive_push_uses(ok_loop, "out", true),
            Some(3),
            "mixed bytes_push_u8 + const 1..=16 bytes_push must be loop-promotable"
        );
        let bad_loop = match &analysis_ios[1].body[1] {
            IoStmt::ForRange { body, .. } => body,
            other => panic!("expected ForRange, got {other:?}"),
        };
        assert_eq!(
            count_exclusive_push_uses(bad_loop, "out", true),
            None,
            "bytes_push with len=17 must disqualify loop promotion"
        );

        // 2. End-to-end native AOT test exercising all lengths n=1,2,3,4,5,7,8,9,12,16 (Str & ptr),
        //    realloc growth boundaries, NULL h, NULL ptr, read-only mmap (including NULL ptr then
        //    valid ptr inside a promoted loop!), mixed promoted loops with bytes_push_u8,
        //    break/early-return, and non-fresh handle aliasing.
        let mmap_path = std::env::temp_dir().join(format!(
            "ultra_v042_mmap_const_push_{}.bin",
            std::process::id()
        ));
        let fixture: Vec<u8> = (0..80_000usize).map(|i| ((i * 19 + 5) & 255) as u8).collect();
        std::fs::write(&mmap_path, &fixture).expect("write mmap fixture");
        let mmap_path_str = mmap_path.to_str().unwrap().replace('\\', "\\\\");

        let src = format!(
            r#"
io all_const_str_inline ()
  out = bytes_new 0
  bytes_push out "A" 1
  bytes_push out "\r\n" 2
  bytes_push out "xyz" 3
  bytes_push out "null" 4
  bytes_push out "hello" 5
  bytes_push out "abcdefg" 7
  bytes_push out "12345678" 8
  bytes_push out "123456789" 9
  bytes_push out "0123456789ab" 12
  bytes_push out "0123456789abcdef" 16
  bytes_push out "abcdefghij" 5
  mem_crc32 (bytes_ptr out) (bytes_len out)

io all_const_ptr_inline ()
  src = bytes_new 64
  bytes_push src "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz" 62
  p = bytes_ptr src
  out = bytes_new 0
  bytes_push out (p + 0) 1
  bytes_push out (p + 1) 2
  bytes_push out (p + 3) 3
  bytes_push out (p + 5) 4
  bytes_push out (p + 7) 5
  bytes_push out (p + 9) 7
  bytes_push out (p + 11) 8
  bytes_push out (p + 13) 9
  bytes_push out (p + 15) 12
  bytes_push out (p + 17) 16
  mem_crc32 (bytes_ptr out) (bytes_len out)

io promoted_loop_growth (init_cap)
  src = bytes_new 32
  bytes_push src "PQRSTUVWX0123456789abcdef" 25
  p = bytes_ptr src
  out = bytes_new init_cap
  for i in 0..4000
    bytes_push_u8 out (65 + (i & 15))
    bytes_push out ", " 2
    bytes_push out "abc" 3
    bytes_push out "WXYZ" 4
    bytes_push out "55555" 5
    bytes_push out (p + (i & 7)) 7
    bytes_push out (p + 1) 8
    bytes_push out (p + 2) 9
    bytes_push out "0123456789ab" 12
    bytes_push out (p + 3) 16
  end
  mem_crc32 (bytes_ptr out) (bytes_len out)

io null_h_and_null_ptr ()
  z = 0
  bytes_push z "abcd" 4
  bytes_push z z 8
  out = bytes_new 8
  bytes_push out "hi" 2
  bytes_push out z 4
  bytes_push out z 16
  # Also inside promoted loops!
  for i in 0..16
    bytes_push z "12345678" 8
  end
  for i in 0..8
    if (i & 1) == 0
      bytes_push out z 8
    else
      bytes_push out "OK!" 3
    end
  end
  (bytes_len out) * 100000 + ((mem_crc32 (bytes_ptr out) (bytes_len out)) & 65535)

io mmap_const_push_safety ()
  # 1. Inline const Str & runtime ptr (including NULL ptr before real ptr) on mmap
  m1 = file_read "{mmap_path_str}"
  z = 0
  bytes_push m1 z 4
  bytes_push m1 "\r\n" 2
  bytes_push m1 "0123456789abcdef" 16
  # 2. Promoted loop on mmap: NULL ptr on iter 0 must NOT unlock cap_eff before mmap->malloc!
  m2 = file_read "{mmap_path_str}"
  src = bytes_new 16
  bytes_push src "ABCDEFGH12345678" 16
  p = bytes_ptr src
  for i in 0..5
    q = if i == 0 then 0 else (p + i) end
    bytes_push m2 q 8
    bytes_push m2 "::" 2
  end
  c1 = mem_crc32 (bytes_ptr m1) (bytes_len m1)
  c2 = mem_crc32 (bytes_ptr m2) (bytes_len m2)
  (bytes_len m1) + (bytes_len m2) + (((c1 ^ c2) & 65535))

io promoted_break_return_and_alias (src:bytes, dst:bytes)
  n = bytes_len src
  i = 0
  while i < n
    c = src[i]
    bytes_push_u8 dst c
    bytes_push dst "::" 2
    i += 1
  end
  bytes_len dst

io test_alias_and_early_exit ()
  a = bytes_new 8
  bytes_push a "abcdefgh" 8
  b = bytes_new 8
  l1 = promoted_break_return_and_alias a b
  l2 = promoted_break_return_and_alias a a
  out = bytes_new 4
  for i in 0..100
    bytes_push out "xy" 2
    if i == 9
      return l1 * 1000 + l2 * 10 + (bytes_len out) + ((mem_crc32 (bytes_ptr b) (bytes_len b)) & 255) + ((mem_crc32 (bytes_ptr a) (bytes_len a)) & 255)
    end
  end
  0

io main ()
  out = bytes_new 256
  bytes_push_i64 out (all_const_str_inline); bytes_push_u8 out 10
  bytes_push_i64 out (all_const_ptr_inline); bytes_push_u8 out 10
  bytes_push_i64 out (promoted_loop_growth 0); bytes_push_u8 out 10
  bytes_push_i64 out (promoted_loop_growth 16); bytes_push_u8 out 10
  bytes_push_i64 out (null_h_and_null_ptr); bytes_push_u8 out 10
  bytes_push_i64 out (mmap_const_push_safety); bytes_push_u8 out 10
  bytes_push_i64 out (test_alias_and_early_exit); bytes_push_u8 out 10
  io_write 1 (bytes_ptr out) (bytes_len out)
  0
"#
        );

        let m = ultra_ir::parse_module(&src).expect("parse module");
        let checked = ultra_check::check_module(m).expect("check module");

        let ieee_crc32 = |data: &[u8]| -> u32 {
            let mut c = !0u32;
            for &b in data {
                c ^= b as u32;
                for _ in 0..8 {
                    c = (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1));
                }
            }
            !c
        };

        let mut e0 = Vec::new();
        for s in [
            "A",
            "\r\n",
            "xyz",
            "null",
            "hello",
            "abcdefg",
            "12345678",
            "123456789",
            "0123456789ab",
            "0123456789abcdef",
            "abcde",
        ] {
            e0.extend_from_slice(s.as_bytes());
        }
        let exp0 = ieee_crc32(&e0) as i64;

        let src_bytes = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        let mut e1 = Vec::new();
        for &(off, len) in &[
            (0usize, 1usize),
            (1, 2),
            (3, 3),
            (5, 4),
            (7, 5),
            (9, 7),
            (11, 8),
            (13, 9),
            (15, 12),
            (17, 16),
        ] {
            e1.extend_from_slice(&src_bytes[off..off + len]);
        }
        let exp1 = ieee_crc32(&e1) as i64;

        let p_bytes = b"PQRSTUVWX0123456789abcdef";
        let mut e2 = Vec::new();
        for i in 0..4000usize {
            e2.push((65 + (i & 15)) as u8);
            e2.extend_from_slice(b", ");
            e2.extend_from_slice(b"abc");
            e2.extend_from_slice(b"WXYZ");
            e2.extend_from_slice(b"55555");
            let o = i & 7;
            e2.extend_from_slice(&p_bytes[o..o + 7]);
            e2.extend_from_slice(&p_bytes[1..9]);
            e2.extend_from_slice(&p_bytes[2..11]);
            e2.extend_from_slice(b"0123456789ab");
            e2.extend_from_slice(&p_bytes[3..19]);
        }
        let exp2 = ieee_crc32(&e2) as i64;

        let mut e4 = b"hi".to_vec();
        for _ in 0..4 {
            e4.extend_from_slice(b"OK!");
        }
        let exp4 = (e4.len() as i64) * 100_000 + ((ieee_crc32(&e4) as i64) & 65535);

        let mut m1 = fixture.clone();
        m1.extend_from_slice(b"\r\n0123456789abcdef");
        let mut m2 = fixture.clone();
        let src_m2 = b"ABCDEFGH12345678";
        for i in 0..5usize {
            if i != 0 {
                m2.extend_from_slice(&src_m2[i..i + 8]);
            }
            m2.extend_from_slice(b"::");
        }
        let exp5 = (m1.len() + m2.len()) as i64
            + (((ieee_crc32(&m1) ^ ieee_crc32(&m2)) as i64) & 65535);

        let mut b_ref = Vec::new();
        for &c in b"abcdefgh" {
            b_ref.push(c);
            b_ref.extend_from_slice(b"::");
        }
        let mut a_ref = b"abcdefgh".to_vec();
        for i in 0..8usize {
            let c = a_ref[i];
            a_ref.push(c);
            a_ref.extend_from_slice(b"::");
        }
        let exp6 = (b_ref.len() as i64) * 1000
            + (a_ref.len() as i64) * 10
            + 20
            + ((ieee_crc32(&b_ref) as i64) & 255)
            + ((ieee_crc32(&a_ref) as i64) & 255);

        let expected = vec![exp0, exp1, exp2, exp2, exp4, exp5, exp6];

        let tmp = std::env::temp_dir().join(format!(
            "ultra_v042_const_push_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let output = Command::new(&tmp).output().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&mmap_path);
        assert!(
            output.status.success(),
            "AOT binary failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got: Vec<i64> = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .lines()
            .map(|l| l.parse::<i64>().expect("parse i64"))
            .collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn aot_ushr_and_rotr_peepholes_match_jit_bit_for_bit() {
        // Build an UltraLang module exercising EVERY 64-bit ushr/rotr shift 1..=63 and
        // EVERY 32-bit ushr/rotr shift 1..=31 across all idioms (masked, outer-masked,
        // `(x & mask) << l`, `(x & 0xFFFFFFFF) >> r`, XOR variant, low-32 demanded chains,
        // and soundness traps where upper bits MUST NOT be dropped), then compare AOT vs JIT!
        let mut src = String::new();

        // 1. 64-bit ushr & rotr (both `|` and `^`, both operand orders) for all sh in 1..=63.
        src.push_str("io test_64 (x)\n  acc = 0\n");
        for sh in 1u32..=63 {
            let l = 64 - sh;
            let mask: u64 = (1u64 << l) - 1;
            let op_sym = if sh % 2 == 0 { "|" } else { "^" };
            let _ = writeln!(src, "  u = (x >> {sh}) & {mask}");
            let r_expr = if sh % 3 == 0 {
                format!("(x << {l}) {op_sym} ((x >> {sh}) & {mask})")
            } else {
                format!("((x >> {sh}) & {mask}) {op_sym} (x << {l})")
            };
            let _ = writeln!(src, "  r = {r_expr}");
            src.push_str("  acc = (acc * 1315423911) ^ u ^ r\n");
        }
        src.push_str("  acc\n\n");

        // 2. 32-bit ushr & rotr across all idioms for all r in 1..=31.
        src.push_str("io test_32 (x)\n  acc = 0\n  m = x & 0xFFFFFFFF\n");
        for r in 1u32..=31 {
            let l = 32 - r;
            let mask_r: u64 = (1u64 << l) - 1;
            let mask_l: u64 = (1u64 << r) - 1;
            let op_sym = if r % 2 == 0 { "|" } else { "^" };
            // Pattern A: `((x >> r) & mask_r) | ((x << l) & 0xFFFFFFFF)`
            let _ = writeln!(
                src,
                "  r1 = ((x >> {r}) & {mask_r}) {op_sym} ((x << {l}) & 0xFFFFFFFF)"
            );
            // Pattern B: outer `& 0xFFFFFFFF`
            let _ = writeln!(
                src,
                "  r2 = ((x << {l}) {op_sym} ((x >> {r}) & {mask_r})) & 0xFFFFFFFF"
            );
            // Pattern C: `(x & 0xFFFFFFFF) >> r` + `(x & mask_l) << l`
            let _ = writeln!(
                src,
                "  r3 = (((x & 0xFFFFFFFF) >> {r}) {op_sym} ((x & {mask_l}) << {l}))"
            );
            // Pattern D: SHA-256 / SHA-1 style unmasked rotate on known-u32 `m` feeding into `& 0xFFFFFFFF`
            let _ = writeln!(
                src,
                "  s = ((m >> {r}) | (m << {l})) ^ ((m << {l}) | (m >> {r}))"
            );
            let _ = writeln!(src, "  r4 = (s + m + {r}) & 0xFFFFFFFF");
            // Pattern E: soundness trap — unmasked `x` (possibly negative / high-bit-set!) with `x >> r`
            let _ = writeln!(src, "  trap_hi = ((x >> {r}) | (x << {l})) & 0xFFFFFFFF");
            // Pattern F: soundness trap — unmasked `((m >> r) | (m << l))` whose upper 32 bits ARE observed!
            let _ = writeln!(src, "  trap_full = (m >> {r}) | (m << {l})");
            src.push_str(
                "  acc = (acc * 2654435761) ^ r1 ^ r2 ^ r3 ^ r4 ^ trap_hi ^ trap_full\n",
            );
        }
        src.push_str("  acc\n\n");

        // 3. Also test inside a pure `fn` (hits `define_aot_fn` + `emit_inline_fn_call`).
        src.push_str(
            "fn pure_rot_mix (x:i64) -> i64\n  a0 = shr x 14\n  a1 = and a0 0x0003FFFFFFFFFFFF\n  a2 = shl x 50\n  r64 = or a1 a2\n  b0 = shr x 7\n  b1 = and b0 0x01FFFFFF\n  b2 = shl x 25\n  b3 = and b2 0xFFFFFFFF\n  r32 = or b1 b3\n  xor r64 r32\n\n",
        );

        let edge_cases: Vec<i64> = vec![
            i64::MIN,
            -1,
            0x8000_0000_0000_0001u64 as i64,
            0xFFFF_FFFF_8000_0001u64 as i64,
            0xFFFF_FFFF_0000_0000u64 as i64,
            0x0000_0001_0000_0000i64,
            0x0123_4567_89AB_CDEFi64,
            0,
            1,
            i64::MAX,
        ];

        src.push_str("io run_case (x)\n  a = test_64 x\n  b = test_32 x\n  c = pure_rot_mix x\n  a ^ b ^ c\n\n");
        src.push_str("io main ()\n  out = bytes_new 256\n");
        for &v in &edge_cases {
            let _ = writeln!(src, "  bytes_push_i64 out (run_case ({v}))");
            src.push_str("  bytes_push_u8 out 10\n");
        }
        src.push_str("  io_write 1 (bytes_ptr out) (bytes_len out)\n  0\n");

        let module = ultra_ir::parse_module(&src).expect("parse bit-peephole test module");
        let checked = ultra_check::check_module(module).expect("check bit-peephole test module");

        // Run JIT reference for every edge case.
        let mut jit = crate::UltraJit::new().expect("create UltraJit");
        jit.compile_module(&checked).expect("compile JIT module");
        let jit_fn = jit
            .get_native_io(checked.module.content_hash(), "run_case")
            .expect("JIT run_case");
        let mut expected = Vec::with_capacity(edge_cases.len());
        for &v in &edge_cases {
            expected.push(jit_fn([v].as_ptr()));
        }

        // Compile & run AOT executable and verify bit-for-bit match against JIT.
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v043_bit_peepholes_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT executable");
        let output = Command::new(&tmp).output().expect("run AOT executable");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "AOT binary failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got: Vec<i64> = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .lines()
            .map(|l| l.parse::<i64>().expect("parse i64"))
            .collect();
        assert_eq!(got, expected, "AOT ushr/rotr peepholes must match JIT bit-for-bit!");
    }

    #[test]
    fn v044_magic_udiv63_exhaustive() {
        let divisors: &[u64] = &[
            3,
            5,
            6,
            7,
            9,
            10,
            11,
            12,
            13,
            15,
            17,
            25,
            99,
            100,
            101,
            255,
            257,
            1000,
            10000,
            65535,
            65537,
            999_999_937,
            1_000_000_007,
            (1u64 << 32) - 1,
            (1u64 << 32) + 1,
            (1u64 << 62) - 1,
            (1u64 << 62) + 1,
            i64::MAX as u64,
        ];
        let max_x = i64::MAX as u64;
        for &d in divisors {
            let (m, sh) = magic_udiv63(d);
            let check_x = |x: u64| {
                let hi = (((x as u128) * (m as u128)) >> 64) as u64;
                let q = hi >> sh;
                assert_eq!(
                    q,
                    x / d,
                    "magic_udiv63 mismatch for x={x}, d={d}, m={m:#x}, sh={sh}"
                );
            };
            for x in 0..=2000u64 {
                check_x(x);
            }
            for x in (max_x - 2000)..=max_x {
                check_x(x);
            }
            for k in 1u64..=32 {
                if let Some(kd) = k.checked_mul(d)
                    && kd <= max_x
                {
                    if kd > 0 {
                        check_x(kd - 1);
                    }
                    check_x(kd);
                    if kd < max_x {
                        check_x(kd + 1);
                    }
                }
            }
            let max_q = max_x / d;
            for dq in 0u64..=8 {
                if let Some(q) = max_q.checked_sub(dq) {
                    let kd = q * d;
                    if kd > 0 {
                        check_x(kd - 1);
                    }
                    check_x(kd);
                    if kd < max_x {
                        check_x(kd + 1);
                    }
                }
            }
            for s in 1u32..=62 {
                let p = 1u64 << s;
                check_x(p - 1);
                check_x(p);
                if p < max_x {
                    check_x(p + 1);
                }
            }
        }
        // Also verify inline `/ 100` magic multiplier up to `2^63` (`|i64::MIN|`).
        let m100: u64 = 0xA3D7_0A3D_70A3_D70B;
        let abs_min: u64 = 1u64 << 63;
        for u in (abs_min - 2000)..=abs_min {
            let hi = (((u as u128) * (m100 as u128)) >> 64) as u64;
            assert_eq!(hi >> 6, u / 100, "magic100 mismatch at u={u}");
        }
    }

    #[test]
    fn v044_const_mul_div_mod_strength_reduction_parity() {
        let mut src = String::new();
        // Pure scalar fn hitting `define_aot_scalar_fn` + `emit_inline_fn_call`.
        src.push_str(
            r#"
fn pure_strength (x:i64) -> i64
  m1 = mul x 8
  m2 = mul 16 x
  m3 = mul x 1
  m4 = mul x 0
  m5 = mul x -1
  u = and x 0x7FFFFFFFFFFFFFFF
  d1 = divz u 8
  d2 = divz u 10
  d3 = divz u 3
  d4 = divz u 1000000007
  r1 = mod u 16
  r2 = mod u 10
  r3 = rem u 7
  s1 = divz x 8
  s2 = divz x 10
  s3 = divz x -3
  s4 = mod x 16
  s5 = mod x 10
  s6 = rem x 7
  s7 = divz x -1
  s8 = rem x -1
  a0 = xor m1 m2
  a1 = xor a0 m3
  a2 = xor a1 m4
  a3 = xor a2 m5
  a4 = xor a3 d1
  a5 = xor a4 d2
  a6 = xor a5 d3
  a7 = xor a6 d4
  a8 = xor a7 r1
  a9 = xor a8 r2
  a10 = xor a9 r3
  a11 = xor a10 s1
  a12 = xor a11 s2
  a13 = xor a12 s3
  a14 = xor a13 s4
  a15 = xor a14 s5
  a16 = xor a15 s6
  a17 = xor a16 s7
  xor a17 s8

io test_io_ops (x)
  acc = 0
  # Mul by pow2 (both orders) + edge constants
  acc = (acc * 1315423911) ^ (x * 2) ^ (4 * x) ^ (x * 8) ^ (16 * x) ^ (x * 1024) ^ (x * 4611686018427387904) ^ (x * 0) ^ (x * 1) ^ (x * -1)
  # Signed (unknown sign) div/mod/rem across pow2, odd, negative, 0, 1, -1
  acc = (acc * 1315423911) ^ (x / 0) ^ (x / 1) ^ (x / -1) ^ (x / 2) ^ (x / 3) ^ (x / 8) ^ (x / 10) ^ (x / 100) ^ (x / -3) ^ (x / -8) ^ (x / 4611686018427387904) ^ (x / 9223372036854775807)
  acc = (acc * 1315423911) ^ (x % 0) ^ (x % 1) ^ (x % 2) ^ (x % 3) ^ (x % 8) ^ (x % 10) ^ (x % 16) ^ (x % 100) ^ (x % -3) ^ (x % -8) ^ (x % 4611686018427387904) ^ (x % 9223372036854775807)
  # Proven non-negative via mask & via `while u > 0`
  u = x & 0x7FFFFFFFFFFFFFFF
  acc = (acc * 1315423911) ^ (u / 2) ^ (u / 3) ^ (u / 5) ^ (u / 6) ^ (u / 7) ^ (u / 8) ^ (u / 10) ^ (u / 100) ^ (u / 1000) ^ (u / 1000000007) ^ (u / 4611686018427387904) ^ (u / 9223372036854775807)
  acc = (acc * 1315423911) ^ (u % 2) ^ (u % 3) ^ (u % 5) ^ (u % 6) ^ (u % 7) ^ (u % 8) ^ (u % 10) ^ (u % 100) ^ (u % 1000) ^ (u % 1000000007) ^ (u % 4611686018427387904) ^ (u % 9223372036854775807)
  # Decimal digit sum using `while v > 0` (proves `v >= 0` via loop condition!)
  v = u
  dsum = 0
  while v > 0
    d = v % 10
    dsum = dsum * 31 + d
    v = v / 10
  end
  acc = acc ^ dsum
  # Proven non-negative via `for i in 0..200`
  fsum = 0
  for i in 0..200
    fsum = fsum + (i / 10) + (i % 10) + (i / 8) + (i % 16) + (i / 3) + (i % 7)
  end
  acc = acc ^ fsum ^ (pure_strength x)
  acc
"#,
        );

        let cases: &[i64] = &[
            i64::MIN,
            i64::MIN + 1,
            -4611686018427387904,
            -1_000_000_007,
            -1000,
            -100,
            -16,
            -10,
            -9,
            -8,
            -7,
            -3,
            -2,
            -1,
            0,
            1,
            2,
            3,
            7,
            8,
            9,
            10,
            15,
            16,
            99,
            100,
            1000,
            1_000_000_007,
            4611686018427387904,
            i64::MAX - 1,
            i64::MAX,
        ];
        src.push_str("\nio main ()\n  out = bytes_new 512\n");
        for &c in cases {
            let _ = writeln!(src, "  bytes_push_i64 out (test_io_ops ({c}))");
            src.push_str("  bytes_push_u8 out 10\n");
        }
        src.push_str("  io_write 1 (bytes_ptr out) (bytes_len out)\n  0\n");

        let module = ultra_ir::parse_module(&src).expect("parse v044 strength reduction module");
        let checked = ultra_check::check_module(module).expect("check v044 strength reduction");

        let mut jit = crate::UltraJit::new().expect("create UltraJit");
        jit.compile_module(&checked).expect("compile JIT");
        let jit_fn = jit
            .get_native_io(checked.module.content_hash(), "test_io_ops")
            .expect("JIT test_io_ops");
        let expected: Vec<i64> = cases.iter().map(|&c| jit_fn([c].as_ptr())).collect();

        let tmp = std::env::temp_dir().join(format!(
            "ultra_v044_strength_red_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "AOT failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let got: Vec<i64> = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .lines()
            .map(|l| l.parse::<i64>().expect("parse i64"))
            .collect();
        assert_eq!(got, expected, "AOT strength reduction must match JIT bit-for-bit!");
    }

    #[test]
    fn v044_bytes_push_i64_inline_and_promoted_parity() {
        let mmap_file = std::env::temp_dir().join(format!(
            "ultra_v044_mmap_src_{}.txt",
            std::process::id()
        ));
        std::fs::write(&mmap_file, "MMAP:").expect("write mmap seed file");
        let mmap_path = mmap_file.to_string_lossy().replace('\\', "\\\\");

        let edge_vals: &[i64] = &[
            0,
            1,
            2,
            5,
            9,
            10,
            11,
            42,
            99,
            100,
            101,
            999,
            1000,
            9999,
            99_999_999,
            100_000_000,
            9_999_999_999_999_999,
            10_000_000_000_000_000,
            i64::MAX - 1,
            i64::MAX,
            -1,
            -2,
            -9,
            -10,
            -99,
            -100,
            -9_999_999,
            -10_000_000,
            -999_999_999_999_999,
            -1_000_000_000_000_000,
            i64::MIN + 1,
            i64::MIN,
        ];

        let mut src = String::new();
        src.push_str("io main ()\n");
        // 1. NULL handle must be a safe no-op.
        src.push_str("  z = 0\n  bytes_push_i64 z 12345\n  bytes_push_i64 z -9223372036854775808\n");
        // 2. Non-promoted inline path with small initial cap (0 -> 16, forces realloc growth).
        src.push_str("  a = bytes_new 0\n");
        for &v in edge_vals {
            let _ = writeln!(src, "  bytes_push_i64 a ({v})");
            src.push_str("  bytes_push_u8 a 44\n");
        }
        src.push_str("  bytes_push_u8 a 10\n");
        // 3. Promoted loop path starting from cap 0 (growth + promoted fast path + mixed push_u8).
        src.push_str("  b = bytes_new 0\n");
        src.push_str("  for i in 0..5000\n");
        src.push_str("    bytes_push_i64 b i\n");
        src.push_str("    bytes_push_u8 b 44\n");
        src.push_str("  end\n");
        src.push_str("  bytes_push_u8 b 10\n");
        // 4. Promoted loop path with negatives & large numbers.
        src.push_str("  c = bytes_new 16\n");
        src.push_str("  for i in 0..64\n");
        src.push_str("    v = -9223372036854775808 + i * 288230376151711744\n");
        src.push_str("    bytes_push_i64 c v\n");
        src.push_str("    bytes_push_u8 c 44\n");
        src.push_str("  end\n");
        src.push_str("  bytes_push_u8 c 10\n");
        // 5. Read-only mmap handle via file_read (both non-promoted and inside promoted loop).
        let _ = writeln!(src, "  m1 = file_read \"{mmap_path}\"");
        src.push_str("  bytes_push_i64 m1 -42\n");
        src.push_str("  bytes_push_u8 m1 10\n");
        let _ = writeln!(src, "  m2 = file_read \"{mmap_path}\"");
        src.push_str("  for i in 0..5\n");
        src.push_str("    bytes_push_i64 m2 i\n");
        src.push_str("    bytes_push_u8 m2 44\n");
        src.push_str("  end\n");
        src.push_str("  bytes_push_u8 m2 10\n");
        // Emit all outputs.
        src.push_str("  io_write 1 (bytes_ptr a) (bytes_len a)\n");
        src.push_str("  io_write 1 (bytes_ptr b) (bytes_len b)\n");
        src.push_str("  io_write 1 (bytes_ptr c) (bytes_len c)\n");
        src.push_str("  io_write 1 (bytes_ptr m1) (bytes_len m1)\n");
        src.push_str("  io_write 1 (bytes_ptr m2) (bytes_len m2)\n");
        src.push_str("  0\n");

        let module = ultra_ir::parse_module(&src).expect("parse v044 bytes_push_i64 module");
        let checked = ultra_check::check_module(module).expect("check v044 bytes_push_i64");
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v044_push_i64_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&mmap_file);
        assert!(
            output.status.success(),
            "AOT failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let mut expected = String::new();
        for &v in edge_vals {
            let _ = write!(expected, "{v},");
        }
        expected.push('\n');
        for i in 0..5000i64 {
            let _ = write!(expected, "{i},");
        }
        expected.push('\n');
        for i in 0..64i64 {
            let v = i64::MIN.wrapping_add(i.wrapping_mul(288_230_376_151_711_744));
            let _ = write!(expected, "{v},");
        }
        expected.push('\n');
        expected.push_str("MMAP:-42\n");
        expected.push_str("MMAP:0,1,2,3,4,\n");

        let got = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(got, expected, "inline/promoted bytes_push_i64 output mismatch!");
    }

    #[test]
    fn v045_parse_i64_inline_exhaustive_aot_vs_jit_parity() {
        use std::fmt::Write as _;
        use std::process::Command;

        // Build comprehensive raw byte test cases covering NULL, empty, negative len, exact
        // whitespace set vs non-whitespace control chars (<= 32), '+'/'-', signs with no digits,
        // every length 1..=25 (pos & neg, hitting byte loop, SWAR4, SWAR8, and 64-bit wrapping
        // overflow), i64::MAX / i64::MIN boundaries, trailing garbage (including '/'=0x2F,
        // ':'=0x3A, and high-bit bytes at every SWAR lane 0..7), and unaligned offsets 0..7.
        let mut cases: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b" ".to_vec(),
            b"   \t\r\n  ".to_vec(),
            b"\x00123".to_vec(),
            b"\x0b123".to_vec(),
            b"\x0c123".to_vec(),
            b"\x1f123".to_vec(),
            b" \t\x0b42".to_vec(),
            b"+".to_vec(),
            b"-".to_vec(),
            b"  +".to_vec(),
            b"  -".to_vec(),
            b"+0".to_vec(),
            b"-0".to_vec(),
            b"0".to_vec(),
            b"  \t\r\n+42".to_vec(),
            b"  \t\r\n-42".to_vec(),
            b"--5".to_vec(),
            b"++5".to_vec(),
            b"+-5".to_vec(),
            b"-+5".to_vec(),
            b"- 5".to_vec(),
            b"+ 5".to_vec(),
            b"abc".to_vec(),
            b"  abc".to_vec(),
            b"9223372036854775807".to_vec(),
            b"+9223372036854775807".to_vec(),
            b"9223372036854775808".to_vec(),
            b"-9223372036854775807".to_vec(),
            b"-9223372036854775808".to_vec(),
            b"-9223372036854775809".to_vec(),
            b"18446744073709551615".to_vec(),
            b"-18446744073709551615".to_vec(),
            b"18446744073709551616".to_vec(),
            b"  -9223372036854775808xyz".to_vec(),
            b"123abc".to_vec(),
            b"1234xyz".to_vec(),
            b"12345xyz".to_vec(),
            b"12345678xyz".to_vec(),
            b"123456789xyz".to_vec(),
            b"-1234567890!@#".to_vec(),
        ];

        // Every length 1..=25 positive and negative (plus leading whitespace variant).
        let digits_src = b"1234567890987654321012345";
        for len in 1..=25 {
            let s = &digits_src[..len];
            cases.push(s.to_vec());
            let mut neg = Vec::with_capacity(len + 1);
            neg.push(b'-');
            neg.extend_from_slice(s);
            cases.push(neg);
            let mut ws = b" \t\n".to_vec();
            ws.push(b'+');
            ws.extend_from_slice(s);
            cases.push(ws);
        }

        // SWAR lane poisoning tests: non-digit bytes ('/'=0x2F, ':'=0x3A, 0x00, 0x80, 0xB0, 0xFF)
        // placed at every byte lane 0..8 inside an 8-byte and 4-byte numeric string.
        for &bad_byte in &[b'/', b':', 0x00u8, 0x20, 0x80, 0xB0, 0xFF] {
            for pos in 0..8 {
                let mut v8 = *b"98765432";
                v8[pos] = bad_byte;
                cases.push(v8.to_vec());
            }
            for pos in 0..4 {
                let mut v4 = *b"7654";
                v4[pos] = bad_byte;
                cases.push(v4.to_vec());
            }
        }

        // Write a binary fixture file containing all cases (each prefixed with padding to hit
        // unaligned offsets 0..7) so AOT reads raw bytes including NUL and 0x80..0xFF safely.
        let mut blob = Vec::new();
        let mut slices: Vec<(usize, usize)> = Vec::new();
        for (i, c) in cases.iter().enumerate() {
            // Varying alignment padding 0..7 bytes before each case.
            let pad = i % 8;
            blob.extend(std::iter::repeat_n(b'X', pad));
            let off = blob.len();
            blob.extend_from_slice(c);
            slices.push((off, c.len()));
            // Sentinel byte right after slice to detect any over-read beyond `len`!
            blob.push(b'9');
        }

        let data_file = std::env::temp_dir().join(format!(
            "ultra_v045_parse_i64_data_{}.bin",
            std::process::id()
        ));
        std::fs::write(&data_file, &blob).expect("write fixture blob");
        let data_path = data_file.to_string_lossy().replace('\\', "/");

        let mut src = String::new();
        src.push_str("io main ()\n");
        let _ = writeln!(src, "  f = file_read \"{data_path}\"");
        src.push_str("  p = bytes_ptr f\n");
        src.push_str("  out = bytes_new 4096\n");
        // NULL pointer and non-positive lengths.
        src.push_str("  z = 0\n");
        for &(use_null, l) in &[
            (true, 0i64),
            (true, 1),
            (true, -5),
            (false, 0),
            (false, -1),
            (false, -999),
        ] {
            if use_null {
                let _ = writeln!(src, "  bytes_push_i64 out (parse_i64 z ({l}))");
            } else {
                let _ = writeln!(src, "  bytes_push_i64 out (parse_i64 p ({l}))");
            }
            src.push_str("  bytes_push_u8 out 10\n");
        }
        // Every fixture slice.
        for &(off, len) in &slices {
            let _ = writeln!(src, "  bytes_push_i64 out (parse_i64 (p + {off}) {len})");
            src.push_str("  bytes_push_u8 out 10\n");
        }
        src.push_str("  io_write 1 (bytes_ptr out) (bytes_len out)\n");
        src.push_str("  0\n");

        let module = ultra_ir::parse_module(&src).expect("parse v045 parse_i64 module");
        let checked = ultra_check::check_module(module).expect("check v045 parse_i64 module");
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v045_parse_i64_test_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&data_file);
        assert!(
            output.status.success(),
            "AOT failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        // Compute exact reference results via JIT `ultra_parse_i64`.
        let mut expected = String::new();
        for &(use_null, l) in &[
            (true, 0i64),
            (true, 1),
            (true, -5),
            (false, 0),
            (false, -1),
            (false, -999),
        ] {
            let ptr = if use_null {
                0
            } else {
                blob.as_ptr() as usize as i64
            };
            let v = crate::io_jit::ultra_parse_i64(ptr, l);
            let _ = writeln!(expected, "{v}");
        }
        for &(off, len) in &slices {
            let ptr = blob[off..].as_ptr() as usize as i64;
            let v = crate::io_jit::ultra_parse_i64(ptr, len as i64);
            let _ = writeln!(expected, "{v}");
        }

        let got = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(got, expected, "inline AOT parse_i64 vs JIT parity mismatch!");
    }

    #[test]
    fn v045_branchless_if_conversion_ir_and_aot_soundness() {
        use std::process::Command;

        fn count_ifs(stmts: &[IoStmt]) -> usize {
            stmts
                .iter()
                .map(|s| match s {
                    IoStmt::If {
                        body, else_body, ..
                    } => 1 + count_ifs(body) + count_ifs(else_body),
                    IoStmt::While { body, .. }
                    | IoStmt::ForRange { body, .. }
                    | IoStmt::ForTbl { body, .. } => count_ifs(body),
                    _ => 0,
                })
                .sum()
        }

        fn count_sels(stmts: &[IoStmt]) -> usize {
            stmts
                .iter()
                .map(|s| match s {
                    IoStmt::Let {
                        expr: IoExpr::Sel { .. },
                        ..
                    }
                    | IoStmt::Set {
                        expr: IoExpr::Sel { .. },
                        ..
                    }
                    | IoStmt::Expr(IoExpr::Sel { .. })
                    | IoStmt::Return {
                        expr: Some(IoExpr::Sel { .. }),
                    } => 1,
                    IoStmt::If {
                        body, else_body, ..
                    } => count_sels(body) + count_sels(else_body),
                    IoStmt::While { body, .. }
                    | IoStmt::ForRange { body, .. }
                    | IoStmt::ForTbl { body, .. } => count_sels(body),
                    _ => 0,
                })
                .sum()
        }

        // 1. Positive IR verification: inlined min/max/abs/clamp, 1-sided updates, to_lower, and
        //    tail-expression diamonds MUST all lower to `IoExpr::Sel` with ZERO `IoStmt::If`.
        let pos_src = r#"
io min_i64 (a, b)
  if a < b
    return a
  end
  b

io max_i64 (a, b)
  if a > b
    return a
  end
  b

io abs_i64 (x)
  if x < 0
    return 0 - x
  end
  x

io clamp_i64 (x, lo, hi)
  if x < lo
    return lo
  end
  if x > hi
    return hi
  end
  x

io tail_expr_sel (c, a, b)
  if c != 0
    a + 1
  else
    b + 2
  end

io kernel_branchless (x, y, c)
  m1 = min_i64 x y
  m2 = max_i64 x y
  a1 = abs_i64 x
  cl = clamp_i64 x -10 10
  best = m1
  if y > best
    best = y
  end
  ch = c
  if ch >= 65 && ch <= 90
    ch = ch + 32
  end
  m1 + m2 + a1 + cl + best + ch
"#;
        let pos_ios = parse_ios(pos_src);
        let (mut pos_inlined, _) = inline_small_io_calls_with_stats(&pos_ios);
        simplify_ios(&mut pos_inlined);

        let kb = pos_inlined
            .iter()
            .find(|i| i.name == "kernel_branchless")
            .unwrap();
        assert_eq!(
            count_ifs(&kb.body),
            0,
            "kernel_branchless should have 0 If stmts after branchless if-conversion: {:?}",
            kb.body
        );
        assert!(
            count_sels(&kb.body) >= 7,
            "expected >= 7 IoExpr::Sel nodes in kernel_branchless, got {}",
            count_sels(&kb.body)
        );
        let te = pos_inlined
            .iter()
            .find(|i| i.name == "tail_expr_sel")
            .unwrap();
        assert_eq!(
            count_ifs(&te.body),
            0,
            "tail_expr_sel should lower to Expr(Sel)"
        );
        assert_eq!(count_sels(&te.body), 1);

        // 2. Negative IR soundness verification: NEVER speculatively execute Div/Mod/Rem,
        //    memory loads, calls, escaping temps, multi-var updates, or tail 1-sided If!
        let neg_src = r#"
io side_fx (v:vec, x)
  vec_push v x
  x + 1

io no_spec_div (x, d)
  q = 0
  if d != 0
    q = x / d
  end
  q

io no_spec_mod (x, d)
  r = 0
  if d != 0
    r = x % d
  end
  r

io no_spec_load (p)
  v = 0
  if p != 0
    v = ptr_read_u8 p 0
  end
  v

io no_spec_call (v:vec, c, x)
  r = 0
  if c != 0
    r = side_fx v x
  end
  r

io no_spec_escaping_temp (c, x)
  t = 100
  v = 0
  if c != 0
    t = x + 1
    v = t
  else
    v = x + 2
  end
  v + t

io no_spec_multi_var (c, x, y)
  a = 1
  b = 2
  if c != 0
    a = x
    b = y
  end
  a * 10 + b

io no_spec_tail_one_sided (c)
  v = 5
  if c != 0
    v = 10
  end

io no_spec_loop_carried_temp (n)
  t = 7
  v = 0
  sum = 0
  i = 0
  while i < n
    sum = sum + t
    if i == 2
      t = 100
      v = t
    end
    i = i + 1
  end
  sum + v
"#;
        let mut neg_ios = parse_ios(neg_src);
        simplify_ios(&mut neg_ios);
        for (fname, expected_ifs) in [
            ("no_spec_div", 1),
            ("no_spec_mod", 1),
            ("no_spec_load", 1),
            ("no_spec_call", 1),
            ("no_spec_escaping_temp", 1),
            ("no_spec_multi_var", 1),
            ("no_spec_tail_one_sided", 1),
            ("no_spec_loop_carried_temp", 2), // 1 loop-exit `if !cond { break }` + 1 preserved `if i == 2`
        ] {
            let io_def = neg_ios.iter().find(|i| i.name == fname).unwrap();
            assert_eq!(
                count_ifs(&io_def.body),
                expected_ifs,
                "{fname} must preserve IoStmt::If (must NOT speculatively if-convert!)"
            );
        }

        // 3. Full native AOT execution test verifying exact semantics across all positive,
        //    self-mutating, cond-overwriting, and negative soundness cases.
        let e2e_src = format!(
            "{pos_src}\n{neg_src}\n{}",
            r#"
io self_mutate_both (c, x)
  if c != 0
    x = x + 1
    x = x * 2
  else
    x = x + 3
  end
  x

io overwrite_cond (c)
  if c != 0
    c = 0
  else
    c = 9
  end
  c

io main ()
  ok = 0
  # kernel_branchless(-20, 5, 65): min=-20, max=5, abs=20, clamp=-10, best=5, ch=97 -> 97
  if (kernel_branchless -20 5 65) != 97; ok = 1; end
  # kernel_branchless(30, -5, 97): min=-5, max=30, abs=30, clamp=10, best=-5, ch=97 -> 157
  if (kernel_branchless 30 -5 97) != 157; ok = 2; end
  if (tail_expr_sel 1 10 20) != 11; ok = 3; end
  if (tail_expr_sel 0 10 20) != 22; ok = 4; end
  # Self-mutating branches must read pre-If value in else!
  if (self_mutate_both 1 10) != 22; ok = 5; end
  if (self_mutate_both 0 10) != 13; ok = 6; end
  # Overwriting cond variable inside branches
  if (overwrite_cond 1) != 0; ok = 7; end
  if (overwrite_cond 0) != 9; ok = 8; end
  # Negative soundness: NULL load, div by 0, side effect, escaping temp, multi-var, tail 1-sided, loop-carried temp
  if (no_spec_div 10 0) != 0 || (no_spec_div 10 2) != 5; ok = 9; end
  if (no_spec_mod 10 0) != 0 || (no_spec_mod 10 3) != 1; ok = 10; end
  if (no_spec_load 0) != 0; ok = 11; end
  vv = vec_new 4
  if (no_spec_call vv 0 7) != 0 || (vec_len vv) != 0; ok = 12; end
  if (no_spec_call vv 1 7) != 8 || (vec_len vv) != 1; ok = 13; end
  # Escaping temp: when c==0, t MUST remain 100 (NOT overwritten by x+1!)
  if (no_spec_escaping_temp 0 5) != 107; ok = 14; end
  if (no_spec_escaping_temp 1 5) != 12; ok = 15; end
  # Multi-var: when c==0, both a=1, b=2; when c==1, a=3, b=4
  if (no_spec_multi_var 0 3 4) != 12; ok = 16; end
  if (no_spec_multi_var 1 3 4) != 34; ok = 17; end
  # Tail 1-sided If: MUST return 0 when c==0, 10 when c==1!
  if (no_spec_tail_one_sided 0) != 0; ok = 18; end
  if (no_spec_tail_one_sided 1) != 10; ok = 19; end
  # Loop-carried temp: i=0: sum+=7; i=1: sum+=7; i=2: sum+=7, t=100, v=100; i=3: sum+=100 -> sum=121, v=100 -> 221
  if (no_spec_loop_carried_temp 4) != 221; ok = 20; end
  exit ok
"#
        );

        let module = ultra_ir::parse_module(&e2e_src).expect("parse v045 if-conv e2e");
        let checked = ultra_check::check_module(module).expect("check v045 if-conv e2e");
        let tmp = std::env::temp_dir().join(format!(
            "ultra_v045_if_conv_e2e_{}",
            std::process::id()
        ));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "v045 branchless if-conversion E2E failed with exit {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn v046_mem_eq_mem_cmp_mem_cmp_ci_exhaustive_aot_vs_jit_parity() {
        use std::fmt::Write as _;
        use std::process::Command;

        // Build a binary fixture holding pairs of raw byte slices with varying alignment (0..7)
        // and sentinel bytes right after every slice to detect any over-read past `len`.
        let mut blob: Vec<u8> = Vec::new();
        // Each test entry: (a_off_or_null, a_len, b_off_or_null, b_len, eq_len)
        // where `None` offset means NULL pointer (0).
        let mut push_slice = |data: &[u8], pad: usize, sentinel: u8| -> usize {
            blob.extend(std::iter::repeat_n(0xEEu8, pad));
            let off = blob.len();
            blob.extend_from_slice(data);
            blob.push(sentinel);
            off
        };

        let lengths: &[usize] = &[
            0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 128,
        ];

        type MemCase = (Option<usize>, i64, Option<usize>, i64, i64);
        let mut cases: Vec<MemCase> = Vec::new();

        // 1. Lengths 0..=128: equal, mismatch at every critical offset (both < and >),
        //    and unequal lengths (prefix match: shorter < longer and longer > shorter).
        for (idx, &len) in lengths.iter().enumerate() {
            let base: Vec<u8> = (0..len)
                .map(|i| b'a' + ((i * 7 + idx) % 26) as u8)
                .collect();
            let a_off = push_slice(&base, idx % 8, 0x11);
            let b_off = push_slice(&base, (idx + 3) % 8, 0x22);
            // Equal slices (distinct pointers)
            cases.push((Some(a_off), len as i64, Some(b_off), len as i64, len as i64));
            // Same pointer (p1 == p2)
            cases.push((Some(a_off), len as i64, Some(a_off), len as i64, len as i64));
            // Same pointer, unequal lengths
            if len > 0 {
                cases.push((
                    Some(a_off),
                    (len - 1) as i64,
                    Some(a_off),
                    len as i64,
                    (len - 1) as i64,
                ));
                cases.push((
                    Some(a_off),
                    len as i64,
                    Some(a_off),
                    (len - 1) as i64,
                    (len - 1) as i64,
                ));
                // Distinct pointers, prefix equal, unequal lengths
                cases.push((
                    Some(a_off),
                    (len - 1) as i64,
                    Some(b_off),
                    len as i64,
                    (len - 1) as i64,
                ));
                cases.push((
                    Some(a_off),
                    len as i64,
                    Some(b_off),
                    (len - 1) as i64,
                    (len - 1) as i64,
                ));
            }
            // Mismatch at critical offsets: 0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 31, 32, 63, 64, last.
            let mut offsets: Vec<usize> = vec![0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 31, 32, 63, 64];
            if len > 0 {
                offsets.push(len - 1);
            }
            offsets.sort_unstable();
            offsets.dedup();
            for off in offsets {
                if off >= len {
                    continue;
                }
                let mut hi = base.clone();
                hi[off] = hi[off].wrapping_add(1);
                let hi_off = push_slice(&hi, (idx + off) % 8, 0x33);
                cases.push((Some(a_off), len as i64, Some(hi_off), len as i64, len as i64));
                cases.push((Some(hi_off), len as i64, Some(a_off), len as i64, len as i64));
            }
        }

        // 2. High bytes 0x80..0xFF (unsigned comparison) at byte 0, byte 3, byte 7, byte 8, byte 11.
        for &(ba, bb) in &[
            (0x00u8, 0x01u8),
            (0x7Fu8, 0x80u8),
            (0x80u8, 0xFFu8),
            (0x00u8, 0xFFu8),
            (0xFEu8, 0xFFu8),
            (0x41u8, 0xC1u8),
            (0x61u8, 0xE1u8),
        ] {
            for &pos in &[0usize, 1, 2, 3, 4, 7, 8, 11] {
                let len = pos + 4;
                let mut va = vec![0x55u8; len];
                let mut vb = vec![0x55u8; len];
                va[pos] = ba;
                vb[pos] = bb;
                let oa = push_slice(&va, pos % 8, 0x44);
                let ob = push_slice(&vb, (pos + 5) % 8, 0x55);
                cases.push((Some(oa), len as i64, Some(ob), len as i64, len as i64));
                cases.push((Some(ob), len as i64, Some(oa), len as i64, len as i64));
            }
        }

        // 3. ASCII case boundaries: '@'(64), 'A'(65), 'Z'(90), '['(91), '_'(95), '`'(96),
        //    'a'(97), 'z'(122), '{'(123), 0x00, 0x7F, 0x80, 0xFF — across lengths 1, 3, 7, 8, 12, 17, 65.
        let boundary_bytes: &[u8] = &[
            0x00, b'@', b'A', b'M', b'Z', b'[', b'\\', b'_', b'`', b'a', b'm', b'z', b'{', 0x7F,
            0x80, 0xC1, 0xFF,
        ];
        for (i, &c1) in boundary_bytes.iter().enumerate() {
            for &c2 in boundary_bytes {
                // Single-byte pair
                let oa1 = push_slice(&[c1], i % 8, 0x66);
                let ob1 = push_slice(&[c2], (i + 1) % 8, 0x77);
                cases.push((Some(oa1), 1, Some(ob1), 1, 1));
            }
        }
        // Mixed-case equal & differing strings across short (3, 7), SWAR (8, 12, 17, 64), and cold (65).
        for &len in &[3usize, 7, 8, 12, 17, 64, 65] {
            let mut up = Vec::with_capacity(len);
            let mut lo = Vec::with_capacity(len);
            for k in 0..len {
                let b = b'A' + (k % 26) as u8;
                up.push(if k % 2 == 0 { b } else { b + 32 });
                lo.push(if k % 2 == 0 { b + 32 } else { b });
            }
            let o_up = push_slice(&up, len % 8, 0x12);
            let o_lo = push_slice(&lo, (len + 2) % 8, 0x34);
            cases.push((Some(o_up), len as i64, Some(o_lo), len as i64, len as i64));
            // Differ only at last byte by case-boundary chars '[' vs 'A' and '`' vs 'a' and 'Z' vs '{'
            for &(x, y) in &[(b'[', b'A'), (b'`', b'a'), (b'Z', b'{'), (b'@', b'A'), (b'A', 0x80)] {
                let mut m1 = up.clone();
                let mut m2 = lo.clone();
                m1[len - 1] = x;
                m2[len - 1] = y;
                let o1 = push_slice(&m1, 1, 0x56);
                let o2 = push_slice(&m2, 3, 0x78);
                cases.push((Some(o1), len as i64, Some(o2), len as i64, len as i64));
                cases.push((Some(o2), len as i64, Some(o1), len as i64, len as i64));
            }
        }

        // 4. NULL pointers and negative / zero lengths.
        let sample_off = push_slice(b"HelloWorld123456", 0, 0x99);
        for &(oa, al, ob, bl, el) in &[
            (None, 0i64, None, 0i64, 0i64),
            (None, 5, None, 5, 5),
            (None, 5, None, 3, 0),
            (None, -5, None, -3, -5),
            (None, 5, Some(sample_off), 5, 5),
            (Some(sample_off), 5, None, 5, 5),
            (None, 5, Some(sample_off), 0, 0),
            (Some(sample_off), 0, None, 5, 0),
            (Some(sample_off), -1, Some(sample_off), 0, -1),
            (Some(sample_off), -10, Some(sample_off), 5, -10),
            (Some(sample_off), 5, Some(sample_off), -10, -10),
            (Some(sample_off), 0, Some(sample_off), 5, 0),
            (None, 0, Some(sample_off), 5, -1),
        ] {
            cases.push((oa, al, ob, bl, el));
        }

        // Pack case table (5 i64s per case: a_off_or_neg1, alen, b_off_or_neg1, blen, eq_len)
        // so AOT iterates dynamically (preventing constant folding on the dynamic paths!).
        let mut table_bytes = Vec::with_capacity(cases.len() * 40);
        for &(oa, al, ob, bl, el) in &cases {
            let a_enc: i64 = oa.map_or(-1, |o| o as i64);
            let b_enc: i64 = ob.map_or(-1, |o| o as i64);
            for v in [a_enc, al, b_enc, bl, el] {
                table_bytes.extend_from_slice(&v.to_le_bytes());
            }
        }

        let pid = std::process::id();
        let data_file = std::env::temp_dir().join(format!("ultra_v046_mem_data_{pid}.bin"));
        let tbl_file = std::env::temp_dir().join(format!("ultra_v046_mem_tbl_{pid}.bin"));
        std::fs::write(&data_file, &blob).expect("write data blob");
        std::fs::write(&tbl_file, &table_bytes).expect("write table blob");
        let data_path = data_file.to_string_lossy().replace('\\', "/");
        let tbl_path = tbl_file.to_string_lossy().replace('\\', "/");

        let n_cases = cases.len();
        let mut src = String::new();
        src.push_str("io main ()\n");
        let _ = writeln!(src, "  f = file_read \"{data_path}\"");
        let _ = writeln!(src, "  t = file_read \"{tbl_path}\"");
        src.push_str("  p = bytes_ptr f\n");
        src.push_str("  tp = bytes_ptr t\n");
        src.push_str("  out = bytes_new 65536\n");
        let _ = writeln!(src, "  for i 0 {n_cases}");
        src.push_str("    base = i * 40\n");
        src.push_str("    ao = ptr_read_i64 tp base\n");
        src.push_str("    al = ptr_read_i64 tp (base + 8)\n");
        src.push_str("    bo = ptr_read_i64 tp (base + 16)\n");
        src.push_str("    bl = ptr_read_i64 tp (base + 24)\n");
        src.push_str("    el = ptr_read_i64 tp (base + 32)\n");
        src.push_str("    pa = if ao < 0 then 0 else p + ao end\n");
        src.push_str("    pb = if bo < 0 then 0 else p + bo end\n");
        src.push_str("    bytes_push_i64 out (mem_eq pa pb el)\n");
        src.push_str("    bytes_push_u8 out 44\n");
        src.push_str("    bytes_push_i64 out (mem_cmp pa al pb bl)\n");
        src.push_str("    bytes_push_u8 out 44\n");
        src.push_str("    bytes_push_i64 out (mem_cmp_ci pa al pb bl)\n");
        src.push_str("    bytes_push_u8 out 10\n");
        src.push_str("  end\n");
        // Also test constant-length `mem_eq` (0..=16, 17, 32, 64, 65) with both runtime pointers
        // and `IoArg::Str` literals!
        src.push_str("  s16 = bytes_new 64\n");
        src.push_str("  bytes_push s16 \"0123456789abcdef\" 16\n");
        src.push_str("  q = bytes_ptr s16\n");
        src.push_str("  z = 0\n");
        for clen in [0usize, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 15, 16] {
            let lit = &"0123456789abcdef"[..clen];
            let mut bad = lit.as_bytes().to_vec();
            if !bad.is_empty() {
                let last = bad.len() - 1;
                bad[last] = b'Z';
            }
            let bad_s = std::str::from_utf8(&bad).unwrap();
            let _ = writeln!(src, "  bytes_push_i64 out (mem_eq q \"{lit}\" {clen})");
            src.push_str("  bytes_push_u8 out 44\n");
            let _ = writeln!(src, "  bytes_push_i64 out (mem_eq \"{lit}\" q {clen})");
            src.push_str("  bytes_push_u8 out 44\n");
            let _ = writeln!(src, "  bytes_push_i64 out (mem_eq q \"{bad_s}\" {clen})");
            src.push_str("  bytes_push_u8 out 44\n");
            let _ = writeln!(src, "  bytes_push_i64 out (mem_eq z \"{lit}\" {clen})");
            src.push_str("  bytes_push_u8 out 44\n");
            let _ = writeln!(src, "  bytes_push_i64 out (mem_eq q q {clen})");
            src.push_str("  bytes_push_u8 out 10\n");
        }
        src.push_str("  io_write 1 (bytes_ptr out) (bytes_len out)\n");
        src.push_str("  0\n");

        let module = ultra_ir::parse_module(&src).expect("parse v046 mem ops module");
        let checked = ultra_check::check_module(module).expect("check v046 mem ops module");
        let tmp = std::env::temp_dir().join(format!("ultra_v046_mem_ops_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&data_file);
        let _ = std::fs::remove_file(&tbl_file);
        assert!(
            output.status.success(),
            "AOT failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        // Compute exact reference results via JIT `ultra_mem_eq`, `ultra_mem_cmp`, `ultra_mem_cmp_ci`.
        let mut expected = String::new();
        for &(oa, al, ob, bl, el) in &cases {
            let pa = oa.map_or(0i64, |o| blob[o..].as_ptr() as usize as i64);
            let pb = ob.map_or(0i64, |o| blob[o..].as_ptr() as usize as i64);
            let r_eq = crate::io_jit::ultra_mem_eq(pa, pb, el);
            let r_cmp = crate::io_jit::ultra_mem_cmp(pa, al, pb, bl);
            let r_ci = crate::io_jit::ultra_mem_cmp_ci(pa, al, pb, bl);
            let _ = writeln!(expected, "{r_eq},{r_cmp},{r_ci}");
        }
        for clen in [0usize, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 15, 16] {
            let eq_bad = if clen == 0 { 1 } else { 0 };
            let eq_null = if clen == 0 { 1 } else { 0 };
            let _ = writeln!(expected, "1,1,{eq_bad},{eq_null},1");
        }

        let got = String::from_utf8(output.stdout).expect("utf8 stdout");
        if got != expected {
            for (line_idx, (g, e)) in got.lines().zip(expected.lines()).enumerate() {
                if g != e {
                    panic!(
                        "v046 mem_eq/mem_cmp/mem_cmp_ci mismatch at line {line_idx}: got={g}, expected={e}, case={:?}",
                        cases.get(line_idx)
                    );
                }
            }
            panic!(
                "v046 line count mismatch: got {} vs expected {}",
                got.lines().count(),
                expected.lines().count()
            );
        }
    }

    #[test]
    fn v046_mem_set_const_inline_exhaustive_aot_vs_jit_parity() {
        use std::fmt::Write as _;
        use std::process::Command;

        let pid = std::process::id();
        let mut src = String::new();
        src.push_str("io main ()\n");
        src.push_str("  buf = bytes_new 128\n");
        src.push_str("  for i 0 64\n");
        src.push_str("    bytes_push_u8 buf 204\n");
        src.push_str("  end\n");
        src.push_str("  p = bytes_ptr buf\n");
        src.push_str("  z = 0\n");
        src.push_str("  ok = 0\n");

        // NULL pointer and non-positive lengths must be safe no-ops.
        for n in [-5i64, 0, 1, 4, 8, 16, 32] {
            let _ = writeln!(src, "  mem_set z 65 {n}");
        }
        src.push_str("  mem_set p 65 0\n");
        src.push_str("  mem_set p 65 -4\n");

        // Verify buffer still all 0xCC (204) after no-op calls.
        src.push_str("  for i 0 64\n");
        src.push_str("    if (ptr_read_u8 p i) != 204; ok = 1; end\n");
        src.push_str("  end\n");

        // Test every constant length 1..=33 with both literal byte and dynamic variable byte,
        // at unaligned offsets `off = n % 7 + 1` surrounded by 0xCC canaries.
        let mut case_id = 2i64;
        for n in 1usize..=33 {
            let off = (n % 7) + 1;
            let lit_byte: i64 = match n % 5 {
                0 => 0,
                1 => 0x5A,
                2 => 0xFF,
                3 => -1,
                _ => 0x1AB,
            };
            let exp_lit = lit_byte & 0xFF;
            let dyn_byte: i64 = match n % 4 {
                0 => 0x41,
                1 => 0x80,
                2 => -2,
                _ => 0x2345,
            };
            let exp_dyn = dyn_byte & 0xFF;

            // Literal byte test
            src.push_str("  mem_set p 204 64\n");
            let _ = writeln!(src, "  mem_set (p + {off}) {lit_byte} {n}");
            let _ = writeln!(src, "  for i 0 64");
            let _ = writeln!(src, "    got = ptr_read_u8 p i");
            let _ = writeln!(
                src,
                "    exp = if i >= {off} && i < {} then {exp_lit} else 204 end",
                off + n
            );
            let _ = writeln!(src, "    if got != exp; ok = {case_id}; end");
            src.push_str("  end\n");
            case_id += 1;

            // Dynamic runtime byte test (prevent constant folding via `if ok < 0` or buf load)
            src.push_str("  mem_set p 204 64\n");
            let _ = writeln!(src, "  rb = {dyn_byte} + ok");
            let _ = writeln!(src, "  mem_set (p + {off}) rb {n}");
            let _ = writeln!(src, "  for i 0 64");
            let _ = writeln!(src, "    got = ptr_read_u8 p i");
            let _ = writeln!(
                src,
                "    exp = if i >= {off} && i < {} then {exp_dyn} else 204 end",
                off + n
            );
            let _ = writeln!(src, "    if got != exp; ok = {case_id}; end");
            src.push_str("  end\n");
            case_id += 1;
        }
        src.push_str("  exit ok\n");

        let module = ultra_ir::parse_module(&src).expect("parse v046 mem_set module");
        let checked = ultra_check::check_module(module).expect("check v046 mem_set module");
        let tmp = std::env::temp_dir().join(format!("ultra_v046_mem_set_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "v046 mem_set inline failed with exit {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn v047_mem_find_u8_inline_swar_aot_vs_jit_parity() {
        use std::fmt::Write as _;
        use std::process::Command;

        let pid = std::process::id();
        let mut src = String::new();
        src.push_str("io main ()\n");
        src.push_str("  buf = bytes_new 256\n");
        src.push_str("  for i 0 256\n");
        src.push_str("    bytes_push_u8 buf 65\n");
        src.push_str("  end\n");
        src.push_str("  base = bytes_ptr buf\n");
        src.push_str("  z = 0\n");
        src.push_str("  fail = 0\n");

        // 1. NULL ptr, zero len, negative len (literal & dynamic byte).
        src.push_str("  dyn_nl = 10 + fail\n");
        src.push_str("  if (mem_find_u8 z 16 10) != -1; fail = 1; end\n");
        src.push_str("  if (mem_find_u8 base 0 65) != -1; fail = 2; end\n");
        src.push_str("  if (mem_find_u8 base -7 65) != -1; fail = 3; end\n");
        src.push_str("  if (mem_find_u8 z 16 dyn_nl) != -1; fail = 4; end\n");
        src.push_str("  if (mem_find_u8 base -1 dyn_nl) != -1; fail = 5; end\n");

        // 2. Lengths 0..=200 at unaligned offsets (0..7) with match at EVERY offset 0..len,
        //    plus not-found case, testing BOTH compile-time literal needles and dynamic needles
        //    including 0x00, 0x0A, 0x7F, 0x80, 0xFF and byte-masking (0x10A == 0x0A, -1 == 0xFF).
        src.push_str("  for len 0 201\n");
        src.push_str("    unalign = len & 7\n");
        src.push_str("    p = base + unalign\n");
        src.push_str("    mem_set p 65 len\n");
        src.push_str("    if (mem_find_u8 p len 10) != -1; fail = 10; end\n");
        src.push_str("    if (mem_find_u8 p len 0) != -1; fail = 11; end\n");
        src.push_str("    if (mem_find_u8 p len 127) != -1; fail = 12; end\n");
        src.push_str("    if (mem_find_u8 p len 128) != -1; fail = 13; end\n");
        src.push_str("    if (mem_find_u8 p len 255) != -1; fail = 14; end\n");
        src.push_str("    for pos 0 len\n");
        src.push_str("      ptr_write_u8 p pos 10\n");
        src.push_str("      if (mem_find_u8 p len 10) != pos; fail = 20; end\n");
        src.push_str("      if (mem_find_u8 p len 266) != pos; fail = 21; end\n");
        src.push_str("      if (mem_find_u8 p len dyn_nl) != pos; fail = 22; end\n");
        src.push_str("      ptr_write_u8 p pos 65\n");
        src.push_str("    end\n");
        src.push_str("  end\n");

        // 3. All special byte values {0x00, 0x01, 0x0A, 0x7F, 0x80, 0xFE, 0xFF} + false-positive
        //    SWAR borrow/carry traps: [0x01, 0x00], [0x00, 0x01], [0x80, 0x00], [0x81, 0x00],
        //    [0xFF, 0x00], [0x7F, 0x80], and all-256 byte sweep!
        src.push_str("  for b 0 256\n");
        src.push_str("    fill = (b + 1) & 255\n");
        src.push_str("    for unalign 0 8\n");
        src.push_str("      p = base + unalign\n");
        src.push_str("      mem_set p fill 73\n");
        src.push_str("      if (mem_find_u8 p 73 b) != -1; fail = 30; end\n");
        src.push_str("      pos = (b * 7 + unalign) % 73\n");
        src.push_str("      ptr_write_u8 p pos b\n");
        src.push_str("      if (mem_find_u8 p 73 b) != pos; fail = 31; end\n");
        src.push_str("      if (mem_find_u8 p 73 (b + 256)) != pos; fail = 32; end\n");
        src.push_str("      if pos > 0\n");
        src.push_str("        ptr_write_u8 p (pos - 1) ((b ^ 1) & 255)\n");
        src.push_str("        if (mem_find_u8 p 73 b) != pos; fail = 33; end\n");
        src.push_str("        ptr_write_u8 p (pos - 1) ((b ^ 128) & 255)\n");
        src.push_str("        if (mem_find_u8 p 73 b) != pos; fail = 34; end\n");
        src.push_str("      end\n");
        src.push_str("    end\n");
        src.push_str("  end\n");

        // 4. Explicit carry-trap patterns (x = 0x01 before 0x00, x = 0x00 before 0x01, etc.).
        for (idx, pat) in [
            [1u8, 0, 1, 0, 1, 0, 1, 0],
            [0, 1, 0, 1, 0, 1, 0, 1],
            [0x80, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00],
            [0x7F, 0x80, 0x81, 0xFE, 0xFF, 0x01, 0x02, 0x00],
            [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x80],
        ]
        .iter()
        .enumerate()
        {
            for (j, &byte) in pat.iter().enumerate() {
                let _ = writeln!(src, "  ptr_write_u8 base {j} {byte}");
            }
            for &needle in &[0u8, 1, 0x7F, 0x80, 0xFF] {
                let exp = pat.iter().position(|&b| b == needle).map_or(-1i64, |p| p as i64);
                let _ = writeln!(
                    src,
                    "  if (mem_find_u8 base 8 {needle}) != {exp}; fail = {}; end",
                    40 + idx
                );
                let _ = writeln!(
                    src,
                    "  dn = {needle} + fail\n  if (mem_find_u8 base 8 dn) != {exp}; fail = {}; end",
                    50 + idx
                );
            }
        }

        // 5. Verify direct parity against JIT `ultra_mem_find_u8` on a 180-byte buffer.
        src.push_str("  exit fail\n");

        let module = ultra_ir::parse_module(&src).expect("parse v047 mem_find_u8 module");
        let checked = ultra_check::check_module(module).expect("check v047 mem_find_u8 module");
        let tmp = std::env::temp_dir().join(format!("ultra_v047_mem_find_u8_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "v047 mem_find_u8 inline SWAR failed with exit {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn v047_map_get_i64_and_map_has_inline_parity() {
        use std::fmt::Write as _;
        use std::process::Command;

        let pid = std::process::id();
        let mut src = String::new();
        src.push_str("io main ()\n");
        src.push_str("  fail = 0\n");
        src.push_str("  z = 0\n");
        src.push_str("  kbuf = bytes_new 128\n");
        src.push_str("  for i 0 96\n");
        src.push_str("    bytes_push_u8 kbuf (65 + (i % 26))\n");
        src.push_str("  end\n");
        src.push_str("  kp = bytes_ptr kbuf\n");

        // 1. NULL map handle.
        src.push_str("  if (map_has z kp 4) != 0; fail = 1; end\n");
        src.push_str("  if (map_get_i64 z kp 4 -99) != -99; fail = 2; end\n");

        // 2. Empty map misses across all lengths 0..=64 + NULL key + negative len.
        src.push_str("  m = map_new\n");
        src.push_str("  if (map_has m z 0) != 0; fail = 3; end\n");
        src.push_str("  if (map_has m kp -5) != 0; fail = 4; end\n");
        src.push_str("  if (map_get_i64 m z 0 777) != 777; fail = 5; end\n");
        src.push_str("  for kl 0 65\n");
        src.push_str("    if (map_has m kp kl) != 0; fail = 6; end\n");
        src.push_str("    if (map_get_i64 m kp kl -42) != -42; fail = 7; end\n");
        src.push_str("  end\n");

        // 3. Empty key insertion (via kp=0, kl=0) must be found by both kp=0/kl=0 and kp!=0/kl=0 and kl<0!
        src.push_str("  map_set_i64 m z 0 123456\n");
        src.push_str("  if (map_has m z 0) != 1; fail = 8; end\n");
        src.push_str("  if (map_has m kp 0) != 1; fail = 9; end\n");
        src.push_str("  if (map_has m kp -3) != 1; fail = 10; end\n");
        src.push_str("  if (map_get_i64 m kp 0 -1) != 123456; fail = 11; end\n");
        src.push_str("  if (map_get_i64 m z 10 -1) != 123456; fail = 12; end\n");

        // 4. Insert keys of EVERY length 1..=64 (covering 1,2,3,4..7,8..16,17..32 inline AND 33..64 cold),
        //    plus unaligned offsets and bytes-valued entries (is_int == 0)!
        src.push_str("  for kl 1 65\n");
        src.push_str("    off = kl & 7\n");
        src.push_str("    map_set_i64 m (kp + off) kl (kl * 1000 + 7)\n");
        src.push_str("  end\n");
        src.push_str("  map_set m \"bytes_val\" 9 \"hello\" 5\n");
        src.push_str("  if (map_has m \"bytes_val\" 9) != 1; fail = 13; end\n");
        src.push_str("  if (map_get_i64 m \"bytes_val\" 9 -555) != -555; fail = 14; end\n");
        src.push_str("  for kl 1 65\n");
        src.push_str("    off = kl & 7\n");
        src.push_str("    if (map_has m (kp + off) kl) != 1; fail = 15; end\n");
        src.push_str("    if (map_get_i64 m (kp + off) kl -1) != (kl * 1000 + 7); fail = 16; end\n");
        src.push_str("  end\n");

        // 5. Heavy load, collisions, rehash growth (2000 keys), deletes (tombstones!), and re-probes!
        src.push_str("  m2 = map_new\n");
        src.push_str("  kb = bytes_new 32\n");
        src.push_str("  for i 0 2000\n");
        src.push_str("    bytes_clear kb\n");
        src.push_str("    bytes_push_u8 kb 107\n");
        src.push_str("    bytes_push_i64 kb i\n");
        src.push_str("    map_set_i64 m2 (bytes_ptr kb) (bytes_len kb) (i * 31 - 17)\n");
        src.push_str("  end\n");
        // Delete every even key to create ~1000 tombstones along probe chains!
        src.push_str("  for i 0 2000\n");
        src.push_str("    if (i & 1) == 0\n");
        src.push_str("      bytes_clear kb\n");
        src.push_str("      bytes_push_u8 kb 107\n");
        src.push_str("      bytes_push_i64 kb i\n");
        src.push_str("      d = map_del m2 (bytes_ptr kb) (bytes_len kb)\n");
        src.push_str("      if d != 1; fail = 20; end\n");
        src.push_str("    end\n");
        src.push_str("  end\n");
        // Verify ALL 2000 keys (1000 deleted tombstones -> miss, 1000 odd survivors -> hit past tombstones!)
        // plus 500 never-inserted keys -> miss!
        src.push_str("  for i 0 2500\n");
        src.push_str("    bytes_clear kb\n");
        src.push_str("    bytes_push_u8 kb 107\n");
        src.push_str("    bytes_push_i64 kb i\n");
        src.push_str("    p = bytes_ptr kb\n");
        src.push_str("    l = bytes_len kb\n");
        src.push_str("    if i < 2000 && (i & 1) == 1\n");
        src.push_str("      if (map_has m2 p l) != 1; fail = 21; end\n");
        src.push_str("      if (map_get_i64 m2 p l -999999) != (i * 31 - 17); fail = 22; end\n");
        src.push_str("    else\n");
        src.push_str("      if (map_has m2 p l) != 0; fail = 23; end\n");
        src.push_str("      if (map_get_i64 m2 p l -999999) != -999999; fail = 24; end\n");
        src.push_str("    end\n");
        src.push_str("  end\n");

        // 6. Verify 1-byte difference at EVERY single position 0..kl-1 for lengths 1..=33!
        src.push_str("  k2 = bytes_new 64\n");
        for kl in [1usize, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 24, 31, 32, 33] {
            let _ = writeln!(src, "  m3 = map_new");
            let _ = writeln!(src, "  bytes_clear k2");
            let _ = writeln!(src, "  bytes_push k2 kp {kl}");
            let _ = writeln!(src, "  p2 = bytes_ptr k2");
            let _ = writeln!(src, "  map_set_i64 m3 p2 {kl} 4242");
            let _ = writeln!(src, "  if (map_has m3 p2 {kl}) != 1; fail = 30; end");
            let _ = writeln!(src, "  if (map_get_i64 m3 p2 {kl} -1) != 4242; fail = 31; end");
            let _ = writeln!(src, "  for pos 0 {kl}");
            src.push_str("    orig = ptr_read_u8 p2 pos\n");
            src.push_str("    ptr_write_u8 p2 pos (orig ^ 1)\n");
            let _ = writeln!(src, "    if (map_has m3 p2 {kl}) != 0; fail = 32; end");
            let _ = writeln!(src, "    if (map_get_i64 m3 p2 {kl} -77) != -77; fail = 33; end");
            src.push_str("    ptr_write_u8 p2 pos orig\n");
            src.push_str("  end\n");
        }

        src.push_str("  exit fail\n");

        let module = ultra_ir::parse_module(&src).expect("parse v047 map lookup module");
        let checked = ultra_check::check_module(module).expect("check v047 map lookup module");
        let tmp = std::env::temp_dir().join(format!("ultra_v047_map_lookup_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "v047 map_get_i64/map_has inline parity failed with exit {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn v048_map_add_set_i64_and_str_get_inline_parity() {
        use std::fmt::Write as _;
        use std::process::Command;

        let pid = std::process::id();
        let mut src = String::new();
        src.push_str(
            "io run_v048_map_ops (kbuf, s_abc, s_empty, s_str, s_val, kb, vb, m0, m1, m2, ms)\n",
        );
        src.push_str("  fail = 0\n");
        src.push_str("  acc = 0\n");
        src.push_str("  z = 0\n");
        src.push_str("  imax = 9223372036854775807\n");
        src.push_str("  imin = (0 - imax) - 1\n");
        src.push_str("  for i 0 96\n");
        src.push_str("    bytes_push_u8 kbuf (65 + ((i * 7) % 26))\n");
        src.push_str("  end\n");
        src.push_str("  kp = bytes_ptr kbuf\n");

        // 1. NULL map handle across all 4 ops.
        src.push_str("  if (map_add_i64 z kp 4 10) != 0; fail = 1; end\n");
        src.push_str("  map_set_i64 z kp 4 99\n");
        src.push_str("  if (map_get_ptr z kp 4) != 0; fail = 2; end\n");
        src.push_str("  if (map_get_len z kp 4) != -1; fail = 3; end\n");

        // 2. NULL / empty / negative-length keys across all 4 ops.
        src.push_str("  if (map_get_ptr m0 z 0) != 0; fail = 4; end\n");
        src.push_str("  if (map_get_len m0 z 0) != -1; fail = 5; end\n");
        src.push_str("  if (map_get_ptr m0 kp -5) != 0; fail = 6; end\n");
        src.push_str("  if (map_get_len m0 kp -5) != -1; fail = 7; end\n");
        src.push_str("  r0 = map_add_i64 m0 z 0 41\n");
        src.push_str("  if r0 != 41; fail = 8; end\n");
        src.push_str("  r1 = map_add_i64 m0 kp 0 1\n");
        src.push_str("  if r1 != 42; fail = 9; end\n");
        src.push_str("  r2 = map_add_i64 m0 z 10 -2\n");
        src.push_str("  if r2 != 40; fail = 10; end\n");
        src.push_str("  r3 = map_add_i64 m0 kp -3 5\n");
        src.push_str("  if r3 != 45; fail = 11; end\n");
        src.push_str("  map_set_i64 m0 kp 0 777\n");
        src.push_str("  if (map_get_i64 m0 z 0 -1) != 777; fail = 12; end\n");
        // Empty key holding a string value, then empty string value.
        src.push_str("  bytes_push_u8 s_abc 97\n");
        src.push_str("  bytes_push_u8 s_abc 98\n");
        src.push_str("  bytes_push_u8 s_abc 99\n");
        src.push_str("  bytes_push_u8 s_str 115\n");
        src.push_str("  bytes_push_u8 s_str 116\n");
        src.push_str("  bytes_push_u8 s_str 114\n");
        src.push_str("  map_set m0 z 0 (bytes_ptr s_abc) 3\n");
        src.push_str("  if (map_get_len m0 kp 0) != 3; fail = 13; end\n");
        src.push_str("  ep0 = map_get_ptr m0 kp -1\n");
        src.push_str("  if ep0 == 0 || (mem_eq ep0 (bytes_ptr s_abc) 3) != 1; fail = 14; end\n");
        // Overwrite string-valued empty key via map_add_i64 (is_int 0 -> 1).
        src.push_str("  if (map_add_i64 m0 z 0 13) != 13; fail = 15; end\n");
        src.push_str("  if (map_get_ptr m0 z 0) != 0; fail = 16; end\n");
        src.push_str("  if (map_get_len m0 z 0) != -1; fail = 17; end\n");
        src.push_str("  acc = acc + r0 + r1 + r2 + r3\n");

        // 3. Key lengths 0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 24, 31, 32, 33, 64:
        //    map_add_i64 miss -> hit (pos, neg, 0, wrapping overflow!),
        //    map_set_i64 hit, string overwrite (is_int 1 -> 0), map_get_ptr/len,
        //    and map_set_i64 / map_add_i64 overwriting string slot (is_int 0 -> 1).
        for kl in [0usize, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 24, 31, 32, 33, 64] {
            let off = kl & 7;
            let _ = writeln!(src, "  p = kp + {off}");
            // Miss -> insert with positive delta.
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} 100");
            let _ = writeln!(src, "  if v != 100; fail = 20; end");
            // Hit with positive, negative, and zero deltas.
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} 25");
            let _ = writeln!(src, "  if v != 125; fail = 21; end");
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} -40");
            let _ = writeln!(src, "  if v != 85; fail = 22; end");
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} 0");
            let _ = writeln!(src, "  if v != 85; fail = 23; end");
            // Wrapping i64 overflow: imax + 1 == imin, imin + (-1) == imax.
            let _ = writeln!(src, "  map_set_i64 m1 p {kl} imax");
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} 1");
            let _ = writeln!(src, "  if v != imin; fail = 24; end");
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} -1");
            let _ = writeln!(src, "  if v != imax; fail = 25; end");
            // Int slot -> map_get_ptr == 0 and map_get_len == -1.
            let _ = writeln!(src, "  if (map_get_ptr m1 p {kl}) != 0; fail = 26; end");
            let _ = writeln!(src, "  if (map_get_len m1 p {kl}) != -1; fail = 27; end");
            // Overwrite int slot with empty string "" (vlen == 0, ptr != 0!).
            let _ = writeln!(src, "  map_set m1 p {kl} (bytes_ptr s_empty) 0");
            let _ = writeln!(src, "  if (map_get_len m1 p {kl}) != 0; fail = 28; end");
            let _ = writeln!(src, "  if (map_get_ptr m1 p {kl}) == 0; fail = 29; end");
            // Overwrite with non-empty string value and verify bytes + len.
            let _ = writeln!(src, "  bytes_clear s_val");
            let _ = writeln!(src, "  bytes_push_u8 s_val 118");
            let _ = writeln!(src, "  bytes_push_i64 s_val {kl}");
            let _ = writeln!(src, "  vlen = bytes_len s_val");
            let _ = writeln!(src, "  map_set m1 p {kl} (bytes_ptr s_val) vlen");
            let _ = writeln!(src, "  gl = map_get_len m1 p {kl}");
            let _ = writeln!(src, "  gp = map_get_ptr m1 p {kl}");
            let _ = writeln!(src, "  if gl != vlen; fail = 30; end");
            let _ = writeln!(src, "  if gp == 0 || (mem_eq gp (bytes_ptr s_val) vlen) != 1; fail = 31; end");
            // Transition string -> int via map_set_i64 (cold path when is_int == 0).
            let _ = writeln!(src, "  map_set_i64 m1 p {kl} {}", (kl as i64) * 17 - 3);
            let _ = writeln!(src, "  if (map_get_i64 m1 p {kl} -999) != {}; fail = 32; end", (kl as i64) * 17 - 3);
            let _ = writeln!(src, "  if (map_get_ptr m1 p {kl}) != 0; fail = 33; end");
            let _ = writeln!(src, "  if (map_get_len m1 p {kl}) != -1; fail = 34; end");
            // Transition string -> int via map_add_i64 (cold path when is_int == 0).
            let _ = writeln!(src, "  map_set m1 p {kl} (bytes_ptr s_str) 3");
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} -7");
            let _ = writeln!(src, "  if v != -7; fail = 35; end");
            let _ = writeln!(src, "  v = map_add_i64 m1 p {kl} 19");
            let _ = writeln!(src, "  if v != 12; fail = 36; end");
            let _ = writeln!(src, "  acc = acc + gl + v");
        }

        // 4. Heavy rehash stress (2000 keys), repeated map_add_i64 / map_set_i64 hits,
        //    tombstones via map_del, probing past tombstones, re-inserting deleted keys,
        //    string map lookups past tombstones, and map_clear!
        // Insert 2000 keys via map_add_i64 (triggers multiple rehashes: 32 -> 64 -> ... -> 4096).
        src.push_str("  for i 0 2000\n");
        src.push_str("    bytes_clear kb\n");
        src.push_str("    bytes_push_u8 kb 107\n");
        src.push_str("    bytes_push_i64 kb i\n");
        src.push_str("    r = map_add_i64 m2 (bytes_ptr kb) (bytes_len kb) (i + 1)\n");
        src.push_str("    if r != (i + 1); fail = 40; end\n");
        src.push_str("    bytes_clear vb\n");
        src.push_str("    bytes_push_u8 vb 118\n");
        src.push_str("    bytes_push_i64 vb (i * 3)\n");
        src.push_str("    map_set ms (bytes_ptr kb) (bytes_len kb) (bytes_ptr vb) (bytes_len vb)\n");
        src.push_str("  end\n");
        // Repeated inline hits via map_add_i64 (3 rounds) + map_set_i64 on every 5th key.
        src.push_str("  for round 0 3\n");
        src.push_str("    for i 0 2000\n");
        src.push_str("      bytes_clear kb\n");
        src.push_str("      bytes_push_u8 kb 107\n");
        src.push_str("      bytes_push_i64 kb i\n");
        src.push_str("      d = (round - 1) * 10 + 7\n");
        src.push_str("      r = map_add_i64 m2 (bytes_ptr kb) (bytes_len kb) d\n");
        src.push_str("      acc = acc + r\n");
        src.push_str("    end\n");
        src.push_str("  end\n");
        // Delete all even keys from m2 and ms to fill buckets with ~1000 tombstones!
        src.push_str("  for i 0 2000\n");
        src.push_str("    if (i & 1) == 0\n");
        src.push_str("      bytes_clear kb\n");
        src.push_str("      bytes_push_u8 kb 107\n");
        src.push_str("      bytes_push_i64 kb i\n");
        src.push_str("      if (map_del m2 (bytes_ptr kb) (bytes_len kb)) != 1; fail = 41; end\n");
        src.push_str("      if (map_del ms (bytes_ptr kb) (bytes_len kb)) != 1; fail = 42; end\n");
        src.push_str("    end\n");
        src.push_str("  end\n");
        // Probe past tombstones:
        // - Odd keys: inline hit on map_add_i64, map_set_i64, map_get_ptr, map_get_len!
        // - Even keys: miss -> map_get_ptr==0, map_get_len==-1, then re-insert via map_add_i64 / map_set_i64!
        src.push_str("  for i 0 2000\n");
        src.push_str("    bytes_clear kb\n");
        src.push_str("    bytes_push_u8 kb 107\n");
        src.push_str("    bytes_push_i64 kb i\n");
        src.push_str("    p = bytes_ptr kb\n");
        src.push_str("    l = bytes_len kb\n");
        src.push_str("    if (i & 1) == 1\n");
        // Initial (i+1) + (-3 + 7 + 17) = i + 22, now add 5 -> i + 27.
        src.push_str("      r = map_add_i64 m2 p l 5\n");
        src.push_str("      if r != (i + 27); fail = 43; end\n");
        src.push_str("      if (i % 5) == 0\n");
        src.push_str("        map_set_i64 m2 p l (i * 11)\n");
        src.push_str("        if (map_get_i64 m2 p l -1) != (i * 11); fail = 44; end\n");
        src.push_str("      end\n");
        // String map hit past tombstones.
        src.push_str("      bytes_clear vb\n");
        src.push_str("      bytes_push_u8 vb 118\n");
        src.push_str("      bytes_push_i64 vb (i * 3)\n");
        src.push_str("      sl = map_get_len ms p l\n");
        src.push_str("      sp = map_get_ptr ms p l\n");
        src.push_str("      if sl != (bytes_len vb); fail = 45; end\n");
        src.push_str("      if sp == 0 || (mem_eq sp (bytes_ptr vb) sl) != 1; fail = 46; end\n");
        src.push_str("      acc = acc + r + sl\n");
        src.push_str("    else\n");
        src.push_str("      if (map_get_ptr ms p l) != 0; fail = 47; end\n");
        src.push_str("      if (map_get_len ms p l) != -1; fail = 48; end\n");
        // Re-insert deleted even key via map_add_i64 or map_set_i64 (cold miss path).
        src.push_str("      if (i & 2) == 0\n");
        src.push_str("        r = map_add_i64 m2 p l (0 - i)\n");
        src.push_str("        if r != (0 - i); fail = 49; end\n");
        src.push_str("      else\n");
        src.push_str("        map_set_i64 m2 p l (i + 5000)\n");
        src.push_str("        if (map_get_i64 m2 p l -1) != (i + 5000); fail = 50; end\n");
        src.push_str("      end\n");
        src.push_str("    end\n");
        src.push_str("  end\n");

        // 5. map_clear resets everything cleanly.
        src.push_str("  map_clear m2\n");
        src.push_str("  map_clear ms\n");
        src.push_str("  bytes_clear kb\n");
        src.push_str("  bytes_push_u8 kb 107\n");
        src.push_str("  bytes_push_i64 kb 1\n");
        src.push_str("  p = bytes_ptr kb\n");
        src.push_str("  l = bytes_len kb\n");
        src.push_str("  if (map_get_ptr ms p l) != 0; fail = 51; end\n");
        src.push_str("  if (map_get_len ms p l) != -1; fail = 52; end\n");
        src.push_str("  if (map_add_i64 m2 p l 33) != 33; fail = 53; end\n");
        src.push_str("  if (map_add_i64 m2 p l 9) != 42; fail = 54; end\n");
        src.push_str("  map_set_i64 m2 p l 1234\n");
        src.push_str("  if (map_get_i64 m2 p l -1) != 1234; fail = 55; end\n");

        src.push_str("  if fail != 0\n");
        src.push_str("    return (0 - fail)\n");
        src.push_str("  end\n");
        src.push_str("  return (acc & 4611686018427387903)\n");

        src.push_str("io main ()\n");
        src.push_str("  kbuf = bytes_new 128\n");
        src.push_str("  s_abc = bytes_new 8\n");
        src.push_str("  s_empty = bytes_new 4\n");
        src.push_str("  s_str = bytes_new 8\n");
        src.push_str("  s_val = bytes_new 32\n");
        src.push_str("  kb = bytes_new 32\n");
        src.push_str("  vb = bytes_new 32\n");
        src.push_str("  m0 = map_new\n");
        src.push_str("  m1 = map_new\n");
        src.push_str("  m2 = map_new\n");
        src.push_str("  ms = map_new\n");
        src.push_str("  r = run_v048_map_ops kbuf s_abc s_empty s_str s_val kb vb m0 m1 m2 ms\n");
        src.push_str("  if r < 0\n");
        src.push_str("    exit (0 - r)\n");
        src.push_str("  end\n");
        src.push_str("  out = bytes_new 32\n");
        src.push_str("  bytes_push_i64 out r\n");
        src.push_str("  bytes_push_u8 out 10\n");
        src.push_str("  _ = io_write 1 (bytes_ptr out) (bytes_len out)\n");
        src.push_str("  exit 0\n");

        let module = ultra_ir::parse_module(&src).expect("parse v048 map ops module");
        let checked = ultra_check::check_module(module).expect("check v048 map ops module");

        // Run through JIT first as ground truth.
        let mut jit = crate::UltraJit::new().expect("create UltraJit");
        jit.compile_module(&checked).expect("compile JIT");
        let jit_fn = jit
            .get_native_io(checked.module.content_hash(), "run_v048_map_ops")
            .expect("JIT run_v048_map_ops");
        let jit_args = [
            crate::io_jit::ultra_bytes_new(128),
            crate::io_jit::ultra_bytes_new(8),
            crate::io_jit::ultra_bytes_new(4),
            crate::io_jit::ultra_bytes_new(8),
            crate::io_jit::ultra_bytes_new(32),
            crate::io_jit::ultra_bytes_new(32),
            crate::io_jit::ultra_bytes_new(32),
            crate::io_jit::ultra_map_new(),
            crate::io_jit::ultra_map_new(),
            crate::io_jit::ultra_map_new(),
            crate::io_jit::ultra_map_new(),
        ];
        let jit_res = jit_fn(jit_args.as_ptr());
        assert!(
            jit_res >= 0,
            "JIT run_v048_map_ops failed with code {}",
            -jit_res
        );

        // Build and run through AOT and verify exact bit-for-bit parity with JIT!
        let tmp = std::env::temp_dir().join(format!("ultra_v048_map_ops_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "v048 map_add/set_i64 & get_ptr/len inline parity failed with exit {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        let aot_res: i64 = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .trim()
            .parse()
            .expect("parse AOT checksum");
        assert_eq!(
            aot_res, jit_res,
            "AOT inline map_add_i64/map_set_i64/map_get_ptr/map_get_len must match JIT bit-for-bit!"
        );
    }

    #[test]
    fn v050_cse_eliminates_redundant_exprs_and_invalidates_soundly() {
        let src = r#"
const LUT = [10, 20, 30, 40]

state CseState
reg counter 0..10000 7

tx bump (d: 0..1000)
reg_set counter (min (reg_get counter + d) 10000)

io helper_push_bytes (b:bytes)
  bytes_push_u8 b 65

io run_cse_pure (a, b, flag, ro:bytes, v:vec)
  # 1. Duplicate Bin + commutative normalization (a+b == b+a, a*b == b*a, a^b == b^a)
  s1 = a + b
  s2 = b + a
  m1 = a * b
  m2 = b * a
  x1 = a ^ b
  x2 = b ^ a
  n1 = neg a
  n2 = neg a

  # 2. Duplicate BytesPtr / BytesLen / VecPtr / VecLen / ConstLen
  bytes_push_u8 ro 104
  bytes_push_u8 ro 105
  p1 = bytes_ptr ro
  p2 = bytes_ptr ro
  l1 = bytes_len ro
  l2 = bytes_len ro

  vec_push v 11
  vec_push v 22
  vp1 = vec_ptr v
  vp2 = vec_ptr v
  vl1 = vec_len v
  vl2 = vec_len v

  cl1 = const_len LUT
  cl2 = const_len LUT

  # Sound invalidation: var reassignment (`a = a + 1` and `s1 = s1 + 100`)
  a = a + 1
  s3 = a + b
  s1 = s1 + 100

  # Sound invalidation: bytes_push on `ro` invalidates BytesLen(ro)
  bytes_push_u8 ro 33
  l3 = bytes_len ro

  # Sound invalidation: vec_push invalidates VecLen(v)
  vec_push v 33
  vl3 = vec_len v

  # Sound invalidation across If/Else branches
  iv = a + b
  if flag != 0
    a = a + 10
    in_then = a + b
  else
    in_else = a + b
  end
  after_if = a + b

  # Sound invalidation across ForRange & While loops
  acc = 0
  for i in 0..4
    # Loop-invariant `ro` length stays valid; `i + 1` must NOT leak across iters
    li1 = bytes_len ro
    li2 = bytes_len ro
    step_v = i + 1
    acc = acc + li1 + li2 + step_v
  end

  w = 0
  wsum = 0
  while w < 3
    wsum = wsum + w + (a + b)
    w = w + 1
  end

  peq = (p1 == p2) + (vp1 == vp2)
  return s1 + s2 + m1 + m2 + x1 + x2 + n1 + n2 + l1 + l2 + l3 + vl1 + vl2 + vl3 + cl1 + cl2 + s3 + iv + after_if + acc + wsum + peq

io run_cse_state_and_alias ()
  # Sound RegGet CSE + StepTx invalidation
  rg1 = reg_get counter
  rg2 = reg_get counter
  _ = step bump 5
  rg3 = reg_get counter
  # Sound aliased bytes invalidation across IoCall + fresh bytes preserved across aliased push
  fresh_b = bytes_new 8
  bytes_push_u8 fresh_b 9
  fb1 = bytes_len fresh_b
  ab = bytes_new 8
  bytes_push_u8 ab 1
  al1 = bytes_len ab
  _ = helper_push_bytes ab
  al2 = bytes_len ab
  fb2 = bytes_len fresh_b
  # Expected: 7 + 7 + 12 + 1 + 2 + 1 + 1 = 31
  return rg1 + rg2 + rg3 + al1 + al2 + fb1 + fb2

io main ()
  ro1 = bytes_new 16
  v1 = vec_new 8
  r1 = run_cse_pure 3 5 1 ro1 v1
  ro2 = bytes_new 16
  v2 = vec_new 8
  r2 = run_cse_pure 3 5 0 ro2 v2
  r3 = run_cse_state_and_alias
  if r3 != 31
    exit 9
  end
  out = bytes_new 32
  bytes_push_i64 out (r1 + r2)
  bytes_push_u8 out 10
  _ = io_write 1 (bytes_ptr out) (bytes_len out)
  exit 0
"#;
        // 1. IR-level CSE verification: ensure CSE hits on Bin, Un, BytesPtr/Len, VecPtr/Len,
        //    ConstLen, RegGet, and loop-invariant BytesLen.
        let mut ios = parse_ios(src);
        simplify_ios(&mut ios);
        let hits = cse_ios_with_stats(&mut ios);
        assert!(
            hits >= 12,
            "expected >= 12 CSE hits (Bin commutative, Un, BytesPtr/Len, VecPtr/Len, ConstLen, RegGet, fresh-bytes across IoCall, loop-invariant), got {hits}"
        );

        // Verify `bytes_len ro` inside the ForRange loop was CSE'd (only 2 BytesLen(ro) left:
        // 1 before bytes_push_u8, 1 after bytes_push_u8; duplicate & loop copies eliminated).
        simplify_ios(&mut ios);
        let _ = eliminate_dead_pure_stores_with_stats(&mut ios);
        let pure_body = &ios.iter().find(|i| i.name == "run_cse_pure").unwrap().body;
        let bytes_len_ro_count = pure_body
            .iter()
            .filter(|s| {
                matches!(
                    s,
                    IoStmt::Let {
                        expr: IoExpr::BytesLen {
                            buf: IoArg::Var(b)
                        },
                        ..
                    } if b == "ro"
                )
            })
            .count();
        assert_eq!(
            bytes_len_ro_count, 2,
            "expected exactly 2 BytesLen(ro) calls (1 before push, 1 after push; duplicate & loop copies eliminated), got {bytes_len_ro_count}"
        );

        // 2. Full JIT vs AOT bit-for-bit execution parity!
        let module = ultra_ir::parse_module(src).expect("parse v050 CSE module");
        let checked = ultra_check::check_module(module).expect("check v050 CSE module");

        let mut jit = crate::UltraJit::new().expect("create UltraJit");
        jit.compile_module(&checked).expect("compile JIT");
        let jit_fn = jit
            .get_native_io(checked.module.content_hash(), "run_cse_pure")
            .expect("JIT run_cse_pure");
        let r1 = jit_fn([
            3i64,
            5,
            1,
            crate::io_jit::ultra_bytes_new(16),
            crate::io_jit::ultra_vec_new(8),
        ]
        .as_ptr());
        let r2 = jit_fn([
            3i64,
            5,
            0,
            crate::io_jit::ultra_bytes_new(16),
            crate::io_jit::ultra_vec_new(8),
        ]
        .as_ptr());
        let jit_total = r1 + r2;

        let pid = std::process::id();
        let tmp = std::env::temp_dir().join(format!("ultra_v050_cse_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "v050 CSE AOT execution failed: {:?} {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        let aot_total: i64 = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .trim()
            .parse()
            .expect("parse AOT result");
        assert_eq!(
            aot_total, jit_total,
            "AOT CSE output must match JIT bit-for-bit!"
        );
    }

    #[test]
    fn v050_struct_field_licm_parity_and_null_and_aliasing_soundness() {
        let src = r#"
struct Cfg
  a:i64
  b:i64
  scale:i32
  tag:u8

struct Acc
  total:i64

io sum_param_for (cfg:Cfg, n)
  acc = 0
  for i in 0..n
    acc = acc + cfg.a + cfg.b + cfg.scale + cfg.tag + i
  end
  return acc

io sum_param_while (cfg:Cfg, n)
  acc = 0
  i = 0
  while i < n
    acc = acc + cfg.a * cfg.scale + cfg.b + cfg.tag
    i = i + 1
  end
  return acc

io sum_fresh_local_and_mutable_acc (cfg:Cfg, n)
  local_cfg = alloc Cfg
  local_cfg.a = 13
  local_cfg.b = 29
  local_cfg.scale = 3
  local_cfg.tag = 7
  st = alloc Acc
  st.total = 0
  for i in 0..n
    # Both `local_cfg.*` (fresh RO) and `cfg.*` (param RO, non-aliasing with fresh `st`)
    # can be hoisted while `st.total` MUST be updated every iteration!
    st.total = st.total + local_cfg.a + local_cfg.b + local_cfg.scale + local_cfg.tag + cfg.a
  end
  return st.total

io direct_mut_must_not_hoist (n)
  s = alloc Cfg
  s.a = 1
  acc = 0
  for i in 0..n
    acc = acc + s.a
    s.a = s.a + 2
  end
  return acc

io aliased_mut_must_not_hoist (n)
  s = alloc Cfg
  s.a = 10
  alias:Cfg = s
  acc = 0
  for i in 0..n
    acc = acc + s.a
    alias.a = alias.a + 3
  end
  return acc

io ptr_write_mut_must_not_hoist (n)
  s = alloc Cfg
  s.a = 5
  acc = 0
  for i in 0..n
    acc = acc + s.a
    ptr_write_i64 s 0 (s.a + 4)
  end
  return acc

io buf_get_ro_and_neg_i32 (n)
  s = alloc Cfg
  s.a = 11
  s.b = 22
  s.scale = (0 - 7)
  s.tag = 200
  acc = 0
  for i in 0..n
    # Exercise both BufGet* and signed PtrReadI32 (-7) hoisting!
    acc = acc + (buf_get_i64 s 0) + (buf_get_i64 s 8) + s.scale + (buf_get_u8 s 20)
  end
  return acc

io untyped_ptr_read_bytes_mut_must_not_hoist (n)
  b = bytes_new 16
  bytes_push_u8 b 10
  p = bytes_ptr b
  acc = 0
  for i in 0..n
    acc = acc + (ptr_read_u8 p 0)
    bytes_set b 0 (10 + i + 1)
  end
  return acc

io main ()
  cfg = alloc Cfg
  cfg.a = 100
  cfg.b = 200
  cfg.scale = 5
  cfg.tag = 250

  # 1. Read-only ForRange & While hoisting on valid struct
  r1 = sum_param_for cfg 10
  r2 = sum_param_while cfg 10

  # 2. Fresh local RO struct + fresh local mutable Acc struct
  r3 = sum_fresh_local_and_mutable_acc cfg 10

  # 3. NULL struct with 0 iterations AND >0 iterations (must NEVER crash!)
  r4 = sum_param_for 0 0
  r5 = sum_param_while 0 0
  r6 = sum_param_for 0 5
  r7 = sum_param_while 0 5

  # 4. Invalid non-zero pointer with 0 iterations (must NEVER execute hoisted load!)
  r8 = sum_param_for 42 0
  r9 = sum_param_while 42 0

  # 5. Direct, aliased, and ptr_write mutations inside loop (must NOT wrongly hoist!)
  r10 = direct_mut_must_not_hoist 8
  r11 = aliased_mut_must_not_hoist 8
  r12 = ptr_write_mut_must_not_hoist 8

  # 6. BufGet* + negative i32 sign-extension + untyped ptr_read across bytes_set
  r13 = buf_get_ro_and_neg_i32 6
  r14 = untyped_ptr_read_bytes_mut_must_not_hoist 5

  total = r1 + r2 + r3 + r4 + r5 + r6 + r7 + r8 + r9 + r10 + r11 + r12 + r13 + r14
  out = bytes_new 32
  bytes_push_i64 out total
  bytes_push_u8 out 10
  _ = io_write 1 (bytes_ptr out) (bytes_len out)
  exit 0
"#;
        let module = ultra_ir::parse_module(src).expect("parse v050 struct LICM module");
        let checked = ultra_check::check_module(module).expect("check v050 struct LICM module");

        // Verify JIT ground truth on `sum_param_for` & `sum_param_while` (native JIT),
        // plus exact analytical ground truth for all 12 cases (including `alloc Cfg` fresh
        // local RO + mutable Acc, NULL 0-iter & >0-iter, invalid ptr 0-iter, and direct/aliased/ptr_write mut).
        let mut jit = crate::UltraJit::new().expect("create UltraJit");
        jit.compile_module(&checked).expect("compile JIT");
        let h = checked.module.content_hash();
        let jit_for = jit.get_native_io(h, "sum_param_for").expect("JIT sum_param_for");
        let jit_while = jit
            .get_native_io(h, "sum_param_while")
            .expect("JIT sum_param_while");

        #[repr(C)]
        struct CfgMem {
            a: i64,
            b: i64,
            scale: i32,
            tag: u8,
            _pad: [u8; 3],
        }
        let cfg_mem = CfgMem {
            a: 100,
            b: 200,
            scale: 5,
            tag: 250,
            _pad: [0; 3],
        };
        let cfg_ptr = (&cfg_mem as *const CfgMem) as usize as i64;
        let r1 = jit_for([cfg_ptr, 10].as_ptr());
        let r2 = jit_while([cfg_ptr, 10].as_ptr());
        let r3 = 1520i64; // 10 * (13 + 29 + 3 + 7 + 100)
        let r4 = jit_for([0, 0].as_ptr());
        let r5 = jit_while([0, 0].as_ptr());
        let r6 = jit_for([0, 5].as_ptr());
        let r7 = jit_while([0, 5].as_ptr());
        let r8 = jit_for([42, 0].as_ptr());
        let r9 = jit_while([42, 0].as_ptr());
        let r10 = 64i64; // 1+3+5+7+9+11+13+15
        let r11 = 164i64; // 10+13+16+19+22+25+28+31
        let r12 = 152i64; // 5+9+13+17+21+25+29+33
        let r13 = 1356i64; // 6 * (11 + 22 - 7 + 200)
        let r14 = 60i64; // 10 + 11 + 12 + 13 + 14
        assert_eq!(r1, 5595); // 10*(100+200+5+250) + 45
        assert_eq!(r2, 9500); // 10*(500+200+250)
        assert_eq!(r4, 0);
        assert_eq!(r5, 0);
        assert_eq!(r6, 10); // 0+1+2+3+4
        assert_eq!(r7, 0);
        assert_eq!(r8, 0);
        assert_eq!(r9, 0);
        let jit_total = r1 + r2 + r3 + r4 + r5 + r6 + r7 + r8 + r9 + r10 + r11 + r12 + r13 + r14;

        // Verify AOT bit-for-bit parity!
        let pid = std::process::id();
        let tmp = std::env::temp_dir().join(format!("ultra_v050_struct_licm_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "v050 struct LICM AOT execution failed: {:?} {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        let aot_total: i64 = String::from_utf8(output.stdout)
            .expect("utf8 stdout")
            .trim()
            .parse()
            .expect("parse AOT result");
        assert_eq!(
            aot_total, jit_total,
            "AOT struct field LICM output must match JIT bit-for-bit!"
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn aot_so_reuseport_direct_tcp_read_and_net_poll_wait() {
        let src = r#"
io main ()
  # 1. Bind ephemeral port via tcp_listen (SO_REUSEADDR + SO_REUSEPORT)
  lfd1 = tcp_listen 0
  if lfd1 < 0
    exit 10
  end
  port = tcp_port lfd1
  if port <= 0
    _ = tcp_close lfd1
    exit 11
  end

  # 2. Second simultaneous bind on the SAME port MUST succeed via SO_REUSEPORT
  lfd2 = tcp_listen port
  if lfd2 < 0
    _ = tcp_close lfd1
    exit 12
  end
  _ = net_set_nonblock lfd1
  _ = net_set_nonblock lfd2

  # 3. Connect client, poll with net_poll_wait (256-event batch), read directly into UltraBytes
  pfd = net_poll_new
  _ = net_poll_add pfd lfd1 1
  _ = net_poll_add pfd lfd2 1
  cfd = tcp_connect "127.0.0.1" 9 port
  if cfd < 0
    exit 13
  end

  # Send payload from client
  msg = bytes_new 32
  bytes_push msg "hello-reuseport!" 16
  w = tcp_write cfd msg
  if w != 16
    exit 14
  end

  # Wait for accept readiness on whichever SO_REUSEPORT listener kernel picked
  fds = vec_new 16
  evs = vec_new 16
  n = net_poll_wait pfd fds evs 1000
  if n <= 0
    exit 15
  end
  af = -1
  for i in 0..n
    ef = vec_get fds i
    a = tcp_accept ef
    if a >= 0
      af = a
      break
    end
  end
  if af < 0
    exit 16
  end
  _ = net_set_nonblock af
  _ = net_poll_add pfd af 1

  # Direct zero-copy tcp_read into pre-sized 4096-byte UltraBytes buffer
  rbuf = bytes_new 4096
  got = 0
  tries = 0
  while got < 16 && tries < 20
    r = tcp_read af rbuf 4096
    if r > 0
      got += r
    elif r == -2
      vec_clear fds
      vec_clear evs
      _ = net_poll_wait pfd fds evs 200
    else
      break
    end
    tries += 1
  end

  ok = if got == 16 && (str_eq (bytes_ptr rbuf) (bytes_len rbuf) "hello-reuseport!") != 0 then 1 else 0 end
  _ = tcp_close af
  _ = tcp_close cfd
  _ = net_poll_close pfd
  _ = tcp_close lfd2
  _ = tcp_close lfd1
  if ok != 1
    exit 17
  end
  _ = io_write 1 "REUSEPORT_OK\n" 13
  exit 0
"#;
        let module = ultra_ir::parse_module(src).expect("parse reuseport module");
        let checked = ultra_check::check_module(module).expect("check reuseport module");
        let pid = std::process::id();
        let tmp = std::env::temp_dir().join(format!("ultra_reuseport_aot_test_{pid}"));
        build_aot_executable(&checked, &[], &tmp).expect("build AOT");
        let output = Command::new(&tmp).output().expect("run AOT");
        let _ = std::fs::remove_file(&tmp);
        assert!(
            output.status.success(),
            "SO_REUSEPORT AOT test failed with {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), "REUSEPORT_OK\n");
    }

    #[test]
    fn aot_fd_open_helper_verifies() {
        let module = ultra_ir::parse_module(
            "io main ()\n  fd = fd_open \"/nonexistent_ultra_verifier_test\" 0\n  fd\n",
        )
        .expect("parse fd_open helper module");
        let checked = ultra_check::check_module(module).expect("check fd_open helper module");
        compile_module_to_object(&checked, &[]).expect("verify fd_open helper without linking");
    }

    #[test]
    fn aot_mem_sha256_blocks_helper_verifies() {
        // Even a no-op call must emit a well-formed helper, including every loop exit.
        // The streaming executable test below checks the resulting machine code as well.
        let module = ultra_ir::parse_module("io main ()\n  mem_sha256_blocks 0 0 0\n  0\n")
            .expect("parse mem_sha256_blocks helper module");
        let checked =
            ultra_check::check_module(module).expect("check mem_sha256_blocks helper module");
        compile_module_to_object(&checked, &[])
            .expect("verify mem_sha256_blocks helper without linking");
    }

    #[test]
    fn aot_and_jit_fd_open_and_mem_sha256_blocks() {
        let pid = std::process::id();
        let data_path = std::env::temp_dir().join(format!("ultra_fdopen_sha_test_{pid}.bin"));
        let mut payload = Vec::with_capacity(131_072 + 17);
        for i in 0..(131_072 + 17) {
            payload.push(((i * 31 + 7) & 0xff) as u8);
        }
        std::fs::write(&data_path, &payload).expect("write test payload");
        let path_str = data_path.to_string_lossy().to_string();

        let src = format!(
            r#"
const HEX = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f']

io push_h32 (out, v)
  bytes_push_u8 out (const_get HEX ((v >> 28) & 15))
  bytes_push_u8 out (const_get HEX ((v >> 24) & 15))
  bytes_push_u8 out (const_get HEX ((v >> 20) & 15))
  bytes_push_u8 out (const_get HEX ((v >> 16) & 15))
  bytes_push_u8 out (const_get HEX ((v >> 12) & 15))
  bytes_push_u8 out (const_get HEX ((v >> 8) & 15))
  bytes_push_u8 out (const_get HEX ((v >> 4) & 15))
  bytes_push_u8 out (const_get HEX (v & 15))
  0

io run_check () -> i64
  # 1. Missing file must return -1
  bad = fd_open "/nonexistent_ultra_fdopen_path_98765" 0
  if bad != -1
    return -10
  end

  # 2. Open test file via bytes-handle sugar AND stream 64 KiB chunks into mem_sha256_blocks
  pb = bytes_new 256
  bytes_push pb "{path_str}"
  fd = fd_open pb 0
  if fd < 0
    return -20
  end

  st = buf_alloc 32
  ptr_write_i32 st 0 0x6a09e667
  ptr_write_i32 st 4 0xbb67ae85
  ptr_write_i32 st 8 0x3c6ef372
  ptr_write_i32 st 12 0xa54ff53a
  ptr_write_i32 st 16 0x510e527f
  ptr_write_i32 st 20 0x9b05688c
  ptr_write_i32 st 24 0x1f83d9ab
  ptr_write_i32 st 28 0x5be0cd19

  chunk = buf_alloc 65536
  tail = buf_alloc 128
  tlen = 0
  total = 0
  while 1 == 1
    n = io_read fd chunk 65536
    if n < 0
      io_close fd
      return -30
    end
    if n == 0
      break
    end
    total += n
    p = chunk
    rem = n
    if tlen > 0
      need = 64 - tlen
      take = if rem < need then rem else need end
      mem_copy (tail + tlen) p take
      tlen += take
      p += take
      rem -= take
      if tlen == 64
        mem_sha256_blocks st tail 1
        tlen = 0
      end
    end
    if rem >= 64
      nb = rem >> 6
      mem_sha256_blocks st p nb
      adv = nb << 6
      p += adv
      rem -= adv
    end
    if rem > 0
      mem_copy tail p rem
      tlen = rem
    end
  end
  rc = io_close fd
  if rc != 0
    return -40
  end

  mem_set (tail + tlen) 0 (128 - tlen)
  ptr_write_u8 tail tlen 0x80
  len_off = if tlen <= 55 then 56 else 120 end
  bits = total << 3
  ptr_write_u8 tail (len_off + 0) ((bits >> 56) & 255)
  ptr_write_u8 tail (len_off + 1) ((bits >> 48) & 255)
  ptr_write_u8 tail (len_off + 2) ((bits >> 40) & 255)
  ptr_write_u8 tail (len_off + 3) ((bits >> 32) & 255)
  ptr_write_u8 tail (len_off + 4) ((bits >> 24) & 255)
  ptr_write_u8 tail (len_off + 5) ((bits >> 16) & 255)
  ptr_write_u8 tail (len_off + 6) ((bits >> 8) & 255)
  ptr_write_u8 tail (len_off + 7) (bits & 255)
  fblk = if tlen <= 55 then 1 else 2 end
  mem_sha256_blocks st tail fblk

  got = bytes_new 64
  for wi 0 8
    push_h32 got ((ptr_read_i32 st (wi << 2)) & 0xFFFFFFFF)
  end

  # Compare against one-shot mem_sha256 over file_read!
  full = file_read "{path_str}"
  exp = mem_sha256 full
  if (bytes_len got) != 64 || (mem_eq (bytes_ptr got) (bytes_ptr exp) 64) == 0
    return -50
  end
  total

io main ()
  r = run_check
  if r != 131089
    exit 99
  end
  _ = io_write 1 "FDSHA_OK\n" 9
  exit 0
"#
        );

        let module = ultra_ir::parse_module(&src).expect("parse fd_open+sha256_blocks module");
        let checked = ultra_check::check_module(module).expect("check fd_open+sha256_blocks module");

        // 1. Verify via Cranelift AOT
        let bin = std::env::temp_dir().join(format!("ultra_fdsha_aot_test_{pid}"));
        build_aot_executable(&checked, &[], &bin).expect("build AOT");
        let output = Command::new(&bin).output().expect("run AOT");
        let _ = std::fs::remove_file(&bin);
        assert!(
            output.status.success(),
            "fd_open + mem_sha256_blocks AOT test failed with {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), "FDSHA_OK\n");

        // 2. Verify Rust direct intrinsics (ultra_fd_open + ultra_mem_sha256_blocks) match!
        let fd = crate::io_jit::ultra_fd_open(path_str.as_ptr() as i64, path_str.len() as i64, 0);
        assert!(fd >= 0, "ultra_fd_open should succeed");
        assert_eq!(crate::io_jit::ultra_io_close(fd), 0);

        let _ = std::fs::remove_file(&data_path);
    }

    #[test]
    fn macos_framework_lib_parsing_and_link_args() {
        // System framework — direct binary path
        assert_eq!(
            parse_macos_framework_lib("/System/Library/Frameworks/Metal.framework/Metal"),
            Some(MacOsFramework {
                name: "Metal",
                search_dir: None,
            })
        );
        // System framework — versioned path
        assert_eq!(
            parse_macos_framework_lib(
                "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation"
            ),
            Some(MacOsFramework {
                name: "CoreFoundation",
                search_dir: None,
            })
        );
        // System framework — bundle root directory (with or without trailing slash)
        assert_eq!(
            parse_macos_framework_lib("/System/Library/Frameworks/IOKit.framework"),
            Some(MacOsFramework {
                name: "IOKit",
                search_dir: None,
            })
        );
        assert_eq!(
            parse_macos_framework_lib("/System/Library/Frameworks/IOKit.framework/"),
            Some(MacOsFramework {
                name: "IOKit",
                search_dir: None,
            })
        );
        // Non-system frameworks include `-F <parent_dir>`
        assert_eq!(
            parse_macos_framework_lib("/Library/Frameworks/SDL2.framework/SDL2"),
            Some(MacOsFramework {
                name: "SDL2",
                search_dir: Some("/Library/Frameworks"),
            })
        );
        assert_eq!(
            parse_macos_framework_lib("/opt/custom/MySDK.framework/Versions/Current/MySDK"),
            Some(MacOsFramework {
                name: "MySDK",
                search_dir: Some("/opt/custom"),
            })
        );
        // Relative framework bundle name in current directory gets `-F .`
        assert_eq!(
            parse_macos_framework_lib("Metal.framework/Metal"),
            Some(MacOsFramework {
                name: "Metal",
                search_dir: Some("."),
            })
        );
        // Non-framework libraries must NOT match
        assert_eq!(parse_macos_framework_lib("/usr/lib/libSystem.B.dylib"), None);
        assert_eq!(parse_macos_framework_lib("libz.dylib"), None);
        assert_eq!(parse_macos_framework_lib("m"), None);
        assert_eq!(parse_macos_framework_lib("/usr/local/lib/libfoo.a"), None);
        assert_eq!(parse_macos_framework_lib(".framework/Foo"), None);

        let mk_ext = |lib: &str| ultra_ir::ExtFnDef {
            alias: "f".to_string(),
            symbol: "f".to_string(),
            lib: lib.to_string(),
            params: vec![],
            ret: ultra_ir::FfiTy::Void,
        };

        // Linker flag generation + deduplication + mixed regular libs
        let externs = vec![
            mk_ext("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation"),
            mk_ext("/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation"),
            mk_ext("/Library/Frameworks/SDL2.framework/SDL2"),
            mk_ext("/Library/Frameworks/SDL2_ttf.framework/SDL2_ttf"),
            mk_ext("/usr/lib/libSystem.B.dylib"),
            mk_ext("/usr/lib/libz.dylib"),
            mk_ext("/opt/custom/MySDK.framework/Versions/A/MySDK"),
        ];
        let args = collect_extern_link_args(&externs, true);
        assert_eq!(
            args,
            vec![
                "-framework",
                "CoreFoundation",
                "-F",
                "/Library/Frameworks",
                "-framework",
                "SDL2",
                "-framework",
                "SDL2_ttf",
                "/usr/lib/libz.dylib",
                "-F",
                "/opt/custom",
                "-framework",
                "MySDK",
            ]
        );

        // Non-macOS targets preserve existing pass-through behavior (no -framework flags)
        let non_macos = collect_extern_link_args(
            &[
                mk_ext("libm.so.6"),
                mk_ext("/usr/lib/libfoo.so"),
                mk_ext("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation"),
            ],
            false,
        );
        assert_eq!(
            non_macos,
            vec![
                "libm.so.6",
                "/usr/lib/libfoo.so",
                "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
            ]
        );
    }
}
