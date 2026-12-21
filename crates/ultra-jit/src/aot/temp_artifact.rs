//! Standalone adapters and writable private state; frozen C runtime is untouched.
use super::*;

pub(super) fn define(
    obj: &mut ObjectModule,
    builder_ctx: &mut FunctionBuilderContext,
    cc: CallConv,
) -> Result<[FuncId; 3], EvalError> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let shared = {
        let mut signature = Signature::new(cc);
        signature.params = vec![AbiParam::new(types::I64); 6];
        signature.returns.push(AbiParam::new(types::I64));
        let core = obj
            .declare_function("__ultra_temp_artifact_core", Linkage::Local, &signature)
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        obj.define_function_bytes(core, 4, crate::temp_artifact::code(), &[])
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        let state = obj
            .declare_data("__ultra_temp_artifact_state", Linkage::Local, true, false)
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        let mut description = DataDescription::new();
        description.define_zeroinit(32);
        description.set_align(16);
        obj.define_data(state, &description)
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        (core, state)
    };
    let mut ids = Vec::new();
    for (operation, (name, arity)) in [("new", 4), ("seal", 3), ("dispose", 2)]
        .into_iter()
        .enumerate()
    {
        let mut signature = Signature::new(cc);
        signature.params = vec![AbiParam::new(types::I64); arity];
        signature.returns.push(AbiParam::new(types::I64));
        let id = obj
            .declare_function(
                &format!("__ultra_temp_artifact_{name}"),
                Linkage::Local,
                &signature,
            )
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        let frontend = obj.isa().frontend_config();
        let mut context = obj.make_context();
        context.func.signature = signature;
        let mut builder = FunctionBuilder::new(&mut context.func, builder_ctx);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            let mut arguments = builder.block_params(entry).to_vec();
            while arguments.len() < 4 {
                arguments.push(builder.ins().iconst(types::I64, 0));
            }
            let state = obj.declare_data_in_func(shared.1, builder.func);
            arguments.push(builder.ins().symbol_value(types::I64, state));
            arguments.push(builder.ins().iconst(types::I64, operation as i64));
            let core = obj.declare_func_in_func(shared.0, builder.func);
            let call = builder.ins().call(core, &arguments);
            let result = builder.inst_results(call)[0];
            builder.ins().return_(&[result]);
        }
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        {
            let _ = operation;
            let result = builder.ins().iconst(types::I64, -4);
            builder.ins().return_(&[result]);
        }
        builder.seal_all_blocks();
        builder.finalize(frontend);
        obj.define_function(id, &mut context)
            .map_err(|error| EvalError::Jit(error.to_string()))?;
        ids.push(id);
    }
    Ok(ids.try_into().expect("three temp artifact operations"))
}
