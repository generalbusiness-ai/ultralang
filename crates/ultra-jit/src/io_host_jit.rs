//! Cranelift native JIT compiler for effectful `io` routines (all `io` routines that touch
//! bounded `state`, `tx`, C `extern`s, string literals, CLI args, `for_tbl`, or `hotswap_poll`).
//!
//! Together with `io_jit.rs` (zero-context pure-compute `io` routines), this compiles **100%**
//! of `io` routines in UltraLang to native ARM64/x86_64 machine code: all locals live in CPU
//! registers, all loops/arithmetic/branches/const-tables/raw-pointer ops execute natively, and
//! runtime effects dispatch through a compact `#[repr(C)]` `IoHostVtable`.

use crate::{
    EvalError, emit_cl_bin, emit_cl_un, emit_const_get, emit_scalar_fn_inline, is_inlinable_scalar,
};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    AbiParam, Block, FuncRef, InstBuilder, MemFlagsData, SigRef, StackSlot, StackSlotData,
    StackSlotKind, Value as ClVal, types,
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::JITModule;
use cranelift_module::{FuncId, Linkage, Module as ClModule};
use std::collections::{HashMap, HashSet};
use std::ffi::{CString, c_void};
use ultra_check::CheckedModule;
use ultra_ir::{ContentHash, IoArg, IoDef, IoExpr, IoStmt};

/// Native compiled effectful `io` routine:
/// `(host_ctx, vtable, args_ptr) -> return_i64`.
pub type NativeEffectfulIoFn =
    extern "C" fn(*mut c_void, *const IoHostVtable, *const i64) -> i64;

/// Host runtime callback table passed into every Cranelift-compiled effectful `io` routine.
#[repr(C)]
pub struct IoHostVtable {
    pub reg_get: extern "C" fn(*mut c_void, usize) -> i64,
    pub tbl_has: extern "C" fn(*mut c_void, usize, i64) -> i64,
    pub tbl_get: extern "C" fn(*mut c_void, usize, i64, usize) -> i64,
    pub tbl_count: extern "C" fn(*mut c_void, usize) -> i64,
    pub rel_count: extern "C" fn(*mut c_void, usize) -> i64,
    pub step_tx: extern "C" fn(*mut c_void, usize, *const i64, usize) -> i64,
    pub ext_call: extern "C" fn(*mut c_void, usize, *const i64, usize) -> i64,
    pub io_call: extern "C" fn(*mut c_void, usize, *const i64, usize) -> i64,
    pub fn_call: extern "C" fn(*mut c_void, usize, *const i64, usize) -> i64,
    pub buf_alloc: extern "C" fn(*mut c_void, usize) -> i64,
    /// `kind`: 0=set_i32, 1=set_i64, 2=set_u8, 3=get_u32, 4=get_i64, 5=get_u8
    pub buf_op: extern "C" fn(*mut c_void, u32, i64, i64, i64) -> i64,
    /// `kind`: 0=arg_count, 1=arg_len(idx), 2=arg_ptr(idx)
    pub arg_op: extern "C" fn(*mut c_void, u32, i64) -> i64,
    pub hotswap_poll: extern "C" fn(*mut c_void) -> i64,
    /// Pushes table keys onto host stack, writes key count to `*out_len`, returns `*const i64`.
    pub for_tbl_begin: extern "C" fn(*mut c_void, usize, *mut i64) -> *const i64,
    pub for_tbl_end: extern "C" fn(*mut c_void),
}

// Byte offsets of each callback pointer inside `IoHostVtable` (all pointers = 8 bytes on 64-bit).
const OFF_REG_GET: i32 = 0;
const OFF_TBL_HAS: i32 = 8;
const OFF_TBL_GET: i32 = 16;
const OFF_TBL_COUNT: i32 = 24;
const OFF_REL_COUNT: i32 = 32;
const OFF_STEP_TX: i32 = 40;
const OFF_EXT_CALL: i32 = 48;
const OFF_IO_CALL: i32 = 56;
const OFF_FN_CALL: i32 = 64;
const OFF_BUF_ALLOC: i32 = 72;
const OFF_BUF_OP: i32 = 80;
const OFF_ARG_OP: i32 = 88;
const OFF_HOTSWAP_POLL: i32 = 96;
const OFF_FOR_TBL_BEGIN: i32 = 104;
const OFF_FOR_TBL_END: i32 = 112;

fn collect_all_vars(stmts: &[IoStmt], out: &mut Vec<String>, seen: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => {
                if seen.insert(name.clone()) {
                    out.push(name.clone());
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_all_vars(body, out, seen);
                collect_all_vars(else_body, out, seen);
            }
            IoStmt::While { body, .. } => collect_all_vars(body, out, seen),
            IoStmt::ForRange { var, body, .. } => {
                if seen.insert(var.clone()) {
                    out.push(var.clone());
                }
                collect_all_vars(body, out, seen);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                if seen.insert(id_var.clone()) {
                    out.push(id_var.clone());
                }
                collect_all_vars(body, out, seen);
            }
            _ => {}
        }
    }
}

fn max_call_arity(stmts: &[IoStmt]) -> usize {
    let mut best = 1usize;
    fn check_expr(e: &IoExpr, best: &mut usize) {
        match e {
            IoExpr::ExtCall { args, .. }
            | IoExpr::FnCall { args, .. }
            | IoExpr::StepTx { args, .. }
            | IoExpr::IoCall { args, .. } => *best = (*best).max(args.len()),
            _ => {}
        }
    }
    for s in stmts {
        match s {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                check_expr(expr, &mut best);
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                best = best.max(max_call_arity(body));
                best = best.max(max_call_arity(else_body));
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                best = best.max(max_call_arity(body));
            }
            _ => {}
        }
    }
    best
}

fn stmt_list_mutates_var(stmts: &[IoStmt], var: &str) -> bool {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } if name == var => return true,
            IoStmt::If {
                body, else_body, ..
            } if stmt_list_mutates_var(body, var) || stmt_list_mutates_var(else_body, var) => {
                return true;
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. }
                if stmt_list_mutates_var(body, var) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Defines an effectful `io` routine in `module` without calling `finalize_definitions()` yet
/// (callers batch a single `finalize_definitions()` across all newly defined functions).
#[allow(clippy::too_many_arguments)]
pub fn define_io_def_effectful(
    module: &mut JITModule,
    builder_ctx: &mut FunctionBuilderContext,
    fn_counter: &mut u64,
    io_def: &IoDef,
    checked: &CheckedModule,
    scalar_ids: &HashMap<ContentHash, FuncId>,
    pure_io_ids: &HashMap<String, FuncId>,
    direct_pure_io_ok: bool,
    const_tables: &HashMap<String, (*const i64, usize)>,
    cstring_arena: &mut Vec<CString>,
) -> Result<FuncId, EvalError> {
    let ptr_ty = module.target_config().pointer_type();
    if ptr_ty != types::I64 {
        return Err(EvalError::Jit(
            "effectful io_jit requires 64-bit pointer architecture".into(),
        ));
    }

    let mut sig = module.make_signature();
    sig.params.push(AbiParam::new(ptr_ty)); // host_ctx
    sig.params.push(AbiParam::new(ptr_ty)); // vtable
    sig.params.push(AbiParam::new(ptr_ty)); // args_ptr
    sig.returns.push(AbiParam::new(types::I64));

    *fn_counter += 1;
    let sym = format!("uio_eff_{}_{}", *fn_counter, io_def.name);
    let func_id = module
        .declare_function(&sym, Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;

    let mut ctx = module.make_context();
    ctx.func.signature = sig;

    // Pre-declare native scalar `fn`s and (when safe) pure-compute `io` helpers for direct `bl`.
    let mut fn_refs: HashMap<String, FuncRef> = HashMap::new();
    for cf in &checked.fns {
        if let Some(&dep_id) = scalar_ids.get(&cf.content_hash) {
            fn_refs.insert(
                cf.def.name.clone(),
                module.declare_func_in_func(dep_id, &mut ctx.func),
            );
        }
    }
    let mut pure_io_refs: HashMap<String, FuncRef> = HashMap::new();
    if direct_pure_io_ok {
        for (name, &dep_id) in pure_io_ids {
            pure_io_refs.insert(
                name.clone(),
                module.declare_func_in_func(dep_id, &mut ctx.func),
            );
        }
    }

    // Build index lookup maps matching `CompiledIoProgram` and `StateSchema` order.
    let reg_map: HashMap<&str, usize> = checked
        .module
        .state
        .as_ref()
        .map(|s| {
            s.regs
                .iter()
                .enumerate()
                .map(|(i, r)| (r.name.as_str(), i))
                .collect()
        })
        .unwrap_or_default();
    let tbl_map: HashMap<&str, usize> = checked
        .module
        .state
        .as_ref()
        .map(|s| {
            s.tables
                .iter()
                .enumerate()
                .map(|(i, t)| (t.name.as_str(), i))
                .collect()
        })
        .unwrap_or_default();
    let rel_map: HashMap<&str, usize> = checked
        .module
        .state
        .as_ref()
        .map(|s| {
            s.rels
                .iter()
                .enumerate()
                .map(|(i, r)| (r.name.as_str(), i))
                .collect()
        })
        .unwrap_or_default();
    let tx_map: HashMap<&str, usize> = checked
        .module
        .txs
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.as_str(), i))
        .collect();
    let mut ext_map: HashMap<&str, usize> = checked
        .module
        .externs
        .iter()
        .enumerate()
        .map(|(i, e)| (e.alias.as_str(), i))
        .collect();
    let mut next_ext_idx = checked.module.externs.len();
    for (name, _) in crate::io_jit::builtin_net_ext_entries() {
        if !ext_map.contains_key(name) {
            ext_map.insert(name, next_ext_idx);
            next_ext_idx += 1;
        }
    }
    let io_map: HashMap<&str, usize> = checked
        .module
        .ios
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name.as_str(), i))
        .collect();
    let fn_idx_map: HashMap<&str, usize> = checked
        .fns
        .iter()
        .enumerate()
        .map(|(i, f)| (f.def.name.as_str(), i))
        .collect();

    let mut var_names = Vec::new();
    let mut seen = HashSet::new();
    for p in &io_def.params {
        if seen.insert(p.clone()) {
            var_names.push(p.clone());
        }
    }
    collect_all_vars(&io_def.body, &mut var_names, &mut seen);

    let max_args = max_call_arity(&io_def.body).max(1);

    // Import indirect call signatures for the vtable methods.
    let make_sig = |module: &JITModule, params: &[types::Type], ret: Option<types::Type>| {
        let mut s = module.make_signature();
        for &p in params {
            s.params.push(AbiParam::new(p));
        }
        if let Some(r) = ret {
            s.returns.push(AbiParam::new(r));
        }
        s
    };

    let sig_ctx_u = ctx.func.import_signature(make_sig(
        module,
        &[ptr_ty, types::I64],
        Some(types::I64),
    ));
    let sig_ctx_u_i = ctx.func.import_signature(make_sig(
        module,
        &[ptr_ty, types::I64, types::I64],
        Some(types::I64),
    ));
    let sig_ctx_u_i_u = ctx.func.import_signature(make_sig(
        module,
        &[ptr_ty, types::I64, types::I64, types::I64],
        Some(types::I64),
    ));
    let sig_ctx_u_p_u = ctx.func.import_signature(make_sig(
        module,
        &[ptr_ty, types::I64, ptr_ty, types::I64],
        Some(types::I64),
    ));
    let sig_buf_op = ctx.func.import_signature(make_sig(
        module,
        &[ptr_ty, types::I32, types::I64, types::I64, types::I64],
        Some(types::I64),
    ));
    let sig_arg_op = ctx.func.import_signature(make_sig(
        module,
        &[ptr_ty, types::I32, types::I64],
        Some(types::I64),
    ));
    let sig_ctx_only_ret =
        ctx.func
            .import_signature(make_sig(module, &[ptr_ty], Some(types::I64)));
    let sig_ctx_only_void = ctx.func.import_signature(make_sig(module, &[ptr_ty], None));
    let sig_for_tbl_begin = ctx.func.import_signature(make_sig(
        module,
        &[ptr_ty, types::I64, ptr_ty],
        Some(ptr_ty),
    ));

    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);

        let host_ctx = b.block_params(entry)[0];
        let vtable = b.block_params(entry)[1];
        let args_ptr = b.block_params(entry)[2];
        let zero = b.ins().iconst(types::I64, 0);

        let mut vars: HashMap<String, Variable> = HashMap::with_capacity(var_names.len());
        for name in &var_names {
            let v = b.declare_var(types::I64);
            b.def_var(v, zero);
            vars.insert(name.clone(), v);
        }
        for (i, p) in io_def.params.iter().enumerate() {
            let pv = b
                .ins()
                .load(types::I64, MemFlagsData::trusted(), args_ptr, (i * 8) as i32);
            b.def_var(vars[p], pv);
        }

        let last_var = b.declare_var(types::I64);
        b.def_var(last_var, zero);

        // Scratch stack slot for passing call args (`[i64; max_args]`) + 8B slot for `for_tbl` len.
        let arg_slot = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            (max_args * 8) as u32,
            3,
        ));
        let len_slot = b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            8,
            3,
        ));

        let sigs = VtableSigs {
            ctx_u: sig_ctx_u,
            ctx_u_i: sig_ctx_u_i,
            ctx_u_i_u: sig_ctx_u_i_u,
            ctx_u_p_u: sig_ctx_u_p_u,
            buf_op: sig_buf_op,
            arg_op: sig_arg_op,
            ctx_only_ret: sig_ctx_only_ret,
            ctx_only_void: sig_ctx_only_void,
            for_tbl_begin: sig_for_tbl_begin,
        };

        let ret_blk = b.create_block();
        b.append_block_param(ret_blk, types::I64);

        let mut emitter = EffIoEmitter {
            b: &mut b,
            checked,
            host_ctx,
            vtable,
            arg_slot,
            len_slot,
            sigs,
            vars: &vars,
            last_var,
            fn_refs: &fn_refs,
            pure_io_refs: &pure_io_refs,
            const_tables,
            cstring_arena,
            reg_map: &reg_map,
            tbl_map: &tbl_map,
            rel_map: &rel_map,
            tx_map: &tx_map,
            ext_map: &ext_map,
            io_map: &io_map,
            fn_idx_map: &fn_idx_map,
            ptr_ty,
            ret_blk,
            loop_exits: Vec::new(),
            non_neg_vars: HashSet::new(),
            arr_len_vars: HashMap::new(),
            proven_arr_bounds: HashSet::new(),
        };

        let terminated = match emitter.emit_stmts(&io_def.body) {
            Ok(t) => t,
            Err(e) => {
                *builder_ctx = FunctionBuilderContext::new();
                return Err(e);
            }
        };
        if !terminated {
            let ret_v = emitter.b.use_var(last_var);
            emitter.b.ins().jump(ret_blk, &[ret_v.into()]);
        }
        emitter.b.switch_to_block(ret_blk);
        emitter.b.seal_block(ret_blk);
        let rv = emitter.b.block_params(ret_blk)[0];
        emitter.b.ins().return_(&[rv]);
        b.finalize(module.target_config());
    }

    module
        .define_function(func_id, &mut ctx)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    module.clear_context(&mut ctx);
    Ok(func_id)
}

struct VtableSigs {
    ctx_u: SigRef,
    ctx_u_i: SigRef,
    ctx_u_i_u: SigRef,
    ctx_u_p_u: SigRef,
    buf_op: SigRef,
    arg_op: SigRef,
    ctx_only_ret: SigRef,
    ctx_only_void: SigRef,
    for_tbl_begin: SigRef,
}

struct LoopExit {
    exit_blk: Block,
    cont_blk: Block,
    /// Number of active `for_tbl` frames to pop via `for_tbl_end` when breaking out of this loop.
    for_tbl_depth: usize,
}

struct EffIoEmitter<'a, 'b> {
    b: &'a mut FunctionBuilder<'b>,
    checked: &'a CheckedModule,
    host_ctx: ClVal,
    vtable: ClVal,
    arg_slot: StackSlot,
    len_slot: StackSlot,
    sigs: VtableSigs,
    vars: &'a HashMap<String, Variable>,
    last_var: Variable,
    fn_refs: &'a HashMap<String, FuncRef>,
    pure_io_refs: &'a HashMap<String, FuncRef>,
    const_tables: &'a HashMap<String, (*const i64, usize)>,
    cstring_arena: &'a mut Vec<CString>,
    reg_map: &'a HashMap<&'a str, usize>,
    tbl_map: &'a HashMap<&'a str, usize>,
    rel_map: &'a HashMap<&'a str, usize>,
    tx_map: &'a HashMap<&'a str, usize>,
    ext_map: &'a HashMap<&'a str, usize>,
    io_map: &'a HashMap<&'a str, usize>,
    fn_idx_map: &'a HashMap<&'a str, usize>,
    ptr_ty: types::Type,
    ret_blk: Block,
    loop_exits: Vec<LoopExit>,
    non_neg_vars: HashSet<String>,
    arr_len_vars: HashMap<String, String>,
    proven_arr_bounds: HashSet<(String, String)>,
}

impl<'a, 'b> EffIoEmitter<'a, 'b> {
    fn intern_cstr(&mut self, s: &str) -> ClVal {
        let cs = CString::new(s)
            .unwrap_or_else(|_| CString::new(s.replace('\0', "")).unwrap());
        let ptr = cs.as_ptr() as usize as i64;
        self.cstring_arena.push(cs);
        self.b.ins().iconst(types::I64, ptr)
    }

    fn eval_arg(&mut self, arg: &IoArg) -> Result<ClVal, EvalError> {
        match arg {
            IoArg::Lit(v) => Ok(self.b.ins().iconst(types::I64, *v)),
            IoArg::Var(name) => {
                let &v = self
                    .vars
                    .get(name)
                    .ok_or_else(|| EvalError::Jit(format!("undefined io var `{name}`")))?;
                Ok(self.b.use_var(v))
            }
            IoArg::Str(s) => Ok(self.intern_cstr(s)),
        }
    }

    fn load_vtable_fn(&mut self, offset: i32) -> ClVal {
        self.b
            .ins()
            .load(self.ptr_ty, MemFlagsData::trusted(), self.vtable, offset)
    }

    fn call_vtable_args(
        &mut self,
        offset: i32,
        idx: usize,
        args: &[IoArg],
    ) -> Result<ClVal, EvalError> {
        // Evaluate all args first before writing into the shared scratch slot.
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(self.eval_arg(a)?);
        }
        for (i, v) in vals.into_iter().enumerate() {
            self.b
                .ins()
                .stack_store(types::I64, v, self.arg_slot, (i * 8) as i32);
        }
        let fptr = self.load_vtable_fn(offset);
        let idx_v = self.b.ins().iconst(types::I64, idx as i64);
        let aptr = self.b.ins().stack_addr(self.ptr_ty, self.arg_slot, 0);
        let n_v = self.b.ins().iconst(types::I64, args.len() as i64);
        let inst = self.b.ins().call_indirect(
            self.sigs.ctx_u_p_u,
            fptr,
            &[self.host_ctx, idx_v, aptr, n_v],
        );
        Ok(self.b.inst_results(inst)[0])
    }

    fn emit_buf_op(
        &mut self,
        kind: u32,
        buf: &IoArg,
        offset: &IoArg,
        val: Option<&IoArg>,
    ) -> Result<ClVal, EvalError> {
        let bp = self.eval_arg(buf)?;
        let off = self.eval_arg(offset)?;
        let v = match val {
            Some(a) => self.eval_arg(a)?,
            None => self.b.ins().iconst(types::I64, 0),
        };
        let fptr = self.load_vtable_fn(OFF_BUF_OP);
        let k = self.b.ins().iconst(types::I32, i64::from(kind));
        let inst = self.b.ins().call_indirect(
            self.sigs.buf_op,
            fptr,
            &[self.host_ctx, k, bp, off, v],
        );
        Ok(self.b.inst_results(inst)[0])
    }

    fn emit_ptr_write(
        &mut self,
        ptr: &IoArg,
        offset: &IoArg,
        val: &IoArg,
        width: u8,
    ) -> Result<(), EvalError> {
        let p = self.eval_arg(ptr)?;
        let off = self.eval_arg(offset)?;
        let v = self.eval_arg(val)?;
        let zero = self.b.ins().iconst(types::I64, 0);
        let p_ok = self.b.ins().icmp(IntCC::NotEqual, p, zero);
        let off_known_non_neg = match offset {
            IoArg::Lit(c) => *c >= 0,
            IoArg::Var(name) => self.non_neg_vars.contains(name),
            IoArg::Str(_) => false,
        };
        let ok = if off_known_non_neg {
            p_ok
        } else {
            let off_ok = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, off, zero);
            self.b.ins().band(p_ok, off_ok)
        };
        let store_blk = self.b.create_block();
        let done_blk = self.b.create_block();
        self.b.ins().brif(ok, store_blk, &[], done_blk, &[]);
        self.b.switch_to_block(store_blk);
        self.b.seal_block(store_blk);
        let addr = self.b.ins().iadd(p, off);
        match width {
            1 => {
                self.b.ins().istore8(MemFlagsData::new(), v, addr, 0);
            }
            2 => {
                self.b.ins().istore16(MemFlagsData::new(), v, addr, 0);
            }
            4 => {
                self.b.ins().istore32(MemFlagsData::new(), v, addr, 0);
            }
            8 => {
                self.b.ins().store(MemFlagsData::new(), v, addr, 0);
            }
            _ => unreachable!(),
        }
        self.b.ins().jump(done_blk, &[]);
        self.b.switch_to_block(done_blk);
        self.b.seal_block(done_blk);
        Ok(())
    }

    fn emit_ptr_read(
        &mut self,
        ptr: &IoArg,
        offset: &IoArg,
        width: u8,
        unsigned: bool,
    ) -> Result<ClVal, EvalError> {
        let p = self.eval_arg(ptr)?;
        let off = self.eval_arg(offset)?;
        let zero = self.b.ins().iconst(types::I64, 0);
        let p_ok = self.b.ins().icmp(IntCC::NotEqual, p, zero);
        let off_known_non_neg = match offset {
            IoArg::Lit(c) => *c >= 0,
            IoArg::Var(name) => self.non_neg_vars.contains(name),
            IoArg::Str(_) => false,
        };
        let ok = if off_known_non_neg {
            p_ok
        } else {
            let off_ok = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, off, zero);
            self.b.ins().band(p_ok, off_ok)
        };
        let load_blk = self.b.create_block();
        let merge_blk = self.b.create_block();
        self.b.append_block_param(merge_blk, types::I64);
        self.b
            .ins()
            .brif(ok, load_blk, &[], merge_blk, &[zero.into()]);
        self.b.switch_to_block(load_blk);
        self.b.seal_block(load_blk);
        let addr = self.b.ins().iadd(p, off);
        let val = match (width, unsigned) {
            (1, _) => self.b.ins().uload8(types::I64, MemFlagsData::new(), addr, 0),
            (2, _) => self.b.ins().uload16(types::I64, MemFlagsData::new(), addr, 0),
            (4, false) => self.b.ins().sload32(MemFlagsData::new(), addr, 0),
            (4, true) => self.b.ins().uload32(MemFlagsData::new(), addr, 0),
            (8, _) => self.b.ins().load(types::I64, MemFlagsData::new(), addr, 0),
            _ => unreachable!(),
        };
        self.b.ins().jump(merge_blk, &[val.into()]);
        self.b.switch_to_block(merge_blk);
        self.b.seal_block(merge_blk);
        Ok(self.b.block_params(merge_blk)[0])
    }

    fn emit_stmts(&mut self, stmts: &[IoStmt]) -> Result<bool, EvalError> {
        for stmt in stmts {
            match stmt {
                IoStmt::Break => {
                    let (exit_blk, pop_n) = {
                        let top = self
                            .loop_exits
                            .last()
                            .ok_or_else(|| EvalError::Jit("break outside loop".into()))?;
                        (top.exit_blk, top.for_tbl_depth)
                    };
                    if pop_n > 0 {
                        let fptr = self.load_vtable_fn(OFF_FOR_TBL_END);
                        for _ in 0..pop_n {
                            self.b
                                .ins()
                                .call_indirect(self.sigs.ctx_only_void, fptr, &[self.host_ctx]);
                        }
                    }
                    self.b.ins().jump(exit_blk, &[]);
                    return Ok(true);
                }
                IoStmt::Continue => {
                    let cont_blk = self
                        .loop_exits
                        .last()
                        .ok_or_else(|| EvalError::Jit("continue outside loop".into()))?
                        .cont_blk;
                    self.b.ins().jump(cont_blk, &[]);
                    return Ok(true);
                }
                IoStmt::Return { expr } => {
                    let val = match expr {
                        Some(e) => self.emit_expr(e)?,
                        None => self.b.ins().iconst(types::I64, 0),
                    };
                    let total_pops: usize = self.loop_exits.iter().map(|l| l.for_tbl_depth).sum();
                    if total_pops > 0 {
                        let fptr = self.load_vtable_fn(OFF_FOR_TBL_END);
                        for _ in 0..total_pops {
                            self.b
                                .ins()
                                .call_indirect(self.sigs.ctx_only_void, fptr, &[self.host_ctx]);
                        }
                    }
                    self.b.ins().jump(self.ret_blk, &[val.into()]);
                    return Ok(true);
                }
                IoStmt::Exit { code } => {
                    let vc = self.eval_arg(code)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_proc_exit as *const () as usize,
                        &[vc],
                    );
                }
                IoStmt::Probe { .. } => {}
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    let val = self.emit_expr(expr)?;
                    let var = self.vars[name];
                    self.b.def_var(var, val);
                    self.b.def_var(self.last_var, val);
                    self.non_neg_vars.remove(name);
                    self.arr_len_vars.remove(name);
                    self.arr_len_vars.retain(|_, a| a != name);
                    if let IoExpr::ArrLen { arr: IoArg::Var(a) } = expr {
                        self.arr_len_vars.insert(name.clone(), a.clone());
                    }
                }
                IoStmt::Expr(expr) => {
                    let val = self.emit_expr(expr)?;
                    self.b.def_var(self.last_var, val);
                }
                IoStmt::BufSetI32 { buf, offset, val } => {
                    self.emit_buf_op(0, buf, offset, Some(val))?;
                }
                IoStmt::BufSetI64 { buf, offset, val } => {
                    self.emit_buf_op(1, buf, offset, Some(val))?;
                }
                IoStmt::BufSetU8 { buf, offset, val } => {
                    self.emit_buf_op(2, buf, offset, Some(val))?;
                }
                IoStmt::PtrWriteU8 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 1)?;
                }
                IoStmt::PtrWriteU16 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 2)?;
                }
                IoStmt::PtrWriteI32 { ptr, offset, val }
                | IoStmt::PtrWriteU32 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 4)?;
                }
                IoStmt::PtrWriteI64 { ptr, offset, val } => {
                    self.emit_ptr_write(ptr, offset, val, 8)?;
                }
                IoStmt::AtomicStoreI64 { ptr, offset, val } => {
                    let vp = self.eval_arg(ptr)?;
                    let vo = self.eval_arg(offset)?;
                    let vv = self.eval_arg(val)?;
                    crate::io_jit::emit_atomic_store_i64(self.b, vp, vo, vv);
                }
                IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                    let vp = self.eval_arg(ptr)?;
                    let vo = self.eval_arg(offset)?;
                    let vv = self.eval_arg(val)?;
                    crate::io_jit::emit_atomic_store_u32(self.b, vp, vo, vv);
                }
                IoStmt::AtomicFence => {
                    crate::io_jit::emit_atomic_fence(self.b);
                }
                IoStmt::ArrSet {
                    arr,
                    idx,
                    val,
                    elem_size,
                } => {
                    let va = self.eval_arg(arr)?;
                    let vi = self.eval_arg(idx)?;
                    let vv = self.eval_arg(val)?;
                    if let (IoArg::Var(a), IoArg::Var(i)) = (arr, idx)
                        && self.proven_arr_bounds.contains(&(a.clone(), i.clone()))
                    {
                        crate::io_jit::emit_arr_set_unchecked(self.b, va, vi, vv, *elem_size);
                    } else {
                        crate::io_jit::emit_arr_set(self.b, va, vi, vv, *elem_size);
                    }
                }
                IoStmt::MemCopy { dst, src, len } => {
                    let vd = self.eval_arg(dst)?;
                    let vs = self.eval_arg(src)?;
                    let vl = self.eval_arg(len)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_mem_copy as *const () as usize,
                        &[vd, vs, vl],
                    );
                }
                IoStmt::MemSet { dst, byte, len } => {
                    let vd = self.eval_arg(dst)?;
                    let vb = self.eval_arg(byte)?;
                    let vl = self.eval_arg(len)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_mem_set as *const () as usize,
                        &[vd, vb, vl],
                    );
                }
                IoStmt::BytesPush { buf, ptr, len } => {
                    let vb = self.eval_arg(buf)?;
                    let vp = self.eval_arg(ptr)?;
                    let vl = self.eval_arg(len)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_bytes_push as *const () as usize,
                        &[vb, vp, vl],
                    );
                }
                IoStmt::BytesPushU8 { buf, byte } => {
                    let vb = self.eval_arg(buf)?;
                    let vc = self.eval_arg(byte)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_bytes_push_u8 as *const () as usize,
                        &[vb, vc],
                    );
                }
                IoStmt::BytesPushI64 { buf, val } => {
                    let vb = self.eval_arg(buf)?;
                    let vv = self.eval_arg(val)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_bytes_push_i64 as *const () as usize,
                        &[vb, vv],
                    );
                }
                IoStmt::BytesClear { buf } => {
                    let vb = self.eval_arg(buf)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_bytes_clear as *const () as usize,
                        &[vb],
                    );
                }
                IoStmt::BytesSet { buf, idx, byte } => {
                    let vb = self.eval_arg(buf)?;
                    let vi = self.eval_arg(idx)?;
                    let vc = self.eval_arg(byte)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_bytes_set as *const () as usize,
                        &[vb, vi, vc],
                    );
                }
                IoStmt::MapSet {
                    map,
                    kptr,
                    klen,
                    vptr,
                    vlen,
                } => {
                    let vm = self.eval_arg(map)?;
                    let vkp = self.eval_arg(kptr)?;
                    let vkl = self.eval_arg(klen)?;
                    let vvp = self.eval_arg(vptr)?;
                    let vvl = self.eval_arg(vlen)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_map_set as *const () as usize,
                        &[vm, vkp, vkl, vvp, vvl],
                    );
                }
                IoStmt::MapSetI64 {
                    map,
                    kptr,
                    klen,
                    val,
                } => {
                    let vm = self.eval_arg(map)?;
                    let vkp = self.eval_arg(kptr)?;
                    let vkl = self.eval_arg(klen)?;
                    let vv = self.eval_arg(val)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_map_set_i64 as *const () as usize,
                        &[vm, vkp, vkl, vv],
                    );
                }
                IoStmt::MapClear { map } => {
                    let vm = self.eval_arg(map)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_map_clear as *const () as usize,
                        &[vm],
                    );
                }
                IoStmt::MapSort { map, mode } => {
                    let vm = self.eval_arg(map)?;
                    let vmode = self.eval_arg(mode)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_map_sort as *const () as usize,
                        &[vm, vmode],
                    );
                }
                IoStmt::VecPush { vec, val } => {
                    let vv = self.eval_arg(vec)?;
                    let vx = self.eval_arg(val)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_vec_push as *const () as usize,
                        &[vv, vx],
                    );
                }
                IoStmt::VecSet { vec, idx, val } => {
                    let vv = self.eval_arg(vec)?;
                    let vi = self.eval_arg(idx)?;
                    let vx = self.eval_arg(val)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_vec_set as *const () as usize,
                        &[vv, vi, vx],
                    );
                }
                IoStmt::VecClear { vec } => {
                    let vv = self.eval_arg(vec)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_vec_clear as *const () as usize,
                        &[vv],
                    );
                }
                IoStmt::VecTrunc { vec, new_len } => {
                    let vv = self.eval_arg(vec)?;
                    let vn = self.eval_arg(new_len)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_vec_trunc as *const () as usize,
                        &[vv, vn],
                    );
                }
                IoStmt::VecSort { vec } => {
                    let vv = self.eval_arg(vec)?;
                    let _ = crate::io_jit::emit_intrinsic_call(
                        self.b,
                        self.ptr_ty,
                        crate::io_jit::ultra_vec_sort as *const () as usize,
                        &[vv],
                    );
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    let cv = self.eval_arg(cond)?;
                    let zero = self.b.ins().iconst(types::I64, 0);
                    let nz = self.b.ins().icmp(IntCC::NotEqual, cv, zero);

                    let then_blk = self.b.create_block();
                    let else_blk = self.b.create_block();
                    let merge_blk = self.b.create_block();

                    self.b.ins().brif(nz, then_blk, &[], else_blk, &[]);

                    self.b.switch_to_block(then_blk);
                    self.b.seal_block(then_blk);
                    let then_term = self.emit_stmts(body)?;
                    if !then_term {
                        self.b.ins().jump(merge_blk, &[]);
                    }

                    self.b.switch_to_block(else_blk);
                    self.b.seal_block(else_blk);
                    let else_term = self.emit_stmts(else_body)?;
                    if !else_term {
                        self.b.ins().jump(merge_blk, &[]);
                    }

                    self.b.seal_block(merge_blk);
                    if then_term && else_term {
                        return Ok(true);
                    }
                    self.b.switch_to_block(merge_blk);
                }
                IoStmt::While { cond, body } => {
                    let header_blk = self.b.create_block();
                    let body_blk = self.b.create_block();
                    let exit_blk = self.b.create_block();

                    self.b.ins().jump(header_blk, &[]);
                    self.b.switch_to_block(header_blk);
                    let cv = self.eval_arg(cond)?;
                    let zero = self.b.ins().iconst(types::I64, 0);
                    let nz = self.b.ins().icmp(IntCC::NotEqual, cv, zero);
                    self.b.ins().brif(nz, body_blk, &[], exit_blk, &[]);

                    self.b.switch_to_block(body_blk);
                    self.b.seal_block(body_blk);
                    self.loop_exits.push(LoopExit {
                        exit_blk,
                        cont_blk: header_blk,
                        for_tbl_depth: 0,
                    });
                    let term = self.emit_stmts(body)?;
                    self.loop_exits.pop();
                    if !term {
                        self.b.ins().jump(header_blk, &[]);
                    }

                    self.b.seal_block(header_blk);
                    self.b.switch_to_block(exit_blk);
                    self.b.seal_block(exit_blk);
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    let sv = self.eval_arg(start)?;
                    let ev = self.eval_arg(end)?;
                    let iv = self.vars[var];
                    self.b.def_var(iv, sv);

                    let header_blk = self.b.create_block();
                    let body_blk = self.b.create_block();
                    let step_blk = self.b.create_block();
                    let exit_blk = self.b.create_block();

                    self.b.ins().jump(header_blk, &[]);
                    self.b.switch_to_block(header_blk);
                    let cur = self.b.use_var(iv);
                    let cond = self.b.ins().icmp(IntCC::SignedLessThan, cur, ev);
                    self.b.ins().brif(cond, body_blk, &[], exit_blk, &[]);

                    self.b.switch_to_block(body_blk);
                    self.b.seal_block(body_blk);
                    let inserted_non_neg = matches!(start, IoArg::Lit(s) if *s >= 0)
                        && !stmt_list_mutates_var(body, var)
                        && self.non_neg_vars.insert(var.clone());
                    let proven_pair = if matches!(start, IoArg::Lit(0))
                        && !stmt_list_mutates_var(body, var)
                        && let IoArg::Var(end_var) = end
                        && let Some(arr_var) = self.arr_len_vars.get(end_var).cloned()
                        && !stmt_list_mutates_var(body, &arr_var)
                        && self.proven_arr_bounds.insert((arr_var.clone(), var.clone()))
                    {
                        Some((arr_var, var.clone()))
                    } else {
                        None
                    };
                    self.loop_exits.push(LoopExit {
                        exit_blk,
                        cont_blk: step_blk,
                        for_tbl_depth: 0,
                    });
                    let term = self.emit_stmts(body)?;
                    self.loop_exits.pop();
                    if let Some(pair) = proven_pair {
                        self.proven_arr_bounds.remove(&pair);
                    }
                    if inserted_non_neg {
                        self.non_neg_vars.remove(var);
                    }
                    if !term {
                        self.b.ins().jump(step_blk, &[]);
                    }

                    self.b.switch_to_block(step_blk);
                    self.b.seal_block(step_blk);
                    let cur2 = self.b.use_var(iv);
                    let one = self.b.ins().iconst(types::I64, 1);
                    let next = self.b.ins().iadd(cur2, one);
                    self.b.def_var(iv, next);
                    self.b.ins().jump(header_blk, &[]);

                    self.b.seal_block(header_blk);
                    self.b.switch_to_block(exit_blk);
                    self.b.seal_block(exit_blk);
                }
                IoStmt::ForTbl {
                    table,
                    id_var,
                    body,
                } => {
                    let tbl_idx = *self
                        .tbl_map
                        .get(table.as_str())
                        .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?;
                    let fptr_begin = self.load_vtable_fn(OFF_FOR_TBL_BEGIN);
                    let tidx_v = self.b.ins().iconst(types::I64, tbl_idx as i64);
                    let len_ptr = self.b.ins().stack_addr(self.ptr_ty, self.len_slot, 0);
                    let inst = self.b.ins().call_indirect(
                        self.sigs.for_tbl_begin,
                        fptr_begin,
                        &[self.host_ctx, tidx_v, len_ptr],
                    );
                    let keys_ptr = self.b.inst_results(inst)[0];
                    let count = self
                        .b
                        .ins()
                        .load(types::I64, MemFlagsData::trusted(), len_ptr, 0);

                    let idx_var = self.b.declare_var(types::I64);
                    let zero = self.b.ins().iconst(types::I64, 0);
                    self.b.def_var(idx_var, zero);
                    let id_v = self.vars[id_var];

                    let header_blk = self.b.create_block();
                    let body_blk = self.b.create_block();
                    let step_blk = self.b.create_block();
                    let normal_end_blk = self.b.create_block();
                    let exit_blk = self.b.create_block();

                    self.b.ins().jump(header_blk, &[]);
                    self.b.switch_to_block(header_blk);
                    let cur_i = self.b.use_var(idx_var);
                    let cond = self.b.ins().icmp(IntCC::SignedLessThan, cur_i, count);
                    self.b.ins().brif(cond, body_blk, &[], normal_end_blk, &[]);

                    self.b.switch_to_block(body_blk);
                    self.b.seal_block(body_blk);
                    let off = self.b.ins().ishl_imm_u(cur_i, 3);
                    let kaddr = self.b.ins().iadd(keys_ptr, off);
                    let key = self
                        .b
                        .ins()
                        .load(types::I64, MemFlagsData::trusted(), kaddr, 0);
                    self.b.def_var(id_v, key);

                    // `break` inside this `for_tbl` pops 1 host key-vec frame before jumping to `exit_blk`.
                    self.loop_exits.push(LoopExit {
                        exit_blk,
                        cont_blk: step_blk,
                        for_tbl_depth: 1,
                    });
                    let term = self.emit_stmts(body)?;
                    self.loop_exits.pop();
                    if !term {
                        self.b.ins().jump(step_blk, &[]);
                    }

                    self.b.switch_to_block(step_blk);
                    self.b.seal_block(step_blk);
                    let cur2 = self.b.use_var(idx_var);
                    let one = self.b.ins().iconst(types::I64, 1);
                    let next = self.b.ins().iadd(cur2, one);
                    self.b.def_var(idx_var, next);
                    self.b.ins().jump(header_blk, &[]);

                    self.b.seal_block(header_blk);
                    self.b.switch_to_block(normal_end_blk);
                    self.b.seal_block(normal_end_blk);
                    let fptr_end = self.load_vtable_fn(OFF_FOR_TBL_END);
                    self.b.ins().call_indirect(
                        self.sigs.ctx_only_void,
                        fptr_end,
                        &[self.host_ctx],
                    );
                    self.b.ins().jump(exit_blk, &[]);

                    self.b.switch_to_block(exit_blk);
                    self.b.seal_block(exit_blk);
                }
            }
        }
        Ok(false)
    }

    fn emit_expr(&mut self, expr: &IoExpr) -> Result<ClVal, EvalError> {
        match expr {
            IoExpr::Val(a) => self.eval_arg(a),
            IoExpr::Bin { op, a, b } => {
                let x = self.eval_arg(a)?;
                let y = self.eval_arg(b)?;
                Ok(emit_cl_bin(self.b, *op, x, y))
            }
            IoExpr::Un { op, a } => {
                let x = self.eval_arg(a)?;
                Ok(emit_cl_un(self.b, *op, x))
            }
            IoExpr::Sel { cond, t, f } => {
                let c = self.eval_arg(cond)?;
                let tv = self.eval_arg(t)?;
                let ev = self.eval_arg(f)?;
                let z = self.b.ins().iconst(types::I64, 0);
                let nz = self.b.ins().icmp(IntCC::NotEqual, c, z);
                Ok(self.b.ins().select(nz, tv, ev))
            }
            IoExpr::PtrReadU8 { ptr, offset } => self.emit_ptr_read(ptr, offset, 1, true),
            IoExpr::PtrReadU16 { ptr, offset } => self.emit_ptr_read(ptr, offset, 2, true),
            IoExpr::PtrReadI32 { ptr, offset } => self.emit_ptr_read(ptr, offset, 4, false),
            IoExpr::PtrReadU32 { ptr, offset } => self.emit_ptr_read(ptr, offset, 4, true),
            IoExpr::PtrReadI64 { ptr, offset } => self.emit_ptr_read(ptr, offset, 8, false),
            IoExpr::AtomicLoadI64 { ptr, offset } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                Ok(crate::io_jit::emit_atomic_load_i64(self.b, vp, vo))
            }
            IoExpr::AtomicLoadU32 { ptr, offset } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                Ok(crate::io_jit::emit_atomic_load_u32(self.b, vp, vo))
            }
            IoExpr::AtomicCasI64 {
                ptr,
                offset,
                expected,
                desired,
            } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                let ve = self.eval_arg(expected)?;
                let vd = self.eval_arg(desired)?;
                Ok(crate::io_jit::emit_atomic_cas_i64(self.b, vp, vo, ve, vd))
            }
            IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
                let vp = self.eval_arg(ptr)?;
                let vo = self.eval_arg(offset)?;
                let vd = self.eval_arg(delta)?;
                Ok(crate::io_jit::emit_atomic_fetch_add_i64(self.b, vp, vo, vd))
            }
            IoExpr::ThreadSpawn { func, arg } => {
                let idx = *self
                    .io_map
                    .get(func.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown io `{func}` in thread_spawn")))?;
                let arg_v = self.eval_arg(arg)?;
                let fptr = self.load_vtable_fn(OFF_BUF_OP);
                let kind_v = self.b.ins().iconst(types::I32, 10);
                let idx_v = self.b.ins().iconst(types::I64, idx as i64);
                let zero_v = self.b.ins().iconst(types::I64, 0);
                let inst = self.b.ins().call_indirect(
                    self.sigs.buf_op,
                    fptr,
                    &[self.host_ctx, kind_v, idx_v, arg_v, zero_v],
                );
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ThreadJoin { tid } => {
                let vt = self.eval_arg(tid)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_thread_join as *const () as usize,
                    &[vt],
                ))
            }
            IoExpr::CpuCount => Ok(crate::io_jit::emit_intrinsic_call(
                self.b,
                self.ptr_ty,
                crate::io_jit::ultra_cpu_count as *const () as usize,
                &[],
            )),
            IoExpr::BufAlloc { size } => {
                let fptr = self.load_vtable_fn(OFF_BUF_ALLOC);
                let sz = self.b.ins().iconst(types::I64, *size as i64);
                let inst = self
                    .b
                    .ins()
                    .call_indirect(self.sigs.ctx_u, fptr, &[self.host_ctx, sz]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::BufGetU32 { buf, offset } => self.emit_buf_op(3, buf, offset, None),
            IoExpr::BufGetI64 { buf, offset } => self.emit_buf_op(4, buf, offset, None),
            IoExpr::BufGetU8 { buf, offset } => self.emit_buf_op(5, buf, offset, None),
            IoExpr::RegGet { reg } => {
                let idx = *self
                    .reg_map
                    .get(reg.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown reg `{reg}`")))?;
                let fptr = self.load_vtable_fn(OFF_REG_GET);
                let idx_v = self.b.ins().iconst(types::I64, idx as i64);
                let inst = self
                    .b
                    .ins()
                    .call_indirect(self.sigs.ctx_u, fptr, &[self.host_ctx, idx_v]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TblHas { table, id } => {
                let idx = *self
                    .tbl_map
                    .get(table.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?;
                let id_v = self.eval_arg(id)?;
                let fptr = self.load_vtable_fn(OFF_TBL_HAS);
                let idx_v = self.b.ins().iconst(types::I64, idx as i64);
                let inst = self.b.ins().call_indirect(
                    self.sigs.ctx_u_i,
                    fptr,
                    &[self.host_ctx, idx_v, id_v],
                );
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TblGet { table, id, col, .. } => {
                let idx = *self
                    .tbl_map
                    .get(table.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?;
                let id_v = self.eval_arg(id)?;
                let fptr = self.load_vtable_fn(OFF_TBL_GET);
                let idx_v = self.b.ins().iconst(types::I64, idx as i64);
                let col_v = self.b.ins().iconst(types::I64, *col as i64);
                let inst = self.b.ins().call_indirect(
                    self.sigs.ctx_u_i_u,
                    fptr,
                    &[self.host_ctx, idx_v, id_v, col_v],
                );
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::TblCount { table } => {
                let idx = *self
                    .tbl_map
                    .get(table.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown table `{table}`")))?;
                let fptr = self.load_vtable_fn(OFF_TBL_COUNT);
                let idx_v = self.b.ins().iconst(types::I64, idx as i64);
                let inst = self
                    .b
                    .ins()
                    .call_indirect(self.sigs.ctx_u, fptr, &[self.host_ctx, idx_v]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::RelCount { rel } => {
                let idx = *self
                    .rel_map
                    .get(rel.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown rel `{rel}`")))?;
                let fptr = self.load_vtable_fn(OFF_REL_COUNT);
                let idx_v = self.b.ins().iconst(types::I64, idx as i64);
                let inst = self
                    .b
                    .ins()
                    .call_indirect(self.sigs.ctx_u, fptr, &[self.host_ctx, idx_v]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::StepTx { tx, args } => {
                let idx = *self
                    .tx_map
                    .get(tx.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown tx `{tx}`")))?;
                self.call_vtable_args(OFF_STEP_TX, idx, args)
            }
            IoExpr::ExtCall { name, args } => {
                let idx = *self
                    .ext_map
                    .get(name.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown extern `{name}`")))?;
                self.call_vtable_args(OFF_EXT_CALL, idx, args)
            }
            IoExpr::IoCall { func, args } => {
                if let Some(&fref) = self.pure_io_refs.get(func) {
                    let mut vals = Vec::with_capacity(args.len());
                    for a in args {
                        vals.push(self.eval_arg(a)?);
                    }
                    let inst = self.b.ins().call(fref, &vals);
                    return Ok(self.b.inst_results(inst)[0]);
                }
                let idx = *self
                    .io_map
                    .get(func.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown io `{func}`")))?;
                self.call_vtable_args(OFF_IO_CALL, idx, args)
            }
            IoExpr::FnCall { func, args } => {
                if let Some(&fref) = self.fn_refs.get(func) {
                    let mut vals = Vec::with_capacity(args.len());
                    for a in args {
                        vals.push(self.eval_arg(a)?);
                    }
                    if let Some(cf) = self.checked.get_fn(func)
                        && is_inlinable_scalar(cf)
                    {
                        return Ok(emit_scalar_fn_inline(
                            self.b,
                            cf,
                            &vals,
                            self.checked,
                            self.fn_refs,
                            0,
                        ));
                    }
                    let inst = self.b.ins().call(fref, &vals);
                    return Ok(self.b.inst_results(inst)[0]);
                }
                let idx = *self
                    .fn_idx_map
                    .get(func.as_str())
                    .ok_or_else(|| EvalError::Jit(format!("unknown fn `{func}`")))?;
                self.call_vtable_args(OFF_FN_CALL, idx, args)
            }
            IoExpr::ArgCount => {
                let fptr = self.load_vtable_fn(OFF_ARG_OP);
                let k = self.b.ins().iconst(types::I32, 0);
                let z = self.b.ins().iconst(types::I64, 0);
                let inst = self
                    .b
                    .ins()
                    .call_indirect(self.sigs.arg_op, fptr, &[self.host_ctx, k, z]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArgLen { index } => {
                let iv = self.eval_arg(index)?;
                let fptr = self.load_vtable_fn(OFF_ARG_OP);
                let k = self.b.ins().iconst(types::I32, 1);
                let inst = self
                    .b
                    .ins()
                    .call_indirect(self.sigs.arg_op, fptr, &[self.host_ctx, k, iv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArgPtr { index } => {
                let iv = self.eval_arg(index)?;
                let fptr = self.load_vtable_fn(OFF_ARG_OP);
                let k = self.b.ins().iconst(types::I32, 2);
                let inst = self
                    .b
                    .ins()
                    .call_indirect(self.sigs.arg_op, fptr, &[self.host_ctx, k, iv]);
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ConstGet { name, idx } => {
                let iv = self.eval_arg(idx)?;
                let (ptr, len) = self.const_tables[name];
                Ok(emit_const_get(self.b, self.ptr_ty, ptr, len, iv))
            }
            IoExpr::ConstLen { name } => {
                let (_, len) = self.const_tables[name];
                Ok(self.b.ins().iconst(types::I64, len as i64))
            }
            IoExpr::MemEq { a, b, len } => {
                let va = self.eval_arg(a)?;
                let vb = self.eval_arg(b)?;
                let vl = self.eval_arg(len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_eq as *const () as usize,
                    &[va, vb, vl],
                ))
            }
            IoExpr::MemFind {
                hay,
                hlen,
                needle,
                nlen,
            } => {
                let vh = self.eval_arg(hay)?;
                let vhl = self.eval_arg(hlen)?;
                let vn = self.eval_arg(needle)?;
                let vnl = self.eval_arg(nlen)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_find as *const () as usize,
                    &[vh, vhl, vn, vnl],
                ))
            }
            IoExpr::FmtI64 { val, dst, cap } => {
                let vv = self.eval_arg(val)?;
                let vd = self.eval_arg(dst)?;
                let vc = self.eval_arg(cap)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_fmt_i64 as *const () as usize,
                    &[vv, vd, vc],
                ))
            }
            IoExpr::ParseI64 { ptr, len } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_parse_i64 as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::MemFindU8 { ptr, len, byte } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vb = self.eval_arg(byte)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_find_u8 as *const () as usize,
                    &[vp, vl, vb],
                ))
            }
            IoExpr::MemCountU8 { ptr, len, byte } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vb = self.eval_arg(byte)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_count_u8 as *const () as usize,
                    &[vp, vl, vb],
                ))
            }
            IoExpr::MemCountClass { ptr, len, lut } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let (lut_ptr, _) = self.const_tables[lut];
                let vlp = self.b.ins().iconst(types::I64, lut_ptr as usize as i64);
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_count_class as *const () as usize,
                    &[vp, vl, vlp],
                ))
            }
            IoExpr::MemCountRuns {
                ptr,
                len,
                lut,
                init_in,
            } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let (lut_ptr, _) = self.const_tables[lut];
                let vlp = self.b.ins().iconst(types::I64, lut_ptr as usize as i64);
                let vin = self.eval_arg(init_in)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_count_runs as *const () as usize,
                    &[vp, vl, vlp, vin],
                ))
            }
            IoExpr::ArrAlloc { elem_size, len } => {
                let fptr = self.load_vtable_fn(OFF_BUF_OP);
                let k = self.b.ins().iconst(types::I32, 6);
                let esz = self.b.ins().iconst(types::I64, i64::from(*elem_size));
                let lv = self.eval_arg(len)?;
                let z = self.b.ins().iconst(types::I64, 0);
                let inst = self.b.ins().call_indirect(
                    self.sigs.buf_op,
                    fptr,
                    &[self.host_ctx, k, esz, lv, z],
                );
                Ok(self.b.inst_results(inst)[0])
            }
            IoExpr::ArrGet {
                arr,
                idx,
                elem_size,
            } => {
                let va = self.eval_arg(arr)?;
                let vi = self.eval_arg(idx)?;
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
                let va = self.eval_arg(arr)?;
                Ok(crate::io_jit::emit_arr_len(self.b, va))
            }
            IoExpr::MemFindClass { ptr, len, lut } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let (lut_ptr, _) = self.const_tables[lut];
                let vlp = self.b.ins().iconst(types::I64, lut_ptr as usize as i64);
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_find_class as *const () as usize,
                    &[vp, vl, vlp],
                ))
            }
            IoExpr::MemHash { ptr, len } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_hash as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::MemCrc32 { ptr, len, seed } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vs = self.eval_arg(seed)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_crc32 as *const () as usize,
                    &[vp, vl, vs],
                ))
            }
            IoExpr::MemSha256 { ptr, len } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_sha256 as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::MemCompress { ptr, len, mode } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vm = self.eval_arg(mode)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_compress as *const () as usize,
                    &[vp, vl, vm],
                ))
            }
            IoExpr::MemDecompress { ptr, len, mode } => {
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                let vm = self.eval_arg(mode)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_decompress as *const () as usize,
                    &[vp, vl, vm],
                ))
            }
            IoExpr::BytesNew { cap } => {
                let vc = self.eval_arg(cap)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_bytes_new as *const () as usize,
                    &[vc],
                ))
            }
            IoExpr::BytesPtr { buf } => {
                let vb = self.eval_arg(buf)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_bytes_ptr as *const () as usize,
                    &[vb],
                ))
            }
            IoExpr::BytesLen { buf } => {
                let vb = self.eval_arg(buf)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_bytes_len as *const () as usize,
                    &[vb],
                ))
            }
            IoExpr::BytesGet { buf, idx } => {
                let vb = self.eval_arg(buf)?;
                let vi = self.eval_arg(idx)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_bytes_get as *const () as usize,
                    &[vb, vi],
                ))
            }
            IoExpr::MapNew => Ok(crate::io_jit::emit_intrinsic_call(
                self.b,
                self.ptr_ty,
                crate::io_jit::ultra_map_new as *const () as usize,
                &[],
            )),
            IoExpr::MapGetPtr { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_get_ptr as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapGetLen { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_get_len as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapGetI64 {
                map,
                kptr,
                klen,
                default,
            } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                let vd = self.eval_arg(default)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_get_i64 as *const () as usize,
                    &[vm, vkp, vkl, vd],
                ))
            }
            IoExpr::MapHas { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_has as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapDel { map, kptr, klen } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_del as *const () as usize,
                    &[vm, vkp, vkl],
                ))
            }
            IoExpr::MapLen { map } => {
                let vm = self.eval_arg(map)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_len as *const () as usize,
                    &[vm],
                ))
            }
            IoExpr::MapKeyPtr { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_key_ptr as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapKeyLen { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_key_len as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapValPtr { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_val_ptr as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapValLen { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_val_len as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::MapValI64 { map, idx } => {
                let vm = self.eval_arg(map)?;
                let vi = self.eval_arg(idx)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_val_i64 as *const () as usize,
                    &[vm, vi],
                ))
            }
            IoExpr::IoWrite { fd, ptr, len } => {
                let vf = self.eval_arg(fd)?;
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_io_write as *const () as usize,
                    &[vf, vp, vl],
                ))
            }
            IoExpr::IoRead { fd, ptr, cap } => {
                let vf = self.eval_arg(fd)?;
                let vp = self.eval_arg(ptr)?;
                let vc = self.eval_arg(cap)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_io_read as *const () as usize,
                    &[vf, vp, vc],
                ))
            }
            IoExpr::IoReadAll { fd } => {
                let vf = self.eval_arg(fd)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_io_read_all as *const () as usize,
                    &[vf],
                ))
            }
            IoExpr::IoClose { fd } => {
                let vf = self.eval_arg(fd)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_io_close as *const () as usize,
                    &[vf],
                ))
            }
            IoExpr::IoSetNonblock { fd, flag } => {
                let vf = self.eval_arg(fd)?;
                let vflag = self.eval_arg(flag)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_io_set_nonblock as *const () as usize,
                    &[vf, vflag],
                ))
            }
            IoExpr::IoPoll {
                fds,
                ready,
                timeout_ms,
            } => {
                let vfds = self.eval_arg(fds)?;
                let vready = self.eval_arg(ready)?;
                let vto = self.eval_arg(timeout_ms)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_io_poll as *const () as usize,
                    &[vfds, vready, vto],
                ))
            }
            IoExpr::TcpListen { port } => {
                let vp = self.eval_arg(port)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_tcp_listen as *const () as usize,
                    &[vp],
                ))
            }
            IoExpr::TcpPort { fd } => {
                let vf = self.eval_arg(fd)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_tcp_port as *const () as usize,
                    &[vf],
                ))
            }
            IoExpr::TcpAccept { fd } => {
                let vf = self.eval_arg(fd)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_tcp_accept as *const () as usize,
                    &[vf],
                ))
            }
            IoExpr::TcpConnect {
                host_ptr,
                host_len,
                port,
            } => {
                let vhp = self.eval_arg(host_ptr)?;
                let vhl = self.eval_arg(host_len)?;
                let vp = self.eval_arg(port)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_tcp_connect as *const () as usize,
                    &[vhp, vhl, vp],
                ))
            }
            IoExpr::FileRead { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr)?;
                let vl = self.eval_arg(path_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_file_read as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::DirList { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr)?;
                let vl = self.eval_arg(path_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_dir_list as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::DirListTyped { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr)?;
                let vl = self.eval_arg(path_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_dir_list_typed as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::PathStat { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr)?;
                let vl = self.eval_arg(path_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_path_stat as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::DirCreate { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr)?;
                let vl = self.eval_arg(path_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_dir_create as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::PathRemove { path_ptr, path_len } => {
                let vp = self.eval_arg(path_ptr)?;
                let vl = self.eval_arg(path_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_path_remove as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::PathRename {
                old_ptr,
                old_len,
                new_ptr,
                new_len,
            } => {
                let vop = self.eval_arg(old_ptr)?;
                let vol = self.eval_arg(old_len)?;
                let vnp = self.eval_arg(new_ptr)?;
                let vnl = self.eval_arg(new_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_path_rename as *const () as usize,
                    &[vop, vol, vnp, vnl],
                ))
            }
            IoExpr::EnvGet { name_ptr, name_len } => {
                let vp = self.eval_arg(name_ptr)?;
                let vl = self.eval_arg(name_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_env_get as *const () as usize,
                    &[vp, vl],
                ))
            }
            IoExpr::ProcExec {
                cmd_ptr,
                cmd_len,
                out_buf,
            } => {
                let vp = self.eval_arg(cmd_ptr)?;
                let vl = self.eval_arg(cmd_len)?;
                let vo = self.eval_arg(out_buf)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_proc_exec as *const () as usize,
                    &[vp, vl, vo],
                ))
            }
            IoExpr::ReCompile { pat_ptr, pat_len, flags } => {
                let vp = self.eval_arg(pat_ptr)?;
                let vl = self.eval_arg(pat_len)?;
                let vf = self.eval_arg(flags)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_re_compile as *const () as usize,
                    &[vp, vl, vf],
                ))
            }
            IoExpr::ReMatch { re, ptr, len } => {
                let vr = self.eval_arg(re)?;
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_re_match as *const () as usize,
                    &[vr, vp, vl],
                ))
            }
            IoExpr::ReFind { re, ptr, len } => {
                let vr = self.eval_arg(re)?;
                let vp = self.eval_arg(ptr)?;
                let vl = self.eval_arg(len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_re_find as *const () as usize,
                    &[vr, vp, vl],
                ))
            }
            IoExpr::FileWrite {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => {
                let vpp = self.eval_arg(path_ptr)?;
                let vpl = self.eval_arg(path_len)?;
                let vdp = self.eval_arg(data_ptr)?;
                let vdl = self.eval_arg(data_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_file_write as *const () as usize,
                    &[vpp, vpl, vdp, vdl],
                ))
            }
            IoExpr::FileAppend {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => {
                let vpp = self.eval_arg(path_ptr)?;
                let vpl = self.eval_arg(path_len)?;
                let vdp = self.eval_arg(data_ptr)?;
                let vdl = self.eval_arg(data_len)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_file_append as *const () as usize,
                    &[vpp, vpl, vdp, vdl],
                ))
            }
            IoExpr::MapAddI64 {
                map,
                kptr,
                klen,
                delta,
            } => {
                let vm = self.eval_arg(map)?;
                let vkp = self.eval_arg(kptr)?;
                let vkl = self.eval_arg(klen)?;
                let vd = self.eval_arg(delta)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_map_add_i64 as *const () as usize,
                    &[vm, vkp, vkl, vd],
                ))
            }
            IoExpr::ClockNs => Ok(crate::io_jit::emit_intrinsic_call(
                self.b,
                self.ptr_ty,
                crate::io_jit::ultra_clock_ns as *const () as usize,
                &[],
            )),
            IoExpr::SleepUs { us } => {
                let vu = self.eval_arg(us)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_sleep_us as *const () as usize,
                    &[vu],
                ))
            }
            IoExpr::MemCmp { a, alen, b, blen } => {
                let va = self.eval_arg(a)?;
                let val = self.eval_arg(alen)?;
                let vb = self.eval_arg(b)?;
                let vbl = self.eval_arg(blen)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_cmp as *const () as usize,
                    &[va, val, vb, vbl],
                ))
            }
            IoExpr::MemCmpCi { a, alen, b, blen } => {
                let va = self.eval_arg(a)?;
                let val = self.eval_arg(alen)?;
                let vb = self.eval_arg(b)?;
                let vbl = self.eval_arg(blen)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_mem_cmp_ci as *const () as usize,
                    &[va, val, vb, vbl],
                ))
            }
            IoExpr::VecNew { cap } => {
                let vc = self.eval_arg(cap)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_vec_new as *const () as usize,
                    &[vc],
                ))
            }
            IoExpr::VecGet { vec, idx } => {
                let vv = self.eval_arg(vec)?;
                let vi = self.eval_arg(idx)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_vec_get as *const () as usize,
                    &[vv, vi],
                ))
            }
            IoExpr::VecPop { vec } => {
                let vv = self.eval_arg(vec)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_vec_pop as *const () as usize,
                    &[vv],
                ))
            }
            IoExpr::VecLen { vec } => {
                let vv = self.eval_arg(vec)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_vec_len as *const () as usize,
                    &[vv],
                ))
            }
            IoExpr::VecPtr { vec } => {
                let vv = self.eval_arg(vec)?;
                Ok(crate::io_jit::emit_intrinsic_call(
                    self.b,
                    self.ptr_ty,
                    crate::io_jit::ultra_vec_ptr as *const () as usize,
                    &[vv],
                ))
            }
            IoExpr::HotswapPoll => {
                let fptr = self.load_vtable_fn(OFF_HOTSWAP_POLL);
                let inst =
                    self.b
                        .ins()
                        .call_indirect(self.sigs.ctx_only_ret, fptr, &[self.host_ctx]);
                Ok(self.b.inst_results(inst)[0])
            }
        }
    }
}
