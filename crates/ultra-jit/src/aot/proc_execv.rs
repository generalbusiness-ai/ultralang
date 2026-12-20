//! A three-argument AOT adapter around the exact JIT/native launch core.
use super::*;

pub(super) fn define(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    cc: CallConv,
    sym_ids: &mut HashMap<String, FuncId>,
) -> Result<FuncId, EvalError> {
    let mut signature = Signature::new(cc);
    signature.params = vec![AbiParam::new(types::I64); 3];
    signature.returns.push(AbiParam::new(types::I64));
    let id = obj
        .declare_function("__ultra_proc_execv", Linkage::Local, &signature)
        .map_err(|error| EvalError::Jit(error.to_string()))?;
    let frontend_config = obj.isa().frontend_config();
    let mut context = obj.make_context();
    context.func.signature = signature;
    let mut builder = FunctionBuilder::new(&mut context.func, builder_ctx);
    let entry = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let mut core_signature = Signature::new(cc);
        core_signature.params = vec![AbiParam::new(types::I64); 4];
        core_signature.returns.push(AbiParam::new(types::I64));
        let core = obj
            .declare_function("__ultra_execv_core", Linkage::Local, &core_signature)
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        obj.define_function_bytes(core, 4, crate::io_jit::proc_execv::code(), &[])
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        let get_env = import_libc_fn(obj, sym_ids, cc, "_NSGetEnviron", &[], Some(types::I64))?;
        let get_env = obj.declare_func_in_func(get_env, builder.func);
        let call = builder.ins().call(get_env, &[]);
        let env_address = builder.inst_results(call)[0];
        let env = builder
            .ins()
            .load(types::I64, MemFlagsData::trusted(), env_address, 0);
        let mut args = builder.block_params(entry).to_vec();
        args.push(env);
        let core = obj.declare_func_in_func(core, builder.func);
        let call = builder.ins().call(core, &args);
        let result = builder.inst_results(call)[0];
        builder.ins().return_(&[result]);
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = sym_ids;
        let result = builder.ins().iconst(types::I64, -95);
        builder.ins().return_(&[result]);
    }
    builder.seal_all_blocks();
    builder.finalize(frontend_config);
    obj.define_function(id, &mut context)
        .map_err(|error| EvalError::Jit(error.to_string()))?;
    Ok(id)
}
