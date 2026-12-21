//! Sub-millisecond Cranelift native JIT compiler and array kernel executor for ultralang.

pub mod aot;
pub mod array_jit;
mod artifact_io;
pub mod file_write_new;
pub mod temp_artifact;
pub mod io_host_jit;
pub mod io_jit;
pub mod runtime_ops;

pub use array_jit::{CompiledArrayKernel, CompiledPipelineKernel, NativeArrayFn, NativePipelineFn};
pub use io_host_jit::{IoHostVtable, NativeEffectfulIoFn};
pub use io_jit::NativeIoFn;
pub use runtime_ops::{EvalError, Value};

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{AbiParam, FuncRef, InstBuilder, Value as ClVal, types};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId, Linkage, Module as ClModule};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use ultra_check::{CheckedFn, CheckedModule};
use ultra_ir::{Arg, BinOp, ContentHash, IoDef, Op, UnOp};

/// Native compiled scalar function pointer (0..=6 i64 args -> i64).
#[derive(Debug, Clone, Copy)]
pub enum NativeScalarFn {
    Arity0(extern "C" fn() -> i64),
    Arity1(extern "C" fn(i64) -> i64),
    Arity2(extern "C" fn(i64, i64) -> i64),
    Arity3(extern "C" fn(i64, i64, i64) -> i64),
    Arity4(extern "C" fn(i64, i64, i64, i64) -> i64),
    Arity5(extern "C" fn(i64, i64, i64, i64, i64) -> i64),
    Arity6(extern "C" fn(i64, i64, i64, i64, i64, i64) -> i64),
}

impl NativeScalarFn {
    #[inline]
    pub fn call(&self, args: &[i64]) -> Result<i64, EvalError> {
        match (*self, args) {
            (Self::Arity0(f), []) => Ok(f()),
            (Self::Arity1(f), [a]) => Ok(f(*a)),
            (Self::Arity2(f), [a, b]) => Ok(f(*a, *b)),
            (Self::Arity3(f), [a, b, c]) => Ok(f(*a, *b, *c)),
            (Self::Arity4(f), [a, b, c, d]) => Ok(f(*a, *b, *c, *d)),
            (Self::Arity5(f), [a, b, c, d, e]) => Ok(f(*a, *b, *c, *d, *e)),
            (Self::Arity6(f), [a, b, c, d, e, g]) => Ok(f(*a, *b, *c, *d, *e, *g)),
            _ => Err(EvalError::ShapeMismatch(format!(
                "native scalar arity mismatch: got {} args",
                args.len()
            ))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompileStats {
    pub newly_compiled_native: usize,
    pub cache_hits: usize,
    pub elapsed_us: u64,
}

/// Persistent content-addressed Cranelift JIT cache supporting live hot-swapping.
pub struct UltraJit {
    module: JITModule,
    builder_ctx: FunctionBuilderContext,
    scalar_cache: HashMap<ContentHash, (FuncId, NativeScalarFn)>,
    array_cache: HashMap<ContentHash, CompiledArrayKernel>,
    pipeline_cache: HashMap<ContentHash, CompiledPipelineKernel>,
    io_cache: HashMap<ContentHash, (FuncId, NativeIoFn)>,
    eff_io_cache: HashMap<ContentHash, (FuncId, NativeEffectfulIoFn)>,
    const_tables: HashMap<String, (*const i64, usize)>,
    const_arena: Vec<Box<[i64]>>,
    cstring_arena: Vec<std::ffi::CString>,
    fn_counter: u64,
}

impl UltraJit {
    pub fn new() -> Result<Self, EvalError> {
        let mut flag_builder = settings::builder();
        flag_builder
            .set("opt_level", "speed")
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let isa_builder = cranelift_native::builder().map_err(|e| EvalError::Jit(e.to_string()))?;
        let isa = isa_builder
            .finish(settings::Flags::new(flag_builder))
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        let builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
        let module = JITModule::new(builder);
        Ok(Self {
            module,
            builder_ctx: FunctionBuilderContext::new(),
            scalar_cache: HashMap::new(),
            array_cache: HashMap::new(),
            pipeline_cache: HashMap::new(),
            io_cache: HashMap::new(),
            eff_io_cache: HashMap::new(),
            const_tables: HashMap::new(),
            const_arena: Vec::new(),
            cstring_arena: Vec::new(),
            fn_counter: 0,
        })
    }

    /// Compiles all eligible pure scalar `fn`s, fused 1D array `fn`s (with NEON/SSE2 SIMD),
    /// multi-stage 1D pipelines, and `io` routines to native machine code (batched into a single
    /// `finalize_definitions()` call!).
    pub fn compile_module(&mut self, checked: &CheckedModule) -> Result<CompileStats, EvalError> {
        self.compile_module_inner(checked, false)
    }

    /// Fast-boot mode for standalone `ultra build` executables: compiles pure scalar/array/io
    /// kernels eagerly and compiles effectful `io` routines lazily on first call.
    pub fn compile_module_lazy(
        &mut self,
        checked: &CheckedModule,
    ) -> Result<CompileStats, EvalError> {
        self.compile_module_inner(checked, true)
    }

    /// On-demand native compilation of a single effectful `io` routine (used by lazy fast-boot).
    pub fn compile_single_effectful_io(
        &mut self,
        checked: &CheckedModule,
        io_name: &str,
    ) -> Option<NativeEffectfulIoFn> {
        let mod_hash = checked.module.content_hash();
        let key = io_cache_key(mod_hash, io_name);
        if let Some(&(_, f)) = self.eff_io_cache.get(&key) {
            return Some(f);
        }
        let io_def = checked.module.ios.iter().find(|d| d.name == io_name)?;
        let scalar_ids: HashMap<ContentHash, FuncId> = self
            .scalar_cache
            .iter()
            .map(|(h, (fid, _))| (*h, *fid))
            .collect();
        let mut pure_io_ids: HashMap<String, FuncId> = HashMap::new();
        for d in &checked.module.ios {
            let k = io_cache_key(mod_hash, &d.name);
            if let Some(&(fid, _)) = self.io_cache.get(&k) {
                pure_io_ids.insert(d.name.clone(), fid);
            }
        }
        let uses_hotswap = checked
            .module
            .ios
            .iter()
            .any(|d| stmts_use_hotswap(&d.body));
        let fid = io_host_jit::define_io_def_effectful(
            &mut self.module,
            &mut self.builder_ctx,
            &mut self.fn_counter,
            io_def,
            checked,
            &scalar_ids,
            &pure_io_ids,
            !uses_hotswap,
            &self.const_tables,
            &mut self.cstring_arena,
        )
        .ok()?;
        self.module.finalize_definitions().ok()?;
        let ptr = self.module.get_finalized_function(fid);
        #[allow(unsafe_code)]
        let native_eff: NativeEffectfulIoFn = unsafe { std::mem::transmute(ptr) };
        self.eff_io_cache.insert(key, (fid, native_eff));
        Some(native_eff)
    }

    fn compile_module_inner(
        &mut self,
        checked: &CheckedModule,
        lazy_effectful: bool,
    ) -> Result<CompileStats, EvalError> {
        let start = Instant::now();
        let mut newly_compiled_native = 0usize;
        let mut cache_hits = 0usize;

        let mut name_to_hash: HashMap<String, ContentHash> = HashMap::new();
        for f in &checked.fns {
            name_to_hash.insert(f.def.name.clone(), f.content_hash);
        }

        // Materialize module `const` lookup tables into stable pinned heap slices for native JIT loads.
        self.const_tables.clear();
        for c in &checked.module.consts {
            let boxed: Box<[i64]> = c.values.clone().into_boxed_slice();
            let ptr = boxed.as_ptr();
            let len = boxed.len();
            self.const_arena.push(boxed);
            self.const_tables.insert(c.name.clone(), (ptr, len));
        }

        // Pass 1: Pure scalar functions (topological DAG order, with small-callee inlining).
        let scalar_fns: Vec<&CheckedFn> = checked
            .fns
            .iter()
            .filter(|f| is_native_scalar_eligible(f))
            .collect();

        let mut remaining: Vec<&CheckedFn> = scalar_fns;
        for _ in 0..=remaining.len() {
            if remaining.is_empty() {
                break;
            }
            let mut next_remaining = Vec::new();
            let mut progressed = false;
            for f in remaining {
                let hash = f.content_hash;
                if self.scalar_cache.contains_key(&hash) {
                    cache_hits += 1;
                    progressed = true;
                    continue;
                }
                let deps_ready = scalar_deps(f).into_iter().all(|dep_name| {
                    name_to_hash
                        .get(&dep_name)
                        .is_some_and(|h| self.scalar_cache.contains_key(h))
                });
                if deps_ready {
                    self.compile_scalar_fn(f, checked, &name_to_hash)?;
                    newly_compiled_native += 1;
                    progressed = true;
                } else {
                    next_remaining.push(f);
                }
            }
            remaining = next_remaining;
            if !progressed {
                break;
            }
        }

        let scalar_ids: HashMap<ContentHash, FuncId> = self
            .scalar_cache
            .iter()
            .map(|(&h, &(id, _))| (h, id))
            .collect();

        // Pass 2: Class A fused single-pass 1D array kernels (with I64X2 SIMD auto-vectorization).
        for f in &checked.fns {
            if self.scalar_cache.contains_key(&f.content_hash) {
                continue;
            }
            if self.array_cache.contains_key(&f.content_hash) {
                cache_hits += 1;
                continue;
            }
            if let Some(analysis) = array_jit::analyze_fused_1d(f, checked, &scalar_ids) {
                let compiled = array_jit::compile_fused_1d_kernel(
                    &mut self.module,
                    &mut self.builder_ctx,
                    &mut self.fn_counter,
                    f,
                    checked,
                    &scalar_ids,
                    &analysis.phases,
                    analysis.simd_ok,
                    analysis.vec1_params,
                    analysis.fixed_len,
                )?;
                self.array_cache.insert(f.content_hash, compiled);
                newly_compiled_native += 1;
            }
        }

        // Pass 3: Class B multi-stage 1D pipeline kernels (liveness-based stack ping-pong buffers).
        for f in &checked.fns {
            if self.scalar_cache.contains_key(&f.content_hash)
                || self.array_cache.contains_key(&f.content_hash)
            {
                continue;
            }
            if self.pipeline_cache.contains_key(&f.content_hash) {
                cache_hits += 1;
                continue;
            }
            if array_jit::is_pipeline_1d_eligible(f, checked, &scalar_ids, &self.array_cache) {
                let compiled = array_jit::compile_pipeline_1d_kernel(
                    &mut self.module,
                    &mut self.builder_ctx,
                    &mut self.fn_counter,
                    f,
                    checked,
                    &scalar_ids,
                    &self.array_cache,
                )?;
                self.pipeline_cache.insert(f.content_hash, compiled);
                newly_compiled_native += 1;
            }
        }

        // Pass 4: Pure-compute `io` routines (topological multi-pass for native io->io calls).
        if !checked.module.ios.is_empty() {
            let scalar_set: HashSet<ContentHash> = scalar_ids.keys().copied().collect();
            let mod_hash = checked.module.content_hash();
            let mut io_ids: HashMap<String, FuncId> = HashMap::new();
            let mut io_compiled_names: HashSet<String> = HashSet::new();

            for io_def in &checked.module.ios {
                let key = io_cache_key(mod_hash, &io_def.name);
                if let Some(&(fid, _)) = self.io_cache.get(&key) {
                    io_ids.insert(io_def.name.clone(), fid);
                    io_compiled_names.insert(io_def.name.clone());
                    cache_hits += 1;
                }
            }

            let mut io_rem: Vec<&IoDef> = checked
                .module
                .ios
                .iter()
                .filter(|d| !io_compiled_names.contains(&d.name))
                .collect();

            let mut pending_pure: Vec<(ContentHash, FuncId, FuncId)> = Vec::new();
            for _ in 0..=io_rem.len() {
                if io_rem.is_empty() {
                    break;
                }
                let mut next_rem = Vec::new();
                let mut progressed = false;
                for io_def in io_rem {
                    if io_jit::is_io_native_eligible(
                        io_def,
                        checked,
                        &scalar_set,
                        &io_compiled_names,
                    ) {
                        let (direct_id, wrap_id) = io_jit::define_io_def_native(
                            &mut self.module,
                            &mut self.builder_ctx,
                            &mut self.fn_counter,
                            io_def,
                            checked,
                            &scalar_ids,
                            &io_ids,
                            &self.const_tables,
                        )?;
                        let key = io_cache_key(mod_hash, &io_def.name);
                        pending_pure.push((key, direct_id, wrap_id));
                        io_ids.insert(io_def.name.clone(), direct_id);
                        io_compiled_names.insert(io_def.name.clone());
                        newly_compiled_native += 1;
                        progressed = true;
                    } else {
                        next_rem.push(io_def);
                    }
                }
                io_rem = next_rem;
                if !progressed {
                    break;
                }
            }

            // Pass 5: Compile ALL remaining effectful `io` routines to native ARM64/x86_64 via
            // `IoHostVtable` trampolines (batched into a single `finalize_definitions()`!).
            let mut pending_eff: Vec<(ContentHash, FuncId)> = Vec::new();
            if !lazy_effectful {
                let uses_hotswap = checked
                    .module
                    .ios
                    .iter()
                    .any(|d| stmts_use_hotswap(&d.body));
                for io_def in io_rem {
                    let key = io_cache_key(mod_hash, &io_def.name);
                    if self.eff_io_cache.contains_key(&key) {
                        cache_hits += 1;
                        continue;
                    }
                    if let Ok(fid) = io_host_jit::define_io_def_effectful(
                        &mut self.module,
                        &mut self.builder_ctx,
                        &mut self.fn_counter,
                        io_def,
                        checked,
                        &scalar_ids,
                        &io_ids,
                        !uses_hotswap,
                        &self.const_tables,
                        &mut self.cstring_arena,
                    ) {
                        pending_eff.push((key, fid));
                        newly_compiled_native += 1;
                    }
                }
            }

            // Single batched finalize + I-cache flush for all newly defined `io` routines!
            if !pending_pure.is_empty() || !pending_eff.is_empty() {
                self.module
                    .finalize_definitions()
                    .map_err(|e| EvalError::Jit(e.to_string()))?;
                for (key, direct_id, wrap_id) in pending_pure {
                    let ptr = self.module.get_finalized_function(wrap_id);
                    #[allow(unsafe_code)]
                    let native: NativeIoFn = unsafe { std::mem::transmute(ptr) };
                    self.io_cache.insert(key, (direct_id, native));
                }
                for (key, fid) in pending_eff {
                    let ptr = self.module.get_finalized_function(fid);
                    #[allow(unsafe_code)]
                    let native_eff: NativeEffectfulIoFn = unsafe { std::mem::transmute(ptr) };
                    self.eff_io_cache.insert(key, (fid, native_eff));
                }
            }
        }

        Ok(CompileStats {
            newly_compiled_native,
            cache_hits,
            elapsed_us: start.elapsed().as_micros() as u64,
        })
    }

    pub fn get_native_scalar(&self, hash: ContentHash) -> Option<NativeScalarFn> {
        self.scalar_cache.get(&hash).map(|(_, f)| *f)
    }

    pub fn get_native_array(&self, hash: ContentHash) -> Option<&CompiledArrayKernel> {
        self.array_cache.get(&hash)
    }

    pub fn get_native_pipeline(&self, hash: ContentHash) -> Option<&CompiledPipelineKernel> {
        self.pipeline_cache.get(&hash)
    }

    pub fn get_native_io(&self, module_hash: ContentHash, io_name: &str) -> Option<NativeIoFn> {
        let key = io_cache_key(module_hash, io_name);
        self.io_cache.get(&key).map(|(_, f)| *f)
    }

    pub fn get_native_effectful_io(
        &self,
        module_hash: ContentHash,
        io_name: &str,
    ) -> Option<NativeEffectfulIoFn> {
        let key = io_cache_key(module_hash, io_name);
        self.eff_io_cache.get(&key).map(|(_, f)| *f)
    }

    /// Executes any `CheckedFn` in `checked`: uses direct Cranelift native ARM64/x86_64 code for
    /// scalar functions, fused 1D array kernels (including NEON/SSE2 SIMD), and 1D pipelines,
    /// falling back to the zero-clone interpreter for 2D/dynamic ops.
    pub fn run_fn(
        &self,
        checked: &CheckedModule,
        fn_name: &str,
        args: &[Value],
    ) -> Result<Value, EvalError> {
        let f = checked
            .get_fn(fn_name)
            .ok_or_else(|| EvalError::UnknownFn(fn_name.to_string()))?;
        if args.len() != f.def.params.len() {
            return Err(EvalError::ShapeMismatch(format!(
                "fn `{fn_name}` expects {} args, got {}",
                f.def.params.len(),
                args.len()
            )));
        }

        // Fast path 1: 100% Cranelift native scalar machine code (zero heap alloc!).
        if let Some(native) = self.get_native_scalar(f.content_hash) {
            let mut s_args = [0i64; 6];
            for (i, a) in args.iter().enumerate() {
                s_args[i] = a.as_scalar()?;
            }
            return Ok(Value::Scalar(native.call(&s_args[..args.len()])?));
        }

        // Fast path 2: Class A fused 1D array kernel (scalar or I64X2 SIMD).
        if let Some(ak) = self.array_cache.get(&f.content_hash)
            && args.len() <= 16
            && let Some(res) = self.try_run_native_array(ak, f, args)?
        {
            return Ok(res);
        }

        // Fast path 3: Class B multi-stage 1D pipeline kernel (stack ping-pong buffers).
        if let Some(pk) = self.pipeline_cache.get(&f.content_hash)
            && args.len() <= 16
        {
            return self.run_native_pipeline(pk, f, args);
        }

        self.eval_array_fn(checked, f, args)
    }

    fn try_run_native_array(
        &self,
        ak: &CompiledArrayKernel,
        f: &CheckedFn,
        args: &[Value],
    ) -> Result<Option<Value>, EvalError> {
        let mut raw_args = [0i64; 16];
        let mut shared_len: Option<usize> = ak.fixed_len;

        for (i, (val, ty)) in args.iter().zip(f.def.params.iter()).enumerate() {
            if ty.rank() == 1 {
                let xs = val.as_vec1()?;
                if let Some(prev) = shared_len {
                    if prev != xs.len() {
                        return Ok(None);
                    }
                } else {
                    shared_len = Some(xs.len());
                }
                raw_args[i] = xs.as_ptr() as i64;
            } else {
                raw_args[i] = val.as_scalar()?;
            }
        }

        let Some(len) = shared_len else {
            return Ok(None);
        };

        if ak.returns_vec1 {
            let mut out = vec![0i64; len];
            (ak.ptr)(raw_args.as_ptr(), len as i64, out.as_mut_ptr());
            Ok(Some(Value::Vec1(out)))
        } else {
            let v = (ak.ptr)(raw_args.as_ptr(), len as i64, std::ptr::null_mut());
            Ok(Some(Value::Scalar(v)))
        }
    }

    fn run_native_pipeline(
        &self,
        pk: &CompiledPipelineKernel,
        f: &CheckedFn,
        args: &[Value],
    ) -> Result<Value, EvalError> {
        let mut raw_args = [0i64; 16];
        let mut raw_lens = [0i64; 16];
        for (i, (val, ty)) in args.iter().zip(f.def.params.iter()).enumerate() {
            if ty.rank() == 1 {
                let xs = val.as_vec1()?;
                raw_args[i] = xs.as_ptr() as i64;
                raw_lens[i] = xs.len() as i64;
            } else {
                raw_args[i] = val.as_scalar()?;
                raw_lens[i] = 0;
            }
        }
        if pk.returns_vec1 {
            let k = pk.fixed_ret_len.unwrap_or(0);
            let mut out = vec![0i64; k];
            (pk.ptr)(raw_args.as_ptr(), raw_lens.as_ptr(), out.as_mut_ptr());
            Ok(Value::Vec1(out))
        } else {
            let v = (pk.ptr)(raw_args.as_ptr(), raw_lens.as_ptr(), std::ptr::null_mut());
            Ok(Value::Scalar(v))
        }
    }

    fn eval_scalar_helper(
        &self,
        checked: &CheckedModule,
        fn_name: &str,
        args: &[i64],
    ) -> Result<i64, EvalError> {
        let f = checked
            .get_fn(fn_name)
            .ok_or_else(|| EvalError::UnknownFn(fn_name.to_string()))?;
        if let Some(native) = self.get_native_scalar(f.content_hash) {
            return native.call(args);
        }
        let v_args: Vec<Value> = args.iter().copied().map(Value::Scalar).collect();
        self.eval_array_fn(checked, f, &v_args)?.as_scalar()
    }

    fn eval_array_fn(
        &self,
        checked: &CheckedModule,
        f: &CheckedFn,
        args: &[Value],
    ) -> Result<Value, EvalError> {
        let mut slots: Vec<Value> = Vec::with_capacity(f.def.params.len() + f.def.ops.len());
        slots.extend_from_slice(args);

        fn resolve<'a>(arg: Arg, slots: &'a [Value]) -> Cow<'a, Value> {
            match arg {
                Arg::Lit(v) => Cow::Owned(Value::Scalar(v)),
                Arg::Ref(r) => Cow::Borrowed(&slots[r.0 as usize]),
            }
        }

        for op in &f.def.ops {
            let val = match op {
                Op::Id(a) => resolve(*a, &slots).into_owned(),
                Op::Bin { op, a, b } => {
                    runtime_ops::broadcast_bin(*op, &resolve(*a, &slots), &resolve(*b, &slots))?
                }
                Op::Un { op, a } => runtime_ops::broadcast_un(*op, &resolve(*a, &slots)),
                Op::Sel { cond, t, f } => runtime_ops::broadcast_sel(
                    &resolve(*cond, &slots),
                    &resolve(*t, &slots),
                    &resolve(*f, &slots),
                )?,
                Op::Iota(n) => {
                    let len = resolve(*n, &slots).as_scalar()?.max(0) as usize;
                    Value::Vec1((0..len as i64).collect())
                }
                Op::Fill { len, val } => {
                    let n = resolve(*len, &slots).as_scalar()?.max(0) as usize;
                    let v = resolve(*val, &slots).as_scalar()?;
                    Value::Vec1(vec![v; n])
                }
                Op::Len(a) => Value::Scalar(resolve(*a, &slots).as_vec1()?.len() as i64),
                Op::Rows(a) => Value::Scalar(resolve(*a, &slots).as_mat2()?.0 as i64),
                Op::Cols(a) => Value::Scalar(resolve(*a, &slots).as_mat2()?.1 as i64),
                Op::At { arr, idx, default } => {
                    let a = resolve(*arr, &slots);
                    let xs = a.as_vec1()?;
                    let i = resolve(*idx, &slots).as_scalar()?;
                    let d = resolve(*default, &slots).as_scalar()?;
                    if i >= 0 && (i as usize) < xs.len() {
                        Value::Scalar(xs[i as usize])
                    } else {
                        Value::Scalar(d)
                    }
                }
                Op::At2 {
                    arr,
                    r,
                    c,
                    default,
                } => {
                    let a = resolve(*arr, &slots);
                    let (rows, cols, data) = a.as_mat2()?;
                    let rv = resolve(*r, &slots).as_scalar()?;
                    let cv = resolve(*c, &slots).as_scalar()?;
                    let d = resolve(*default, &slots).as_scalar()?;
                    if rv >= 0 && cv >= 0 && (rv as usize) < rows && (cv as usize) < cols {
                        Value::Scalar(data[(rv as usize) * cols + (cv as usize)])
                    } else {
                        Value::Scalar(d)
                    }
                }
                Op::Slice { arr, start, len } => {
                    let a = resolve(*arr, &slots);
                    let xs = a.as_vec1()?;
                    let s = resolve(*start, &slots).as_scalar()?.max(0) as usize;
                    let l = resolve(*len, &slots).as_scalar()?.max(0) as usize;
                    let s_clamped = s.min(xs.len());
                    let e_clamped = s_clamped.saturating_add(l).min(xs.len());
                    Value::Vec1(xs[s_clamped..e_clamped].to_vec())
                }
                Op::Shift1 { arr, delta, fill } => {
                    let a = resolve(*arr, &slots);
                    let xs = a.as_vec1()?;
                    let fv = resolve(*fill, &slots).as_scalar()?;
                    Value::Vec1(runtime_ops::shift1(xs, *delta, fv))
                }
                Op::Shift2 { arr, dr, dc, fill } => {
                    let a = resolve(*arr, &slots);
                    let (rows, cols, data) = a.as_mat2()?;
                    let fv = resolve(*fill, &slots).as_scalar()?;
                    Value::Mat2 {
                        rows,
                        cols,
                        data: runtime_ops::shift2(rows, cols, data, *dr, *dc, fv),
                    }
                }
                Op::WinSum1 { width, arr } => {
                    let a = resolve(*arr, &slots);
                    let xs = a.as_vec1()?;
                    Value::Vec1(runtime_ops::win_sum1(*width, xs))
                }
                Op::WinSum2 { kh, kw, arr } => {
                    let a = resolve(*arr, &slots);
                    let (rows, cols, data) = a.as_mat2()?;
                    Value::Mat2 {
                        rows,
                        cols,
                        data: runtime_ops::win_sum2(*kh, *kw, rows, cols, data),
                    }
                }
                Op::Rev(a) => {
                    let av = resolve(*a, &slots);
                    let mut v = av.as_vec1()?.to_vec();
                    v.reverse();
                    Value::Vec1(v)
                }
                Op::Sort(a) => {
                    let av = resolve(*a, &slots);
                    let mut v = av.as_vec1()?.to_vec();
                    v.sort_unstable();
                    Value::Vec1(v)
                }
                Op::Keep { mask, arr } => {
                    let mv = resolve(*mask, &slots);
                    let av = resolve(*arr, &slots);
                    let m = mv.as_vec1()?;
                    let a = av.as_vec1()?;
                    if m.len() != a.len() {
                        return Err(EvalError::ShapeMismatch("keep len mismatch".into()));
                    }
                    Value::Vec1(
                        m.iter()
                            .zip(a.iter())
                            .filter_map(|(&k, &x)| if k != 0 { Some(x) } else { None })
                            .collect(),
                    )
                }
                Op::Where(a) => {
                    let av = resolve(*a, &slots);
                    let xs = av.as_vec1()?;
                    Value::Vec1(
                        xs.iter()
                            .enumerate()
                            .filter_map(|(i, &x)| if x != 0 { Some(i as i64) } else { None })
                            .collect(),
                    )
                }
                Op::Hist { arr, bins } => {
                    let av = resolve(*arr, &slots);
                    let xs = av.as_vec1()?;
                    let nb = resolve(*bins, &slots).as_scalar()?.max(0) as usize;
                    let mut counts = vec![0i64; nb];
                    for &x in xs {
                        if x >= 0 && (x as usize) < nb {
                            counts[x as usize] += 1;
                        }
                    }
                    Value::Vec1(counts)
                }
                Op::Sum(a) => match &*resolve(*a, &slots) {
                    Value::Vec1(xs) => {
                        Value::Scalar(xs.iter().copied().fold(0i64, i64::wrapping_add))
                    }
                    Value::Mat2 { data, .. } => {
                        Value::Scalar(data.iter().copied().fold(0i64, i64::wrapping_add))
                    }
                    Value::Scalar(v) => Value::Scalar(*v),
                },
                Op::SumRows(a) => {
                    let av = resolve(*a, &slots);
                    let (rows, cols, data) = av.as_mat2()?;
                    let mut out = Vec::with_capacity(rows);
                    for r in 0..rows {
                        let s = data[r * cols..(r + 1) * cols]
                            .iter()
                            .copied()
                            .fold(0i64, i64::wrapping_add);
                        out.push(s);
                    }
                    Value::Vec1(out)
                }
                Op::SumCols(a) => {
                    let av = resolve(*a, &slots);
                    let (rows, cols, data) = av.as_mat2()?;
                    let mut out = vec![0i64; cols];
                    for r in 0..rows {
                        for c in 0..cols {
                            out[c] = out[c].wrapping_add(data[r * cols + c]);
                        }
                    }
                    Value::Vec1(out)
                }
                Op::Prod(a) => match &*resolve(*a, &slots) {
                    Value::Vec1(xs) => {
                        Value::Scalar(xs.iter().copied().fold(1i64, i64::wrapping_mul))
                    }
                    Value::Mat2 { data, .. } => {
                        Value::Scalar(data.iter().copied().fold(1i64, i64::wrapping_mul))
                    }
                    Value::Scalar(v) => Value::Scalar(*v),
                },
                Op::Amin(a) => match &*resolve(*a, &slots) {
                    Value::Vec1(xs) => Value::Scalar(xs.iter().copied().min().unwrap_or(0)),
                    Value::Mat2 { data, .. } => {
                        Value::Scalar(data.iter().copied().min().unwrap_or(0))
                    }
                    Value::Scalar(v) => Value::Scalar(*v),
                },
                Op::Amax(a) => match &*resolve(*a, &slots) {
                    Value::Vec1(xs) => Value::Scalar(xs.iter().copied().max().unwrap_or(0)),
                    Value::Mat2 { data, .. } => {
                        Value::Scalar(data.iter().copied().max().unwrap_or(0))
                    }
                    Value::Scalar(v) => Value::Scalar(*v),
                },
                Op::ScanAdd(a) => {
                    let av = resolve(*a, &slots);
                    let xs = av.as_vec1()?;
                    let mut acc = 0i64;
                    let mut out = Vec::with_capacity(xs.len());
                    for &x in xs {
                        acc = acc.wrapping_add(x);
                        out.push(acc);
                    }
                    Value::Vec1(out)
                }
                Op::ScanMax(a) => {
                    let av = resolve(*a, &slots);
                    let xs = av.as_vec1()?;
                    let mut out = Vec::with_capacity(xs.len());
                    let mut acc = i64::MIN;
                    for &x in xs {
                        acc = acc.max(x);
                        out.push(acc);
                    }
                    Value::Vec1(out)
                }
                Op::ScanMin(a) => {
                    let av = resolve(*a, &slots);
                    let xs = av.as_vec1()?;
                    let mut out = Vec::with_capacity(xs.len());
                    let mut acc = i64::MAX;
                    for &x in xs {
                        acc = acc.min(x);
                        out.push(acc);
                    }
                    Value::Vec1(out)
                }
                Op::Dot { a, b } => {
                    let av = resolve(*a, &slots);
                    let bv = resolve(*b, &slots);
                    let xs = av.as_vec1()?;
                    let ys = bv.as_vec1()?;
                    if xs.len() != ys.len() {
                        return Err(EvalError::ShapeMismatch("dot len mismatch".into()));
                    }
                    let s = xs
                        .iter()
                        .zip(ys.iter())
                        .fold(0i64, |acc, (&x, &y)| acc.wrapping_add(x.wrapping_mul(y)));
                    Value::Scalar(s)
                }
                Op::Matmul { a, b } => {
                    let av = resolve(*a, &slots);
                    let bv = resolve(*b, &slots);
                    let (m, k, ad) = av.as_mat2()?;
                    let (k2, n, bd) = bv.as_mat2()?;
                    runtime_ops::matmul(m, k, ad, k2, n, bd)?
                }
                Op::Map { func, arr } => {
                    let target = checked
                        .get_fn(func)
                        .ok_or_else(|| EvalError::UnknownFn(func.clone()))?;
                    let native = self.get_native_scalar(target.content_hash);
                    match &*resolve(*arr, &slots) {
                        Value::Vec1(xs) => {
                            let mut out = Vec::with_capacity(xs.len());
                            for &x in xs {
                                let y = match native {
                                    Some(NativeScalarFn::Arity1(fp)) => fp(x),
                                    _ => self.eval_scalar_helper(checked, func, &[x])?,
                                };
                                out.push(y);
                            }
                            Value::Vec1(out)
                        }
                        Value::Mat2 { rows, cols, data } => {
                            let mut out = Vec::with_capacity(data.len());
                            for &x in data {
                                let y = match native {
                                    Some(NativeScalarFn::Arity1(fp)) => fp(x),
                                    _ => self.eval_scalar_helper(checked, func, &[x])?,
                                };
                                out.push(y);
                            }
                            Value::Mat2 {
                                rows: *rows,
                                cols: *cols,
                                data: out,
                            }
                        }
                        Value::Scalar(x) => Value::Scalar(match native {
                            Some(NativeScalarFn::Arity1(fp)) => fp(*x),
                            _ => self.eval_scalar_helper(checked, func, &[*x])?,
                        }),
                    }
                }
                Op::Zip { func, a, b } => {
                    let target = checked
                        .get_fn(func)
                        .ok_or_else(|| EvalError::UnknownFn(func.clone()))?;
                    let native = self.get_native_scalar(target.content_hash);
                    let call2 = |x: i64, y: i64| -> Result<i64, EvalError> {
                        match native {
                            Some(NativeScalarFn::Arity2(fp)) => Ok(fp(x, y)),
                            _ => self.eval_scalar_helper(checked, func, &[x, y]),
                        }
                    };
                    match (&*resolve(*a, &slots), &*resolve(*b, &slots)) {
                        (Value::Vec1(xs), Value::Vec1(ys)) if xs.len() == ys.len() => {
                            let mut out = Vec::with_capacity(xs.len());
                            for (&x, &y) in xs.iter().zip(ys.iter()) {
                                out.push(call2(x, y)?);
                            }
                            Value::Vec1(out)
                        }
                        (Value::Vec1(xs), Value::Scalar(y)) => {
                            let mut out = Vec::with_capacity(xs.len());
                            for &x in xs {
                                out.push(call2(x, *y)?);
                            }
                            Value::Vec1(out)
                        }
                        (Value::Scalar(x), Value::Vec1(ys)) => {
                            let mut out = Vec::with_capacity(ys.len());
                            for &y in ys {
                                out.push(call2(*x, y)?);
                            }
                            Value::Vec1(out)
                        }
                        (
                            Value::Mat2 {
                                rows: r1,
                                cols: c1,
                                data: d1,
                            },
                            Value::Mat2 {
                                rows: r2,
                                cols: c2,
                                data: d2,
                            },
                        ) if r1 == r2 && c1 == c2 => {
                            let mut out = Vec::with_capacity(d1.len());
                            for (&x, &y) in d1.iter().zip(d2.iter()) {
                                out.push(call2(x, y)?);
                            }
                            Value::Mat2 {
                                rows: *r1,
                                cols: *c1,
                                data: out,
                            }
                        }
                        _ => return Err(EvalError::ShapeMismatch("zip shape mismatch".into())),
                    }
                }
                Op::Fold { func, init, arr } => {
                    let target = checked
                        .get_fn(func)
                        .ok_or_else(|| EvalError::UnknownFn(func.clone()))?;
                    let native = self.get_native_scalar(target.content_hash);
                    let mut acc = resolve(*init, &slots).as_scalar()?;
                    let av = resolve(*arr, &slots);
                    for &x in av.as_vec1()? {
                        acc = match native {
                            Some(NativeScalarFn::Arity2(fp)) => fp(acc, x),
                            _ => self.eval_scalar_helper(checked, func, &[acc, x])?,
                        };
                    }
                    Value::Scalar(acc)
                }
                Op::Scan { func, init, arr } => {
                    let target = checked
                        .get_fn(func)
                        .ok_or_else(|| EvalError::UnknownFn(func.clone()))?;
                    let native = self.get_native_scalar(target.content_hash);
                    let mut acc = resolve(*init, &slots).as_scalar()?;
                    let av = resolve(*arr, &slots);
                    let xs = av.as_vec1()?;
                    let mut out = Vec::with_capacity(xs.len());
                    for &x in xs {
                        acc = match native {
                            Some(NativeScalarFn::Arity2(fp)) => fp(acc, x),
                            _ => self.eval_scalar_helper(checked, func, &[acc, x])?,
                        };
                        out.push(acc);
                    }
                    Value::Vec1(out)
                }
                Op::Gen { func, len } => {
                    let target = checked
                        .get_fn(func)
                        .ok_or_else(|| EvalError::UnknownFn(func.clone()))?;
                    let native = self.get_native_scalar(target.content_hash);
                    let n = resolve(*len, &slots).as_scalar()?.max(0) as usize;
                    let mut out = Vec::with_capacity(n);
                    for i in 0..n as i64 {
                        let y = match native {
                            Some(NativeScalarFn::Arity1(fp)) => fp(i),
                            _ => self.eval_scalar_helper(checked, func, &[i])?,
                        };
                        out.push(y);
                    }
                    Value::Vec1(out)
                }
                Op::Gen2 { func, rows, cols } => {
                    let target = checked
                        .get_fn(func)
                        .ok_or_else(|| EvalError::UnknownFn(func.clone()))?;
                    let native = self.get_native_scalar(target.content_hash);
                    let r_n = resolve(*rows, &slots).as_scalar()?.max(0) as usize;
                    let c_n = resolve(*cols, &slots).as_scalar()?.max(0) as usize;
                    let mut out = Vec::with_capacity(r_n * c_n);
                    for r in 0..r_n as i64 {
                        for c in 0..c_n as i64 {
                            let y = match native {
                                Some(NativeScalarFn::Arity2(fp)) => fp(r, c),
                                _ => self.eval_scalar_helper(checked, func, &[r, c])?,
                            };
                            out.push(y);
                        }
                    }
                    Value::Mat2 {
                        rows: r_n,
                        cols: c_n,
                        data: out,
                    }
                }
                Op::Fix {
                    max_steps,
                    func,
                    init,
                } => {
                    let target = checked
                        .get_fn(func)
                        .ok_or_else(|| EvalError::UnknownFn(func.clone()))?;
                    let native = self.get_native_scalar(target.content_hash);
                    let mut cur = resolve(*init, &slots).as_scalar()?;
                    for _ in 0..*max_steps {
                        let next = match native {
                            Some(NativeScalarFn::Arity1(fp)) => fp(cur),
                            _ => self.eval_scalar_helper(checked, func, &[cur])?,
                        };
                        if next == cur {
                            break;
                        }
                        cur = next;
                    }
                    Value::Scalar(cur)
                }
                Op::Call { func, args } => {
                    let resolved: Vec<Value> =
                        args.iter().map(|a| resolve(*a, &slots).into_owned()).collect();
                    self.run_fn(checked, func, &resolved)?
                }
                Op::ConstGet { name, idx } => {
                    let i = resolve(*idx, &slots).as_scalar()?;
                    let c = checked
                        .module
                        .consts
                        .iter()
                        .find(|c| c.name == *name)
                        .ok_or_else(|| EvalError::UnknownFn(name.clone()))?;
                    let clamped = i.clamp(0, (c.values.len().saturating_sub(1)) as i64) as usize;
                    Value::Scalar(c.values[clamped])
                }
                Op::ConstLen { name } => {
                    let c = checked
                        .module
                        .consts
                        .iter()
                        .find(|c| c.name == *name)
                        .ok_or_else(|| EvalError::UnknownFn(name.clone()))?;
                    Value::Scalar(c.values.len() as i64)
                }
            };
            slots.push(val);
        }

        slots
            .pop()
            .ok_or_else(|| EvalError::ShapeMismatch("empty function body".into()))
    }

    fn compile_scalar_fn(
        &mut self,
        f: &CheckedFn,
        checked: &CheckedModule,
        name_to_hash: &HashMap<String, ContentHash>,
    ) -> Result<(), EvalError> {
        let mut sig = self.module.make_signature();
        for _ in &f.def.params {
            sig.params.push(AbiParam::new(types::I64));
        }
        sig.returns.push(AbiParam::new(types::I64));

        self.fn_counter += 1;
        let sym_name = format!("u_{}_{}", self.fn_counter, f.content_hash.short_hex());
        let func_id = self
            .module
            .declare_function(&sym_name, Linkage::Local, &sig)
            .map_err(|e| EvalError::Jit(e.to_string()))?;

        let mut ctx = self.module.make_context();
        ctx.func.signature = sig;

        // Pre-declare local FuncRefs for any scalar calls/fix targets (and transitive deps for inlining).
        let mut callees: HashMap<String, FuncRef> = HashMap::new();
        for other in &checked.fns {
            if let Some(h) = name_to_hash.get(&other.def.name)
                && let Some((dep_id, _)) = self.scalar_cache.get(h)
            {
                let fref = self.module.declare_func_in_func(*dep_id, &mut ctx.func);
                callees.insert(other.def.name.clone(), fref);
            }
        }

        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut self.builder_ctx);
            let entry = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.switch_to_block(entry);
            b.seal_block(entry);

            let mut vals: Vec<ClVal> = b.block_params(entry).to_vec();

            let load_arg = |arg: Arg, vals: &[ClVal], b: &mut FunctionBuilder| -> ClVal {
                match arg {
                    Arg::Lit(v) => b.ins().iconst(types::I64, v),
                    Arg::Ref(r) => vals[r.0 as usize],
                }
            };

            for op in &f.def.ops {
                let res = match op {
                    Op::Id(a) => load_arg(*a, &vals, &mut b),
                    Op::Bin { op, a, b: rhs } => {
                        let x = load_arg(*a, &vals, &mut b);
                        let y = load_arg(*rhs, &vals, &mut b);
                        emit_cl_bin(&mut b, *op, x, y)
                    }
                    Op::Un { op, a } => {
                        let x = load_arg(*a, &vals, &mut b);
                        emit_cl_un(&mut b, *op, x)
                    }
                    Op::Sel { cond, t, f: fv } => {
                        let c = load_arg(*cond, &vals, &mut b);
                        let tv = load_arg(*t, &vals, &mut b);
                        let ev = load_arg(*fv, &vals, &mut b);
                        let z = b.ins().iconst(types::I64, 0);
                        let nz = b.ins().icmp(IntCC::NotEqual, c, z);
                        b.ins().select(nz, tv, ev)
                    }
                    Op::Call { func, args } => {
                        let call_args: Vec<_> =
                            args.iter().map(|a| load_arg(*a, &vals, &mut b)).collect();
                        if let Some(cf) = checked.get_fn(func)
                            && is_inlinable_scalar(cf)
                        {
                            emit_scalar_fn_inline(&mut b, cf, &call_args, checked, &callees, 0)
                        } else {
                            let fref = callees[func];
                            let inst = b.ins().call(fref, &call_args);
                            b.inst_results(inst)[0]
                        }
                    }
                    Op::ConstGet { name, idx } => {
                        let iv = load_arg(*idx, &vals, &mut b);
                        let (ptr, len) = self.const_tables[name];
                        emit_const_get(
                            &mut b,
                            self.module.target_config().pointer_type(),
                            ptr,
                            len,
                            iv,
                        )
                    }
                    Op::ConstLen { name } => {
                        let (_, len) = self.const_tables[name];
                        b.ins().iconst(types::I64, len as i64)
                    }
                    Op::Fix {
                        max_steps,
                        func,
                        init,
                    } => {
                        let fref = callees[func];
                        let init_v = load_arg(*init, &vals, &mut b);
                        let max_v = b.ins().iconst(types::I64, *max_steps as i64);
                        let zero = b.ins().iconst(types::I64, 0);

                        let loop_blk = b.create_block();
                        let exit_blk = b.create_block();
                        b.append_block_param(loop_blk, types::I64); // cur
                        b.append_block_param(loop_blk, types::I64); // rem
                        b.append_block_param(exit_blk, types::I64); // final

                        b.ins().jump(loop_blk, &[init_v.into(), max_v.into()]);
                        b.switch_to_block(loop_blk);
                        let cur = b.block_params(loop_blk)[0];
                        let rem = b.block_params(loop_blk)[1];
                        let done_rem = b.ins().icmp(IntCC::SignedLessThanOrEqual, rem, zero);
                        let body_blk = b.create_block();
                        b.ins()
                            .brif(done_rem, exit_blk, &[cur.into()], body_blk, &[]);

                        b.switch_to_block(body_blk);
                        b.seal_block(body_blk);
                        let next = if let Some(cf) = checked.get_fn(func)
                            && is_inlinable_scalar(cf)
                        {
                            emit_scalar_fn_inline(&mut b, cf, &[cur], checked, &callees, 0)
                        } else {
                            let call = b.ins().call(fref, &[cur]);
                            b.inst_results(call)[0]
                        };
                        let same = b.ins().icmp(IntCC::Equal, next, cur);
                        let one = b.ins().iconst(types::I64, 1);
                        let rem_next = b.ins().isub(rem, one);
                        b.ins().brif(
                            same,
                            exit_blk,
                            &[next.into()],
                            loop_blk,
                            &[next.into(), rem_next.into()],
                        );

                        b.seal_block(loop_blk);
                        b.switch_to_block(exit_blk);
                        b.seal_block(exit_blk);
                        b.block_params(exit_blk)[0]
                    }
                    _ => unreachable!("is_native_scalar_eligible guarantees scalar ops only"),
                };
                vals.push(res);
            }

            let ret_val = *vals.last().unwrap();
            b.ins().return_(&[ret_val]);
            b.finalize(self.module.target_config());
        }

        self.module
            .define_function(func_id, &mut ctx)
            .map_err(|e| EvalError::Jit(e.to_string()))?;
        self.module.clear_context(&mut ctx);
        self.module
            .finalize_definitions()
            .map_err(|e| EvalError::Jit(e.to_string()))?;

        let ptr = self.module.get_finalized_function(func_id);
        // SAFETY: `sig` has exactly `f.def.params.len()` i64 params and 1 i64 return using the
        // host C ABI, verified by `is_native_scalar_eligible`.
        #[allow(unsafe_code)]
        let native = unsafe {
            match f.def.params.len() {
                0 => NativeScalarFn::Arity0(std::mem::transmute::<*const u8, extern "C" fn() -> i64>(ptr)),
                1 => NativeScalarFn::Arity1(std::mem::transmute::<*const u8, extern "C" fn(i64) -> i64>(ptr)),
                2 => NativeScalarFn::Arity2(std::mem::transmute::<*const u8, extern "C" fn(i64, i64) -> i64>(ptr)),
                3 => NativeScalarFn::Arity3(std::mem::transmute::<*const u8, extern "C" fn(i64, i64, i64) -> i64>(ptr)),
                4 => NativeScalarFn::Arity4(std::mem::transmute::<*const u8, extern "C" fn(i64, i64, i64, i64) -> i64>(ptr)),
                5 => NativeScalarFn::Arity5(std::mem::transmute::<*const u8, extern "C" fn(i64, i64, i64, i64, i64) -> i64>(ptr)),
                6 => NativeScalarFn::Arity6(std::mem::transmute::<*const u8, extern "C" fn(i64, i64, i64, i64, i64, i64) -> i64>(ptr)),
                _ => return Err(EvalError::Jit("scalar arity > 6 unsupported".into())),
            }
        };

        self.scalar_cache.insert(f.content_hash, (func_id, native));
        Ok(())
    }
}

fn io_cache_key(module_hash: ContentHash, io_name: &str) -> ContentHash {
    let mut bytes = Vec::with_capacity(64 + 1 + io_name.len());
    bytes.extend_from_slice(module_hash.full_hex().as_bytes());
    bytes.push(b':');
    bytes.extend_from_slice(io_name.as_bytes());
    ContentHash::hash_bytes("io_native", &bytes)
}

pub(crate) fn is_inlinable_scalar(f: &CheckedFn) -> bool {
    is_native_scalar_eligible(f)
        && f.def.ops.len() <= 64
        && f.def.ops.iter().all(|op| {
            !matches!(
                op,
                Op::Fix { .. } | Op::ConstGet { .. } | Op::ConstLen { .. }
            )
        })
}

pub(crate) fn emit_scalar_fn_inline(
    b: &mut FunctionBuilder,
    f: &CheckedFn,
    param_vals: &[ClVal],
    checked: &CheckedModule,
    callees: &HashMap<String, FuncRef>,
    depth: usize,
) -> ClVal {
    let mut vals: Vec<ClVal> = Vec::with_capacity(f.def.params.len() + f.def.ops.len());
    vals.extend_from_slice(param_vals);
    let load_arg = |arg: Arg, vals: &[ClVal], b: &mut FunctionBuilder| -> ClVal {
        match arg {
            Arg::Lit(v) => b.ins().iconst(types::I64, v),
            Arg::Ref(r) => vals[r.0 as usize],
        }
    };
    for op in &f.def.ops {
        let res = match op {
            Op::Id(a) => load_arg(*a, &vals, b),
            Op::Bin { op, a, b: rhs } => {
                let x = load_arg(*a, &vals, b);
                let y = load_arg(*rhs, &vals, b);
                emit_cl_bin(b, *op, x, y)
            }
            Op::Un { op, a } => {
                let x = load_arg(*a, &vals, b);
                emit_cl_un(b, *op, x)
            }
            Op::Sel { cond, t, f: fv } => {
                let c = load_arg(*cond, &vals, b);
                let tv = load_arg(*t, &vals, b);
                let ev = load_arg(*fv, &vals, b);
                let z = b.ins().iconst(types::I64, 0);
                let nz = b.ins().icmp(IntCC::NotEqual, c, z);
                b.ins().select(nz, tv, ev)
            }
            Op::Call { func, args } => {
                let cargs: Vec<_> = args.iter().map(|a| load_arg(*a, &vals, b)).collect();
                if depth < 4
                    && let Some(cf) = checked.get_fn(func)
                    && is_inlinable_scalar(cf)
                {
                    emit_scalar_fn_inline(b, cf, &cargs, checked, callees, depth + 1)
                } else {
                    let fref = callees[func];
                    let inst = b.ins().call(fref, &cargs);
                    b.inst_results(inst)[0]
                }
            }
            _ => unreachable!("is_inlinable_scalar checked"),
        };
        vals.push(res);
    }
    *vals.last().unwrap()
}

pub(crate) fn emit_cl_un(b: &mut FunctionBuilder, op: UnOp, x: ClVal) -> ClVal {
    match op {
        UnOp::Neg => b.ins().ineg(x),
        UnOp::Abs => b.ins().iabs(x),
        UnOp::Not => {
            let z = b.ins().iconst(types::I64, 0);
            let cmp = b.ins().icmp(IntCC::Equal, x, z);
            b.ins().uextend(types::I64, cmp)
        }
    }
}

fn stmts_use_hotswap(stmts: &[ultra_ir::IoStmt]) -> bool {
    for s in stmts {
        match s {
            ultra_ir::IoStmt::Let {
                expr: ultra_ir::IoExpr::HotswapPoll,
                ..
            }
            | ultra_ir::IoStmt::Set {
                expr: ultra_ir::IoExpr::HotswapPoll,
                ..
            }
            | ultra_ir::IoStmt::Expr(ultra_ir::IoExpr::HotswapPoll) => return true,
            ultra_ir::IoStmt::If {
                body, else_body, ..
            } if stmts_use_hotswap(body) || stmts_use_hotswap(else_body) => return true,
            ultra_ir::IoStmt::While { body, .. }
            | ultra_ir::IoStmt::ForRange { body, .. }
            | ultra_ir::IoStmt::ForTbl { body, .. }
                if stmts_use_hotswap(body) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn is_native_scalar_eligible(f: &CheckedFn) -> bool {
    if f.def.params.len() > 6 || f.def.ret.rank() != 0 {
        return false;
    }
    if f.def.params.iter().any(|p| p.rank() != 0) {
        return false;
    }
    f.def.ops.iter().all(|op| {
        matches!(
            op,
            Op::Id(_)
                | Op::Bin { .. }
                | Op::Un { .. }
                | Op::Sel { .. }
                | Op::Call { .. }
                | Op::Fix { .. }
                | Op::ConstGet { .. }
                | Op::ConstLen { .. }
        )
    })
}

pub(crate) fn emit_const_get(
    b: &mut FunctionBuilder,
    ptr_ty: types::Type,
    ptr: *const i64,
    len: usize,
    idx: ClVal,
) -> ClVal {
    let zero = b.ins().iconst(types::I64, 0);
    let max_i = b.ins().iconst(types::I64, len.saturating_sub(1) as i64);
    let lt0 = b.ins().icmp(IntCC::SignedLessThan, idx, zero);
    let idx1 = b.ins().select(lt0, zero, idx);
    let gt_max = b.ins().icmp(IntCC::SignedGreaterThan, idx1, max_i);
    let clamped = b.ins().select(gt_max, max_i, idx1);
    let off = b.ins().ishl_imm_u(clamped, 3);
    let base = b.ins().iconst(types::I64, ptr as usize as i64);
    let addr_i64 = b.ins().iadd(base, off);
    let addr = if ptr_ty == types::I64 {
        addr_i64
    } else {
        b.ins().ireduce(ptr_ty, addr_i64)
    };
    b.ins()
        .load(types::I64, cranelift_codegen::ir::MemFlagsData::new(), addr, 0)
}

fn scalar_deps(f: &CheckedFn) -> Vec<String> {
    let mut deps = Vec::new();
    for op in &f.def.ops {
        match op {
            Op::Call { func, .. } | Op::Fix { func, .. } => deps.push(func.clone()),
            _ => {}
        }
    }
    deps
}

pub(crate) fn emit_cl_bin(
    b: &mut FunctionBuilder,
    op: BinOp,
    x: ClVal,
    y: ClVal,
) -> ClVal {
    match op {
        BinOp::Add => b.ins().iadd(x, y),
        BinOp::Sub => b.ins().isub(x, y),
        BinOp::Mul => b.ins().imul(x, y),
        BinOp::Div | BinOp::Divz => {
            // Branchless safe divisor: replace 0 with 1, then zero result if y == 0 (never traps!).
            let zero = b.ins().iconst(types::I64, 0);
            let one = b.ins().iconst(types::I64, 1);
            let is_zero = b.ins().icmp(IntCC::Equal, y, zero);
            let safe_y = b.ins().select(is_zero, one, y);
            // Also guard i64::MIN / -1 trap.
            let min_v = b.ins().iconst(types::I64, i64::MIN);
            let neg1 = b.ins().iconst(types::I64, -1);
            let is_min = b.ins().icmp(IntCC::Equal, x, min_v);
            let is_neg1 = b.ins().icmp(IntCC::Equal, safe_y, neg1);
            let overflow = b.ins().band(is_min, is_neg1);
            let final_y = b.ins().select(overflow, one, safe_y);
            let q = b.ins().sdiv(x, final_y);
            let q2 = b.ins().select(overflow, min_v, q);
            b.ins().select(is_zero, zero, q2)
        }
        BinOp::Rem => {
            let zero = b.ins().iconst(types::I64, 0);
            let one = b.ins().iconst(types::I64, 1);
            let is_zero = b.ins().icmp(IntCC::Equal, y, zero);
            let safe_y = b.ins().select(is_zero, one, y);
            let min_v = b.ins().iconst(types::I64, i64::MIN);
            let neg1 = b.ins().iconst(types::I64, -1);
            let is_min = b.ins().icmp(IntCC::Equal, x, min_v);
            let is_neg1 = b.ins().icmp(IntCC::Equal, safe_y, neg1);
            let overflow = b.ins().band(is_min, is_neg1);
            let final_y = b.ins().select(overflow, one, safe_y);
            let r = b.ins().srem(x, final_y);
            let r2 = b.ins().select(overflow, zero, r);
            b.ins().select(is_zero, zero, r2)
        }
        BinOp::Mod => {
            let zero = b.ins().iconst(types::I64, 0);
            let one = b.ins().iconst(types::I64, 1);
            let is_zero = b.ins().icmp(IntCC::Equal, y, zero);
            let safe_y = b.ins().select(is_zero, one, y);
            let r = b.ins().srem(x, safe_y);
            let is_neg = b.ins().icmp(IntCC::SignedLessThan, r, zero);
            let adj = b.ins().iadd(r, safe_y);
            let res = b.ins().select(is_neg, adj, r);
            b.ins().select(is_zero, zero, res)
        }
        BinOp::Min => b.ins().smin(x, y),
        BinOp::Max => b.ins().smax(x, y),
        BinOp::Eq => {
            let c = b.ins().icmp(IntCC::Equal, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Ne => {
            let c = b.ins().icmp(IntCC::NotEqual, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Lt => {
            let c = b.ins().icmp(IntCC::SignedLessThan, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Le => {
            let c = b.ins().icmp(IntCC::SignedLessThanOrEqual, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Gt => {
            let c = b.ins().icmp(IntCC::SignedGreaterThan, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Ge => {
            let c = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::And => b.ins().band(x, y),
        BinOp::Or => b.ins().bor(x, y),
        BinOp::Xor => b.ins().bxor(x, y),
        BinOp::Shl => b.ins().ishl(x, y),
        BinOp::Shr => b.ins().sshr(x, y),
        BinOp::Ushr => b.ins().ushr(x, y),
        BinOp::Ult => {
            let c = b.ins().icmp(IntCC::UnsignedLessThan, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Ule => {
            let c = b.ins().icmp(IntCC::UnsignedLessThanOrEqual, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Ugt => {
            let c = b.ins().icmp(IntCC::UnsignedGreaterThan, x, y);
            b.ins().uextend(types::I64, c)
        }
        BinOp::Uge => {
            let c = b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, x, y);
            b.ins().uextend(types::I64, c)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultra_check::check_module;
    use ultra_ir::parse_module;

    #[test]
    fn jits_scalar_array_and_runs_game_of_life_blinker() {
        let src = r#"
fn sq (i64) -> i64
mul @0 @0

fn sum_sq ([N]i64) -> i64
map sq @0
sum @1

fn life ([H,W]0..1) -> [H,W]0..1
win_sum2 3 3 @0
sub @1 @0
eq @2 3
eq @2 2
and @0 @4
or @3 @5
"#;
        let checked = check_module(parse_module(src).unwrap()).unwrap();
        let mut jit = UltraJit::new().unwrap();
        let stats = jit.compile_module(&checked).unwrap();
        // Both `sq` (scalar) and `sum_sq` (fused 1D array kernel) compile natively!
        assert_eq!(stats.newly_compiled_native, 2);

        let r = jit
            .run_fn(&checked, "sum_sq", &[Value::Vec1(vec![1, 2, 3, 4])])
            .unwrap();
        assert_eq!(r, Value::Scalar(30));

        // 3x3 vertical blinker -> horizontal blinker
        let blinker = Value::Mat2 {
            rows: 3,
            cols: 3,
            data: vec![0, 1, 0, 0, 1, 0, 0, 1, 0],
        };
        let next = jit.run_fn(&checked, "life", &[blinker]).unwrap();
        assert_eq!(
            next,
            Value::Mat2 {
                rows: 3,
                cols: 3,
                data: vec![0, 0, 0, 1, 1, 1, 0, 0, 0]
            }
        );
    }

    #[test]
    fn jits_simd_array_kernel_even_odd_and_empty() {
        let src = r#"
fn batched_dp_step (diag:[N]i64, up:[N]i64, left:[N]i64, ca:[N]i64, cb:[N]i64) -> [N]i64
neq = ne ca cb
sub_c = add diag neq
u1 = add up 1
l1 = add left 1
m1 = min sub_c u1
min m1 l1

fn sum_min_vec (a:[N]i64, b:[N]i64) -> i64
m = min a b
sum m
"#;
        let checked = check_module(parse_module(src).unwrap()).unwrap();
        let mut jit = UltraJit::new().unwrap();
        jit.compile_module(&checked).unwrap();

        let step_f = checked.get_fn("batched_dp_step").unwrap();
        let ak = jit.get_native_array(step_f.content_hash).unwrap();
        assert!(ak.simd_vectorized, "batched_dp_step should auto-vectorize with I64X2");

        for len in [0usize, 1, 2, 3, 7, 16, 33] {
            let diag: Vec<i64> = (0..len as i64).map(|i| (i * 3) % 10).collect();
            let up: Vec<i64> = (0..len as i64).map(|i| (i * 5 + 1) % 10).collect();
            let left: Vec<i64> = (0..len as i64).map(|i| (i * 7 + 2) % 10).collect();
            let ca: Vec<i64> = (0..len as i64).map(|i| i % 4).collect();
            let cb: Vec<i64> = (0..len as i64).map(|i| (i + 1) % 4).collect();
            let args = vec![
                Value::Vec1(diag),
                Value::Vec1(up),
                Value::Vec1(left),
                Value::Vec1(ca),
                Value::Vec1(cb),
            ];
            let got = jit.run_fn(&checked, "batched_dp_step", &args).unwrap();
            let expected = jit.eval_array_fn(&checked, step_f, &args).unwrap();
            assert_eq!(got, expected, "SIMD mismatch at len={len}");
        }

        let sm_f = checked.get_fn("sum_min_vec").unwrap();
        let ak2 = jit.get_native_array(sm_f.content_hash).unwrap();
        assert!(ak2.simd_vectorized);
        for len in [0usize, 1, 2, 5, 17] {
            let a: Vec<i64> = (0..len as i64).map(|i| i - 5).collect();
            let b: Vec<i64> = (0..len as i64).map(|i| 3 - i).collect();
            let args = vec![Value::Vec1(a), Value::Vec1(b)];
            assert_eq!(
                jit.run_fn(&checked, "sum_min_vec", &args).unwrap(),
                jit.eval_array_fn(&checked, sm_f, &args).unwrap()
            );
        }
    }

    #[test]
    fn jits_fused_dp_row_and_pipeline_levenshtein() {
        let src = r#"
fn dp_row (prev:[5]i64, b_pad:[5]i64, idx:[5]i64, ca:i64, row_i:i64) -> [5]i64
prev_left = shift1 prev 1 999999
cost = ne b_pad ca
diag = add prev_left cost
up = add prev 1
u0 = min diag up
is0 = eq idx 0
u = sel is0 row_i u0
u_adj = sub u idx
sm = scan_min u_adj
add sm idx

fn lev4 (a:[4]i64, b_pad:[5]i64) -> i64
idx = iota 5
r0 = id idx
c0 = at a 0 0
r1 = call dp_row r0 b_pad idx c0 1
c1 = at a 1 0
r2 = call dp_row r1 b_pad idx c1 2
c2 = at a 2 0
r3 = call dp_row r2 b_pad idx c2 3
c3 = at a 3 0
r4 = call dp_row r3 b_pad idx c3 4
at r4 4 0
"#;
        let checked = check_module(parse_module(src).unwrap()).unwrap();
        let mut jit = UltraJit::new().unwrap();
        jit.compile_module(&checked).unwrap();

        let dp_f = checked.get_fn("dp_row").unwrap();
        assert!(jit.get_native_array(dp_f.content_hash).is_some());
        let lev_f = checked.get_fn("lev4").unwrap();
        assert!(jit.get_native_pipeline(lev_f.content_hash).is_some());

        // "kitt" vs "sitt" -> 1; "abcd" vs "wxyz" -> 4; "abac" vs "baca" -> 2
        let cases = [
            (vec![107, 105, 116, 116], vec![-1, 115, 105, 116, 116], 1),
            (vec![97, 98, 99, 100], vec![-1, 119, 120, 121, 122], 4),
            (vec![97, 98, 97, 99], vec![-1, 98, 97, 99, 97], 2),
        ];
        for (a, b_pad, want) in cases {
            let args = vec![Value::Vec1(a), Value::Vec1(b_pad)];
            let got = jit.run_fn(&checked, "lev4", &args).unwrap();
            let interp = jit.eval_array_fn(&checked, lev_f, &args).unwrap();
            assert_eq!(got, Value::Scalar(want));
            assert_eq!(got, interp);
        }
    }

    #[test]
    fn jits_native_compute_io_routine() {
        let src = r#"
fn add1 (x:i64) -> i64
add x 1

io sum_range (n)
acc = 0
for_range i 0 n
  inc = call add1 i
  set acc add acc inc
end
id acc
"#;
        let checked = check_module(parse_module(src).unwrap()).unwrap();
        let mut jit = UltraJit::new().unwrap();
        jit.compile_module(&checked).unwrap();

        let mod_hash = checked.module.content_hash();
        let native_io = jit.get_native_io(mod_hash, "sum_range").expect("io should compile natively");
        let args = [10i64];
        let res = native_io(args.as_ptr());
        assert_eq!(res, 55); // sum(1..=10)
    }
}
