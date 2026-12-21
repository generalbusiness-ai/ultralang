//! Cranelift native JIT compiler for 1D array kernels (`[N]i64`).
//!
//! Supports two general-purpose native compilation tiers:
//! 1. **Fused Single-Pass 1D Kernels** (`NativeArrayKernel`): fuses elementwise ops, `iota`,
//!    `fill`, `shift1` (delta 0..=4), `scan_add`/`scan_min`/`scan_max`/`scan`, `map`/`zip`,
//!    `sum`/`prod`/`amin`/`amax`/`dot`/`fold` into a single zero-allocation native loop.
//!    Automatically emits **128-bit SIMD (`types::I64X2`, AArch64 NEON / x86 SSE2)** for
//!    dependency-free elementwise and reduction kernels with a scalar tail.
//! 2. **Multi-Stage 1D Pipelines** (`NativePipelineKernel`): compiles functions orchestrating
//!    multiple native 1D kernels (`call`, `iota`, `fill`, `at`, scalar ops) using liveness-based
//!    stack-slot ping-pong buffer reuse (zero heap allocations).

use crate::{EvalError, emit_cl_bin, emit_cl_un, emit_scalar_fn_inline, is_inlinable_scalar};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    AbiParam, FuncRef, InstBuilder, MemFlagsData, StackSlot, StackSlotData, StackSlotKind,
    Value as ClVal, types,
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::JITModule;
use cranelift_module::{FuncId, Linkage, Module as ClModule};
use std::collections::HashMap;
use ultra_check::{CheckedFn, CheckedModule};
use ultra_ir::{Arg, BinOp, ContentHash, Dim, Op, Ty, UnOp};

/// Native compiled Class A fused 1D kernel:
/// `args: *const i64` (scalar values or `*const i64` pointers for 1D params),
/// `len: i64` (shared 1D domain length),
/// `out_ptr: *mut i64` (caller-provided output buffer when `returns_vec1 == true`).
pub type NativeArrayFn = extern "C" fn(*const i64, i64, *mut i64) -> i64;

#[derive(Debug, Clone)]
pub struct CompiledArrayKernel {
    pub func_id: FuncId,
    pub ptr: NativeArrayFn,
    pub returns_vec1: bool,
    pub simd_vectorized: bool,
    /// Indices of parameters that are 1D arrays (all must share the same runtime length).
    pub vec1_param_indices: Vec<usize>,
    /// If there are no 1D params, optional constant output length from `iota`/`fill`.
    pub fixed_len: Option<usize>,
}

/// Native compiled Class B multi-stage 1D pipeline:
/// `args: *const i64` (scalar values or `*const i64` pointers for 1D params),
/// `lens: *const i64` (runtime length for each param; 0 for scalars),
/// `out_ptr: *mut i64` (caller-provided output buffer if returning Vec1).
pub type NativePipelineFn = extern "C" fn(*const i64, *const i64, *mut i64) -> i64;

#[derive(Debug, Clone)]
pub struct CompiledPipelineKernel {
    pub func_id: FuncId,
    pub ptr: NativePipelineFn,
    pub returns_vec1: bool,
    pub fixed_ret_len: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotPhase {
    /// Available before the loop (scalar param, `len`, or pre-loop scalar op).
    PreScalar,
    /// Per-element value inside the fused `j = 0..len` loop.
    InLoopVec,
    /// Scalar accumulator reduced across the loop, available after loop exit.
    Reduction,
    /// Scalar computed after the loop from reduction(s) and/or pre-loop scalars.
    PostScalar,
}

pub(crate) struct FusedAnalysis {
    pub phases: Vec<SlotPhase>,
    pub simd_ok: bool,
    pub vec1_params: Vec<usize>,
    pub fixed_len: Option<usize>,
}

/// Checks if `f` can be compiled as a Class A single-pass fused 1D kernel, and whether
/// it can use 128-bit `I64X2` SIMD auto-vectorization.
pub(crate) fn analyze_fused_1d(
    f: &CheckedFn,
    checked: &CheckedModule,
    scalar_ids: &HashMap<ContentHash, FuncId>,
) -> Option<FusedAnalysis> {
    if f.def.ret.rank() > 1 || f.def.params.iter().any(|p| p.rank() > 1) {
        return None;
    }
    // Must actually touch 1D arrays (pure scalar fns use compile_scalar_fn).
    let has_any_vec1 = f.slot_types.iter().any(|t| t.rank() == 1);
    if !has_any_vec1 {
        return None;
    }

    // All 1D array params must have compatible single-domain dimension.
    let mut domain_dim: Option<Dim> = None;
    let mut vec1_params = Vec::new();
    for (i, p) in f.def.params.iter().enumerate() {
        if let Ty::Arr1(d, _) = p {
            vec1_params.push(i);
            if let Some(ref existing) = domain_dim {
                if existing != d {
                    return None;
                }
            } else {
                domain_dim = Some(d.clone());
            }
        }
    }

    let mut phases: Vec<SlotPhase> = Vec::with_capacity(f.slot_types.len());
    for p in &f.def.params {
        phases.push(if p.rank() == 1 {
            SlotPhase::InLoopVec
        } else {
            SlotPhase::PreScalar
        });
    }

    let arg_phase = |arg: Arg, phases: &[SlotPhase]| -> SlotPhase {
        match arg {
            Arg::Lit(_) => SlotPhase::PreScalar,
            Arg::Ref(r) => phases[r.0 as usize],
        }
    };

    let mut simd_ok = true;
    let mut fixed_len: Option<usize> = match domain_dim {
        Some(Dim::Const(n)) => Some(n),
        _ => None,
    };

    for (op_idx, op) in f.def.ops.iter().enumerate() {
        let out_ty = &f.slot_types[f.def.params.len() + op_idx];
        let phase = match op {
            Op::Id(a) => arg_phase(*a, &phases),
            Op::Bin { op: bop, a, b } => {
                let pa = arg_phase(*a, &phases);
                let pb = arg_phase(*b, &phases);
                let is_vec = pa == SlotPhase::InLoopVec || pb == SlotPhase::InLoopVec;
                if is_vec {
                    if matches!(pa, SlotPhase::Reduction | SlotPhase::PostScalar)
                        || matches!(pb, SlotPhase::Reduction | SlotPhase::PostScalar)
                    {
                        return None;
                    }
                    if !is_simd_binop(*bop) {
                        simd_ok = false;
                    }
                    SlotPhase::InLoopVec
                } else if matches!(pa, SlotPhase::Reduction | SlotPhase::PostScalar)
                    || matches!(pb, SlotPhase::Reduction | SlotPhase::PostScalar)
                {
                    SlotPhase::PostScalar
                } else {
                    SlotPhase::PreScalar
                }
            }
            Op::Un { op: uop, a } => {
                let pa = arg_phase(*a, &phases);
                match pa {
                    SlotPhase::InLoopVec => {
                        if !is_simd_unop(*uop) {
                            simd_ok = false;
                        }
                        SlotPhase::InLoopVec
                    }
                    SlotPhase::Reduction | SlotPhase::PostScalar => SlotPhase::PostScalar,
                    SlotPhase::PreScalar => SlotPhase::PreScalar,
                }
            }
            Op::Sel { cond, t, f: fv } => {
                let pc = arg_phase(*cond, &phases);
                let pt = arg_phase(*t, &phases);
                let pf = arg_phase(*fv, &phases);
                let any_vec = pc == SlotPhase::InLoopVec
                    || pt == SlotPhase::InLoopVec
                    || pf == SlotPhase::InLoopVec;
                let any_post = matches!(pc, SlotPhase::Reduction | SlotPhase::PostScalar)
                    || matches!(pt, SlotPhase::Reduction | SlotPhase::PostScalar)
                    || matches!(pf, SlotPhase::Reduction | SlotPhase::PostScalar);
                if any_vec && any_post {
                    return None;
                }
                if any_vec {
                    SlotPhase::InLoopVec
                } else if any_post {
                    SlotPhase::PostScalar
                } else {
                    SlotPhase::PreScalar
                }
            }
            Op::Len(a) => {
                if arg_phase(*a, &phases) != SlotPhase::InLoopVec {
                    return None;
                }
                SlotPhase::PreScalar
            }
            Op::Iota(n) => {
                if arg_phase(*n, &phases) != SlotPhase::PreScalar {
                    return None;
                }
                if let Ty::Arr1(d, _) = out_ty {
                    if let Some(ref existing) = domain_dim {
                        if existing != d {
                            return None;
                        }
                    } else {
                        domain_dim = Some(d.clone());
                    }
                    if let Dim::Const(k) = d {
                        fixed_len = Some(*k);
                    }
                }
                SlotPhase::InLoopVec
            }
            Op::Fill { len, val } => {
                if arg_phase(*len, &phases) != SlotPhase::PreScalar
                    || arg_phase(*val, &phases) != SlotPhase::PreScalar
                {
                    return None;
                }
                if let Ty::Arr1(d, _) = out_ty {
                    if let Some(ref existing) = domain_dim {
                        if existing != d {
                            return None;
                        }
                    } else {
                        domain_dim = Some(d.clone());
                    }
                    if let Dim::Const(k) = d {
                        fixed_len = Some(*k);
                    }
                }
                SlotPhase::InLoopVec
            }
            Op::Shift1 { arr, delta, fill } => {
                if *delta < 0 || *delta > 4 {
                    return None;
                }
                if arg_phase(*arr, &phases) != SlotPhase::InLoopVec
                    || arg_phase(*fill, &phases) != SlotPhase::PreScalar
                {
                    return None;
                }
                simd_ok = false;
                SlotPhase::InLoopVec
            }
            Op::ScanAdd(a) | Op::ScanMin(a) | Op::ScanMax(a) => {
                if arg_phase(*a, &phases) != SlotPhase::InLoopVec {
                    return None;
                }
                simd_ok = false;
                SlotPhase::InLoopVec
            }
            Op::Sum(a) | Op::Amin(a) | Op::Amax(a) => {
                if arg_phase(*a, &phases) != SlotPhase::InLoopVec {
                    return None;
                }
                SlotPhase::Reduction
            }
            Op::Prod(a) => {
                if arg_phase(*a, &phases) != SlotPhase::InLoopVec {
                    return None;
                }
                simd_ok = false;
                SlotPhase::Reduction
            }
            Op::Dot { a, b } => {
                if arg_phase(*a, &phases) != SlotPhase::InLoopVec
                    || arg_phase(*b, &phases) != SlotPhase::InLoopVec
                {
                    return None;
                }
                simd_ok = false; // i64x2 imul isn't single-inst on NEON
                SlotPhase::Reduction
            }
            Op::Map { func, arr } => {
                if arg_phase(*arr, &phases) != SlotPhase::InLoopVec {
                    return None;
                }
                let cf = checked.get_fn(func)?;
                if !scalar_ids.contains_key(&cf.content_hash) || cf.def.params.len() != 1 {
                    return None;
                }
                if !is_simd_scalar_fn(cf) {
                    simd_ok = false;
                }
                SlotPhase::InLoopVec
            }
            Op::Zip { func, a, b } => {
                let pa = arg_phase(*a, &phases);
                let pb = arg_phase(*b, &phases);
                if matches!(pa, SlotPhase::Reduction | SlotPhase::PostScalar)
                    || matches!(pb, SlotPhase::Reduction | SlotPhase::PostScalar)
                {
                    return None;
                }
                if pa != SlotPhase::InLoopVec && pb != SlotPhase::InLoopVec {
                    return None;
                }
                let cf = checked.get_fn(func)?;
                if !scalar_ids.contains_key(&cf.content_hash) || cf.def.params.len() != 2 {
                    return None;
                }
                if !is_simd_scalar_fn(cf) {
                    simd_ok = false;
                }
                SlotPhase::InLoopVec
            }
            Op::Fold { func, init, arr } => {
                if arg_phase(*init, &phases) != SlotPhase::PreScalar
                    || arg_phase(*arr, &phases) != SlotPhase::InLoopVec
                {
                    return None;
                }
                let cf = checked.get_fn(func)?;
                if !scalar_ids.contains_key(&cf.content_hash) || cf.def.params.len() != 2 {
                    return None;
                }
                simd_ok = false;
                SlotPhase::Reduction
            }
            Op::Scan { func, init, arr } => {
                if arg_phase(*init, &phases) != SlotPhase::PreScalar
                    || arg_phase(*arr, &phases) != SlotPhase::InLoopVec
                {
                    return None;
                }
                let cf = checked.get_fn(func)?;
                if !scalar_ids.contains_key(&cf.content_hash) || cf.def.params.len() != 2 {
                    return None;
                }
                simd_ok = false;
                SlotPhase::InLoopVec
            }
            Op::Call { func, args } => {
                // Only pure scalar helper calls (pre-loop or post-loop) allowed in Class A.
                let cf = checked.get_fn(func)?;
                if !scalar_ids.contains_key(&cf.content_hash) || cf.def.ret.rank() != 0 {
                    return None;
                }
                let mut any_post = false;
                for a in args {
                    match arg_phase(*a, &phases) {
                        SlotPhase::InLoopVec => return None,
                        SlotPhase::Reduction | SlotPhase::PostScalar => any_post = true,
                        SlotPhase::PreScalar => {}
                    }
                }
                if any_post {
                    SlotPhase::PostScalar
                } else {
                    SlotPhase::PreScalar
                }
            }
            _ => return None,
        };
        phases.push(phase);
    }

    // Need a way to know `len` at runtime: either at least one Vec1 param or a fixed length.
    if vec1_params.is_empty() && fixed_len.is_none() {
        return None;
    }

    Some(FusedAnalysis {
        phases,
        simd_ok,
        vec1_params,
        fixed_len,
    })
}

fn is_simd_binop(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Add
            | BinOp::Sub
            | BinOp::Min
            | BinOp::Max
            | BinOp::And
            | BinOp::Or
            | BinOp::Xor
            | BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::Ult
            | BinOp::Ule
            | BinOp::Ugt
            | BinOp::Uge
    )
}

fn is_simd_unop(op: UnOp) -> bool {
    matches!(op, UnOp::Neg | UnOp::Not)
}

fn is_simd_scalar_fn(cf: &CheckedFn) -> bool {
    cf.def.ops.len() <= 32
        && cf.def.ops.iter().all(|op| match op {
            Op::Id(_) | Op::Sel { .. } => true,
            Op::Bin { op, .. } => is_simd_binop(*op),
            Op::Un { op, .. } => is_simd_unop(*op),
            _ => false,
        })
}

fn emit_simd_bin(b: &mut FunctionBuilder, op: BinOp, x: ClVal, y: ClVal) -> ClVal {
    match op {
        BinOp::Add => b.ins().iadd(x, y),
        BinOp::Sub => b.ins().isub(x, y),
        BinOp::And => b.ins().band(x, y),
        BinOp::Or => b.ins().bor(x, y),
        BinOp::Xor => b.ins().bxor(x, y),
        BinOp::Min => {
            // Use icmp + bitselect (lowers to cmgt.2d + bsl on AArch64 NEON!)
            let lt = b.ins().icmp(IntCC::SignedLessThan, x, y);
            b.ins().bitselect(lt, x, y)
        }
        BinOp::Max => {
            let gt = b.ins().icmp(IntCC::SignedGreaterThan, x, y);
            b.ins().bitselect(gt, x, y)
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
        | BinOp::Uge => {
            let cc = match op {
                BinOp::Eq => IntCC::Equal,
                BinOp::Ne => IntCC::NotEqual,
                BinOp::Lt => IntCC::SignedLessThan,
                BinOp::Le => IntCC::SignedLessThanOrEqual,
                BinOp::Gt => IntCC::SignedGreaterThan,
                BinOp::Ge => IntCC::SignedGreaterThanOrEqual,
                BinOp::Ult => IntCC::UnsignedLessThan,
                BinOp::Ule => IntCC::UnsignedLessThanOrEqual,
                BinOp::Ugt => IntCC::UnsignedGreaterThan,
                BinOp::Uge => IntCC::UnsignedGreaterThanOrEqual,
                _ => unreachable!(),
            };
            let mask = b.ins().icmp(cc, x, y);
            let one_s = b.ins().iconst(types::I64, 1);
            let one_v = b.ins().splat(types::I64X2, one_s);
            b.ins().band(mask, one_v)
        }
        _ => unreachable!("is_simd_binop checked"),
    }
}

fn emit_simd_un(b: &mut FunctionBuilder, op: UnOp, x: ClVal) -> ClVal {
    match op {
        UnOp::Neg => b.ins().ineg(x),
        UnOp::Not => {
            let z_s = b.ins().iconst(types::I64, 0);
            let z_v = b.ins().splat(types::I64X2, z_s);
            let one_s = b.ins().iconst(types::I64, 1);
            let one_v = b.ins().splat(types::I64X2, one_s);
            let eq = b.ins().icmp(IntCC::Equal, x, z_v);
            b.ins().band(eq, one_v)
        }
        _ => unreachable!("is_simd_unop checked"),
    }
}

fn emit_simd_sel(b: &mut FunctionBuilder, cond: ClVal, t: ClVal, f: ClVal) -> ClVal {
    let z_s = b.ins().iconst(types::I64, 0);
    let z_v = b.ins().splat(types::I64X2, z_s);
    let nz = b.ins().icmp(IntCC::NotEqual, cond, z_v);
    b.ins().bitselect(nz, t, f)
}

fn emit_simd_scalar_fn_inline(
    b: &mut FunctionBuilder,
    cf: &CheckedFn,
    param_vals: &[ClVal],
) -> ClVal {
    let mut vals: Vec<ClVal> = Vec::with_capacity(cf.def.params.len() + cf.def.ops.len());
    vals.extend_from_slice(param_vals);
    let load = |arg: Arg, vals: &[ClVal], b: &mut FunctionBuilder| -> ClVal {
        match arg {
            Arg::Lit(v) => {
                let s = b.ins().iconst(types::I64, v);
                b.ins().splat(types::I64X2, s)
            }
            Arg::Ref(r) => vals[r.0 as usize],
        }
    };
    for op in &cf.def.ops {
        let v = match op {
            Op::Id(a) => load(*a, &vals, b),
            Op::Bin { op, a, b: rhs } => {
                let x = load(*a, &vals, b);
                let y = load(*rhs, &vals, b);
                emit_simd_bin(b, *op, x, y)
            }
            Op::Un { op, a } => {
                let x = load(*a, &vals, b);
                emit_simd_un(b, *op, x)
            }
            Op::Sel { cond, t, f } => {
                let c = load(*cond, &vals, b);
                let tv = load(*t, &vals, b);
                let fv = load(*f, &vals, b);
                emit_simd_sel(b, c, tv, fv)
            }
            _ => unreachable!("is_simd_scalar_fn checked"),
        };
        vals.push(v);
    }
    *vals.last().unwrap()
}

/// Compiles a Class A fused 1D array kernel (with optional NEON `I64X2` SIMD).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_fused_1d_kernel(
    module: &mut JITModule,
    builder_ctx: &mut FunctionBuilderContext,
    fn_counter: &mut u64,
    f: &CheckedFn,
    checked: &CheckedModule,
    scalar_ids: &HashMap<ContentHash, FuncId>,
    phases: &[SlotPhase],
    use_simd: bool,
    vec1_param_indices: Vec<usize>,
    fixed_len: Option<usize>,
) -> Result<CompiledArrayKernel, EvalError> {
    let ptr_ty = module.target_config().pointer_type();
    let mut sig = module.make_signature();
    sig.params.push(AbiParam::new(ptr_ty)); // args_ptr: *const i64
    sig.params.push(AbiParam::new(types::I64)); // len: i64
    sig.params.push(AbiParam::new(ptr_ty)); // out_ptr: *mut i64
    sig.returns.push(AbiParam::new(types::I64));

    *fn_counter += 1;
    let sym = format!("uarr_{}_{}", *fn_counter, f.content_hash.short_hex());
    let func_id = module
        .declare_function(&sym, Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    let mut ctx = module.make_context();
    ctx.func.signature = sig;

    // Declare any scalar callees used by Map/Zip/Fold/Scan/Call.
    let mut fn_refs: HashMap<String, FuncRef> = HashMap::new();
    for op in &f.def.ops {
        let name = match op {
            Op::Map { func, .. }
            | Op::Zip { func, .. }
            | Op::Fold { func, .. }
            | Op::Scan { func, .. }
            | Op::Call { func, .. } => Some(func),
            _ => None,
        };
        if let Some(dep) = name
            && !fn_refs.contains_key(dep)
            && let Some(cf) = checked.get_fn(dep)
            && let Some(&dep_id) = scalar_ids.get(&cf.content_hash)
        {
            fn_refs.insert(dep.clone(), module.declare_func_in_func(dep_id, &mut ctx.func));
        }
    }

    let returns_vec1 = f.def.ret.rank() == 1;
    let n_params = f.def.params.len();
    let total_slots = f.slot_types.len();

    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);

        let args_ptr = b.block_params(entry)[0];
        let len_val = b.block_params(entry)[1];
        let out_ptr = b.block_params(entry)[2];

        // Load params: scalars as I64, 1D params as ptr_ty base pointers.
        let mut pre_scalars: Vec<Option<ClVal>> = vec![None; total_slots];
        let mut param_ptrs: Vec<Option<ClVal>> = vec![None; n_params];
        for (i, p) in f.def.params.iter().enumerate() {
            let raw = b
                .ins()
                .load(types::I64, MemFlagsData::trusted(), args_ptr, (i * 8) as i32);
            if p.rank() == 1 {
                let ptr = if ptr_ty == types::I64 {
                    raw
                } else {
                    b.ins().ireduce(ptr_ty, raw)
                };
                param_ptrs[i] = Some(ptr);
            } else {
                pre_scalars[i] = Some(raw);
            }
        }

        // Emit pre-loop scalar ops.
        for (op_idx, op) in f.def.ops.iter().enumerate() {
            let slot = n_params + op_idx;
            if phases[slot] != SlotPhase::PreScalar {
                continue;
            }
            let val = match op {
                Op::Id(a) => load_scalar_arg(*a, &pre_scalars, &mut b),
                Op::Len(_) => len_val,
                Op::Bin { op: bop, a, b: rhs } => {
                    let x = load_scalar_arg(*a, &pre_scalars, &mut b);
                    let y = load_scalar_arg(*rhs, &pre_scalars, &mut b);
                    emit_cl_bin(&mut b, *bop, x, y)
                }
                Op::Un { op: uop, a } => {
                    let x = load_scalar_arg(*a, &pre_scalars, &mut b);
                    emit_cl_un(&mut b, *uop, x)
                }
                Op::Sel { cond, t, f: fv } => {
                    let c = load_scalar_arg(*cond, &pre_scalars, &mut b);
                    let tv = load_scalar_arg(*t, &pre_scalars, &mut b);
                    let ev = load_scalar_arg(*fv, &pre_scalars, &mut b);
                    let z = b.ins().iconst(types::I64, 0);
                    let nz = b.ins().icmp(IntCC::NotEqual, c, z);
                    b.ins().select(nz, tv, ev)
                }
                Op::Call { func, args } => {
                    let cargs: Vec<_> = args
                        .iter()
                        .map(|a| load_scalar_arg(*a, &pre_scalars, &mut b))
                        .collect();
                    let cf = checked.get_fn(func).unwrap();
                    if is_inlinable_scalar(cf) {
                        emit_scalar_fn_inline(&mut b, cf, &cargs, checked, &fn_refs, 0)
                    } else {
                        let fref = fn_refs[func];
                        let inst = b.ins().call(fref, &cargs);
                        b.inst_results(inst)[0]
                    }
                }
                _ => unreachable!("pre-loop phase invariant"),
            };
            pre_scalars[slot] = Some(val);
        }

        // Declare loop-carried state variables for Shift1, Scan*, Reductions, Fold.
        let mut shift_vars: HashMap<usize, Vec<Variable>> = HashMap::new();
        let mut scan_vars: HashMap<usize, Variable> = HashMap::new();
        let mut red_vars: HashMap<usize, Variable> = HashMap::new();
        let mut simd_red_vars: HashMap<usize, Variable> = HashMap::new();

        for (op_idx, op) in f.def.ops.iter().enumerate() {
            let slot = n_params + op_idx;
            match op {
                Op::Shift1 { delta, fill, .. } if *delta > 0 => {
                    let fv = load_scalar_arg(*fill, &pre_scalars, &mut b);
                    let mut vs = Vec::with_capacity(*delta as usize);
                    for _ in 0..(*delta as usize) {
                        let v = b.declare_var(types::I64);
                        b.def_var(v, fv);
                        vs.push(v);
                    }
                    shift_vars.insert(slot, vs);
                }
                Op::ScanAdd(_) => {
                    let v = b.declare_var(types::I64);
                    let z = b.ins().iconst(types::I64, 0);
                    b.def_var(v, z);
                    scan_vars.insert(slot, v);
                }
                Op::ScanMin(_) => {
                    let v = b.declare_var(types::I64);
                    let init = b.ins().iconst(types::I64, i64::MAX);
                    b.def_var(v, init);
                    scan_vars.insert(slot, v);
                }
                Op::ScanMax(_) => {
                    let v = b.declare_var(types::I64);
                    let init = b.ins().iconst(types::I64, i64::MIN);
                    b.def_var(v, init);
                    scan_vars.insert(slot, v);
                }
                Op::Scan { init, .. } => {
                    let v = b.declare_var(types::I64);
                    let iv = load_scalar_arg(*init, &pre_scalars, &mut b);
                    b.def_var(v, iv);
                    scan_vars.insert(slot, v);
                }
                Op::Sum(_) | Op::Dot { .. } => {
                    let v = b.declare_var(types::I64);
                    let z = b.ins().iconst(types::I64, 0);
                    b.def_var(v, z);
                    red_vars.insert(slot, v);
                    if use_simd {
                        let sv = b.declare_var(types::I64X2);
                        let zv = b.ins().splat(types::I64X2, z);
                        b.def_var(sv, zv);
                        simd_red_vars.insert(slot, sv);
                    }
                }
                Op::Prod(_) => {
                    let v = b.declare_var(types::I64);
                    let one = b.ins().iconst(types::I64, 1);
                    b.def_var(v, one);
                    red_vars.insert(slot, v);
                }
                Op::Amin(_) => {
                    let v = b.declare_var(types::I64);
                    let init = b.ins().iconst(types::I64, i64::MAX);
                    b.def_var(v, init);
                    red_vars.insert(slot, v);
                    if use_simd {
                        let sv = b.declare_var(types::I64X2);
                        let iv = b.ins().splat(types::I64X2, init);
                        b.def_var(sv, iv);
                        simd_red_vars.insert(slot, sv);
                    }
                }
                Op::Amax(_) => {
                    let v = b.declare_var(types::I64);
                    let init = b.ins().iconst(types::I64, i64::MIN);
                    b.def_var(v, init);
                    red_vars.insert(slot, v);
                    if use_simd {
                        let sv = b.declare_var(types::I64X2);
                        let iv = b.ins().splat(types::I64X2, init);
                        b.def_var(sv, iv);
                        simd_red_vars.insert(slot, sv);
                    }
                }
                Op::Fold { init, .. } => {
                    let v = b.declare_var(types::I64);
                    let iv = load_scalar_arg(*init, &pre_scalars, &mut b);
                    b.def_var(v, iv);
                    red_vars.insert(slot, v);
                }
                _ => {}
            }
        }

        let j_var = b.declare_var(types::I64);
        let zero = b.ins().iconst(types::I64, 0);
        b.def_var(j_var, zero);

        // =====================================================================
        // Optional NEON / SSE2 128-bit I64X2 SIMD main loop (steps j by 2)
        // =====================================================================
        if use_simd {
            let two = b.ins().iconst(types::I64, 2);
            // loop while j + 2 <= len
            let simd_hdr = b.create_block();
            let simd_body = b.create_block();
            let simd_exit = b.create_block();
            b.ins().jump(simd_hdr, &[]);

            b.switch_to_block(simd_hdr);
            let j_cur = b.use_var(j_var);
            let j_plus_2 = b.ins().iadd(j_cur, two);
            let can_simd = b
                .ins()
                .icmp(IntCC::SignedLessThanOrEqual, j_plus_2, len_val);
            b.ins().brif(can_simd, simd_body, &[], simd_exit, &[]);

            b.switch_to_block(simd_body);
            b.seal_block(simd_body);

            let byte_off = b.ins().ishl_imm_u(j_cur, 3); // j * 8
            let simd_flags = MemFlagsData::new().with_notrap();
            let mut vec_vals: Vec<Option<ClVal>> = vec![None; total_slots];
            for i in 0..n_params {
                if let Some(base) = param_ptrs[i] {
                    let addr = b.ins().iadd(base, byte_off);
                    let v = b.ins().load(types::I64X2, simd_flags, addr, 0);
                    vec_vals[i] = Some(v);
                }
            }

            let load_simd_arg = |arg: Arg,
                                 vec_vals: &[Option<ClVal>],
                                 pre_scalars: &[Option<ClVal>],
                                 b: &mut FunctionBuilder|
             -> ClVal {
                match arg {
                    Arg::Lit(v) => {
                        let s = b.ins().iconst(types::I64, v);
                        b.ins().splat(types::I64X2, s)
                    }
                    Arg::Ref(r) => {
                        let idx = r.0 as usize;
                        if let Some(v) = vec_vals[idx] {
                            v
                        } else {
                            let s = pre_scalars[idx].unwrap();
                            b.ins().splat(types::I64X2, s)
                        }
                    }
                }
            };

            for (op_idx, op) in f.def.ops.iter().enumerate() {
                let slot = n_params + op_idx;
                match phases[slot] {
                    SlotPhase::InLoopVec => {
                        let v = match op {
                            Op::Id(a) => load_simd_arg(*a, &vec_vals, &pre_scalars, &mut b),
                            Op::Iota(_) => {
                                let base_v = b.ins().splat(types::I64X2, j_cur);
                                let one = b.ins().iconst(types::I64, 1);
                                let j1 = b.ins().iadd(j_cur, one);
                                b.ins().insertlane(base_v, j1, 1)
                            }
                            Op::Fill { val, .. } => {
                                let s = load_scalar_arg(*val, &pre_scalars, &mut b);
                                b.ins().splat(types::I64X2, s)
                            }
                            Op::Bin { op: bop, a, b: rhs } => {
                                let x = load_simd_arg(*a, &vec_vals, &pre_scalars, &mut b);
                                let y = load_simd_arg(*rhs, &vec_vals, &pre_scalars, &mut b);
                                emit_simd_bin(&mut b, *bop, x, y)
                            }
                            Op::Un { op: uop, a } => {
                                let x = load_simd_arg(*a, &vec_vals, &pre_scalars, &mut b);
                                emit_simd_un(&mut b, *uop, x)
                            }
                            Op::Sel { cond, t, f: fv } => {
                                let c = load_simd_arg(*cond, &vec_vals, &pre_scalars, &mut b);
                                let tv = load_simd_arg(*t, &vec_vals, &pre_scalars, &mut b);
                                let ev = load_simd_arg(*fv, &vec_vals, &pre_scalars, &mut b);
                                emit_simd_sel(&mut b, c, tv, ev)
                            }
                            Op::Map { func, arr } => {
                                let x = load_simd_arg(*arr, &vec_vals, &pre_scalars, &mut b);
                                let cf = checked.get_fn(func).unwrap();
                                emit_simd_scalar_fn_inline(&mut b, cf, &[x])
                            }
                            Op::Zip { func, a, b: rhs } => {
                                let x = load_simd_arg(*a, &vec_vals, &pre_scalars, &mut b);
                                let y = load_simd_arg(*rhs, &vec_vals, &pre_scalars, &mut b);
                                let cf = checked.get_fn(func).unwrap();
                                emit_simd_scalar_fn_inline(&mut b, cf, &[x, y])
                            }
                            _ => unreachable!("SIMD eligibility invariant"),
                        };
                        vec_vals[slot] = Some(v);
                    }
                    SlotPhase::Reduction => {
                        let sv = simd_red_vars[&slot];
                        let cur_acc = b.use_var(sv);
                        let next_acc = match op {
                            Op::Sum(a) => {
                                let x = load_simd_arg(*a, &vec_vals, &pre_scalars, &mut b);
                                b.ins().iadd(cur_acc, x)
                            }
                            Op::Amin(a) => {
                                let x = load_simd_arg(*a, &vec_vals, &pre_scalars, &mut b);
                                emit_simd_bin(&mut b, BinOp::Min, cur_acc, x)
                            }
                            Op::Amax(a) => {
                                let x = load_simd_arg(*a, &vec_vals, &pre_scalars, &mut b);
                                emit_simd_bin(&mut b, BinOp::Max, cur_acc, x)
                            }
                            _ => unreachable!("SIMD reduction invariant"),
                        };
                        b.def_var(sv, next_acc);
                    }
                    SlotPhase::PreScalar | SlotPhase::PostScalar => {}
                }
            }

            if returns_vec1 {
                let last_vec = vec_vals[total_slots - 1].unwrap();
                let dst = b.ins().iadd(out_ptr, byte_off);
                b.ins().store(simd_flags, last_vec, dst, 0);
            }

            b.def_var(j_var, j_plus_2);
            b.ins().jump(simd_hdr, &[]);

            b.seal_block(simd_hdr);
            b.switch_to_block(simd_exit);
            b.seal_block(simd_exit);

            // Horizontally merge SIMD reduction accumulators into scalar reduction vars
            // before running the scalar tail loop!
            for (op_idx, op) in f.def.ops.iter().enumerate() {
                let slot = n_params + op_idx;
                if let Some(&sv) = simd_red_vars.get(&slot) {
                    let v = b.use_var(sv);
                    let l0 = b.ins().extractlane(v, 0);
                    let l1 = b.ins().extractlane(v, 1);
                    let merged = match op {
                        Op::Sum(_) => b.ins().iadd(l0, l1),
                        Op::Amin(_) => b.ins().smin(l0, l1),
                        Op::Amax(_) => b.ins().smax(l0, l1),
                        _ => unreachable!(),
                    };
                    b.def_var(red_vars[&slot], merged);
                }
            }
        }

        // =====================================================================
        // Scalar fused loop (handles full loop when !use_simd, or tail when use_simd)
        // =====================================================================
        let loop_hdr = b.create_block();
        let loop_body = b.create_block();
        let loop_exit = b.create_block();
        b.ins().jump(loop_hdr, &[]);

        b.switch_to_block(loop_hdr);
        let j_cur = b.use_var(j_var);
        let cond = b.ins().icmp(IntCC::SignedLessThan, j_cur, len_val);
        b.ins().brif(cond, loop_body, &[], loop_exit, &[]);

        b.switch_to_block(loop_body);
        b.seal_block(loop_body);

        let byte_off = b.ins().ishl_imm_u(j_cur, 3);
        let mut elem_vals: Vec<Option<ClVal>> = pre_scalars.clone();
        for i in 0..n_params {
            if let Some(base) = param_ptrs[i] {
                let addr = b.ins().iadd(base, byte_off);
                let v = b.ins().load(types::I64, MemFlagsData::trusted(), addr, 0);
                elem_vals[i] = Some(v);
            }
        }

        for (op_idx, op) in f.def.ops.iter().enumerate() {
            let slot = n_params + op_idx;
            match phases[slot] {
                SlotPhase::InLoopVec => {
                    let v = match op {
                        Op::Id(a) => load_scalar_arg(*a, &elem_vals, &mut b),
                        Op::Iota(_) => j_cur,
                        Op::Fill { val, .. } => load_scalar_arg(*val, &elem_vals, &mut b),
                        Op::Bin { op: bop, a, b: rhs } => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            let y = load_scalar_arg(*rhs, &elem_vals, &mut b);
                            emit_cl_bin(&mut b, *bop, x, y)
                        }
                        Op::Un { op: uop, a } => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            emit_cl_un(&mut b, *uop, x)
                        }
                        Op::Sel { cond, t, f: fv } => {
                            let c = load_scalar_arg(*cond, &elem_vals, &mut b);
                            let tv = load_scalar_arg(*t, &elem_vals, &mut b);
                            let ev = load_scalar_arg(*fv, &elem_vals, &mut b);
                            let z = b.ins().iconst(types::I64, 0);
                            let nz = b.ins().icmp(IntCC::NotEqual, c, z);
                            b.ins().select(nz, tv, ev)
                        }
                        Op::Shift1 { arr, delta, .. } => {
                            let cur_x = load_scalar_arg(*arr, &elem_vals, &mut b);
                            if *delta == 0 {
                                cur_x
                            } else {
                                let vs = &shift_vars[&slot];
                                let out_v = b.use_var(*vs.last().unwrap());
                                for k in (1..vs.len()).rev() {
                                    let prev = b.use_var(vs[k - 1]);
                                    b.def_var(vs[k], prev);
                                }
                                b.def_var(vs[0], cur_x);
                                out_v
                            }
                        }
                        Op::ScanAdd(a) => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            let sv = scan_vars[&slot];
                            let prev = b.use_var(sv);
                            let next = b.ins().iadd(prev, x);
                            b.def_var(sv, next);
                            next
                        }
                        Op::ScanMin(a) => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            let sv = scan_vars[&slot];
                            let prev = b.use_var(sv);
                            let next = b.ins().smin(prev, x);
                            b.def_var(sv, next);
                            next
                        }
                        Op::ScanMax(a) => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            let sv = scan_vars[&slot];
                            let prev = b.use_var(sv);
                            let next = b.ins().smax(prev, x);
                            b.def_var(sv, next);
                            next
                        }
                        Op::Scan { func, arr, .. } => {
                            let x = load_scalar_arg(*arr, &elem_vals, &mut b);
                            let sv = scan_vars[&slot];
                            let prev = b.use_var(sv);
                            let cf = checked.get_fn(func).unwrap();
                            let next = if is_inlinable_scalar(cf) {
                                emit_scalar_fn_inline(&mut b, cf, &[prev, x], checked, &fn_refs, 0)
                            } else {
                                let fref = fn_refs[func];
                                let inst = b.ins().call(fref, &[prev, x]);
                                b.inst_results(inst)[0]
                            };
                            b.def_var(sv, next);
                            next
                        }
                        Op::Map { func, arr } => {
                            let x = load_scalar_arg(*arr, &elem_vals, &mut b);
                            let cf = checked.get_fn(func).unwrap();
                            if is_inlinable_scalar(cf) {
                                emit_scalar_fn_inline(&mut b, cf, &[x], checked, &fn_refs, 0)
                            } else {
                                let fref = fn_refs[func];
                                let inst = b.ins().call(fref, &[x]);
                                b.inst_results(inst)[0]
                            }
                        }
                        Op::Zip { func, a, b: rhs } => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            let y = load_scalar_arg(*rhs, &elem_vals, &mut b);
                            let cf = checked.get_fn(func).unwrap();
                            if is_inlinable_scalar(cf) {
                                emit_scalar_fn_inline(&mut b, cf, &[x, y], checked, &fn_refs, 0)
                            } else {
                                let fref = fn_refs[func];
                                let inst = b.ins().call(fref, &[x, y]);
                                b.inst_results(inst)[0]
                            }
                        }
                        _ => unreachable!("in-loop phase invariant"),
                    };
                    elem_vals[slot] = Some(v);
                }
                SlotPhase::Reduction => {
                    let rv = red_vars[&slot];
                    let prev = b.use_var(rv);
                    let next = match op {
                        Op::Sum(a) => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            b.ins().iadd(prev, x)
                        }
                        Op::Prod(a) => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            b.ins().imul(prev, x)
                        }
                        Op::Amin(a) => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            b.ins().smin(prev, x)
                        }
                        Op::Amax(a) => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            b.ins().smax(prev, x)
                        }
                        Op::Dot { a, b: rhs } => {
                            let x = load_scalar_arg(*a, &elem_vals, &mut b);
                            let y = load_scalar_arg(*rhs, &elem_vals, &mut b);
                            let p = b.ins().imul(x, y);
                            b.ins().iadd(prev, p)
                        }
                        Op::Fold { func, arr, .. } => {
                            let x = load_scalar_arg(*arr, &elem_vals, &mut b);
                            let cf = checked.get_fn(func).unwrap();
                            if is_inlinable_scalar(cf) {
                                emit_scalar_fn_inline(&mut b, cf, &[prev, x], checked, &fn_refs, 0)
                            } else {
                                let fref = fn_refs[func];
                                let inst = b.ins().call(fref, &[prev, x]);
                                b.inst_results(inst)[0]
                            }
                        }
                        _ => unreachable!("reduction phase invariant"),
                    };
                    b.def_var(rv, next);
                }
                SlotPhase::PreScalar | SlotPhase::PostScalar => {}
            }
        }

        if returns_vec1 {
            let last_elem = elem_vals[total_slots - 1].unwrap();
            let dst = b.ins().iadd(out_ptr, byte_off);
            b.ins().store(MemFlagsData::trusted(), last_elem, dst, 0);
        }

        let one = b.ins().iconst(types::I64, 1);
        let j_next = b.ins().iadd(j_cur, one);
        b.def_var(j_var, j_next);
        b.ins().jump(loop_hdr, &[]);

        b.seal_block(loop_hdr);
        b.switch_to_block(loop_exit);
        b.seal_block(loop_exit);

        // Finalize reductions & post-loop scalar ops.
        let mut post_scalars = pre_scalars;
        let zero_c = b.ins().iconst(types::I64, 0);
        let len_is_zero = b.ins().icmp(IntCC::Equal, len_val, zero_c);

        for (op_idx, op) in f.def.ops.iter().enumerate() {
            let slot = n_params + op_idx;
            match phases[slot] {
                SlotPhase::Reduction => {
                    let raw = b.use_var(red_vars[&slot]);
                    let fin = match op {
                        Op::Amin(_) | Op::Amax(_) => b.ins().select(len_is_zero, zero_c, raw),
                        _ => raw,
                    };
                    post_scalars[slot] = Some(fin);
                }
                SlotPhase::PostScalar => {
                    let val = match op {
                        Op::Id(a) => load_scalar_arg(*a, &post_scalars, &mut b),
                        Op::Bin { op: bop, a, b: rhs } => {
                            let x = load_scalar_arg(*a, &post_scalars, &mut b);
                            let y = load_scalar_arg(*rhs, &post_scalars, &mut b);
                            emit_cl_bin(&mut b, *bop, x, y)
                        }
                        Op::Un { op: uop, a } => {
                            let x = load_scalar_arg(*a, &post_scalars, &mut b);
                            emit_cl_un(&mut b, *uop, x)
                        }
                        Op::Sel { cond, t, f: fv } => {
                            let c = load_scalar_arg(*cond, &post_scalars, &mut b);
                            let tv = load_scalar_arg(*t, &post_scalars, &mut b);
                            let ev = load_scalar_arg(*fv, &post_scalars, &mut b);
                            let nz = b.ins().icmp(IntCC::NotEqual, c, zero_c);
                            b.ins().select(nz, tv, ev)
                        }
                        Op::Call { func, args } => {
                            let cargs: Vec<_> = args
                                .iter()
                                .map(|a| load_scalar_arg(*a, &post_scalars, &mut b))
                                .collect();
                            let cf = checked.get_fn(func).unwrap();
                            if is_inlinable_scalar(cf) {
                                emit_scalar_fn_inline(&mut b, cf, &cargs, checked, &fn_refs, 0)
                            } else {
                                let fref = fn_refs[func];
                                let inst = b.ins().call(fref, &cargs);
                                b.inst_results(inst)[0]
                            }
                        }
                        _ => unreachable!("post-loop phase invariant"),
                    };
                    post_scalars[slot] = Some(val);
                }
                SlotPhase::PreScalar | SlotPhase::InLoopVec => {}
            }
        }

        let ret_val = if returns_vec1 {
            len_val
        } else {
            post_scalars[total_slots - 1].unwrap()
        };
        b.ins().return_(&[ret_val]);
        b.finalize(module.target_config());
    }

    module
        .define_function(func_id, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    module.clear_context(&mut ctx);
    module
        .finalize_definitions()
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    let raw_ptr = module.get_finalized_function(func_id);
    #[allow(unsafe_code)]
    let ptr: NativeArrayFn = unsafe { std::mem::transmute(raw_ptr) };

    Ok(CompiledArrayKernel {
        func_id,
        ptr,
        returns_vec1,
        simd_vectorized: use_simd,
        vec1_param_indices,
        fixed_len,
    })
}

fn load_scalar_arg(arg: Arg, vals: &[Option<ClVal>], b: &mut FunctionBuilder) -> ClVal {
    match arg {
        Arg::Lit(v) => b.ins().iconst(types::I64, v),
        Arg::Ref(r) => vals[r.0 as usize].expect("scalar slot must be initialized"),
    }
}

// =============================================================================
// Class B: Multi-Stage Native 1D Pipeline Compiler (Stack Ping-Pong Buffers)
// =============================================================================

const MAX_STACK_VEC_ELEMS: usize = 2048;

pub fn is_pipeline_1d_eligible(
    f: &CheckedFn,
    checked: &CheckedModule,
    scalar_ids: &HashMap<ContentHash, FuncId>,
    array_kernels: &HashMap<ContentHash, CompiledArrayKernel>,
) -> bool {
    if f.def.ret.rank() > 1 || f.def.params.iter().any(|p| p.rank() > 1) {
        return false;
    }
    if let Ty::Arr1(d, _) = &f.def.ret
        && !matches!(d, Dim::Const(n) if *n <= MAX_STACK_VEC_ELEMS)
    {
        return false;
    }
    let n_params = f.def.params.len();
    for (op_idx, op) in f.def.ops.iter().enumerate() {
        let out_ty = &f.slot_types[n_params + op_idx];
        let ok = match op {
            Op::Id(_) => out_ty.rank() <= 1,
            Op::Len(Arg::Ref(r)) => f.slot_types[r.0 as usize].rank() == 1,
            Op::Bin { .. } | Op::Un { .. } | Op::Sel { .. } => out_ty.rank() == 0,
            Op::At { arr: Arg::Ref(r), .. } => f.slot_types[r.0 as usize].rank() == 1,
            Op::Iota(Arg::Lit(n)) | Op::Fill { len: Arg::Lit(n), .. } => {
                *n >= 0 && (*n as usize) <= MAX_STACK_VEC_ELEMS
            }
            Op::Call { func, args } => {
                if let Some(cf) = checked.get_fn(func) {
                    if scalar_ids.contains_key(&cf.content_hash) {
                        true
                    } else if let Some(ak) = array_kernels.get(&cf.content_hash) {
                        // All vector args must share a known constant length <= MAX_STACK_VEC_ELEMS
                        let mut known_len: Option<usize> = ak.fixed_len;
                        let mut all_ok = true;
                        for &pi in &ak.vec1_param_indices {
                            if let Some(Arg::Ref(r)) = args.get(pi) {
                                if let Ty::Arr1(Dim::Const(k), _) = f.slot_types[r.0 as usize] {
                                    if k > MAX_STACK_VEC_ELEMS {
                                        all_ok = false;
                                    }
                                    if let Some(prev) = known_len {
                                        if prev != k {
                                            all_ok = false;
                                        }
                                    } else {
                                        known_len = Some(k);
                                    }
                                } else {
                                    all_ok = false;
                                }
                            } else {
                                all_ok = false;
                            }
                        }
                        all_ok && known_len.is_some()
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Compiles a Class B multi-stage 1D pipeline function with liveness-driven stack-slot reuse.
pub fn compile_pipeline_1d_kernel(
    module: &mut JITModule,
    builder_ctx: &mut FunctionBuilderContext,
    fn_counter: &mut u64,
    f: &CheckedFn,
    checked: &CheckedModule,
    scalar_ids: &HashMap<ContentHash, FuncId>,
    array_kernels: &HashMap<ContentHash, CompiledArrayKernel>,
) -> Result<CompiledPipelineKernel, EvalError> {
    let ptr_ty = module.target_config().pointer_type();
    let mut sig = module.make_signature();
    sig.params.push(AbiParam::new(ptr_ty)); // args_ptr: *const i64
    sig.params.push(AbiParam::new(ptr_ty)); // lens_ptr: *const i64
    sig.params.push(AbiParam::new(ptr_ty)); // out_ptr: *mut i64
    sig.returns.push(AbiParam::new(types::I64));

    *fn_counter += 1;
    let sym = format!("upipe_{}_{}", *fn_counter, f.content_hash.short_hex());
    let func_id = module
        .declare_function(&sym, Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    let mut ctx = module.make_context();
    ctx.func.signature = sig;

    let mut scalar_refs: HashMap<String, FuncRef> = HashMap::new();
    let mut array_refs: HashMap<String, FuncRef> = HashMap::new();
    let mut max_call_args = 0usize;

    for op in &f.def.ops {
        if let Op::Call { func, args } = op
            && let Some(cf) = checked.get_fn(func)
        {
            if let Some(&sid) = scalar_ids.get(&cf.content_hash) {
                scalar_refs
                    .entry(func.clone())
                    .or_insert_with(|| module.declare_func_in_func(sid, &mut ctx.func));
            } else if let Some(ak) = array_kernels.get(&cf.content_hash) {
                max_call_args = max_call_args.max(args.len());
                array_refs
                    .entry(func.clone())
                    .or_insert_with(|| module.declare_func_in_func(ak.func_id, &mut ctx.func));
            }
        }
    }

    let n_params = f.def.params.len();
    let total_slots = f.slot_types.len();

    // Compute last-use op_idx for every SSA slot so dead intermediate stack buffers can be reused!
    // Also follow `Op::Id` aliasing to the canonical root buffer.
    let mut alias_root: Vec<usize> = (0..total_slots).collect();
    for (op_idx, op) in f.def.ops.iter().enumerate() {
        let slot = n_params + op_idx;
        if let Op::Id(Arg::Ref(r)) = op {
            alias_root[slot] = alias_root[r.0 as usize];
        }
    }
    let mut last_use: Vec<usize> = vec![0; total_slots];
    for (op_idx, op) in f.def.ops.iter().enumerate() {
        let mut mark = |a: Arg| {
            if let Arg::Ref(r) = a {
                let root = alias_root[r.0 as usize];
                last_use[root] = last_use[root].max(op_idx);
            }
        };
        match op {
            Op::Id(a) | Op::Len(a) | Op::Iota(a) | Op::Un { a, .. } => mark(*a),
            Op::Bin { a, b, .. } => {
                mark(*a);
                mark(*b);
            }
            Op::Sel { cond, t, f } => {
                mark(*cond);
                mark(*t);
                mark(*f);
            }
            Op::Fill { len, val } => {
                mark(*len);
                mark(*val);
            }
            Op::At { arr, idx, default } => {
                mark(*arr);
                mark(*idx);
                mark(*default);
            }
            Op::Call { args, .. } => {
                for a in args {
                    mark(*a);
                }
            }
            _ => {}
        }
    }
    // Keep the final returned slot alive until the end.
    let final_root = alias_root[total_slots - 1];
    last_use[final_root] = f.def.ops.len();

    let returns_vec1 = f.def.ret.rank() == 1;
    let fixed_ret_len = match &f.def.ret {
        Ty::Arr1(Dim::Const(k), _) => Some(*k),
        _ => None,
    };

    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);

        let args_ptr = b.block_params(entry)[0];
        let lens_ptr = b.block_params(entry)[1];
        let out_ptr = b.block_params(entry)[2];

        let call_args_slot = if max_call_args > 0 {
            Some(b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                (max_call_args * 8) as u32,
                3,
            )))
        } else {
            None
        };

        // Per-slot values: scalar ClVal OR (vec_ptr ClVal, vec_len ClVal, optional owned StackSlot + len)
        let mut scalars: Vec<Option<ClVal>> = vec![None; total_slots];
        let mut vec_ptrs: Vec<Option<ClVal>> = vec![None; total_slots];
        let mut vec_lens: Vec<Option<ClVal>> = vec![None; total_slots];
        let mut owned_buf: Vec<Option<(usize, StackSlot)>> = vec![None; total_slots];
        let mut free_bufs: HashMap<usize, Vec<StackSlot>> = HashMap::new();

        for (i, p) in f.def.params.iter().enumerate() {
            let raw = b
                .ins()
                .load(types::I64, MemFlagsData::trusted(), args_ptr, (i * 8) as i32);
            if p.rank() == 1 {
                let ptr = if ptr_ty == types::I64 {
                    raw
                } else {
                    b.ins().ireduce(ptr_ty, raw)
                };
                let len = b
                    .ins()
                    .load(types::I64, MemFlagsData::trusted(), lens_ptr, (i * 8) as i32);
                vec_ptrs[i] = Some(ptr);
                vec_lens[i] = Some(len);
            } else {
                scalars[i] = Some(raw);
            }
        }

        let alloc_buf = |len: usize,
                         free_bufs: &mut HashMap<usize, Vec<StackSlot>>,
                         b: &mut FunctionBuilder|
         -> StackSlot {
            if let Some(list) = free_bufs.get_mut(&len)
                && let Some(ss) = list.pop()
            {
                return ss;
            }
            b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                (len.max(1) * 8) as u32,
                3,
            ))
        };

        for (op_idx, op) in f.def.ops.iter().enumerate() {
            let slot = n_params + op_idx;
            match op {
                Op::Id(a) => match a {
                    Arg::Lit(v) => scalars[slot] = Some(b.ins().iconst(types::I64, *v)),
                    Arg::Ref(r) => {
                        let idx = r.0 as usize;
                        if f.slot_types[idx].rank() == 1 {
                            vec_ptrs[slot] = vec_ptrs[idx];
                            vec_lens[slot] = vec_lens[idx];
                        } else {
                            scalars[slot] = scalars[idx];
                        }
                    }
                },
                Op::Len(Arg::Ref(r)) => {
                    scalars[slot] = vec_lens[r.0 as usize];
                }
                Op::Bin { op: bop, a, b: rhs } => {
                    let x = load_scalar_arg(*a, &scalars, &mut b);
                    let y = load_scalar_arg(*rhs, &scalars, &mut b);
                    scalars[slot] = Some(emit_cl_bin(&mut b, *bop, x, y));
                }
                Op::Un { op: uop, a } => {
                    let x = load_scalar_arg(*a, &scalars, &mut b);
                    scalars[slot] = Some(emit_cl_un(&mut b, *uop, x));
                }
                Op::Sel { cond, t, f: fv } => {
                    let c = load_scalar_arg(*cond, &scalars, &mut b);
                    let tv = load_scalar_arg(*t, &scalars, &mut b);
                    let ev = load_scalar_arg(*fv, &scalars, &mut b);
                    let z = b.ins().iconst(types::I64, 0);
                    let nz = b.ins().icmp(IntCC::NotEqual, c, z);
                    scalars[slot] = Some(b.ins().select(nz, tv, ev));
                }
                Op::At { arr, idx, default } => {
                    let Arg::Ref(ar) = arr else { unreachable!() };
                    let base = vec_ptrs[ar.0 as usize].unwrap();
                    let len = vec_lens[ar.0 as usize].unwrap();
                    let iv = load_scalar_arg(*idx, &scalars, &mut b);
                    let dv = load_scalar_arg(*default, &scalars, &mut b);
                    let z = b.ins().iconst(types::I64, 0);
                    let ge0 = b.ins().icmp(IntCC::SignedGreaterThanOrEqual, iv, z);
                    let ltn = b.ins().icmp(IntCC::SignedLessThan, iv, len);
                    let ok = b.ins().band(ge0, ltn);

                    let load_blk = b.create_block();
                    let merge_blk = b.create_block();
                    b.append_block_param(merge_blk, types::I64);
                    b.ins().brif(ok, load_blk, &[], merge_blk, &[dv.into()]);

                    b.switch_to_block(load_blk);
                    b.seal_block(load_blk);
                    let off = b.ins().ishl_imm_u(iv, 3);
                    let addr = b.ins().iadd(base, off);
                    let loaded = b.ins().load(types::I64, MemFlagsData::trusted(), addr, 0);
                    b.ins().jump(merge_blk, &[loaded.into()]);

                    b.switch_to_block(merge_blk);
                    b.seal_block(merge_blk);
                    scalars[slot] = Some(b.block_params(merge_blk)[0]);
                }
                Op::Iota(Arg::Lit(n)) => {
                    let k = *n as usize;
                    let ss = alloc_buf(k, &mut free_bufs, &mut b);
                    let ptr = b.ins().stack_addr(ptr_ty, ss, 0);
                    let len_c = b.ins().iconst(types::I64, *n);
                    // Fill [0..k) in a small native loop.
                    let jv = b.declare_var(types::I64);
                    let z = b.ins().iconst(types::I64, 0);
                    b.def_var(jv, z);
                    let hdr = b.create_block();
                    let body = b.create_block();
                    let exit = b.create_block();
                    b.ins().jump(hdr, &[]);
                    b.switch_to_block(hdr);
                    let jc = b.use_var(jv);
                    let c = b.ins().icmp(IntCC::SignedLessThan, jc, len_c);
                    b.ins().brif(c, body, &[], exit, &[]);
                    b.switch_to_block(body);
                    b.seal_block(body);
                    let off = b.ins().ishl_imm_u(jc, 3);
                    let dst = b.ins().iadd(ptr, off);
                    b.ins().store(MemFlagsData::trusted(), jc, dst, 0);
                    let one = b.ins().iconst(types::I64, 1);
                    let jn = b.ins().iadd(jc, one);
                    b.def_var(jv, jn);
                    b.ins().jump(hdr, &[]);
                    b.seal_block(hdr);
                    b.switch_to_block(exit);
                    b.seal_block(exit);

                    vec_ptrs[slot] = Some(ptr);
                    vec_lens[slot] = Some(len_c);
                    owned_buf[slot] = Some((k, ss));
                }
                Op::Fill {
                    len: Arg::Lit(n),
                    val,
                } => {
                    let k = *n as usize;
                    let fv = load_scalar_arg(*val, &scalars, &mut b);
                    let ss = alloc_buf(k, &mut free_bufs, &mut b);
                    let ptr = b.ins().stack_addr(ptr_ty, ss, 0);
                    let len_c = b.ins().iconst(types::I64, *n);
                    let jv = b.declare_var(types::I64);
                    let z = b.ins().iconst(types::I64, 0);
                    b.def_var(jv, z);
                    let hdr = b.create_block();
                    let body = b.create_block();
                    let exit = b.create_block();
                    b.ins().jump(hdr, &[]);
                    b.switch_to_block(hdr);
                    let jc = b.use_var(jv);
                    let c = b.ins().icmp(IntCC::SignedLessThan, jc, len_c);
                    b.ins().brif(c, body, &[], exit, &[]);
                    b.switch_to_block(body);
                    b.seal_block(body);
                    let off = b.ins().ishl_imm_u(jc, 3);
                    let dst = b.ins().iadd(ptr, off);
                    b.ins().store(MemFlagsData::trusted(), fv, dst, 0);
                    let one = b.ins().iconst(types::I64, 1);
                    let jn = b.ins().iadd(jc, one);
                    b.def_var(jv, jn);
                    b.ins().jump(hdr, &[]);
                    b.seal_block(hdr);
                    b.switch_to_block(exit);
                    b.seal_block(exit);

                    vec_ptrs[slot] = Some(ptr);
                    vec_lens[slot] = Some(len_c);
                    owned_buf[slot] = Some((k, ss));
                }
                Op::Call { func, args } => {
                    let cf = checked.get_fn(func).unwrap();
                    if scalar_ids.contains_key(&cf.content_hash) {
                        let cargs: Vec<_> = args
                            .iter()
                            .map(|a| load_scalar_arg(*a, &scalars, &mut b))
                            .collect();
                        let res = if is_inlinable_scalar(cf) {
                            emit_scalar_fn_inline(&mut b, cf, &cargs, checked, &scalar_refs, 0)
                        } else {
                            let fref = scalar_refs[func];
                            let inst = b.ins().call(fref, &cargs);
                            b.inst_results(inst)[0]
                        };
                        scalars[slot] = Some(res);
                    } else {
                        let ak = &array_kernels[&cf.content_hash];
                        let fref = array_refs[func];
                        let cs = call_args_slot.unwrap();
                        let mut k_len = ak.fixed_len.unwrap_or(0);
                        for (ai, a) in args.iter().enumerate() {
                            let v = match a {
                                Arg::Lit(lit) => b.ins().iconst(types::I64, *lit),
                                Arg::Ref(r) => {
                                    let idx = r.0 as usize;
                                    if let Ty::Arr1(Dim::Const(k), _) = f.slot_types[idx] {
                                        k_len = k;
                                        let p = vec_ptrs[idx].unwrap();
                                        if ptr_ty == types::I64 {
                                            p
                                        } else {
                                            b.ins().uextend(types::I64, p)
                                        }
                                    } else {
                                        scalars[idx].unwrap()
                                    }
                                }
                            };
                            b.ins().stack_store(ptr_ty, v, cs, (ai * 8) as i32);
                        }
                        let c_ptr = b.ins().stack_addr(ptr_ty, cs, 0);
                        let len_c = b.ins().iconst(types::I64, k_len as i64);
                        if ak.returns_vec1 {
                            let ss = alloc_buf(k_len, &mut free_bufs, &mut b);
                            let dst = b.ins().stack_addr(ptr_ty, ss, 0);
                            b.ins().call(fref, &[c_ptr, len_c, dst]);
                            vec_ptrs[slot] = Some(dst);
                            vec_lens[slot] = Some(len_c);
                            owned_buf[slot] = Some((k_len, ss));
                        } else {
                            let null_p = b.ins().iconst(ptr_ty, 0);
                            let inst = b.ins().call(fref, &[c_ptr, len_c, null_p]);
                            scalars[slot] = Some(b.inst_results(inst)[0]);
                        }
                    }
                }
                _ => unreachable!("is_pipeline_1d_eligible checked"),
            }

            // Reclaim any intermediate owned stack buffers whose last use was this op!
            for s in n_params..slot {
                if last_use[s] == op_idx
                    && let Some((k, ss)) = owned_buf[s].take()
                {
                    free_bufs.entry(k).or_default().push(ss);
                }
            }
        }

        let ret_val = if returns_vec1 {
            let src = vec_ptrs[total_slots - 1].unwrap();
            let k = fixed_ret_len.unwrap();
            let len_c = b.ins().iconst(types::I64, k as i64);
            let jv = b.declare_var(types::I64);
            let z = b.ins().iconst(types::I64, 0);
            b.def_var(jv, z);
            let hdr = b.create_block();
            let body = b.create_block();
            let exit = b.create_block();
            b.ins().jump(hdr, &[]);
            b.switch_to_block(hdr);
            let jc = b.use_var(jv);
            let c = b.ins().icmp(IntCC::SignedLessThan, jc, len_c);
            b.ins().brif(c, body, &[], exit, &[]);
            b.switch_to_block(body);
            b.seal_block(body);
            let off = b.ins().ishl_imm_u(jc, 3);
            let sa = b.ins().iadd(src, off);
            let da = b.ins().iadd(out_ptr, off);
            let v = b.ins().load(types::I64, MemFlagsData::trusted(), sa, 0);
            b.ins().store(MemFlagsData::trusted(), v, da, 0);
            let one = b.ins().iconst(types::I64, 1);
            let jn = b.ins().iadd(jc, one);
            b.def_var(jv, jn);
            b.ins().jump(hdr, &[]);
            b.seal_block(hdr);
            b.switch_to_block(exit);
            b.seal_block(exit);
            len_c
        } else {
            scalars[total_slots - 1].unwrap()
        };
        b.ins().return_(&[ret_val]);
        b.finalize(module.target_config());
    }

    module
        .define_function(func_id, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    module.clear_context(&mut ctx);
    module
        .finalize_definitions()
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    let raw_ptr = module.get_finalized_function(func_id);
    #[allow(unsafe_code)]
    let ptr: NativePipelineFn = unsafe { std::mem::transmute(raw_ptr) };

    Ok(CompiledPipelineKernel {
        func_id,
        ptr,
        returns_vec1,
        fixed_ret_len,
    })
}
