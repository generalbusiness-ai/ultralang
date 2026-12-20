//! Native create-new helper; no additions to the frozen C runtime.
use super::*;

/// Apple ARM64 places variadic mode_t on the stack, not in x2. Keep the libc
/// import's two fixed parameters and use a tiny ABI adapter for open(O_CREAT).
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn declare_create_open(
    obj: &mut ObjectModule,
    sym_ids: &mut HashMap<String, FuncId>,
    cc: CallConv,
    ptr_ty: types::Type,
) -> Result<FuncId, EvalError> {
    let open = import_libc_fn(
        obj,
        sym_ids,
        cc,
        "open",
        &[ptr_ty, types::I32],
        Some(types::I32),
    )?;
    let adapter = obj
        .declare_function(
            "__ultra_aot_open_with_mode",
            Linkage::Local,
            &make_i64_sig(cc, 3, true),
        )
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let instructions: [u32; 7] = [
        0xd10083ff, // sub sp, sp, #32
        0xa9017bfd, // stp x29, x30, [sp, #16]
        0xb90003e2, // str w2, [sp] -- first variadic argument
        0x94000000, // bl open (relocation below)
        0xa9417bfd, // ldp x29, x30, [sp, #16]
        0x910083ff, // add sp, sp, #32
        0xd65f03c0, // ret
    ];
    let bytes: Vec<_> = instructions
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    obj.define_function_bytes(
        adapter,
        4,
        &bytes,
        &[cranelift_module::ModuleReloc {
            offset: 12,
            kind: cranelift_codegen::binemit::Reloc::Arm64Call,
            name: cranelift_module::ModuleRelocTarget::user(0, open.as_u32()),
            addend: 0,
        }],
    )
    .map_err(|e| EvalError::Jit(e.to_string()))?;
    Ok(adapter)
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn declare_create_open(
    obj: &mut ObjectModule,
    sym_ids: &mut HashMap<String, FuncId>,
    cc: CallConv,
    ptr_ty: types::Type,
) -> Result<FuncId, EvalError> {
    import_libc_fn(
        obj,
        sym_ids,
        cc,
        "open",
        &[ptr_ty, types::I32, types::I32],
        Some(types::I32),
    )
}

pub(super) fn define(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    frontend_cfg: TargetFrontendConfig,
    ptr_ty: types::Type,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
    io_write_id: FuncId,
) -> Result<FuncId, EvalError> {
    let sig = make_i64_sig(cc, 5, true);
    let fid = obj
        .declare_function("__ultra_aot_file_write_new", Linkage::Local, &sig)
        .map_err(|e| EvalError::Jit(e.to_string()))?;
    let mut ctx = obj.make_context();
    ctx.func.signature = sig;
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_pointer_width = "64")
    ))]
    let refs = {
        let open = declare_create_open(obj, sym_ids, cc, ptr_ty)?;
        let memcpy = import_libc_fn(
            obj,
            sym_ids,
            cc,
            "memcpy",
            &[ptr_ty, ptr_ty, types::I64],
            Some(ptr_ty),
        )?;
        let chmod = import_libc_fn(
            obj,
            sym_ids,
            cc,
            "fchmod",
            &[types::I32, types::I32],
            Some(types::I32),
        )?;
        let close = import_libc_fn(obj, sym_ids, cc, "close", &[types::I32], Some(types::I32))?;
        let errno_name = if cfg!(target_os = "macos") {
            "__error"
        } else {
            "__errno_location"
        };
        let errno = import_libc_fn(obj, sym_ids, cc, errno_name, &[], Some(ptr_ty))?;
        [open, memcpy, chmod, close, errno, io_write_id]
            .map(|id| obj.declare_func_in_func(id, &mut ctx.func))
    };
    {
        let mut b = FunctionBuilder::new(&mut ctx.func, builder_ctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        #[cfg(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_pointer_width = "64")
        ))]
        {
            let [open, memcpy, chmod, close, errno, write] = refs;
            let pp = b.block_params(entry)[0];
            let pl = b.block_params(entry)[1];
            let dp = b.block_params(entry)[2];
            let dl = b.block_params(entry)[3];
            let mode = b.block_params(entry)[4];
            let scan = b.create_block();
            let scan_byte = b.create_block();
            let scan_next = b.create_block();
            let copy = b.create_block();
            let create = b.create_block();
            let open_error = b.create_block();
            let classify = b.create_block();
            let write_payload = b.create_block();
            let set_mode = b.create_block();
            let close_fd = b.create_block();
            let bad = b.create_block();
            b.append_block_param(scan, types::I64);
            b.append_block_param(close_fd, types::I64);
            let zero = b.ins().iconst(types::I64, 0);
            let neg1 = b.ins().iconst(types::I64, -1);
            let neg2 = b.ins().iconst(types::I64, -2);
            let neg3 = b.ins().iconst(types::I64, -3);
            let path_invalid = b.ins().icmp_imm_s(IntCC::SignedLessThanOrEqual, pp, 0);
            let path_empty = b.ins().icmp_imm_s(IntCC::SignedLessThanOrEqual, pl, 0);
            let path_long = b.ins().icmp_imm_s(IntCC::SignedGreaterThan, pl, 4095);
            let data_negative = b.ins().icmp_imm_s(IntCC::SignedLessThan, dp, 0);
            let len_negative = b.ins().icmp_imm_s(IntCC::SignedLessThan, dl, 0);
            let data_null = b.ins().icmp_imm_s(IntCC::Equal, dp, 0);
            let len_nonzero = b.ins().icmp_imm_s(IntCC::NotEqual, dl, 0);
            let null_payload = b.ins().band(data_null, len_nonzero);
            let mode_bits = b.ins().band_imm_u(mode, !0o777i64);
            let bad_mode = b.ins().icmp_imm_s(IntCC::NotEqual, mode_bits, 0);
            let path_end = b.ins().iadd(pp, pl);
            let data_end = b.ins().iadd(dp, dl);
            let path_overflow = b.ins().icmp(IntCC::SignedLessThan, path_end, pp);
            let data_overflow = b.ins().icmp(IntCC::SignedLessThan, data_end, dp);
            let invalid = [
                path_empty,
                path_long,
                data_negative,
                len_negative,
                null_payload,
                bad_mode,
                path_overflow,
                data_overflow,
            ]
            .into_iter()
            .fold(path_invalid, |a, c| b.ins().bor(a, c));
            b.ins().brif(invalid, bad, &[], scan, &[zero.into()]);
            b.switch_to_block(scan);
            let off = b.block_params(scan)[0];
            let done = b.ins().icmp(IntCC::Equal, off, pl);
            b.ins().brif(done, copy, &[], scan_byte, &[]);
            b.switch_to_block(scan_byte);
            let p = b.ins().iadd(pp, off);
            let ch = b.ins().uload8(types::I64, MemFlagsData::new(), p, 0);
            let nul = b.ins().icmp_imm_s(IntCC::Equal, ch, 0);
            b.ins().brif(nul, bad, &[], scan_next, &[]);
            b.switch_to_block(scan_next);
            let next = b.ins().iadd_imm_s(off, 1);
            b.ins().jump(scan, &[next.into()]);
            b.switch_to_block(copy);
            let slot =
                b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 4096, 3));
            let cpath = b.ins().stack_addr(ptr_ty, slot, 0);
            b.ins().call(memcpy, &[cpath, pp, pl]);
            let end = b.ins().iadd(cpath, pl);
            let z8 = b.ins().iconst(types::I8, 0);
            b.ins().store(MemFlagsData::trusted(), z8, end, 0);
            b.ins().jump(create, &[]);
            b.switch_to_block(create);
            let flags =
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW;
            #[cfg(target_os = "macos")]
            let inst = {
                let flags = b.ins().iconst(types::I64, i64::from(flags));
                let initial = b.ins().iconst(types::I64, 0o600);
                b.ins().call(open, &[cpath, flags, initial])
            };
            #[cfg(target_os = "linux")]
            let inst = {
                let flags = b.ins().iconst(types::I32, i64::from(flags));
                let initial = b.ins().iconst(types::I32, 0o600);
                b.ins().call(open, &[cpath, flags, initial])
            };
            #[cfg(target_os = "macos")]
            let fd = b.inst_results(inst)[0];
            #[cfg(target_os = "linux")]
            let fd = {
                let fd32 = b.inst_results(inst)[0];
                b.ins().sextend(types::I64, fd32)
            };
            // The ABI adapter returns an int in w0; canonicalize its sign before testing.
            let fd32 = b.ins().ireduce(types::I32, fd);
            let fd = b.ins().sextend(types::I64, fd32);
            let failed = b.ins().icmp_imm_s(IntCC::SignedLessThan, fd, 0);
            b.ins().brif(failed, open_error, &[], write_payload, &[]);
            b.switch_to_block(open_error);
            let inst = b.ins().call(errno, &[]);
            let ep = b.inst_results(inst)[0];
            let error = b.ins().load(types::I32, MemFlagsData::trusted(), ep, 0);
            let interrupted = b
                .ins()
                .icmp_imm_s(IntCC::Equal, error, i64::from(libc::EINTR));
            b.ins().brif(interrupted, create, &[], classify, &[]);
            b.switch_to_block(classify);
            let exists = b
                .ins()
                .icmp_imm_s(IntCC::Equal, error, i64::from(libc::EEXIST));
            let result = b.ins().select(exists, neg2, neg1);
            b.ins().return_(&[result]);
            b.switch_to_block(write_payload);
            // Existing kernel io_write retries EINTR and handles partial writes.
            let inst = b.ins().call(write, &[fd, dp, dl]);
            let count = b.inst_results(inst)[0];
            let complete = b.ins().icmp(IntCC::Equal, count, dl);
            b.ins()
                .brif(complete, set_mode, &[], close_fd, &[neg3.into()]);
            b.switch_to_block(set_mode);
            let mode32 = b.ins().ireduce(types::I32, mode);
            let inst = b.ins().call(chmod, &[fd32, mode32]);
            let rc = b.inst_results(inst)[0];
            let ok = b.ins().icmp_imm_s(IntCC::Equal, rc, 0);
            let result = b.ins().select(ok, zero, neg3);
            b.ins().jump(close_fd, &[result.into()]);
            b.switch_to_block(close_fd);
            let result = b.block_params(close_fd)[0];
            let inst = b.ins().call(close, &[fd32]);
            let rc = b.inst_results(inst)[0];
            let ok = b.ins().icmp_imm_s(IntCC::Equal, rc, 0);
            let result = b.ins().select(ok, result, neg3);
            b.ins().return_(&[result]);
            b.switch_to_block(bad);
            b.ins().return_(&[neg1]);
        }
        #[cfg(not(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_pointer_width = "64")
        )))]
        {
            let _ = (ptr_ty, sym_ids, io_write_id);
            let result = b.ins().iconst(types::I64, -4);
            b.ins().return_(&[result]);
        }
        b.seal_all_blocks();
        b.finalize(frontend_cfg);
    }
    obj.define_function(fid, &mut ctx)
        .map_err(|e| aot_helper_codegen_error("__ultra_aot_file_write_new", &ctx.func, e))?;
    obj.clear_context(&mut ctx);
    Ok(fid)
}
