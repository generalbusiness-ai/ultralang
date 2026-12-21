use std::collections::{HashMap, HashSet};
use thiserror::Error;
use ultra_ir::{
    Arg, BinOp, ContentHash, CountTarget, Dim, ExtFnDef, FnDef, Interval, InvKind, IoDef, IoExpr,
    IoStmt, Module, Op, RegRhs, StateSchema, TxDef, TxOp, Ty, UnOp,
};

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CheckError {
    #[error("duplicate function `{0}`")]
    DuplicateFn(String),
    #[error("duplicate transaction `{0}`")]
    DuplicateTx(String),
    #[error("duplicate extern `{0}`")]
    DuplicateExt(String),
    #[error("duplicate io block `{0}`")]
    DuplicateIo(String),
    #[error("duplicate test `{0}`")]
    DuplicateTest(String),
    #[error("in fn `{func}` line @{slot}: {msg}")]
    FnError {
        func: String,
        slot: usize,
        msg: String,
    },
    #[error("in tx `{tx}` line @{slot}: {msg}")]
    TxError {
        tx: String,
        slot: usize,
        msg: String,
    },
    #[error("in inv `{inv}`: {msg}")]
    InvError { inv: String, msg: String },
    #[error("in io `{io}`: {msg}")]
    IoError { io: String, msg: String },
    #[error("module has transactions or invariants without a `state` block")]
    MissingState,
}

/// Verified function with inferred type for every SSA slot (`params` followed by `ops`).
#[derive(Debug, Clone)]
pub struct CheckedFn {
    pub def: FnDef,
    pub content_hash: ContentHash,
    pub slot_types: Vec<Ty>,
}

/// Verified transaction with inferred interval for every SSA slot.
#[derive(Debug, Clone)]
pub struct CheckedTx {
    pub def: TxDef,
    pub slot_intervals: Vec<Interval>,
}

/// Parse-don't-validate output of `check_module`: guaranteed type, shape, range, and ref sound.
#[derive(Debug, Clone)]
pub struct CheckedModule {
    pub module: Module,
    pub fns: Vec<CheckedFn>,
    pub txs: Vec<CheckedTx>,
}

impl CheckedModule {
    pub fn get_fn(&self, name: &str) -> Option<&CheckedFn> {
        self.fns.iter().find(|f| f.def.name == name)
    }

    pub fn get_tx(&self, name: &str) -> Option<&CheckedTx> {
        self.txs.iter().find(|t| t.def.name == name)
    }

    pub fn get_io(&self, name: &str) -> Option<&IoDef> {
        self.module.ios.iter().find(|i| i.name == name)
    }

    pub fn get_ext(&self, alias: &str) -> Option<&ExtFnDef> {
        self.module.externs.iter().find(|e| e.alias == alias)
    }
}

pub fn check_module(mut module: Module) -> Result<CheckedModule, CheckError> {
    // Lower compile-time `fmt`/`println` type-directed pushes (`__fmt_push`) and validate/strip
    // `pmatch_env` payload/reply binder arities (`__pmatch_arity_check`) before handle-provenance
    // and finalization.
    lower_ergonomics_markers(&mut module)?;

    // Check handle provenance on typed local bindings (`x:bytes = ...`, `x:vec = ...`,
    // `x:MyStruct = ...`) BEFORE `module.finalize()` lowers `__struct_cast` away.
    for io in &module.ios {
        check_io_handle_provenance(&io.name, &io.params, &io.body)?;
    }
    for t in &module.tests {
        check_io_handle_provenance(&format!("test {}", t.name), &t.params, &t.body)?;
    }

    // Ensure structs, unified calls, and named columns are resolved even if a caller
    // passed a manually constructed or un-finalized `Module`.
    module.finalize().map_err(|msg| CheckError::IoError {
        io: "<module>".into(),
        msg,
    })?;

    let mut const_sigs: HashMap<String, (usize, Interval)> = HashMap::new();
    for c in &module.consts {
        if c.values.is_empty() {
            return Err(CheckError::IoError {
                io: "<const>".into(),
                msg: format!("const `{}` cannot be empty", c.name),
            });
        }
        let lo = *c.values.iter().min().unwrap();
        let hi = *c.values.iter().max().unwrap();
        if const_sigs
            .insert(
                c.name.clone(),
                (c.values.len(), Interval::new(lo, hi).unwrap()),
            )
            .is_some()
        {
            return Err(CheckError::IoError {
                io: "<const>".into(),
                msg: format!("duplicate const `{}`", c.name),
            });
        }
    }

    let mut fn_sigs: HashMap<String, (&[Ty], &Ty)> = HashMap::new();
    for f in &module.fns {
        if fn_sigs.contains_key(&f.name) {
            return Err(CheckError::DuplicateFn(f.name.clone()));
        }
        fn_sigs.insert(f.name.clone(), (&f.params, &f.ret));
    }

    let mut checked_fns = Vec::with_capacity(module.fns.len());
    for f in &module.fns {
        checked_fns.push(check_fn(f, &fn_sigs, &const_sigs)?);
    }

    if (!module.txs.is_empty() || !module.invs.is_empty()) && module.state.is_none() {
        return Err(CheckError::MissingState);
    }

    let mut checked_txs = Vec::with_capacity(module.txs.len());
    if let Some(state) = &module.state {
        let mut seen_txs = HashMap::new();
        for tx in &module.txs {
            if seen_txs.insert(tx.name.as_str(), ()).is_some() {
                return Err(CheckError::DuplicateTx(tx.name.clone()));
            }
            checked_txs.push(check_tx(tx, state, &fn_sigs, &const_sigs)?);
        }
        for inv in &module.invs {
            check_inv(&inv.name, &inv.kind, state, &fn_sigs, &const_sigs)?;
        }
    }

    let mut ext_sigs: HashMap<String, usize> = HashMap::new();
    let mut ext_by_symbol: HashMap<String, String> = HashMap::new();
    for ext in &module.externs {
        if ext_sigs.insert(ext.alias.clone(), ext.params.len()).is_some() {
            return Err(CheckError::DuplicateExt(ext.alias.clone()));
        }
        ext_by_symbol
            .entry(ext.symbol.clone())
            .or_insert_with(|| ext.alias.clone());
    }

    let mut io_sigs: HashMap<String, usize> = HashMap::new();
    for io in &module.ios {
        if io_sigs.insert(io.name.clone(), io.params.len()).is_some() {
            return Err(CheckError::DuplicateIo(io.name.clone()));
        }
    }

    let mut test_names: HashSet<String> = HashSet::new();
    for t in &module.tests {
        if !test_names.insert(t.name.clone()) {
            return Err(CheckError::DuplicateTest(t.name.clone()));
        }
        if !t.params.is_empty() {
            return Err(CheckError::IoError {
                io: format!("test {}", t.name),
                msg: "`test` blocks cannot take parameters".into(),
            });
        }
    }

    let tx_sigs: HashMap<String, usize> = module
        .txs
        .iter()
        .map(|t| (t.name.clone(), t.params.len()))
        .collect();

    for io in &module.ios {
        let mut seen_params: HashSet<&str> = HashSet::with_capacity(io.params.len());
        for p in &io.params {
            if !seen_params.insert(p.as_str()) {
                return Err(CheckError::IoError {
                    io: io.name.clone(),
                    msg: format!("duplicate parameter `{p}`"),
                });
            }
        }
        let mut bound_vars: HashSet<String> = io.params.iter().cloned().collect();
        collect_io_bound_vars(&io.body, &mut bound_vars);
        check_io_stmts(
            &io.name,
            &io.body,
            module.state.as_ref(),
            &ext_sigs,
            &ext_by_symbol,
            &fn_sigs,
            &tx_sigs,
            &io_sigs,
            &test_names,
            &const_sigs,
            &bound_vars,
            0,
        )?;
        check_io_handle_provenance(&io.name, &io.params, &io.body)?;
    }

    for t in &module.tests {
        let mut bound_vars: HashSet<String> = HashSet::new();
        collect_io_bound_vars(&t.body, &mut bound_vars);
        check_io_stmts(
            &format!("test {}", t.name),
            &t.body,
            module.state.as_ref(),
            &ext_sigs,
            &ext_by_symbol,
            &fn_sigs,
            &tx_sigs,
            &io_sigs,
            &test_names,
            &const_sigs,
            &bound_vars,
            0,
        )?;
        check_io_handle_provenance(&format!("test {}", t.name), &t.params, &t.body)?;
    }

    Ok(CheckedModule {
        module,
        fns: checked_fns,
        txs: checked_txs,
    })
}

fn is_bytes_expr_tc(
    expr: &IoExpr,
    bytes_vars: &HashSet<String>,
    bytes_returning_ios: &HashSet<String>,
) -> bool {
    match expr {
        IoExpr::BytesNew { .. }
        | IoExpr::FileRead { .. }
        | IoExpr::IoReadAll { .. }
        | IoExpr::DirList { .. }
        | IoExpr::DirListTyped { .. }
        | IoExpr::EnvGet { .. }
        | IoExpr::MemSha256 { .. }
        | IoExpr::MemCompress { .. }
        | IoExpr::MemDecompress { .. } => true,
        IoExpr::ExtCall { name, args } if name == "__struct_cast" => {
            matches!(args.first(), Some(ultra_ir::IoArg::Str(ty)) if ty == "bytes")
        }
        IoExpr::IoCall { func, .. } => bytes_returning_ios.contains(func),
        IoExpr::ExtCall { name, .. } => bytes_returning_ios.contains(name),
        IoExpr::Val(ultra_ir::IoArg::Var(v)) => bytes_vars.contains(v),
        IoExpr::Sel { t, f, .. } => {
            matches!(t, ultra_ir::IoArg::Var(v) if bytes_vars.contains(v))
                && matches!(f, ultra_ir::IoArg::Var(v) if bytes_vars.contains(v))
        }
        _ => false,
    }
}

fn collect_io_return_bytes(
    stmts: &[IoStmt],
    bytes_vars: &mut HashSet<String>,
    bytes_returning_ios: &HashSet<String>,
    saw_return: &mut bool,
    all_bytes: &mut bool,
) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                if is_bytes_expr_tc(expr, bytes_vars, bytes_returning_ios) {
                    bytes_vars.insert(name.clone());
                } else {
                    bytes_vars.remove(name);
                }
            }
            IoStmt::Return { expr: Some(e) } => {
                *saw_return = true;
                if !is_bytes_expr_tc(e, bytes_vars, bytes_returning_ios) {
                    *all_bytes = false;
                }
            }
            IoStmt::Return { expr: None } => {
                *saw_return = true;
                *all_bytes = false;
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut tb = bytes_vars.clone();
                let mut eb = bytes_vars.clone();
                collect_io_return_bytes(body, &mut tb, bytes_returning_ios, saw_return, all_bytes);
                collect_io_return_bytes(
                    else_body,
                    &mut eb,
                    bytes_returning_ios,
                    saw_return,
                    all_bytes,
                );
                bytes_vars.retain(|k| tb.contains(k) && eb.contains(k));
                for k in tb {
                    if eb.contains(&k) {
                        bytes_vars.insert(k);
                    }
                }
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                let mut lb = bytes_vars.clone();
                collect_io_return_bytes(body, &mut lb, bytes_returning_ios, saw_return, all_bytes);
                bytes_vars.retain(|k| lb.contains(k));
            }
            _ => {}
        }
    }
}

fn infer_bytes_returning_ios(module: &Module) -> HashSet<String> {
    let mut bytes_ios: HashSet<String> = HashSet::new();
    for _ in 0..4 {
        let mut changed = false;
        for io in &module.ios {
            if bytes_ios.contains(&io.name) {
                continue;
            }
            let mut bv = HashSet::new();
            for (i, p) in io.params.iter().enumerate() {
                if io.param_arrays.get(i).copied().flatten() == Some(10) {
                    bv.insert(p.clone());
                }
            }
            let mut saw_ret = false;
            let mut all_bytes = true;
            collect_io_return_bytes(&io.body, &mut bv, &bytes_ios, &mut saw_ret, &mut all_bytes);
            if saw_ret && all_bytes {
                bytes_ios.insert(io.name.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    bytes_ios
}

fn lookup_proto_for_arity<'a>(
    protocols: &'a [ultra_ir::ProtocolDef],
    proto_name: &str,
) -> Option<&'a ultra_ir::ProtocolDef> {
    if let Some(p) = protocols.iter().find(|p| p.name == proto_name) {
        return Some(p);
    }
    if proto_name.starts_with('_') {
        let suffix = format!("_{proto_name}");
        let mut matches = protocols.iter().filter(|p| p.name.ends_with(&suffix));
        if let Some(first) = matches.next()
            && matches.next().is_none()
        {
            return Some(first);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn lower_ergonomics_stmts(
    io_name: &str,
    stmts: &mut Vec<IoStmt>,
    protocols: &[ultra_ir::ProtocolDef],
    bytes_returning_ios: &HashSet<String>,
    bytes_vars: &mut HashSet<String>,
    tmp_counter: &mut usize,
) -> Result<(), CheckError> {
    let mut out = Vec::with_capacity(stmts.len());
    for mut stmt in std::mem::take(stmts) {
        match &mut stmt {
            IoStmt::Expr(IoExpr::ExtCall { name, args }) if name == "__pmatch_arity_check" => {
                let (
                    Some(ultra_ir::IoArg::Str(proto_name)),
                    Some(ultra_ir::IoArg::Str(variant_name)),
                    Some(ultra_ir::IoArg::Lit(n_payload)),
                    Some(ultra_ir::IoArg::Lit(n_reply)),
                ) = (args.first(), args.get(1), args.get(2), args.get(3))
                else {
                    return Err(CheckError::IoError {
                        io: io_name.to_string(),
                        msg: "malformed `pmatch_env` arity check".into(),
                    });
                };
                let Some(pdef) = lookup_proto_for_arity(protocols, proto_name) else {
                    return Err(CheckError::IoError {
                        io: io_name.to_string(),
                        msg: format!("unknown protocol `{proto_name}` in `pmatch_env`"),
                    });
                };
                let Some(vdef) = pdef.find_variant(variant_name) else {
                    return Err(CheckError::IoError {
                        io: io_name.to_string(),
                        msg: format!(
                            "protocol `{}` has no variant `{variant_name}` in `pmatch_env`",
                            pdef.name
                        ),
                    });
                };
                let n_payload_u = (*n_payload).max(0) as usize;
                let n_reply_u = (*n_reply).max(0) as usize;
                if n_payload_u > 0 && n_payload_u != vdef.fields.len() {
                    return Err(CheckError::IoError {
                        io: io_name.to_string(),
                        msg: format!(
                            "`pmatch_env` arm `{}.{}` binds {n_payload_u} payload variable(s), but variant declares {} field(s)",
                            pdef.name,
                            vdef.name,
                            vdef.fields.len()
                        ),
                    });
                }
                if n_reply_u > 0 && vdef.ret_ty.is_none() {
                    return Err(CheckError::IoError {
                        io: io_name.to_string(),
                        msg: format!(
                            "`pmatch_env` arm `{}.{}` binds `@reply` variable(s), but variant is fire-and-forget (no `-> <ret_type>`)",
                            pdef.name, vdef.name
                        ),
                    });
                }
                for (fidx, field) in vdef.fields.iter().enumerate() {
                    if matches!(field.ty, ultra_ir::ProtoTy::Bytes)
                        && let Some(ultra_ir::IoArg::Str(bname)) = args.get(4 + fidx)
                        && !bname.is_empty()
                        && bname != "_"
                    {
                        bytes_vars.insert(bname.clone());
                    }
                }
                continue;
            }
            IoStmt::Expr(IoExpr::ExtCall { name, args })
                if name == "__fmt_push" && args.len() == 2 =>
            {
                let buf = args[0].clone();
                let val = args[1].clone();
                if let ultra_ir::IoArg::Var(ref v) = val
                    && bytes_vars.contains(v)
                {
                    let n = *tmp_counter;
                    *tmp_counter += 1;
                    let p_var = format!("__fp_p_{n}");
                    let l_var = format!("__fp_l_{n}");
                    out.push(IoStmt::Let {
                        name: p_var.clone(),
                        expr: IoExpr::BytesPtr { buf: val.clone() },
                    });
                    out.push(IoStmt::Let {
                        name: l_var.clone(),
                        expr: IoExpr::BytesLen { buf: val },
                    });
                    out.push(IoStmt::BytesPush {
                        buf,
                        ptr: ultra_ir::IoArg::Var(p_var),
                        len: ultra_ir::IoArg::Var(l_var),
                    });
                } else {
                    out.push(IoStmt::BytesPushI64 { buf, val });
                }
                continue;
            }
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                if is_bytes_expr_tc(expr, bytes_vars, bytes_returning_ios) {
                    bytes_vars.insert(name.clone());
                } else {
                    bytes_vars.remove(name);
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut then_bv = bytes_vars.clone();
                let mut else_bv = bytes_vars.clone();
                lower_ergonomics_stmts(
                    io_name,
                    body,
                    protocols,
                    bytes_returning_ios,
                    &mut then_bv,
                    tmp_counter,
                )?;
                lower_ergonomics_stmts(
                    io_name,
                    else_body,
                    protocols,
                    bytes_returning_ios,
                    &mut else_bv,
                    tmp_counter,
                )?;
                bytes_vars.retain(|k| then_bv.contains(k) && else_bv.contains(k));
                for k in then_bv {
                    if else_bv.contains(&k) {
                        bytes_vars.insert(k);
                    }
                }
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                let mut loop_bv = bytes_vars.clone();
                lower_ergonomics_stmts(
                    io_name,
                    body,
                    protocols,
                    bytes_returning_ios,
                    &mut loop_bv,
                    tmp_counter,
                )?;
                bytes_vars.retain(|k| loop_bv.contains(k));
            }
            _ => {}
        }
        out.push(stmt);
    }
    *stmts = out;
    Ok(())
}

fn lower_ergonomics_markers(module: &mut Module) -> Result<(), CheckError> {
    let bytes_returning_ios = infer_bytes_returning_ios(module);
    let protocols = module.protocols.clone();
    let mut tmp_counter = 0usize;
    for io in &mut module.ios {
        let mut bv = HashSet::new();
        for (i, p) in io.params.iter().enumerate() {
            if io.param_arrays.get(i).copied().flatten() == Some(10) {
                bv.insert(p.clone());
            }
        }
        lower_ergonomics_stmts(
            &io.name,
            &mut io.body,
            &protocols,
            &bytes_returning_ios,
            &mut bv,
            &mut tmp_counter,
        )?;
    }
    for t in &mut module.tests {
        let mut bv = HashSet::new();
        for (i, p) in t.params.iter().enumerate() {
            if t.param_arrays.get(i).copied().flatten() == Some(10) {
                bv.insert(p.clone());
            }
        }
        let tname = format!("test {}", t.name);
        lower_ergonomics_stmts(
            &tname,
            &mut t.body,
            &protocols,
            &bytes_returning_ios,
            &mut bv,
            &mut tmp_counter,
        )?;
    }
    Ok(())
}

/// Static handle-provenance lattice for `io` / `test` blocks: prevents forged raw integer
/// literals (e.g. `b:bytes = 1`, `v:vec = 7`) and pure scalar arithmetic (e.g. `b:bytes = 1 + 2`)
/// from being used as runtime container/struct handles while permitting valid allocators, struct
/// field loads, parameters, and the `0` null-handle sentinel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandleProv {
    /// Valid handle, allocator result, pointer, param, struct/table/vec load, or opaque call.
    MayBeHandle,
    /// `0` null-handle sentinel.
    NullLit,
    /// Pointer arithmetic derived from a valid pointer/handle (`ptr +/- offset`).
    PtrArith,
    /// String literal pointer (valid raw pointer, not an opaque container handle).
    StrLit,
    /// Raw non-zero integer literal (never a valid handle or pointer).
    ForgedLit(i64),
    /// Pure non-handle scalar computation (never a valid handle or pointer).
    ScalarNonHandle,
}

fn join_prov(a: HandleProv, b: HandleProv) -> HandleProv {
    if a == b {
        return a;
    }
    match (a, b) {
        (HandleProv::NullLit, other) | (other, HandleProv::NullLit) => other,
        (HandleProv::MayBeHandle, HandleProv::PtrArith)
        | (HandleProv::PtrArith, HandleProv::MayBeHandle) => HandleProv::PtrArith,
        (HandleProv::MayBeHandle, _) | (_, HandleProv::MayBeHandle) => HandleProv::MayBeHandle,
        (HandleProv::PtrArith, _) | (_, HandleProv::PtrArith) => HandleProv::PtrArith,
        (HandleProv::StrLit, _) | (_, HandleProv::StrLit) => HandleProv::StrLit,
        (HandleProv::ForgedLit(_), HandleProv::ForgedLit(_))
        | (HandleProv::ForgedLit(_), HandleProv::ScalarNonHandle)
        | (HandleProv::ScalarNonHandle, HandleProv::ForgedLit(_))
        | (HandleProv::ScalarNonHandle, HandleProv::ScalarNonHandle) => {
            HandleProv::ScalarNonHandle
        }
    }
}

fn prov_of_arg(arg: &ultra_ir::IoArg, env: &HashMap<String, HandleProv>) -> HandleProv {
    match arg {
        ultra_ir::IoArg::Lit(0) => HandleProv::NullLit,
        ultra_ir::IoArg::Lit(n) => HandleProv::ForgedLit(*n),
        ultra_ir::IoArg::Str(_) => HandleProv::StrLit,
        ultra_ir::IoArg::Var(name) => env.get(name).copied().unwrap_or(HandleProv::MayBeHandle),
    }
}

fn describe_forged_prov(prov: HandleProv, arg: &ultra_ir::IoArg) -> String {
    let via = match arg {
        ultra_ir::IoArg::Var(v) => format!(" via `{v}`"),
        _ => String::new(),
    };
    match prov {
        HandleProv::ForgedLit(n) => format!("forged integer literal `{n}`{via}"),
        HandleProv::ScalarNonHandle => format!("non-handle scalar expression{via}"),
        HandleProv::PtrArith => format!("pointer arithmetic expression{via}"),
        HandleProv::StrLit => format!("string literal{via}"),
        HandleProv::MayBeHandle | HandleProv::NullLit => "handle".into(),
    }
}

fn require_container_handle(
    io_name: &str,
    context: &str,
    expected_ty: &str,
    arg: &ultra_ir::IoArg,
    env: &HashMap<String, HandleProv>,
) -> Result<(), CheckError> {
    let prov = prov_of_arg(arg, env);
    match prov {
        HandleProv::MayBeHandle | HandleProv::NullLit => Ok(()),
        other => Err(CheckError::IoError {
            io: io_name.to_string(),
            msg: format!(
                "forged handle in {context}: expected a valid `{expected_ty}` handle, got {}",
                describe_forged_prov(other, arg)
            ),
        }),
    }
}

fn require_raw_ptr(
    io_name: &str,
    context: &str,
    arg: &ultra_ir::IoArg,
    env: &HashMap<String, HandleProv>,
) -> Result<(), CheckError> {
    let prov = prov_of_arg(arg, env);
    match prov {
        HandleProv::MayBeHandle
        | HandleProv::NullLit
        | HandleProv::PtrArith
        | HandleProv::StrLit => Ok(()),
        other => Err(CheckError::IoError {
            io: io_name.to_string(),
            msg: format!(
                "forged handle in {context}: expected a valid pointer/struct handle, got {}",
                describe_forged_prov(other, arg)
            ),
        }),
    }
}

fn check_and_infer_handle_expr(
    io_name: &str,
    bound_target: Option<&str>,
    expr: &IoExpr,
    env: &HashMap<String, HandleProv>,
) -> Result<HandleProv, CheckError> {
    match expr {
        IoExpr::ExtCall { name, args } if name == "__struct_cast" => {
            if let (Some(ultra_ir::IoArg::Str(ty_name)), Some(val_arg)) =
                (args.first(), args.get(1))
            {
                let target_desc = match bound_target {
                    Some(v) => format!("`{v}:{ty_name}`"),
                    None => format!("typed binding `:{ty_name}`"),
                };
                require_container_handle(io_name, &target_desc, ty_name, val_arg, env)?;
            }
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::ExtCall { name, .. }
            if matches!(
                name.as_str(),
                "__actor_ref"
                    | "__actor_id"
                    | "__proto_cast"
                    | "__proto_tag"
                    | "__proto_send"
                    | "__proto_call"
                    | "__pmatch_check"
            ) =>
        {
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::ExtCall { name, args }
            if matches!(name.as_str(), "temp_artifact_new" | "temp_artifact_seal" | "temp_artifact_dispose") => {
            let positions: &[usize] = match name.as_str() {
                "temp_artifact_new" => &[0, 2],
                "temp_artifact_seal" => &[1],
                _ => &[],
            };
            for &position in positions {
                if let Some(arg) = args.get(position) {
                    require_raw_ptr(io_name, name, arg, env)?;
                }
            }
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::ExtCall { name, args } if name == "proc_execv" => {
            if let Some(vector) = args.get(2) {
                require_container_handle(io_name, "`proc_execv`", "vec", vector, env)?;
            }
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::Val(a) => Ok(prov_of_arg(a, env)),
        IoExpr::Bin { op, a, b } => {
            let pa = prov_of_arg(a, env);
            let pb = prov_of_arg(b, env);
            let is_ptr_like = |p: HandleProv| {
                matches!(
                    p,
                    HandleProv::MayBeHandle | HandleProv::PtrArith | HandleProv::StrLit
                )
            };
            if matches!(op, BinOp::Add | BinOp::Sub | BinOp::And | BinOp::Or)
                && (is_ptr_like(pa) || is_ptr_like(pb))
            {
                Ok(HandleProv::PtrArith)
            } else {
                Ok(HandleProv::ScalarNonHandle)
            }
        }
        IoExpr::Un { .. } => Ok(HandleProv::ScalarNonHandle),
        IoExpr::Sel { t, f, .. } => Ok(join_prov(prov_of_arg(t, env), prov_of_arg(f, env))),

        // Bytes handle consumers
        IoExpr::BytesPtr { buf } => {
            require_container_handle(io_name, "`bytes_ptr`", "bytes", buf, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::BytesLen { buf } => {
            require_container_handle(io_name, "`bytes_len`", "bytes", buf, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::BytesGet { buf, .. } => {
            require_container_handle(io_name, "`bytes_get`", "bytes", buf, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }

        // Vec handle consumers
        IoExpr::VecGet { vec, .. } => {
            require_container_handle(io_name, "`vec_get`", "vec", vec, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::VecPop { vec } => {
            require_container_handle(io_name, "`vec_pop`", "vec", vec, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::VecLen { vec } => {
            require_container_handle(io_name, "`vec_len`", "vec", vec, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::VecPtr { vec } => {
            require_container_handle(io_name, "`vec_ptr`", "vec", vec, env)?;
            Ok(HandleProv::MayBeHandle)
        }

        // Map handle consumers
        IoExpr::MapGetPtr { map, .. } | IoExpr::MapKeyPtr { map, .. } | IoExpr::MapValPtr { map, .. } => {
            require_container_handle(io_name, "`map` op", "map", map, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::MapGetI64 { map, .. } | IoExpr::MapValI64 { map, .. } => {
            require_container_handle(io_name, "`map` op", "map", map, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::MapGetLen { map, .. }
        | IoExpr::MapHas { map, .. }
        | IoExpr::MapDel { map, .. }
        | IoExpr::MapLen { map }
        | IoExpr::MapKeyLen { map, .. }
        | IoExpr::MapValLen { map, .. }
        | IoExpr::MapAddI64 { map, .. } => {
            require_container_handle(io_name, "`map` op", "map", map, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }

        // Typed array handle consumers
        IoExpr::ArrGet { arr, elem_size, .. } => {
            require_container_handle(io_name, "`arr_get`", "array", arr, env)?;
            if *elem_size == 8 {
                Ok(HandleProv::MayBeHandle)
            } else {
                Ok(HandleProv::ScalarNonHandle)
            }
        }
        IoExpr::ArrLen { arr } => {
            require_container_handle(io_name, "`arr_len`", "array", arr, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }

        // Raw pointer / struct / buffer consumers
        IoExpr::PtrReadI64 { ptr, .. } => {
            require_raw_ptr(io_name, "`ptr_read_i64`", ptr, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::AtomicLoadI64 { ptr, .. } => {
            require_raw_ptr(io_name, "`atomic_load_i64`", ptr, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::AtomicCasI64 { ptr, .. } => {
            require_raw_ptr(io_name, "`atomic_cas_i64`", ptr, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::AtomicLoadU32 { ptr, .. } => {
            require_raw_ptr(io_name, "`atomic_load_u32`", ptr, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::AtomicFetchAddI64 { ptr, .. } => {
            require_raw_ptr(io_name, "`atomic_fetch_add_i64`", ptr, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::PtrReadU8 { ptr, .. }
        | IoExpr::PtrReadU16 { ptr, .. }
        | IoExpr::PtrReadI32 { ptr, .. }
        | IoExpr::PtrReadU32 { ptr, .. } => {
            require_raw_ptr(io_name, "`ptr_read`", ptr, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }
        IoExpr::BufGetI64 { buf, .. } => {
            require_raw_ptr(io_name, "`buf_get_i64`", buf, env)?;
            Ok(HandleProv::MayBeHandle)
        }
        IoExpr::BufGetU8 { buf, .. } | IoExpr::BufGetU32 { buf, .. } => {
            require_raw_ptr(io_name, "`buf_get`", buf, env)?;
            Ok(HandleProv::ScalarNonHandle)
        }

        // Handle / pointer / opaque producers
        IoExpr::BytesNew { .. }
        | IoExpr::VecNew { .. }
        | IoExpr::MapNew
        | IoExpr::BufAlloc { .. }
        | IoExpr::ArrAlloc { .. }
        | IoExpr::FileRead { .. }
        | IoExpr::IoReadAll { .. }
        | IoExpr::DirList { .. }
        | IoExpr::DirListTyped { .. }
        | IoExpr::EnvGet { .. }
        | IoExpr::MemSha256 { .. }
        | IoExpr::MemCompress { .. }
        | IoExpr::MemDecompress { .. }
        | IoExpr::ReCompile { .. }
        | IoExpr::ArgPtr { .. }
        | IoExpr::TblGet { .. }
        | IoExpr::RegGet { .. }
        | IoExpr::IoCall { .. }
        | IoExpr::ExtCall { .. }
        | IoExpr::StepTx { .. } => Ok(HandleProv::MayBeHandle),

        // Pure scalar producers (never return runtime handles)
        IoExpr::FnCall { .. }
        | IoExpr::ConstGet { .. }
        | IoExpr::ConstLen { .. }
        | IoExpr::TblHas { .. }
        | IoExpr::TblCount { .. }
        | IoExpr::RelCount { .. }
        | IoExpr::ArgCount
        | IoExpr::ArgLen { .. }
        | IoExpr::HotswapPoll
        | IoExpr::ClockNs
        | IoExpr::ThreadSpawn { .. }
        | IoExpr::ThreadJoin { .. }
        | IoExpr::CpuCount
        | IoExpr::SleepUs { .. }
        | IoExpr::MemEq { .. }
        | IoExpr::MemFind { .. }
        | IoExpr::MemCmp { .. }
        | IoExpr::MemCmpCi { .. }
        | IoExpr::MemFindU8 { .. }
        | IoExpr::MemCountU8 { .. }
        | IoExpr::MemCountClass { .. }
        | IoExpr::MemCountRuns { .. }
        | IoExpr::MemFindClass { .. }
        | IoExpr::MemHash { .. }
        | IoExpr::MemCrc32 { .. }
        | IoExpr::FmtI64 { .. }
        | IoExpr::ParseI64 { .. }
        | IoExpr::IoWrite { .. }
        | IoExpr::IoRead { .. }
        | IoExpr::IoClose { .. }
        | IoExpr::IoSetNonblock { .. }
        | IoExpr::IoPoll { .. }
        | IoExpr::TcpListen { .. }
        | IoExpr::TcpPort { .. }
        | IoExpr::TcpAccept { .. }
        | IoExpr::TcpConnect { .. }
        | IoExpr::FileWrite { .. }
        | IoExpr::FileAppend { .. }
        | IoExpr::PathStat { .. }
        | IoExpr::DirCreate { .. }
        | IoExpr::PathRemove { .. }
        | IoExpr::PathRename { .. }
        | IoExpr::ProcExec { .. }
        | IoExpr::ReMatch { .. }
        | IoExpr::ReFind { .. } => Ok(HandleProv::ScalarNonHandle),
    }
}

fn check_handle_stmts(
    io_name: &str,
    stmts: &[IoStmt],
    env: &mut HashMap<String, HandleProv>,
) -> Result<(), CheckError> {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                let p = check_and_infer_handle_expr(io_name, Some(name), expr, env)?;
                env.insert(name.clone(), p);
            }
            IoStmt::Expr(expr) | IoStmt::Return { expr: Some(expr) } => {
                let _ = check_and_infer_handle_expr(io_name, None, expr, env)?;
            }
            IoStmt::BytesPush { buf, .. }
            | IoStmt::BytesPushU8 { buf, .. }
            | IoStmt::BytesPushI64 { buf, .. }
            | IoStmt::BytesClear { buf }
            | IoStmt::BytesSet { buf, .. } => {
                require_container_handle(io_name, "`bytes` write", "bytes", buf, env)?;
            }
            IoStmt::VecPush { vec, .. }
            | IoStmt::VecSet { vec, .. }
            | IoStmt::VecClear { vec }
            | IoStmt::VecTrunc { vec, .. }
            | IoStmt::VecSort { vec } => {
                require_container_handle(io_name, "`vec` write", "vec", vec, env)?;
            }
            IoStmt::MapSet { map, .. }
            | IoStmt::MapSetI64 { map, .. }
            | IoStmt::MapClear { map }
            | IoStmt::MapSort { map, .. } => {
                require_container_handle(io_name, "`map` write", "map", map, env)?;
            }
            IoStmt::ArrSet { arr, .. } => {
                require_container_handle(io_name, "`arr_set`", "array", arr, env)?;
            }
            IoStmt::PtrWriteU8 { ptr, .. }
            | IoStmt::PtrWriteU16 { ptr, .. }
            | IoStmt::PtrWriteI32 { ptr, .. }
            | IoStmt::PtrWriteU32 { ptr, .. }
            | IoStmt::PtrWriteI64 { ptr, .. }
            | IoStmt::AtomicStoreI64 { ptr, .. }
            | IoStmt::AtomicStoreU32 { ptr, .. } => {
                require_raw_ptr(io_name, "`ptr_write`", ptr, env)?;
            }
            IoStmt::BufSetU8 { buf, .. }
            | IoStmt::BufSetI32 { buf, .. }
            | IoStmt::BufSetI64 { buf, .. } => {
                require_raw_ptr(io_name, "`buf_set`", buf, env)?;
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut then_env = env.clone();
                let mut else_env = env.clone();
                check_handle_stmts(io_name, body, &mut then_env)?;
                check_handle_stmts(io_name, else_body, &mut else_env)?;
                let mut merged = env.clone();
                for (k, &v) in &then_env {
                    let other = else_env.get(k).copied().unwrap_or(v);
                    merged.insert(k.clone(), join_prov(v, other));
                }
                for (k, &v) in &else_env {
                    if !then_env.contains_key(k) {
                        let other = env.get(k).copied().unwrap_or(v);
                        merged.insert(k.clone(), join_prov(v, other));
                    }
                }
                *env = merged;
            }
            IoStmt::While { body, .. } => {
                // Two-step join fixed-point: handles loop-carried handle initialization cleanly.
                let mut body_env = env.clone();
                check_handle_stmts(io_name, body, &mut body_env)?;
                for (k, &v) in &body_env {
                    let prev = env.get(k).copied().unwrap_or(v);
                    env.insert(k.clone(), join_prov(prev, v));
                }
                let mut second_env = env.clone();
                check_handle_stmts(io_name, body, &mut second_env)?;
                for (k, &v) in &second_env {
                    let prev = env.get(k).copied().unwrap_or(v);
                    env.insert(k.clone(), join_prov(prev, v));
                }
            }
            IoStmt::ForRange { var, body, .. } => {
                env.insert(var.clone(), HandleProv::ScalarNonHandle);
                let mut body_env = env.clone();
                check_handle_stmts(io_name, body, &mut body_env)?;
                for (k, &v) in &body_env {
                    let prev = env.get(k).copied().unwrap_or(v);
                    env.insert(k.clone(), join_prov(prev, v));
                }
                let mut second_env = env.clone();
                second_env.insert(var.clone(), HandleProv::ScalarNonHandle);
                check_handle_stmts(io_name, body, &mut second_env)?;
                for (k, &v) in &second_env {
                    let prev = env.get(k).copied().unwrap_or(v);
                    env.insert(k.clone(), join_prov(prev, v));
                }
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                env.insert(id_var.clone(), HandleProv::ScalarNonHandle);
                let mut body_env = env.clone();
                check_handle_stmts(io_name, body, &mut body_env)?;
                for (k, &v) in &body_env {
                    let prev = env.get(k).copied().unwrap_or(v);
                    env.insert(k.clone(), join_prov(prev, v));
                }
                let mut second_env = env.clone();
                second_env.insert(id_var.clone(), HandleProv::ScalarNonHandle);
                check_handle_stmts(io_name, body, &mut second_env)?;
                for (k, &v) in &second_env {
                    let prev = env.get(k).copied().unwrap_or(v);
                    env.insert(k.clone(), join_prov(prev, v));
                }
            }
            IoStmt::Return { expr: None }
            | IoStmt::Exit { .. }
            | IoStmt::Probe { .. }
            | IoStmt::AtomicFence
            | IoStmt::Break
            | IoStmt::Continue
            | IoStmt::MemCopy { .. }
            | IoStmt::MemSet { .. } => {}
        }
    }
    Ok(())
}

fn check_io_handle_provenance(
    io_name: &str,
    params: &[String],
    body: &[IoStmt],
) -> Result<(), CheckError> {
    let mut env: HashMap<String, HandleProv> = HashMap::with_capacity(params.len() + 16);
    for p in params {
        env.insert(p.clone(), HandleProv::MayBeHandle);
    }
    check_handle_stmts(io_name, body, &mut env)
}

fn collect_io_bound_vars(stmts: &[IoStmt], out: &mut std::collections::HashSet<String>) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => {
                out.insert(name.clone());
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_io_bound_vars(body, out);
                collect_io_bound_vars(else_body, out);
            }
            IoStmt::While { body, .. } => collect_io_bound_vars(body, out),
            IoStmt::ForRange { var, body, .. } => {
                out.insert(var.clone());
                collect_io_bound_vars(body, out);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                out.insert(id_var.clone());
                collect_io_bound_vars(body, out);
            }
            _ => {}
        }
    }
}

fn check_io_arg(
    arg: &ultra_ir::IoArg,
    bound_vars: &std::collections::HashSet<String>,
) -> Result<(), String> {
    if let ultra_ir::IoArg::Var(name) = arg
        && !bound_vars.contains(name)
    {
        return Err(format!("undefined variable `{name}`"));
    }
    Ok(())
}

fn check_io_expr_vars(
    expr: &IoExpr,
    bound_vars: &std::collections::HashSet<String>,
) -> Result<(), String> {
    match expr {
        IoExpr::Val(a) => check_io_arg(a, bound_vars),
        IoExpr::Bin { a, b, .. } => {
            check_io_arg(a, bound_vars)?;
            check_io_arg(b, bound_vars)
        }
        IoExpr::Un { a, .. } => check_io_arg(a, bound_vars),
        IoExpr::Sel { cond, t, f } => {
            check_io_arg(cond, bound_vars)?;
            check_io_arg(t, bound_vars)?;
            check_io_arg(f, bound_vars)
        }
        IoExpr::ExtCall { args, .. }
        | IoExpr::FnCall { args, .. }
        | IoExpr::IoCall { args, .. }
        | IoExpr::StepTx { args, .. } => {
            for a in args {
                check_io_arg(a, bound_vars)?;
            }
            Ok(())
        }
        IoExpr::ConstGet { idx, .. } => check_io_arg(idx, bound_vars),
        IoExpr::ConstLen { .. } | IoExpr::RegGet { .. } | IoExpr::TblCount { .. }
        | IoExpr::RelCount { .. } | IoExpr::ArgCount | IoExpr::HotswapPoll
        | IoExpr::MapNew | IoExpr::ClockNs | IoExpr::CpuCount | IoExpr::BufAlloc { .. } => Ok(()),
        IoExpr::TblHas { id, .. } | IoExpr::TblGet { id, .. } => check_io_arg(id, bound_vars),
        IoExpr::BufGetU32 { buf, offset }
        | IoExpr::BufGetI64 { buf, offset }
        | IoExpr::BufGetU8 { buf, offset } => {
            check_io_arg(buf, bound_vars)?;
            check_io_arg(offset, bound_vars)
        }
        IoExpr::PtrReadU8 { ptr, offset }
        | IoExpr::PtrReadU16 { ptr, offset }
        | IoExpr::PtrReadI32 { ptr, offset }
        | IoExpr::PtrReadU32 { ptr, offset }
        | IoExpr::PtrReadI64 { ptr, offset }
        | IoExpr::AtomicLoadI64 { ptr, offset }
        | IoExpr::AtomicLoadU32 { ptr, offset } => {
            check_io_arg(ptr, bound_vars)?;
            check_io_arg(offset, bound_vars)
        }
        IoExpr::AtomicCasI64 {
            ptr,
            offset,
            expected,
            desired,
        } => {
            check_io_arg(ptr, bound_vars)?;
            check_io_arg(offset, bound_vars)?;
            check_io_arg(expected, bound_vars)?;
            check_io_arg(desired, bound_vars)
        }
        IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
            check_io_arg(ptr, bound_vars)?;
            check_io_arg(offset, bound_vars)?;
            check_io_arg(delta, bound_vars)
        }
        IoExpr::ThreadSpawn { arg, .. } => check_io_arg(arg, bound_vars),
        IoExpr::ThreadJoin { tid } => check_io_arg(tid, bound_vars),
        IoExpr::ArgLen { index } | IoExpr::ArgPtr { index } => check_io_arg(index, bound_vars),
        IoExpr::MemEq { a, b, len } => {
            check_io_arg(a, bound_vars)?;
            check_io_arg(b, bound_vars)?;
            check_io_arg(len, bound_vars)
        }
        IoExpr::MemFind { hay, hlen, needle, nlen } => {
            check_io_arg(hay, bound_vars)?;
            check_io_arg(hlen, bound_vars)?;
            check_io_arg(needle, bound_vars)?;
            check_io_arg(nlen, bound_vars)
        }
        IoExpr::FmtI64 { val, dst, cap } => {
            check_io_arg(val, bound_vars)?;
            check_io_arg(dst, bound_vars)?;
            check_io_arg(cap, bound_vars)
        }
        IoExpr::ParseI64 { ptr, len }
        | IoExpr::MemHash { ptr, len }
        | IoExpr::MemSha256 { ptr, len }
        | IoExpr::MemCountClass { ptr, len, .. }
        | IoExpr::MemFindClass { ptr, len, .. }
        | IoExpr::FileRead { path_ptr: ptr, path_len: len }
        | IoExpr::DirList { path_ptr: ptr, path_len: len }
        | IoExpr::DirListTyped { path_ptr: ptr, path_len: len }
        | IoExpr::PathStat { path_ptr: ptr, path_len: len }
        | IoExpr::DirCreate { path_ptr: ptr, path_len: len }
        | IoExpr::PathRemove { path_ptr: ptr, path_len: len }
        | IoExpr::EnvGet { name_ptr: ptr, name_len: len } => {
            check_io_arg(ptr, bound_vars)?;
            check_io_arg(len, bound_vars)
        }
        IoExpr::MemFindU8 { ptr, len, byte }
        | IoExpr::MemCountU8 { ptr, len, byte }
        | IoExpr::MemCrc32 { ptr, len, seed: byte }
        | IoExpr::MemCompress { ptr, len, mode: byte }
        | IoExpr::MemDecompress { ptr, len, mode: byte }
        | IoExpr::ReCompile { pat_ptr: ptr, pat_len: len, flags: byte }
        | IoExpr::ProcExec { cmd_ptr: ptr, cmd_len: len, out_buf: byte }
        | IoExpr::ReMatch { re: byte, ptr, len }
        | IoExpr::ReFind { re: byte, ptr, len } => {
            check_io_arg(ptr, bound_vars)?;
            check_io_arg(len, bound_vars)?;
            check_io_arg(byte, bound_vars)
        }
        IoExpr::MemCountRuns { ptr, len, init_in, .. } => {
            check_io_arg(ptr, bound_vars)?;
            check_io_arg(len, bound_vars)?;
            check_io_arg(init_in, bound_vars)
        }
        IoExpr::ArrAlloc { len, .. } => check_io_arg(len, bound_vars),
        IoExpr::ArrGet { arr, idx, .. } => {
            check_io_arg(arr, bound_vars)?;
            check_io_arg(idx, bound_vars)
        }
        IoExpr::ArrLen { arr } => check_io_arg(arr, bound_vars),
        IoExpr::BytesNew { cap } | IoExpr::VecNew { cap } => check_io_arg(cap, bound_vars),
        IoExpr::BytesPtr { buf } | IoExpr::BytesLen { buf } => check_io_arg(buf, bound_vars),
        IoExpr::BytesGet { buf, idx } => {
            check_io_arg(buf, bound_vars)?;
            check_io_arg(idx, bound_vars)
        }
        IoExpr::MapGetPtr { map, kptr, klen }
        | IoExpr::MapGetLen { map, kptr, klen }
        | IoExpr::MapHas { map, kptr, klen }
        | IoExpr::MapDel { map, kptr, klen } => {
            check_io_arg(map, bound_vars)?;
            check_io_arg(kptr, bound_vars)?;
            check_io_arg(klen, bound_vars)
        }
        IoExpr::MapGetI64 { map, kptr, klen, default } => {
            check_io_arg(map, bound_vars)?;
            check_io_arg(kptr, bound_vars)?;
            check_io_arg(klen, bound_vars)?;
            check_io_arg(default, bound_vars)
        }
        IoExpr::MapLen { map } => check_io_arg(map, bound_vars),
        IoExpr::MapKeyPtr { map, idx }
        | IoExpr::MapKeyLen { map, idx }
        | IoExpr::MapValPtr { map, idx }
        | IoExpr::MapValLen { map, idx }
        | IoExpr::MapValI64 { map, idx } => {
            check_io_arg(map, bound_vars)?;
            check_io_arg(idx, bound_vars)
        }
        IoExpr::IoWrite { fd, ptr, len } | IoExpr::IoRead { fd, ptr, cap: len } => {
            check_io_arg(fd, bound_vars)?;
            check_io_arg(ptr, bound_vars)?;
            check_io_arg(len, bound_vars)
        }
        IoExpr::IoReadAll { fd }
        | IoExpr::IoClose { fd }
        | IoExpr::TcpPort { fd }
        | IoExpr::TcpAccept { fd } => check_io_arg(fd, bound_vars),
        IoExpr::IoSetNonblock { fd, flag } => {
            check_io_arg(fd, bound_vars)?;
            check_io_arg(flag, bound_vars)
        }
        IoExpr::IoPoll {
            fds,
            ready,
            timeout_ms,
        } => {
            check_io_arg(fds, bound_vars)?;
            check_io_arg(ready, bound_vars)?;
            check_io_arg(timeout_ms, bound_vars)
        }
        IoExpr::TcpListen { port } => check_io_arg(port, bound_vars),
        IoExpr::TcpConnect {
            host_ptr,
            host_len,
            port,
        } => {
            check_io_arg(host_ptr, bound_vars)?;
            check_io_arg(host_len, bound_vars)?;
            check_io_arg(port, bound_vars)
        }
        IoExpr::FileWrite { path_ptr, path_len, data_ptr, data_len }
        | IoExpr::FileAppend { path_ptr, path_len, data_ptr, data_len }
        | IoExpr::PathRename {
            old_ptr: path_ptr,
            old_len: path_len,
            new_ptr: data_ptr,
            new_len: data_len,
        } => {
            check_io_arg(path_ptr, bound_vars)?;
            check_io_arg(path_len, bound_vars)?;
            check_io_arg(data_ptr, bound_vars)?;
            check_io_arg(data_len, bound_vars)
        }
        IoExpr::MapAddI64 { map, kptr, klen, delta } => {
            check_io_arg(map, bound_vars)?;
            check_io_arg(kptr, bound_vars)?;
            check_io_arg(klen, bound_vars)?;
            check_io_arg(delta, bound_vars)
        }
        IoExpr::SleepUs { us } => check_io_arg(us, bound_vars),
        IoExpr::MemCmp { a, alen, b, blen } | IoExpr::MemCmpCi { a, alen, b, blen } => {
            check_io_arg(a, bound_vars)?;
            check_io_arg(alen, bound_vars)?;
            check_io_arg(b, bound_vars)?;
            check_io_arg(blen, bound_vars)
        }
        IoExpr::VecGet { vec, idx } => {
            check_io_arg(vec, bound_vars)?;
            check_io_arg(idx, bound_vars)
        }
        IoExpr::VecPop { vec } | IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } => {
            check_io_arg(vec, bound_vars)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_io_stmts(
    io_name: &str,
    stmts: &[IoStmt],
    state: Option<&StateSchema>,
    ext_sigs: &HashMap<String, usize>,
    ext_by_symbol: &HashMap<String, String>,
    fn_sigs: &HashMap<String, (&[Ty], &Ty)>,
    tx_sigs: &HashMap<String, usize>,
    io_sigs: &HashMap<String, usize>,
    test_names: &HashSet<String>,
    const_sigs: &HashMap<String, (usize, Interval)>,
    bound_vars: &std::collections::HashSet<String>,
    loop_depth: usize,
) -> Result<(), CheckError> {
    let err = |msg: String| CheckError::IoError {
        io: io_name.to_string(),
        msg,
    };
    for stmt in stmts {
        match stmt {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                if let IoExpr::Val(ultra_ir::IoArg::Var(name)) = expr
                    && !bound_vars.contains(name)
                    && test_names.contains(name)
                {
                    return Err(err(format!(
                        "cannot call `test` `{name}` as a function (tests are top-level entrypoints only)"
                    )));
                }
                check_io_expr(
                    expr,
                    state,
                    ext_sigs,
                    ext_by_symbol,
                    fn_sigs,
                    tx_sigs,
                    io_sigs,
                    test_names,
                    const_sigs,
                )
                .map_err(err)?;
                check_io_expr_vars(expr, bound_vars).map_err(err)?;
            }
            IoStmt::Return { expr: None } => {}
            IoStmt::Exit { code } => {
                check_io_arg(code, bound_vars).map_err(err)?;
            }
            IoStmt::Probe { name, a0, a1 } => {
                if name.is_empty() {
                    return Err(err("probe name must be non-empty".into()));
                }
                if matches!(a0, ultra_ir::IoArg::Str(_)) || matches!(a1, ultra_ir::IoArg::Str(_)) {
                    return Err(err(
                        "probe arguments a0 and a1 must be i64 expressions, not string literals"
                            .into(),
                    ));
                }
                check_io_arg(a0, bound_vars).map_err(err)?;
                check_io_arg(a1, bound_vars).map_err(err)?;
            }
            IoStmt::Break => {
                if loop_depth == 0 {
                    return Err(err("`break` used outside of a loop".into()));
                }
            }
            IoStmt::Continue => {
                if loop_depth == 0 {
                    return Err(err("`continue` used outside of a loop".into()));
                }
            }
            IoStmt::BufSetI32 { buf, offset, val }
            | IoStmt::BufSetI64 { buf, offset, val }
            | IoStmt::BufSetU8 { buf, offset, val } => {
                check_io_arg(buf, bound_vars).map_err(err)?;
                check_io_arg(offset, bound_vars).map_err(err)?;
                check_io_arg(val, bound_vars).map_err(err)?;
            }
            IoStmt::PtrWriteU8 { ptr, offset, val }
            | IoStmt::PtrWriteU16 { ptr, offset, val }
            | IoStmt::PtrWriteI32 { ptr, offset, val }
            | IoStmt::PtrWriteU32 { ptr, offset, val }
            | IoStmt::PtrWriteI64 { ptr, offset, val }
            | IoStmt::AtomicStoreI64 { ptr, offset, val }
            | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                check_io_arg(ptr, bound_vars).map_err(err)?;
                check_io_arg(offset, bound_vars).map_err(err)?;
                check_io_arg(val, bound_vars).map_err(err)?;
            }
            IoStmt::AtomicFence => {}
            IoStmt::ArrSet { arr, idx, val, .. } => {
                check_io_arg(arr, bound_vars).map_err(err)?;
                check_io_arg(idx, bound_vars).map_err(err)?;
                check_io_arg(val, bound_vars).map_err(err)?;
            }
            IoStmt::MemCopy { dst, src, len } => {
                check_io_arg(dst, bound_vars).map_err(err)?;
                check_io_arg(src, bound_vars).map_err(err)?;
                check_io_arg(len, bound_vars).map_err(err)?;
            }
            IoStmt::MemSet { dst, byte, len } => {
                check_io_arg(dst, bound_vars).map_err(err)?;
                check_io_arg(byte, bound_vars).map_err(err)?;
                check_io_arg(len, bound_vars).map_err(err)?;
            }
            IoStmt::BytesPush { buf, ptr, len } => {
                check_io_arg(buf, bound_vars).map_err(err)?;
                check_io_arg(ptr, bound_vars).map_err(err)?;
                check_io_arg(len, bound_vars).map_err(err)?;
            }
            IoStmt::BytesPushU8 { buf, byte: val } | IoStmt::BytesPushI64 { buf, val } => {
                check_io_arg(buf, bound_vars).map_err(err)?;
                check_io_arg(val, bound_vars).map_err(err)?;
            }
            IoStmt::BytesClear { buf } => {
                check_io_arg(buf, bound_vars).map_err(err)?;
            }
            IoStmt::BytesSet { buf, idx, byte } => {
                check_io_arg(buf, bound_vars).map_err(err)?;
                check_io_arg(idx, bound_vars).map_err(err)?;
                check_io_arg(byte, bound_vars).map_err(err)?;
            }
            IoStmt::MapSet { map, kptr, klen, vptr, vlen } => {
                check_io_arg(map, bound_vars).map_err(err)?;
                check_io_arg(kptr, bound_vars).map_err(err)?;
                check_io_arg(klen, bound_vars).map_err(err)?;
                check_io_arg(vptr, bound_vars).map_err(err)?;
                check_io_arg(vlen, bound_vars).map_err(err)?;
            }
            IoStmt::MapSetI64 { map, kptr, klen, val } => {
                check_io_arg(map, bound_vars).map_err(err)?;
                check_io_arg(kptr, bound_vars).map_err(err)?;
                check_io_arg(klen, bound_vars).map_err(err)?;
                check_io_arg(val, bound_vars).map_err(err)?;
            }
            IoStmt::MapClear { map } => {
                check_io_arg(map, bound_vars).map_err(err)?;
            }
            IoStmt::MapSort { map, mode } => {
                check_io_arg(map, bound_vars).map_err(err)?;
                check_io_arg(mode, bound_vars).map_err(err)?;
            }
            IoStmt::VecPush { vec, val } => {
                check_io_arg(vec, bound_vars).map_err(err)?;
                check_io_arg(val, bound_vars).map_err(err)?;
            }
            IoStmt::VecSet { vec, idx, val } => {
                check_io_arg(vec, bound_vars).map_err(err)?;
                check_io_arg(idx, bound_vars).map_err(err)?;
                check_io_arg(val, bound_vars).map_err(err)?;
            }
            IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => {
                check_io_arg(vec, bound_vars).map_err(err)?;
            }
            IoStmt::VecTrunc { vec, new_len } => {
                check_io_arg(vec, bound_vars).map_err(err)?;
                check_io_arg(new_len, bound_vars).map_err(err)?;
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                check_io_arg(cond, bound_vars).map_err(err)?;
                check_io_stmts(
                    io_name,
                    body,
                    state,
                    ext_sigs,
                    ext_by_symbol,
                    fn_sigs,
                    tx_sigs,
                    io_sigs,
                    test_names,
                    const_sigs,
                    bound_vars,
                    loop_depth,
                )?;
                check_io_stmts(
                    io_name,
                    else_body,
                    state,
                    ext_sigs,
                    ext_by_symbol,
                    fn_sigs,
                    tx_sigs,
                    io_sigs,
                    test_names,
                    const_sigs,
                    bound_vars,
                    loop_depth,
                )?;
            }
            IoStmt::While { cond, body } => {
                check_io_arg(cond, bound_vars).map_err(err)?;
                check_io_stmts(
                    io_name,
                    body,
                    state,
                    ext_sigs,
                    ext_by_symbol,
                    fn_sigs,
                    tx_sigs,
                    io_sigs,
                    test_names,
                    const_sigs,
                    bound_vars,
                    loop_depth + 1,
                )?;
            }
            IoStmt::ForRange {
                start, end, body, ..
            } => {
                check_io_arg(start, bound_vars).map_err(err)?;
                check_io_arg(end, bound_vars).map_err(err)?;
                check_io_stmts(
                    io_name,
                    body,
                    state,
                    ext_sigs,
                    ext_by_symbol,
                    fn_sigs,
                    tx_sigs,
                    io_sigs,
                    test_names,
                    const_sigs,
                    bound_vars,
                    loop_depth + 1,
                )?;
            }
            IoStmt::ForTbl { table, body, .. } => {
                let s = state.ok_or_else(|| err("for_tbl requires a `state` block".into()))?;
                find_table(s, table).map_err(err)?;
                check_io_stmts(
                    io_name,
                    body,
                    state,
                    ext_sigs,
                    ext_by_symbol,
                    fn_sigs,
                    tx_sigs,
                    io_sigs,
                    test_names,
                    const_sigs,
                    bound_vars,
                    loop_depth + 1,
                )?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn check_io_expr(
    expr: &IoExpr,
    state: Option<&StateSchema>,
    ext_sigs: &HashMap<String, usize>,
    ext_by_symbol: &HashMap<String, String>,
    fn_sigs: &HashMap<String, (&[Ty], &Ty)>,
    tx_sigs: &HashMap<String, usize>,
    io_sigs: &HashMap<String, usize>,
    test_names: &HashSet<String>,
    const_sigs: &HashMap<String, (usize, Interval)>,
) -> Result<(), String> {
    match expr {
        IoExpr::ExtCall { name, args } => {
            // Direct-syscall zero-`cc` TCP & kqueue/epoll reactor builtins implemented by
            // `lib/compiler/{ir,arm64,x86_64,wasm,c99}.ultra` (zero C runtime additions).
            let builtin_arity = match name.as_str() {
                "tcp_read" => Some(3),
                "tcp_write" => Some(2),
                "tcp_close" => Some(1),
                "net_set_nonblock" => Some(1),
                "net_poll_new" => Some(0),
                "net_poll_add" => Some(3),
                "net_poll_wait" => Some(4),
                "net_poll_close" => Some(1),
                "fd_open" => Some(3),
                "file_write_new" => Some(5),
                "proc_execv" => Some(3),
                "temp_artifact_new" => Some(4),
                "temp_artifact_seal" => Some(3),
                "temp_artifact_dispose" => Some(2),
                "mem_sha256_blocks" => Some(3),
                _ => None,
            };
            let expected = if let Some(a) = builtin_arity {
                a
            } else {
                *ext_sigs.get(name).ok_or_else(|| {
                    if let Some(alias) = ext_by_symbol.get(name) {
                        format!("unknown extern `{name}` (hint: declared under alias `{alias}`)")
                    } else if test_names.contains(name) {
                        format!("cannot call `test` `{name}` as a function (tests are top-level entrypoints only)")
                    } else if io_sigs.contains_key(name) {
                        format!("unknown extern `{name}` (hint: `{name}` is an `io` routine — use `io_call {name} ...`)")
                    } else if fn_sigs.contains_key(name) {
                        format!("unknown extern `{name}` (hint: `{name}` is a pure `fn` — use `call {name} ...`)")
                    } else if tx_sigs.contains_key(name) {
                        format!("unknown extern `{name}` (hint: `{name}` is a `tx` — use `step {name} ...`)")
                    } else if matches!(
                        name.as_str(),
                        "reg_set"
                            | "tbl_put"
                            | "tbl_del"
                            | "rel_has"
                            | "rel_add"
                            | "rel_del"
                            | "rel_del_where"
                            | "q_len"
                            | "q_full"
                            | "q_push"
                            | "q_peek"
                            | "q_pop"
                            | "guard"
                            | "emit"
                    ) {
                        format!(
                            "unknown extern `{name}` (hint: `{name}` is a `tx`-only state op; declare a `tx` and call it from `io` via `step <TX> ...`)"
                        )
                    } else {
                        format!("unknown extern `{name}`")
                    }
                })?
            };
            if expected != args.len() {
                return Err(format!(
                    "extern `{name}` expects {expected} arg(s), got {}",
                    args.len()
                ));
            }
        }
        IoExpr::FnCall { func, args } => {
            let (params, _) = fn_sigs.get(func).ok_or_else(|| {
                if io_sigs.contains_key(func) {
                    format!(
                        "unknown fn `{func}` (hint: `{func}` is an `io` routine — use `io_call {func} ...`)"
                    )
                } else if tx_sigs.contains_key(func) {
                    format!("unknown fn `{func}` (hint: `{func}` is a `tx` — use `step {func} ...`)")
                } else if ext_sigs.contains_key(func) {
                    format!(
                        "unknown fn `{func}` (hint: `{func}` is an `ext` — call `{func} ...` directly)"
                    )
                } else {
                    format!("unknown fn `{func}`")
                }
            })?;
            if params.len() != args.len() {
                return Err(format!(
                    "fn `{func}` expects {} arg(s), got {}",
                    params.len(),
                    args.len()
                ));
            }
        }
        IoExpr::StepTx { tx, args } => {
            let expected = tx_sigs.get(tx).ok_or_else(|| {
                if io_sigs.contains_key(tx) {
                    format!(
                        "unknown tx `{tx}` (hint: `{tx}` is an `io` routine — use `io_call {tx} ...`)"
                    )
                } else if fn_sigs.contains_key(tx) {
                    format!("unknown tx `{tx}` (hint: `{tx}` is a pure `fn` — use `call {tx} ...`)")
                } else if ext_sigs.contains_key(tx) {
                    format!(
                        "unknown tx `{tx}` (hint: `{tx}` is an `ext` — call `{tx} ...` directly)"
                    )
                } else {
                    format!("unknown tx `{tx}`")
                }
            })?;
            if *expected != args.len() {
                return Err(format!(
                    "tx `{tx}` expects {expected} arg(s), got {}",
                    args.len()
                ));
            }
        }
        IoExpr::ThreadSpawn { func, .. } => {
            let expected = io_sigs.get(func).ok_or_else(|| {
                if test_names.contains(func) {
                    format!("cannot pass `test` `{func}` to `thread_spawn`")
                } else if fn_sigs.contains_key(func) {
                    format!(
                        "thread_spawn target `{func}` is a pure `fn`; expected an `io` routine taking 1 `i64` argument"
                    )
                } else if tx_sigs.contains_key(func) {
                    format!(
                        "thread_spawn target `{func}` is a `tx`; expected an `io` routine taking 1 `i64` argument"
                    )
                } else {
                    format!("unknown io `{func}` in `thread_spawn`")
                }
            })?;
            if *expected != 1 {
                return Err(format!(
                    "thread_spawn target io `{func}` must take exactly 1 `i64` argument, but takes {expected}"
                ));
            }
        }
        IoExpr::ThreadJoin { .. }
        | IoExpr::CpuCount
        | IoExpr::AtomicLoadI64 { .. }
        | IoExpr::AtomicLoadU32 { .. }
        | IoExpr::AtomicCasI64 { .. }
        | IoExpr::AtomicFetchAddI64 { .. } => {}
        IoExpr::IoCall { func, args } => {
            let expected = io_sigs.get(func).ok_or_else(|| {
                if test_names.contains(func) {
                    format!(
                        "cannot call `test` `{func}` as an `io` routine (tests are top-level entrypoints only)"
                    )
                } else if fn_sigs.contains_key(func) {
                    format!(
                        "unknown io `{func}` (hint: `{func}` is a pure `fn` — use `call {func} ...`)"
                    )
                } else if tx_sigs.contains_key(func) {
                    format!("unknown io `{func}` (hint: `{func}` is a `tx` — use `step {func} ...`)")
                } else if ext_sigs.contains_key(func) {
                    format!(
                        "unknown io `{func}` (hint: `{func}` is an `ext` — call `{func} ...` directly)"
                    )
                } else {
                    format!("unknown io `{func}`")
                }
            })?;
            if *expected != args.len() {
                return Err(format!(
                    "io `{func}` expects {expected} arg(s), got {}",
                    args.len()
                ));
            }
        }
        IoExpr::RegGet { reg } => {
            let s = state.ok_or("reg_get requires a `state` block")?;
            find_reg(s, reg)?;
        }
        IoExpr::TblHas { table, .. } | IoExpr::TblCount { table } => {
            let s = state.ok_or("table op requires a `state` block")?;
            find_table(s, table)?;
        }
        IoExpr::TblGet { table, col, .. } => {
            let s = state.ok_or("tbl_get requires a `state` block")?;
            let t = find_table(s, table)?;
            if *col >= t.cols {
                return Err(format!("table `{table}` col {col} out of bounds"));
            }
        }
        IoExpr::RelCount { rel } => {
            let s = state.ok_or("rel_count requires a `state` block")?;
            find_rel(s, rel)?;
        }
        IoExpr::ConstGet { name, .. } | IoExpr::ConstLen { name } => {
            if !const_sigs.contains_key(name) {
                return Err(format!("unknown const `{name}`"));
            }
        }
        IoExpr::MemEq { .. }
        | IoExpr::MemFind { .. }
        | IoExpr::FmtI64 { .. }
        | IoExpr::ParseI64 { .. }
        | IoExpr::MemFindU8 { .. }
        | IoExpr::MemCountU8 { .. }
        | IoExpr::ArrAlloc { .. }
        | IoExpr::ArrGet { .. }
        | IoExpr::ArrLen { .. }
        | IoExpr::MemHash { .. }
        | IoExpr::MemCrc32 { .. }
        | IoExpr::MemSha256 { .. }
        | IoExpr::MemCompress { .. }
        | IoExpr::MemDecompress { .. }
        | IoExpr::BytesNew { .. }
        | IoExpr::BytesPtr { .. }
        | IoExpr::BytesLen { .. }
        | IoExpr::BytesGet { .. }
        | IoExpr::MapNew
        | IoExpr::MapGetPtr { .. }
        | IoExpr::MapGetLen { .. }
        | IoExpr::MapGetI64 { .. }
        | IoExpr::MapHas { .. }
        | IoExpr::MapDel { .. }
        | IoExpr::MapLen { .. }
        | IoExpr::MapKeyPtr { .. }
        | IoExpr::MapKeyLen { .. }
        | IoExpr::MapValPtr { .. }
        | IoExpr::MapValLen { .. }
        | IoExpr::MapValI64 { .. }
        | IoExpr::IoWrite { .. }
        | IoExpr::IoRead { .. }
        | IoExpr::IoReadAll { .. }
        | IoExpr::IoClose { .. }
        | IoExpr::IoSetNonblock { .. }
        | IoExpr::IoPoll { .. }
        | IoExpr::TcpListen { .. }
        | IoExpr::TcpPort { .. }
        | IoExpr::TcpAccept { .. }
        | IoExpr::TcpConnect { .. }
        | IoExpr::FileRead { .. }
        | IoExpr::DirList { .. }
        | IoExpr::DirListTyped { .. }
        | IoExpr::PathStat { .. }
        | IoExpr::DirCreate { .. }
        | IoExpr::PathRemove { .. }
        | IoExpr::PathRename { .. }
        | IoExpr::EnvGet { .. }
        | IoExpr::ProcExec { .. }
        | IoExpr::ReCompile { .. }
        | IoExpr::ReMatch { .. }
        | IoExpr::ReFind { .. }
        | IoExpr::FileWrite { .. }
        | IoExpr::FileAppend { .. }
        | IoExpr::MapAddI64 { .. }
        | IoExpr::ClockNs
        | IoExpr::SleepUs { .. }
        | IoExpr::MemCmp { .. }
        | IoExpr::MemCmpCi { .. }
        | IoExpr::VecNew { .. }
        | IoExpr::VecGet { .. }
        | IoExpr::VecPop { .. }
        | IoExpr::VecLen { .. }
        | IoExpr::VecPtr { .. } => {}
        IoExpr::MemCountClass { lut, .. }
        | IoExpr::MemCountRuns { lut, .. }
        | IoExpr::MemFindClass { lut, .. } => {
            let Some(&(len, _)) = const_sigs.get(lut) else {
                return Err(format!("unknown const LUT `{lut}`"));
            };
            if len < 256 {
                return Err(format!(
                    "const LUT `{lut}` has {len} entries, but byte-class ops require >= 256 entries"
                ));
            }
        }
        IoExpr::Val(_)
        | IoExpr::Bin { .. }
        | IoExpr::Un { .. }
        | IoExpr::Sel { .. }
        | IoExpr::BufAlloc { .. }
        | IoExpr::BufGetU32 { .. }
        | IoExpr::BufGetI64 { .. }
        | IoExpr::BufGetU8 { .. }
        | IoExpr::PtrReadU8 { .. }
        | IoExpr::PtrReadU16 { .. }
        | IoExpr::PtrReadI32 { .. }
        | IoExpr::PtrReadU32 { .. }
        | IoExpr::PtrReadI64 { .. }
        | IoExpr::ArgCount
        | IoExpr::ArgLen { .. }
        | IoExpr::ArgPtr { .. }
        | IoExpr::HotswapPoll => {}
    }
    Ok(())
}

fn check_fn(
    f: &FnDef,
    fn_sigs: &HashMap<String, (&[Ty], &Ty)>,
    const_sigs: &HashMap<String, (usize, Interval)>,
) -> Result<CheckedFn, CheckError> {
    let mut slots: Vec<Ty> = f.params.clone();
    for (op_idx, op) in f.ops.iter().enumerate() {
        let slot = f.params.len() + op_idx;
        let ty = check_fn_op(op, &slots, fn_sigs, const_sigs).map_err(|msg| CheckError::FnError {
            func: f.name.clone(),
            slot,
            msg,
        })?;
        slots.push(ty);
    }

    let actual_ret = slots.last().ok_or_else(|| CheckError::FnError {
        func: f.name.clone(),
        slot: 0,
        msg: "function body is empty".into(),
    })?;
    if !ty_compatible(actual_ret, &f.ret) {
        return Err(CheckError::FnError {
            func: f.name.clone(),
            slot: slots.len() - 1,
            msg: format!(
                "return type mismatch: inferred `{actual_ret}`, declared `{}`",
                f.ret
            ),
        });
    }

    Ok(CheckedFn {
        content_hash: f.content_hash(),
        def: f.clone(),
        slot_types: slots,
    })
}

fn resolve_arg_ty(arg: Arg, slots: &[Ty]) -> Result<Ty, String> {
    match arg {
        Arg::Lit(v) => Ok(Ty::Int(Interval::exact(v))),
        Arg::Ref(r) => slots
            .get(r.0 as usize)
            .cloned()
            .ok_or_else(|| format!("undefined ref `{r}` (only @0..@{} exist here)", slots.len().saturating_sub(1))),
    }
}

fn broadcast_shape(a: &Ty, b: &Ty) -> Result<Ty, String> {
    match (a, b) {
        (Ty::Int(_), other) | (other, Ty::Int(_)) => Ok(other.clone()),
        (Ty::Arr1(d1, _), Ty::Arr1(d2, _)) if dims_compat(d1, d2) => {
            Ok(Ty::Arr1(merge_dim(d1, d2), Interval::FULL))
        }
        (Ty::Arr2(h1, w1, _), Ty::Arr2(h2, w2, _)) if dims_compat(h1, h2) && dims_compat(w1, w2) => {
            Ok(Ty::Arr2(merge_dim(h1, h2), merge_dim(w1, w2), Interval::FULL))
        }
        _ => Err(format!("incompatible shapes `{a}` and `{b}`")),
    }
}

fn dims_compat(a: &Dim, b: &Dim) -> bool {
    a == b || matches!(a, Dim::Dyn) || matches!(b, Dim::Dyn)
}

fn merge_dim(a: &Dim, b: &Dim) -> Dim {
    match (a, b) {
        (Dim::Dyn, other) | (other, Dim::Dyn) => other.clone(),
        (d, _) => d.clone(),
    }
}

fn ty_compatible(actual: &Ty, declared: &Ty) -> bool {
    match (actual, declared) {
        (Ty::Int(_), Ty::Int(_)) => true,
        (Ty::Arr1(d1, _), Ty::Arr1(d2, _)) => dims_compat(d1, d2),
        (Ty::Arr2(h1, w1, _), Ty::Arr2(h2, w2, _)) => dims_compat(h1, h2) && dims_compat(w1, w2),
        _ => false,
    }
}

fn eval_bin_interval(op: BinOp, a: Interval, b: Interval) -> Result<Interval, String> {
    Ok(match op {
        BinOp::Add => a + b,
        BinOp::Sub => a - b,
        BinOp::Mul => a * b,
        BinOp::Div => a.checked_div(b).ok_or_else(|| {
            format!("division by interval `{b}` which may contain 0 (use `divz` or narrow divisor)")
        })?,
        BinOp::Divz => a.divz(b),
        BinOp::Rem => a.checked_rem(b).ok_or_else(|| {
            format!("remainder by interval `{b}` which may contain 0")
        })?,
        BinOp::Mod => a.modulo(b).ok_or_else(|| {
            format!("modulo requires strictly positive divisor, got `{b}`")
        })?,
        BinOp::Min => a.min(b),
        BinOp::Max => a.max(b),
        BinOp::Eq
        | BinOp::Ne
        | BinOp::Lt
        | BinOp::Le
        | BinOp::Gt
        | BinOp::Ge
        | BinOp::Ult
        | BinOp::Ule
        | BinOp::Ugt
        | BinOp::Uge => Interval::BOOL,
        BinOp::And => a.bit_and(b),
        BinOp::Or => a.bit_or(b),
        BinOp::Xor => a.bit_xor(b),
        BinOp::Shl | BinOp::Shr | BinOp::Ushr => {
            if b.lo() < 0 || b.hi() > 63 {
                return Err(format!("shift amount `{b}` outside 0..63"));
            }
            Interval::FULL
        }
    })
}

fn check_fn_op(
    op: &Op,
    slots: &[Ty],
    fn_sigs: &HashMap<String, (&[Ty], &Ty)>,
    const_sigs: &HashMap<String, (usize, Interval)>,
) -> Result<Ty, String> {
    match op {
        Op::Id(a) => resolve_arg_ty(*a, slots),
        Op::Bin { op, a, b } => {
            let ta = resolve_arg_ty(*a, slots)?;
            let tb = resolve_arg_ty(*b, slots)?;
            let shape = broadcast_shape(&ta, &tb)?;
            let iv = eval_bin_interval(*op, ta.interval(), tb.interval())?;
            Ok(shape.with_interval(iv))
        }
        Op::Un { op, a } => {
            let ta = resolve_arg_ty(*a, slots)?;
            let iv = match op {
                UnOp::Neg => -ta.interval(),
                UnOp::Abs => ta.interval().abs(),
                UnOp::Not => ta.interval().logical_not(),
            };
            Ok(ta.with_interval(iv))
        }
        Op::Sel { cond, t, f } => {
            let tc = resolve_arg_ty(*cond, slots)?;
            let tt = resolve_arg_ty(*t, slots)?;
            let tf = resolve_arg_ty(*f, slots)?;
            let s1 = broadcast_shape(&tc, &tt)?;
            let s2 = broadcast_shape(&s1, &tf)?;
            Ok(s2.with_interval(tt.interval().union(tf.interval())))
        }
        Op::Iota(n) => {
            let tn = resolve_arg_ty(*n, slots)?;
            expect_scalar(&tn, "iota len")?;
            let dim = match n {
                Arg::Lit(v) if *v >= 0 => Dim::Const(*v as usize),
                _ => Dim::Dyn,
            };
            Ok(Ty::Arr1(dim, Interval::new(0, i64::MAX).unwrap()))
        }
        Op::Fill { len, val } => {
            let tl = resolve_arg_ty(*len, slots)?;
            let tv = resolve_arg_ty(*val, slots)?;
            expect_scalar(&tl, "fill len")?;
            expect_scalar(&tv, "fill val")?;
            let dim = match len {
                Arg::Lit(v) if *v >= 0 => Dim::Const(*v as usize),
                _ => Dim::Dyn,
            };
            Ok(Ty::Arr1(dim, tv.interval()))
        }
        Op::Len(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            if ta.rank() != 1 {
                return Err(format!("`len` expects 1D array, got `{ta}`"));
            }
            Ok(Ty::Int(Interval::new(0, i64::MAX).unwrap()))
        }
        Op::Rows(a) | Op::Cols(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            if ta.rank() != 2 {
                return Err(format!("`rows`/`cols` expects 2D array, got `{ta}`"));
            }
            Ok(Ty::Int(Interval::new(0, i64::MAX).unwrap()))
        }
        Op::At { arr, idx, default } => {
            let ta = resolve_arg_ty(*arr, slots)?;
            let ti = resolve_arg_ty(*idx, slots)?;
            let td = resolve_arg_ty(*default, slots)?;
            if ta.rank() != 1 {
                return Err(format!("`at` expects 1D array, got `{ta}`"));
            }
            expect_scalar(&ti, "at idx")?;
            expect_scalar(&td, "at default")?;
            Ok(Ty::Int(ta.interval().union(td.interval())))
        }
        Op::At2 {
            arr,
            r,
            c,
            default,
        } => {
            let ta = resolve_arg_ty(*arr, slots)?;
            let tr = resolve_arg_ty(*r, slots)?;
            let tc = resolve_arg_ty(*c, slots)?;
            let td = resolve_arg_ty(*default, slots)?;
            if ta.rank() != 2 {
                return Err(format!("`at2` expects 2D array, got `{ta}`"));
            }
            expect_scalar(&tr, "at2 r")?;
            expect_scalar(&tc, "at2 c")?;
            expect_scalar(&td, "at2 default")?;
            Ok(Ty::Int(ta.interval().union(td.interval())))
        }
        Op::Slice { arr, start, len } => {
            let ta = resolve_arg_ty(*arr, slots)?;
            let ts = resolve_arg_ty(*start, slots)?;
            let tl = resolve_arg_ty(*len, slots)?;
            if ta.rank() != 1 {
                return Err(format!("`slice` expects 1D array, got `{ta}`"));
            }
            expect_scalar(&ts, "slice start")?;
            expect_scalar(&tl, "slice len")?;
            Ok(Ty::Arr1(Dim::Dyn, ta.interval()))
        }
        Op::Shift1 { arr, fill, .. } => {
            let ta = resolve_arg_ty(*arr, slots)?;
            let tf = resolve_arg_ty(*fill, slots)?;
            expect_scalar(&tf, "shift1 fill")?;
            match ta {
                Ty::Arr1(d, iv) => Ok(Ty::Arr1(d, iv.union(tf.interval()))),
                _ => Err(format!("`shift1` expects 1D array, got `{ta}`")),
            }
        }
        Op::Shift2 { arr, fill, .. } => {
            let ta = resolve_arg_ty(*arr, slots)?;
            let tf = resolve_arg_ty(*fill, slots)?;
            expect_scalar(&tf, "shift2 fill")?;
            match ta {
                Ty::Arr2(h, w, iv) => Ok(Ty::Arr2(h, w, iv.union(tf.interval()))),
                _ => Err(format!("`shift2` expects 2D array, got `{ta}`")),
            }
        }
        Op::WinSum1 { width, arr } => {
            if *width == 0 {
                return Err("win_sum1 width must be >= 1".into());
            }
            let ta = resolve_arg_ty(*arr, slots)?;
            match ta {
                Ty::Arr1(d, iv) => Ok(Ty::Arr1(d, iv.scale_count(*width as i64))),
                _ => Err(format!("`win_sum1` expects 1D array, got `{ta}`")),
            }
        }
        Op::WinSum2 { kh, kw, arr } => {
            if *kh == 0 || *kw == 0 {
                return Err("win_sum2 kernel dims must be >= 1".into());
            }
            let ta = resolve_arg_ty(*arr, slots)?;
            match ta {
                Ty::Arr2(h, w, iv) => {
                    let count = (*kh as i64).saturating_mul(*kw as i64);
                    Ok(Ty::Arr2(h, w, iv.scale_count(count)))
                }
                _ => Err(format!("`win_sum2` expects 2D array, got `{ta}`")),
            }
        }
        Op::Rev(a) | Op::Sort(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            if ta.rank() != 1 {
                return Err(format!("`rev`/`sort` expects 1D array, got `{ta}`"));
            }
            Ok(ta)
        }
        Op::Keep { mask, arr } => {
            let tm = resolve_arg_ty(*mask, slots)?;
            let ta = resolve_arg_ty(*arr, slots)?;
            match (&tm, &ta) {
                (Ty::Arr1(d1, _), Ty::Arr1(d2, iv)) if dims_compat(d1, d2) => {
                    Ok(Ty::Arr1(Dim::Dyn, *iv))
                }
                _ => Err(format!("`keep` expects matching 1D arrays, got `{tm}`, `{ta}`")),
            }
        }
        Op::Where(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            if ta.rank() != 1 {
                return Err(format!("`where` expects 1D array, got `{ta}`"));
            }
            Ok(Ty::Arr1(Dim::Dyn, Interval::new(0, i64::MAX).unwrap()))
        }
        Op::Hist { arr, bins } => {
            let ta = resolve_arg_ty(*arr, slots)?;
            let tb = resolve_arg_ty(*bins, slots)?;
            if ta.rank() != 1 {
                return Err(format!("`hist` expects 1D array, got `{ta}`"));
            }
            expect_scalar(&tb, "hist bins")?;
            let dim = match bins {
                Arg::Lit(v) if *v >= 0 => Dim::Const(*v as usize),
                _ => Dim::Dyn,
            };
            Ok(Ty::Arr1(dim, Interval::new(0, i64::MAX).unwrap()))
        }
        Op::Sum(a) | Op::Prod(a) | Op::Amin(a) | Op::Amax(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            if ta.rank() == 0 {
                return Err(format!("reduction expects array, got scalar `{ta}`"));
            }
            Ok(Ty::Int(Interval::FULL))
        }
        Op::SumRows(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            match ta {
                Ty::Arr2(h, _, _) => Ok(Ty::Arr1(h, Interval::FULL)),
                _ => Err(format!("`sum_rows` expects 2D array, got `{ta}`")),
            }
        }
        Op::SumCols(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            match ta {
                Ty::Arr2(_, w, _) => Ok(Ty::Arr1(w, Interval::FULL)),
                _ => Err(format!("`sum_cols` expects 2D array, got `{ta}`")),
            }
        }
        Op::ScanAdd(a) | Op::ScanMax(a) | Op::ScanMin(a) => {
            let ta = resolve_arg_ty(*a, slots)?;
            match ta {
                Ty::Arr1(d, _) => Ok(Ty::Arr1(d, Interval::FULL)),
                _ => Err(format!("scan expects 1D array, got `{ta}`")),
            }
        }
        Op::Dot { a, b } => {
            let ta = resolve_arg_ty(*a, slots)?;
            let tb = resolve_arg_ty(*b, slots)?;
            match (&ta, &tb) {
                (Ty::Arr1(d1, _), Ty::Arr1(d2, _)) if dims_compat(d1, d2) => {
                    Ok(Ty::Int(Interval::FULL))
                }
                _ => Err(format!("`dot` expects matching 1D arrays, got `{ta}`, `{tb}`")),
            }
        }
        Op::Matmul { a, b } => {
            let ta = resolve_arg_ty(*a, slots)?;
            let tb = resolve_arg_ty(*b, slots)?;
            match (&ta, &tb) {
                (Ty::Arr2(m, k1, _), Ty::Arr2(k2, n, _)) if dims_compat(k1, k2) => {
                    Ok(Ty::Arr2(m.clone(), n.clone(), Interval::FULL))
                }
                _ => Err(format!("`matmul` expects [M,K] and [K,N], got `{ta}`, `{tb}`")),
            }
        }
        Op::Map { func, arr } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != 1 || params[0].rank() != 0 || ret.rank() != 0 {
                return Err(format!("`map` requires scalar fn (int)->int, `{func}` has {} args", params.len()));
            }
            let ta = resolve_arg_ty(*arr, slots)?;
            if ta.rank() == 0 {
                return Err(format!("`map` expects array, got `{ta}`"));
            }
            Ok(ta.with_interval(ret.interval()))
        }
        Op::Zip { func, a, b } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != 2 || params[0].rank() != 0 || params[1].rank() != 0 || ret.rank() != 0
            {
                return Err("`zip` requires scalar fn (int, int)->int".into());
            }
            let ta = resolve_arg_ty(*a, slots)?;
            let tb = resolve_arg_ty(*b, slots)?;
            let shape = broadcast_shape(&ta, &tb)?;
            if shape.rank() == 0 {
                return Err("`zip` expects at least one array".into());
            }
            Ok(shape.with_interval(ret.interval()))
        }
        Op::Fold { func, init, arr } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != 2 || params[0].rank() != 0 || params[1].rank() != 0 || ret.rank() != 0
            {
                return Err("`fold` requires scalar fn (acc, elem)->acc".into());
            }
            let ti = resolve_arg_ty(*init, slots)?;
            let ta = resolve_arg_ty(*arr, slots)?;
            expect_scalar(&ti, "fold init")?;
            if ta.rank() != 1 {
                return Err(format!("`fold` expects 1D array, got `{ta}`"));
            }
            Ok((*ret).clone())
        }
        Op::Scan { func, init, arr } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != 2 || params[0].rank() != 0 || params[1].rank() != 0 || ret.rank() != 0
            {
                return Err("`scan` requires scalar fn (acc, elem)->acc".into());
            }
            let ti = resolve_arg_ty(*init, slots)?;
            let ta = resolve_arg_ty(*arr, slots)?;
            expect_scalar(&ti, "scan init")?;
            match ta {
                Ty::Arr1(d, _) => Ok(Ty::Arr1(d, ret.interval())),
                _ => Err(format!("`scan` expects 1D array, got `{ta}`")),
            }
        }
        Op::Gen { func, len } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != 1 || params[0].rank() != 0 || ret.rank() != 0 {
                return Err("`gen` requires scalar fn (idx)->val".into());
            }
            let tl = resolve_arg_ty(*len, slots)?;
            expect_scalar(&tl, "gen len")?;
            let dim = match len {
                Arg::Lit(v) if *v >= 0 => Dim::Const(*v as usize),
                _ => Dim::Dyn,
            };
            Ok(Ty::Arr1(dim, ret.interval()))
        }
        Op::Gen2 { func, rows, cols } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != 2 || params[0].rank() != 0 || params[1].rank() != 0 || ret.rank() != 0
            {
                return Err("`gen2` requires scalar fn (r, c)->val".into());
            }
            expect_scalar(&resolve_arg_ty(*rows, slots)?, "gen2 rows")?;
            expect_scalar(&resolve_arg_ty(*cols, slots)?, "gen2 cols")?;
            let dr = match rows {
                Arg::Lit(v) if *v >= 0 => Dim::Const(*v as usize),
                _ => Dim::Dyn,
            };
            let dc = match cols {
                Arg::Lit(v) if *v >= 0 => Dim::Const(*v as usize),
                _ => Dim::Dyn,
            };
            Ok(Ty::Arr2(dr, dc, ret.interval()))
        }
        Op::Fix {
            max_steps,
            func,
            init,
        } => {
            if *max_steps == 0 {
                return Err("`fix` max_steps must be >= 1".into());
            }
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != 1 || params[0].rank() != 0 || ret.rank() != 0 {
                return Err("`fix` requires scalar fn (state)->state".into());
            }
            expect_scalar(&resolve_arg_ty(*init, slots)?, "fix init")?;
            Ok((*ret).clone())
        }
        Op::Call { func, args } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != args.len() {
                return Err(format!(
                    "call `{func}` expects {} args, got {}",
                    params.len(),
                    args.len()
                ));
            }
            for (i, (arg, param_ty)) in args.iter().zip(params.iter()).enumerate() {
                let actual = resolve_arg_ty(*arg, slots)?;
                if !ty_compatible(&actual, param_ty) {
                    return Err(format!(
                        "call `{func}` arg {i}: expected `{param_ty}`, got `{actual}`"
                    ));
                }
            }
            Ok((*ret).clone())
        }
        Op::ConstGet { name, idx } => {
            let (_, iv) = const_sigs
                .get(name)
                .ok_or_else(|| format!("unknown const `{name}`"))?;
            expect_scalar(&resolve_arg_ty(*idx, slots)?, "const_get idx")?;
            Ok(Ty::Int(*iv))
        }
        Op::ConstLen { name } => {
            let (len, _) = const_sigs
                .get(name)
                .ok_or_else(|| format!("unknown const `{name}`"))?;
            Ok(Ty::Int(Interval::exact(*len as i64)))
        }
    }
}

fn expect_scalar(ty: &Ty, what: &str) -> Result<(), String> {
    if ty.rank() != 0 {
        Err(format!("{what} expects scalar int, got `{ty}`"))
    } else {
        Ok(())
    }
}

fn check_tx(
    tx: &TxDef,
    state: &StateSchema,
    fn_sigs: &HashMap<String, (&[Ty], &Ty)>,
    const_sigs: &HashMap<String, (usize, Interval)>,
) -> Result<CheckedTx, CheckError> {
    let mut seen_params: HashSet<&str> = HashSet::with_capacity(tx.params.len());
    for (idx, p) in tx.params.iter().enumerate() {
        if !seen_params.insert(p.name.as_str()) {
            return Err(CheckError::TxError {
                tx: tx.name.clone(),
                slot: idx,
                msg: format!("duplicate parameter `{}`", p.name),
            });
        }
    }
    let mut slots: Vec<Interval> = tx.params.iter().map(|p| p.range).collect();
    for (idx, op) in tx.ops.iter().enumerate() {
        let slot = tx.params.len() + idx;
        let iv = check_tx_op(op, &slots, state, fn_sigs, const_sigs).map_err(|msg| {
            CheckError::TxError {
                tx: tx.name.clone(),
                slot,
                msg,
            }
        })?;
        slots.push(iv);
    }
    Ok(CheckedTx {
        def: tx.clone(),
        slot_intervals: slots,
    })
}

fn resolve_tx_arg(arg: Arg, slots: &[Interval]) -> Result<Interval, String> {
    match arg {
        Arg::Lit(v) => Ok(Interval::exact(v)),
        Arg::Ref(r) => slots
            .get(r.0 as usize)
            .copied()
            .ok_or_else(|| format!("undefined ref `{r}`")),
    }
}

fn check_tx_op(
    op: &TxOp,
    slots: &[Interval],
    state: &StateSchema,
    fn_sigs: &HashMap<String, (&[Ty], &Ty)>,
    const_sigs: &HashMap<String, (usize, Interval)>,
) -> Result<Interval, String> {
    match op {
        TxOp::Id(a) => resolve_tx_arg(*a, slots),
        TxOp::Bin { op, a, b } => {
            let ia = resolve_tx_arg(*a, slots)?;
            let ib = resolve_tx_arg(*b, slots)?;
            eval_bin_interval(*op, ia, ib)
        }
        TxOp::Un { op, a } => {
            let ia = resolve_tx_arg(*a, slots)?;
            Ok(match op {
                UnOp::Neg => -ia,
                UnOp::Abs => ia.abs(),
                UnOp::Not => ia.logical_not(),
            })
        }
        TxOp::Sel { cond, t, f } => {
            let _ = resolve_tx_arg(*cond, slots)?;
            let it = resolve_tx_arg(*t, slots)?;
            let if_ = resolve_tx_arg(*f, slots)?;
            Ok(it.union(if_))
        }
        TxOp::RegGet { reg } => {
            let r = state
                .regs
                .iter()
                .find(|r| r.name == *reg)
                .ok_or_else(|| format!("unknown reg `{reg}`"))?;
            Ok(r.range)
        }
        TxOp::RegSet { reg, val } => {
            let _r = state
                .regs
                .iter()
                .find(|r| r.name == *reg)
                .ok_or_else(|| format!("unknown reg `{reg}`"))?;
            let _ = resolve_tx_arg(*val, slots)?;
            Ok(Interval::BOOL)
        }
        TxOp::TblHas { table, id } => {
            let _ = find_table(state, table)?;
            let _ = resolve_tx_arg(*id, slots)?;
            Ok(Interval::BOOL)
        }
        TxOp::TblGet { table, id, col, .. } => {
            let t = find_table(state, table)?;
            if *col >= t.cols {
                return Err(format!(
                    "table `{table}` has {} col(s), col {col} out of bounds",
                    t.cols
                ));
            }
            let _ = resolve_tx_arg(*id, slots)?;
            Ok(Interval::FULL)
        }
        TxOp::TblPut { table, id, cols } => {
            let t = find_table(state, table)?;
            if cols.len() != t.cols {
                return Err(format!(
                    "table `{table}` expects {} col(s), got {}",
                    t.cols,
                    cols.len()
                ));
            }
            let _ = resolve_tx_arg(*id, slots)?;
            for c in cols {
                let _ = resolve_tx_arg(*c, slots)?;
            }
            Ok(Interval::BOOL)
        }
        TxOp::TblDel { table, id } => {
            let _ = find_table(state, table)?;
            let _ = resolve_tx_arg(*id, slots)?;
            Ok(Interval::BOOL)
        }
        TxOp::TblCount { table } => {
            let t = find_table(state, table)?;
            Ok(Interval::new(0, t.cap as i64).unwrap())
        }
        TxOp::RelHas { rel, vals } | TxOp::RelAdd { rel, vals } | TxOp::RelDel { rel, vals } => {
            let r = find_rel(state, rel)?;
            if vals.len() != r.arity {
                return Err(format!(
                    "rel `{rel}` has arity {}, got {}",
                    r.arity,
                    vals.len()
                ));
            }
            for v in vals {
                let _ = resolve_tx_arg(*v, slots)?;
            }
            Ok(Interval::BOOL)
        }
        TxOp::RelDelWhere { rel, col, val } => {
            let r = find_rel(state, rel)?;
            if *col >= r.arity {
                return Err(format!(
                    "rel `{rel}` has arity {}, col {col} out of bounds",
                    r.arity
                ));
            }
            let _ = resolve_tx_arg(*val, slots)?;
            Ok(Interval::new(0, r.cap as i64).unwrap())
        }
        TxOp::RelCount { rel } => {
            let r = find_rel(state, rel)?;
            Ok(Interval::new(0, r.cap as i64).unwrap())
        }
        TxOp::QLen { queue } => {
            let q = find_queue(state, queue)?;
            Ok(Interval::new(0, q.cap as i64).unwrap())
        }
        TxOp::QFull { queue } => {
            let _ = find_queue(state, queue)?;
            Ok(Interval::BOOL)
        }
        TxOp::QPush { queue, val } => {
            let _ = find_queue(state, queue)?;
            let _ = resolve_tx_arg(*val, slots)?;
            Ok(Interval::BOOL)
        }
        TxOp::QPeek { queue } | TxOp::QPop { queue } => {
            let _ = find_queue(state, queue)?;
            Ok(Interval::FULL)
        }
        TxOp::Guard(cond) => {
            let _ = resolve_tx_arg(*cond, slots)?;
            Ok(Interval::BOOL)
        }
        TxOp::Emit { val, .. } => {
            let _ = resolve_tx_arg(*val, slots)?;
            Ok(Interval::BOOL)
        }
        TxOp::CallFn { func, args } => {
            let (params, ret) = fn_sigs
                .get(func)
                .ok_or_else(|| format!("unknown fn `{func}`"))?;
            if params.len() != args.len() {
                return Err(format!(
                    "call `{func}` expects {} arg(s), got {}",
                    params.len(),
                    args.len()
                ));
            }
            if ret.rank() != 0 {
                return Err(format!("tx call `{func}` must return scalar"));
            }
            for (p, a) in params.iter().zip(args.iter()) {
                if p.rank() != 0 {
                    return Err(format!("tx call `{func}` only supports scalar params"));
                }
                let _ = resolve_tx_arg(*a, slots)?;
            }
            Ok(ret.interval())
        }
        TxOp::ConstGet { name, idx } => {
            let (_, iv) = const_sigs
                .get(name)
                .ok_or_else(|| format!("unknown const `{name}`"))?;
            let _ = resolve_tx_arg(*idx, slots)?;
            Ok(*iv)
        }
        TxOp::ConstLen { name } => {
            let (len, _) = const_sigs
                .get(name)
                .ok_or_else(|| format!("unknown const `{name}`"))?;
            Ok(Interval::exact(*len as i64))
        }
    }
}

fn check_inv(
    name: &str,
    kind: &InvKind,
    state: &StateSchema,
    fn_sigs: &HashMap<String, (&[Ty], &Ty)>,
    const_sigs: &HashMap<String, (usize, Interval)>,
) -> Result<(), CheckError> {
    let err = |msg: String| CheckError::InvError {
        inv: name.to_string(),
        msg,
    };
    match kind {
        InvKind::NoDangling { rel, col, table } => {
            let r = find_rel(state, rel).map_err(err)?;
            if *col >= r.arity {
                return Err(err(format!("rel `{rel}` col {col} out of bounds")));
            }
            let _ = find_table(state, table).map_err(err)?;
        }
        InvKind::ColImpliesNoRel {
            table,
            col,
            rel,
            rel_col,
            ..
        } => {
            let t = find_table(state, table).map_err(err)?;
            if *col >= t.cols {
                return Err(err(format!("table `{table}` col {col} out of bounds")));
            }
            let r = find_rel(state, rel).map_err(err)?;
            if *rel_col >= r.arity {
                return Err(err(format!("rel `{rel}` col {rel_col} out of bounds")));
            }
        }
        InvKind::CountEq { target, reg } => {
            check_target(target, state).map_err(err)?;
            find_reg(state, reg).map_err(err)?;
        }
        InvKind::RegBound { reg, rhs, .. } => {
            find_reg(state, reg).map_err(err)?;
            if let RegRhs::Reg(r2) = rhs {
                find_reg(state, r2).map_err(err)?;
            }
        }
        InvKind::CountBound { target, .. } => {
            check_target(target, state).map_err(err)?;
        }
        InvKind::Expr { ops } => {
            let mut slots: Vec<Interval> = Vec::with_capacity(ops.len());
            for op in ops {
                match op {
                    TxOp::RegSet { .. }
                    | TxOp::TblPut { .. }
                    | TxOp::TblDel { .. }
                    | TxOp::RelAdd { .. }
                    | TxOp::RelDel { .. }
                    | TxOp::RelDelWhere { .. }
                    | TxOp::QPush { .. }
                    | TxOp::QPop { .. }
                    | TxOp::Guard(_)
                    | TxOp::Emit { .. } => {
                        return Err(err("`inv expr` must be strictly read-only (no state mutations)".into()));
                    }
                    _ => {}
                }
                let iv = check_tx_op(op, &slots, state, fn_sigs, const_sigs).map_err(err)?;
                slots.push(iv);
            }
        }
    }
    Ok(())
}

fn check_target(t: &CountTarget, state: &StateSchema) -> Result<(), String> {
    match t {
        CountTarget::Table(n) => find_table(state, n).map(|_| ()),
        CountTarget::Rel(n) => find_rel(state, n).map(|_| ()),
        CountTarget::Queue(n) => find_queue(state, n).map(|_| ()),
    }
}

fn find_reg<'a>(state: &'a StateSchema, name: &str) -> Result<&'a ultra_ir::RegDef, String> {
    state
        .regs
        .iter()
        .find(|r| r.name == name)
        .ok_or_else(|| format!("unknown reg `{name}`"))
}

fn find_table<'a>(state: &'a StateSchema, name: &str) -> Result<&'a ultra_ir::TableDef, String> {
    state
        .tables
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("unknown table `{name}`"))
}

fn find_rel<'a>(state: &'a StateSchema, name: &str) -> Result<&'a ultra_ir::RelDef, String> {
    state
        .rels
        .iter()
        .find(|r| r.name == name)
        .ok_or_else(|| format!("unknown rel `{name}`"))
}

fn find_queue<'a>(state: &'a StateSchema, name: &str) -> Result<&'a ultra_ir::QueueDef, String> {
    state
        .queues
        .iter()
        .find(|q| q.name == name)
        .ok_or_else(|| format!("unknown queue `{name}`"))
}

#[cfg(test)]
mod v038_tests {
    use super::*;
    use ultra_ir::parse_module;

    #[test]
    fn rejects_undefined_io_fn_tx_ext_calls() {
        let undef_io = r#"
io main ()
  x = io_call missing_io 1 2
  return x
"#;
        let err = check_module(parse_module(undef_io).unwrap()).unwrap_err();
        assert!(err.to_string().contains("unknown io `missing_io`"), "{err}");

        let undef_fn = r#"
io main ()
  x = call missing_fn 1
  return x
"#;
        let err = check_module(parse_module(undef_fn).unwrap()).unwrap_err();
        assert!(err.to_string().contains("unknown fn `missing_fn`"), "{err}");

        let undef_tx = r#"
state S
reg x 0..10 0
io main ()
  r = step MISSING_TX 1
  return r
"#;
        let err = check_module(parse_module(undef_tx).unwrap()).unwrap_err();
        assert!(err.to_string().contains("unknown tx `MISSING_TX`"), "{err}");

        let undef_ext = r#"
io main ()
  x = missing_ext 1 2
  return x
"#;
        let err = check_module(parse_module(undef_ext).unwrap()).unwrap_err();
        assert!(err.to_string().contains("unknown extern `missing_ext`"), "{err}");
    }

    #[test]
    fn rejects_arity_mismatches_for_io_fn_tx_ext_calls() {
        let bad_io = r#"
io add2 (a, b)
  return a + b

io main ()
  x = add2 1
  return x
"#;
        let err = check_module(parse_module(bad_io).unwrap()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("expects 2 arg(s), got 1"), "{msg}");

        let bad_fn = r#"
fn add2 (a:i64, b:i64) -> i64
  add a b

io main ()
  x = call add2 1 2 3
  return x
"#;
        let err = check_module(parse_module(bad_fn).unwrap()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("expects 2 arg(s), got 3"), "{msg}");

        let bad_tx = r#"
state S
reg x 0..10 0

tx SET (v:0..10)
  reg_set x v

io main ()
  r = step SET 1 2
  return r
"#;
        let err = check_module(parse_module(bad_tx).unwrap()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("expects 1 arg(s), got 2"), "{msg}");

        let bad_ext = r#"
extern "libc"
ext my_c_fn = c_impl (i64, i64) -> i64

io main ()
  x = my_c_fn 42
  return x
"#;
        let err = check_module(parse_module(bad_ext).unwrap()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("expects 2 arg(s), got 1"), "{msg}");
    }

    #[test]
    fn rejects_duplicate_params_in_io_and_tx() {
        let dup_io = r#"
io foo (x, x)
  return x
"#;
        let err = check_module(parse_module(dup_io).unwrap()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("duplicate parameter `x`"), "{msg}");

        let dup_tx = r#"
state S
reg r 0..10 0

tx BAD (a:0..5, a:0..5)
  reg_set r a
"#;
        let err = check_module(parse_module(dup_tx).unwrap()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("duplicate parameter `a`"), "{msg}");
    }

    #[test]
    fn accepts_valid_calls_and_unique_params() {
        let ok = r#"
state S
reg r 0..10 0

extern "libc"
ext ext_add = c_add (i64, i64) -> i64

fn pure_add (a:i64, b:i64) -> i64
  add a b

tx SET (v:0..10)
  reg_set r v

io helper (x, y)
  return x + y

io main ()
  a = helper 1 2
  b = call pure_add a 3
  c = step SET 4
  d = ext_add b c
  return d
"#;
        check_module(parse_module(ok).unwrap()).unwrap();
    }

    #[test]
    fn v049_typecheck_catches_broken_test_blocks() {
        // 1. Valid test block calling fn, tx, and io passes typecheck.
        let valid = r#"
state S
reg n 0..100 0

fn add1 (x:i64) -> i64
  add x 1
end

tx INC (d:1..5)
  cur = reg_get n
  nxt = min (add cur d) 100
  reg_set n nxt
end

io helper (x)
  return x * 2
end

test all_good
  step INC 3
  assert_eq (reg_get n) 3
  assert_eq (add1 4) 5
  assert_eq (helper 6) 12
  assert_ne (reg_get n) 0
  assert (1 == 1)
end
"#;
        check_module(parse_module(valid).unwrap()).unwrap();

        // 2. Undefined function call inside `test` is rejected.
        let bad_undef = r#"
test broken_undef
  x = nope 1 2
  assert_eq x 3
end
"#;
        let err = check_module(parse_module(bad_undef).unwrap()).unwrap_err();
        assert!(err.to_string().contains("nope"), "{err}");

        // 3. Wrong arity inside `test` is rejected.
        let bad_arity = r#"
fn add2 (a:i64, b:i64) -> i64
  add a b
end

test broken_arity
  assert_eq (add2 1) 1
end
"#;
        let err = check_module(parse_module(bad_arity).unwrap()).unwrap_err();
        assert!(err.to_string().contains("expects 2 arg(s), got 1"), "{err}");

        // 4. Bad `tx` call inside `test` is rejected.
        let bad_tx = r#"
state S
reg n 0..10 0

test broken_tx
  step NO_SUCH_TX 1
end
"#;
        let err = check_module(parse_module(bad_tx).unwrap()).unwrap_err();
        assert!(err.to_string().contains("NO_SUCH_TX"), "{err}");

        // 5. Calling a `test` name as an `io` function is rejected cleanly (via `io_call`, bare 0-arg, or args).
        for call_stmt in ["io_call my_test", "my_test", "my_test 1"] {
            let src = format!(
                "test my_test\n  assert 1\nend\n\nio main ()\n  {call_stmt}\nend\n"
            );
            let err = check_module(parse_module(&src).unwrap()).unwrap_err();
            assert!(
                err.to_string().contains("cannot call `test` `my_test`"),
                "for `{call_stmt}` got: {err}"
            );
        }
    }

    #[test]
    fn rfd0018_thread_spawn_static_validation() {
        // Valid: `io` taking exactly 1 `i64` parameter.
        let ok = r#"
io worker (arg:i64)
  return arg + 1

io main ()
  t = thread_spawn worker 41
  r = thread_join t
  n = cpu_count
  return r + n
"#;
        check_module(parse_module(ok).unwrap()).unwrap();

        // Reject unknown target.
        let bad_undef = r#"
io main ()
  t = thread_spawn missing_worker 0
  return t
"#;
        let err = check_module(parse_module(bad_undef).unwrap()).unwrap_err();
        assert!(err.to_string().contains("unknown io `missing_worker`"), "{err}");

        // Reject wrong arity (0 params).
        let bad_arity0 = r#"
io worker0 ()
  return 0

io main ()
  return thread_spawn worker0 0
"#;
        let err = check_module(parse_module(bad_arity0).unwrap()).unwrap_err();
        assert!(err.to_string().contains("must take exactly 1 `i64` argument"), "{err}");

        // Reject wrong arity (2 params).
        let bad_arity2 = r#"
io worker2 (a:i64, b:i64)
  return a + b

io main ()
  return thread_spawn worker2 0
"#;
        let err = check_module(parse_module(bad_arity2).unwrap()).unwrap_err();
        assert!(err.to_string().contains("must take exactly 1 `i64` argument"), "{err}");

        // Reject pure `fn` target.
        let bad_fn = r#"
fn pure_fn (x:i64) -> i64
  add x 1
end

io main ()
  return thread_spawn pure_fn 0
"#;
        let err = check_module(parse_module(bad_fn).unwrap()).unwrap_err();
        assert!(err.to_string().contains("is a pure `fn`"), "{err}");

        // Reject `test` target.
        let bad_test = r#"
test my_t
  assert 1
end

io main ()
  return thread_spawn my_t 0
"#;
        let err = check_module(parse_module(bad_test).unwrap()).unwrap_err();
        assert!(err.to_string().contains("cannot pass `test`"), "{err}");
    }
}
