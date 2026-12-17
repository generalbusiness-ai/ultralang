//! Live, atomic hot-swappable runtime for ultralang programs with direct C FFI (`io`).
//!
//! Keeps bounded live state (`StateSnapshot`) strictly separated from immutable,
//! content-addressed compiled code (`UltraJit`). Agents can hot-swap pure kernels,
//! transitions, additive schemas, and `io` frame routines atomically while running.

pub mod ffi;

use ffi::FfiRegistry;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::CString;
use std::path::Path;
use std::time::{Instant, SystemTime};
use thiserror::Error;
use ultra_check::{
    CheckError, CheckedModule, ModelCheckConfig, ModelCheckFailure, ModelCheckProof, StateSnapshot,
    StepOutcome, check_all_invs, check_module, exec_tx_on_snapshot, model_check,
};
use ultra_ir::{
    BinaryError, ContentHash, IoArg, IoExpr, IoStmt, ParseError, StateSchema, load_module_bytes,
    parse_module,
};
use ultra_jit::{CompileStats, EvalError, UltraJit, Value, runtime_ops};

#[derive(Debug, Error)]
pub enum RtError {
    #[error("parse error: {0}")]
    Parse(#[from] ParseError),
    #[error("binary load error: {0}")]
    Binary(#[from] BinaryError),
    #[error("check error: {0}")]
    Check(#[from] CheckError),
    #[error("model check failed on `{}`: {} (trace: {:?})", .0.invariant, .0.reason, .0.trace)]
    ModelCheck(ModelCheckFailure),
    #[error("live state violates new invariant `{invariant}`: {reason}")]
    LiveInvariantViolation { invariant: String, reason: String },
    #[error("schema mismatch on hotswap: {0}")]
    SchemaMismatch(String),
    #[error("eval/jit error: {0}")]
    Eval(#[from] EvalError),
    #[error("unknown transaction `{0}`")]
    UnknownTx(String),
    #[error("unknown io routine `{0}`")]
    UnknownIo(String),
    #[error("ffi/io error: {0}")]
    Io(String),
    #[error("module has no `state` block")]
    NoState,
    #[error("transaction runtime error: {0}")]
    TxRuntime(String),
    #[error("nothing to roll back to")]
    NoRollbackHistory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwapReport {
    pub prev_hash: Option<String>,
    pub new_hash: String,
    pub epoch: u64,
    pub model_check: ModelCheckProof,
    pub newly_compiled_native: usize,
    pub jit_cache_hits: usize,
    pub total_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepReport {
    pub epoch: u64,
    pub committed: bool,
    pub return_val: i64,
    pub emitted: Vec<(i64, i64)>,
    pub elapsed_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RollbackReport {
    pub from_hash: String,
    pub restored_hash: String,
    pub epoch: u64,
}

/// Live running ultralang instance supporting sub-millisecond atomic hot-swaps, C FFI, and rollback.
pub struct LiveRuntime {
    active: CheckedModule,
    active_hash: ContentHash,
    state: Option<StateSnapshot>,
    jit: UltraJit,
    ffi: FfiRegistry,
    history: Vec<(ContentHash, CheckedModule)>,
    epoch: u64,
    steps_executed: u64,
}

impl LiveRuntime {
    /// Boots a new live runtime from UTF-8 text or binary (`ULTR`) `.ultra` bytes.
    pub fn boot_bytes(bytes: &[u8], mc_cfg: ModelCheckConfig) -> Result<(Self, SwapReport), RtError> {
        let start = Instant::now();
        let (module, _) = load_module_bytes(bytes)?;
        let checked = check_module(module)?;
        let proof = model_check(&checked, mc_cfg).map_err(RtError::ModelCheck)?;
        let mut jit = UltraJit::new()?;
        let compile_stats: CompileStats = jit.compile_module(&checked)?;
        let hash = checked.module.content_hash();
        let state = checked.module.state.as_ref().map(StateSnapshot::initial);

        let report = SwapReport {
            prev_hash: None,
            new_hash: hash.to_string(),
            epoch: 0,
            model_check: proof,
            newly_compiled_native: compile_stats.newly_compiled_native,
            jit_cache_hits: compile_stats.cache_hits,
            total_us: start.elapsed().as_micros() as u64,
        };

        Ok((
            Self {
                active: checked,
                active_hash: hash,
                state,
                jit,
                ffi: FfiRegistry::new(),
                history: Vec::new(),
                epoch: 0,
                steps_executed: 0,
            },
            report,
        ))
    }

    pub fn boot(src: &str, mc_cfg: ModelCheckConfig) -> Result<(Self, SwapReport), RtError> {
        Self::boot_bytes(src.as_bytes(), mc_cfg)
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn active_hash(&self) -> ContentHash {
        self.active_hash
    }

    pub fn steps_executed(&self) -> u64 {
        self.steps_executed
    }

    pub fn state(&self) -> Option<&StateSnapshot> {
        self.state.as_ref()
    }

    pub fn state_summary(&self) -> Option<String> {
        let schema = self.active.module.state.as_ref()?;
        let snap = self.state.as_ref()?;
        Some(snap.format_compact(schema))
    }

    pub fn call_fn(&self, name: &str, args: &[Value]) -> Result<Value, RtError> {
        Ok(self.jit.run_fn(&self.active, name, args)?)
    }

    pub fn step(&mut self, tx_name: &str, args: &[i64]) -> Result<StepReport, RtError> {
        let start = Instant::now();
        let schema = self.active.module.state.as_ref().ok_or(RtError::NoState)?;
        let tx = self
            .active
            .get_tx(tx_name)
            .ok_or_else(|| RtError::UnknownTx(tx_name.to_string()))?;
        let state = self.state.as_mut().ok_or(RtError::NoState)?;

        let active_ref = &self.active;
        let jit_ref = &self.jit;
        let outcome: StepOutcome = exec_tx_on_snapshot(
            schema,
            &tx.def,
            args,
            state,
            None,
            |fn_name, fn_args| {
                let vals: Vec<Value> = fn_args.iter().copied().map(Value::Scalar).collect();
                jit_ref
                    .run_fn(active_ref, fn_name, &vals)
                    .and_then(|v| v.as_scalar())
                    .unwrap_or(0)
            },
        )
        .map_err(RtError::TxRuntime)?;

        self.steps_executed += 1;
        Ok(StepReport {
            epoch: self.epoch,
            committed: outcome.committed,
            return_val: outcome.return_val,
            emitted: outcome.emitted,
            elapsed_us: start.elapsed().as_micros() as u64,
        })
    }

    pub fn hotswap(
        &mut self,
        new_src: &str,
        mc_cfg: ModelCheckConfig,
    ) -> Result<SwapReport, RtError> {
        self.hotswap_bytes(new_src.as_bytes(), mc_cfg)
    }

    /// Atomically hot-swaps a running program (supports code-only updates AND additive schema
    /// evolution: existing regs/tables/rels/queues preserve their live values while newly added
    /// ones initialize cleanly). Rejects without touching live state if any check or invariant fails.
    pub fn hotswap_bytes(
        &mut self,
        new_bytes: &[u8],
        mc_cfg: ModelCheckConfig,
    ) -> Result<SwapReport, RtError> {
        let start = Instant::now();
        let (module, _) = load_module_bytes(new_bytes)?;
        let checked = check_module(module)?;

        // Migrate live state cleanly across identical or additive schema changes.
        let migrated_state = match (
            &self.active.module.state,
            &self.state,
            &checked.module.state,
        ) {
            (Some(old_s), Some(old_snap), Some(new_s)) => {
                Some(migrate_state_additive(old_s, old_snap, new_s)?)
            }
            (None, None, Some(new_s)) => Some(StateSnapshot::initial(new_s)),
            (None, None, None) => None,
            (Some(_), _, None) => {
                return Err(RtError::SchemaMismatch(
                    "cannot remove active `state` block in hotswap".into(),
                ));
            }
            _ => None,
        };

        // Verify all invariants over the reachable state space.
        let proof = model_check(&checked, mc_cfg).map_err(RtError::ModelCheck)?;

        // Also verify the CURRENT (migrated) live state satisfies every new invariant!
        if let (Some(schema), Some(live_snap)) = (&checked.module.state, &migrated_state)
            && let Some((inv_name, reason)) =
                check_all_invs(schema, &checked.module.invs, live_snap)
        {
            return Err(RtError::LiveInvariantViolation {
                invariant: inv_name,
                reason,
            });
        }

        // Compile any new or changed functions off the hot path (content-hash cached!).
        let compile_stats = self.jit.compile_module(&checked)?;
        let new_hash = checked.module.content_hash();
        let prev_hash = self.active_hash;

        // Atomic step-boundary swap!
        let old_module = std::mem::replace(&mut self.active, checked);
        self.state = migrated_state;
        self.history.push((prev_hash, old_module));
        self.active_hash = new_hash;
        self.epoch += 1;

        Ok(SwapReport {
            prev_hash: Some(prev_hash.to_string()),
            new_hash: new_hash.to_string(),
            epoch: self.epoch,
            model_check: proof,
            newly_compiled_native: compile_stats.newly_compiled_native,
            jit_cache_hits: compile_stats.cache_hits,
            total_us: start.elapsed().as_micros() as u64,
        })
    }

    pub fn rollback(&mut self) -> Result<RollbackReport, RtError> {
        let (prev_hash, prev_module) = self.history.pop().ok_or(RtError::NoRollbackHistory)?;
        let from_hash = self.active_hash;
        self.active = prev_module;
        self.active_hash = prev_hash;
        self.epoch += 1;
        Ok(RollbackReport {
            from_hash: from_hash.to_string(),
            restored_hash: prev_hash.to_string(),
            epoch: self.epoch,
        })
    }

    /// Runs an `io` entry routine (e.g. `main`), watching `watch_path` for live hot-swaps
    /// whenever `hotswap_poll` executes.
    pub fn run_io(
        &mut self,
        io_name: &str,
        args: &[i64],
        watch_path: Option<&Path>,
    ) -> Result<i64, RtError> {
        let mut watch_state = watch_path.map(|p| {
            let mtime = std::fs::metadata(p).and_then(|m| m.modified()).ok();
            (p.to_path_buf(), mtime)
        });
        let mut buffers: Vec<Box<[u8]>> = Vec::new();
        self.exec_io_routine(io_name, args, &mut buffers, &mut watch_state)
    }

    fn exec_io_routine(
        &mut self,
        io_name: &str,
        args: &[i64],
        buffers: &mut Vec<Box<[u8]>>,
        watch_state: &mut Option<(std::path::PathBuf, Option<SystemTime>)>,
    ) -> Result<i64, RtError> {
        let io_def = self
            .active
            .get_io(io_name)
            .ok_or_else(|| RtError::UnknownIo(io_name.to_string()))?
            .clone();
        if args.len() != io_def.params.len() {
            return Err(RtError::Io(format!(
                "io `{io_name}` expects {} args, got {}",
                io_def.params.len(),
                args.len()
            )));
        }
        let mut vars: HashMap<String, i64> = HashMap::new();
        for (p, &v) in io_def.params.iter().zip(args.iter()) {
            vars.insert(p.clone(), v);
        }
        let (last, _) = self.exec_io_stmts(&io_def.body, &mut vars, buffers, watch_state)?;
        Ok(last)
    }

    fn exec_io_stmts(
        &mut self,
        stmts: &[IoStmt],
        vars: &mut HashMap<String, i64>,
        buffers: &mut Vec<Box<[u8]>>,
        watch_state: &mut Option<(std::path::PathBuf, Option<SystemTime>)>,
    ) -> Result<(i64, bool), RtError> {
        let mut last = 0i64;
        for stmt in stmts {
            match stmt {
                IoStmt::Break => return Ok((last, true)),
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    let v = self.eval_io_expr(expr, vars, buffers, watch_state)?;
                    vars.insert(name.clone(), v);
                    last = v;
                }
                IoStmt::Expr(expr) => {
                    last = self.eval_io_expr(expr, vars, buffers, watch_state)?;
                }
                IoStmt::BufSetI32 { buf, offset, val } => {
                    let ptr = resolve_io_int(buf, vars)? as usize;
                    let v = resolve_io_int(val, vars)? as i32;
                    let found = buffers
                        .iter_mut()
                        .find(|b| b.as_ptr() as usize == ptr)
                        .ok_or_else(|| RtError::Io("buf_set_i32: unknown buffer handle".into()))?;
                    if *offset + 4 > found.len() {
                        return Err(RtError::Io(format!(
                            "buf_set_i32 offset {offset} out of bounds for len {}",
                            found.len()
                        )));
                    }
                    found[*offset..*offset + 4].copy_from_slice(&v.to_le_bytes());
                }
                IoStmt::If { cond, body } => {
                    if resolve_io_int(cond, vars)? != 0 {
                        let (v, brk) = self.exec_io_stmts(body, vars, buffers, watch_state)?;
                        last = v;
                        if brk {
                            return Ok((last, true));
                        }
                    }
                }
                IoStmt::While { cond, body } => {
                    while resolve_io_int(cond, vars)? != 0 {
                        let (v, brk) = self.exec_io_stmts(body, vars, buffers, watch_state)?;
                        last = v;
                        if brk {
                            break;
                        }
                    }
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    let s = resolve_io_int(start, vars)?;
                    let e = resolve_io_int(end, vars)?;
                    for i in s..e {
                        vars.insert(var.clone(), i);
                        let (v, brk) = self.exec_io_stmts(body, vars, buffers, watch_state)?;
                        last = v;
                        if brk {
                            break;
                        }
                    }
                }
                IoStmt::ForTbl {
                    table,
                    id_var,
                    body,
                } => {
                    let keys: Vec<i64> = {
                        let schema = self.active.module.state.as_ref().ok_or(RtError::NoState)?;
                        let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                        let idx = schema
                            .tables
                            .iter()
                            .position(|t| t.name == *table)
                            .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                        snap.tables[idx].keys().copied().collect()
                    };
                    for k in keys {
                        vars.insert(id_var.clone(), k);
                        let (v, brk) = self.exec_io_stmts(body, vars, buffers, watch_state)?;
                        last = v;
                        if brk {
                            break;
                        }
                    }
                }
            }
        }
        Ok((last, false))
    }

    fn eval_io_expr(
        &mut self,
        expr: &IoExpr,
        vars: &HashMap<String, i64>,
        buffers: &mut Vec<Box<[u8]>>,
        watch_state: &mut Option<(std::path::PathBuf, Option<SystemTime>)>,
    ) -> Result<i64, RtError> {
        match expr {
            IoExpr::Val(a) => resolve_io_int(a, vars),
            IoExpr::Bin { op, a, b } => Ok(runtime_ops::eval_scalar_bin(
                *op,
                resolve_io_int(a, vars)?,
                resolve_io_int(b, vars)?,
            )),
            IoExpr::Un { op, a } => Ok(runtime_ops::eval_scalar_un(*op, resolve_io_int(a, vars)?)),
            IoExpr::Sel { cond, t, f } => {
                if resolve_io_int(cond, vars)? != 0 {
                    resolve_io_int(t, vars)
                } else {
                    resolve_io_int(f, vars)
                }
            }
            IoExpr::ExtCall { name, args } => {
                let ext = self
                    .active
                    .get_ext(name)
                    .ok_or_else(|| RtError::Io(format!("unknown extern `{name}`")))?
                    .clone();
                let mut cstrings: Vec<CString> = Vec::new();
                let mut raw_args: Vec<u64> = Vec::with_capacity(args.len());
                for a in args {
                    match a {
                        IoArg::Str(s) => {
                            let cs = CString::new(s.as_str())
                                .map_err(|e| RtError::Io(format!("cstr error: {e}")))?;
                            raw_args.push(cs.as_ptr() as u64);
                            cstrings.push(cs);
                        }
                        _ => raw_args.push(resolve_io_int(a, vars)? as u64),
                    }
                }
                let ret = self.ffi.call(&ext, &raw_args).map_err(RtError::Io)?;
                drop(cstrings);
                Ok(ret)
            }
            IoExpr::FnCall { func, args } => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(Value::Scalar(resolve_io_int(a, vars)?));
                }
                Ok(self.call_fn(func, &vals)?.as_scalar()?)
            }
            IoExpr::StepTx { tx, args } => {
                let mut a_vals = Vec::with_capacity(args.len());
                for a in args {
                    a_vals.push(resolve_io_int(a, vars)?);
                }
                let rep = self.step(tx, &a_vals)?;
                Ok(rep.return_val)
            }
            IoExpr::IoCall { func, args } => {
                let mut a_vals = Vec::with_capacity(args.len());
                for a in args {
                    a_vals.push(resolve_io_int(a, vars)?);
                }
                self.exec_io_routine(func, &a_vals, buffers, watch_state)
            }
            IoExpr::BufAlloc { size } => {
                let buf = vec![0u8; *size].into_boxed_slice();
                let ptr = buf.as_ptr() as usize as i64;
                buffers.push(buf);
                Ok(ptr)
            }
            IoExpr::BufGetU32 { buf, offset } => {
                let ptr = resolve_io_int(buf, vars)? as usize;
                let found = buffers
                    .iter()
                    .find(|b| b.as_ptr() as usize == ptr)
                    .ok_or_else(|| RtError::Io("buf_get_u32: unknown buffer handle".into()))?;
                if *offset + 4 > found.len() {
                    return Err(RtError::Io("buf_get_u32 out of bounds".into()));
                }
                Ok(u32::from_le_bytes([
                    found[*offset],
                    found[*offset + 1],
                    found[*offset + 2],
                    found[*offset + 3],
                ]) as i64)
            }
            IoExpr::PtrReadU8 { ptr, offset } => {
                let base = resolve_io_int(ptr, vars)? as usize;
                let off = resolve_io_int(offset, vars)?;
                if base == 0 || off < 0 {
                    return Ok(0);
                }
                // SAFETY: Caller passes pointer returned from C FFI (e.g. SDL_GetKeyboardState).
                #[allow(unsafe_code)]
                let byte = unsafe { *((base as *const u8).add(off as usize)) };
                Ok(i64::from(byte))
            }
            IoExpr::RegGet { reg } => {
                let schema = self.active.module.state.as_ref().ok_or(RtError::NoState)?;
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                let idx = schema
                    .regs
                    .iter()
                    .position(|r| r.name == *reg)
                    .ok_or_else(|| RtError::Io(format!("unknown reg `{reg}`")))?;
                Ok(snap.regs[idx])
            }
            IoExpr::TblHas { table, id } => {
                let schema = self.active.module.state.as_ref().ok_or(RtError::NoState)?;
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                let idx = schema
                    .tables
                    .iter()
                    .position(|t| t.name == *table)
                    .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                let key = resolve_io_int(id, vars)?;
                Ok(i64::from(snap.tables[idx].contains_key(&key)))
            }
            IoExpr::TblGet { table, id, col } => {
                let schema = self.active.module.state.as_ref().ok_or(RtError::NoState)?;
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                let idx = schema
                    .tables
                    .iter()
                    .position(|t| t.name == *table)
                    .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                let key = resolve_io_int(id, vars)?;
                Ok(snap.tables[idx]
                    .get(&key)
                    .and_then(|row| row.get(*col))
                    .copied()
                    .unwrap_or(0))
            }
            IoExpr::TblCount { table } => {
                let schema = self.active.module.state.as_ref().ok_or(RtError::NoState)?;
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                let idx = schema
                    .tables
                    .iter()
                    .position(|t| t.name == *table)
                    .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                Ok(snap.tables[idx].len() as i64)
            }
            IoExpr::RelCount { rel } => {
                let schema = self.active.module.state.as_ref().ok_or(RtError::NoState)?;
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                let idx = schema
                    .rels
                    .iter()
                    .position(|r| r.name == *rel)
                    .ok_or_else(|| RtError::Io(format!("unknown rel `{rel}`")))?;
                Ok(snap.rels[idx].len() as i64)
            }
            IoExpr::HotswapPoll => {
                let Some((path, last_mtime)) = watch_state.as_mut() else {
                    return Ok(0);
                };
                let Ok(meta) = std::fs::metadata(&*path) else {
                    return Ok(0);
                };
                let cur_mtime = meta.modified().ok();
                if cur_mtime == *last_mtime {
                    return Ok(0);
                }
                *last_mtime = cur_mtime;
                let Ok(bytes) = std::fs::read(&*path) else {
                    return Ok(0);
                };
                match self.hotswap_bytes(&bytes, ModelCheckConfig::default()) {
                    Ok(rep) => {
                        eprintln!(
                            "[ultra hotswap] OK epoch={} {} -> {} (mc:{} states, {}us)",
                            rep.epoch,
                            rep.prev_hash.unwrap_or_default(),
                            rep.new_hash,
                            rep.model_check.states_explored,
                            rep.total_us
                        );
                        Ok(1)
                    }
                    Err(e) => {
                        eprintln!("[ultra hotswap] REJECTED (kept live epoch {}): {e}", self.epoch);
                        Ok(0)
                    }
                }
            }
        }
    }
}

fn resolve_io_int(arg: &IoArg, vars: &HashMap<String, i64>) -> Result<i64, RtError> {
    match arg {
        IoArg::Lit(v) => Ok(*v),
        IoArg::Var(name) => vars
            .get(name)
            .copied()
            .ok_or_else(|| RtError::Io(format!("undefined io var `{name}`"))),
        IoArg::Str(_) => Err(RtError::Io(
            "string literal only valid as direct `ext` argument".into(),
        )),
    }
}

/// Preserves all existing live regs/tables/rels/queues by name across additive schema evolution,
/// initializing newly added fields cleanly. Rejects incompatible column/arity shrinks.
fn migrate_state_additive(
    old_s: &StateSchema,
    old_snap: &StateSnapshot,
    new_s: &StateSchema,
) -> Result<StateSnapshot, RtError> {
    let mut regs = Vec::with_capacity(new_s.regs.len());
    for nr in &new_s.regs {
        if let Some(oi) = old_s.regs.iter().position(|r| r.name == nr.name) {
            let v = old_snap.regs[oi];
            if !nr.range.contains(v) {
                return Err(RtError::SchemaMismatch(format!(
                    "live reg `{}` value {v} outside new range {}",
                    nr.name, nr.range
                )));
            }
            regs.push(v);
        } else {
            regs.push(nr.init);
        }
    }

    let mut tables = Vec::with_capacity(new_s.tables.len());
    for nt in &new_s.tables {
        if let Some(oi) = old_s.tables.iter().position(|t| t.name == nt.name) {
            let ot = &old_s.tables[oi];
            if nt.cols < ot.cols {
                return Err(RtError::SchemaMismatch(format!(
                    "cannot shrink columns on table `{}` ({} -> {})",
                    nt.name, ot.cols, nt.cols
                )));
            }
            let mut migrated = BTreeMap::new();
            for (&k, row) in &old_snap.tables[oi] {
                let mut new_row = row.clone();
                new_row.resize(nt.cols, 0);
                migrated.insert(k, new_row);
            }
            tables.push(migrated);
        } else {
            tables.push(BTreeMap::new());
        }
    }

    let mut rels = Vec::with_capacity(new_s.rels.len());
    for nr in &new_s.rels {
        if let Some(oi) = old_s.rels.iter().position(|r| r.name == nr.name) {
            if old_s.rels[oi].arity != nr.arity {
                return Err(RtError::SchemaMismatch(format!(
                    "cannot change arity on rel `{}`",
                    nr.name
                )));
            }
            rels.push(old_snap.rels[oi].clone());
        } else {
            rels.push(BTreeSet::new());
        }
    }

    let mut queues = Vec::with_capacity(new_s.queues.len());
    for nq in &new_s.queues {
        if let Some(oi) = old_s.queues.iter().position(|q| q.name == nq.name) {
            queues.push(old_snap.queues[oi].clone());
        } else {
            queues.push(VecDeque::new());
        }
    }

    Ok(StateSnapshot {
        regs,
        tables,
        rels,
        queues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_hotswap_preserves_state_and_rejects_broken_update() {
        let v1 = r#"
state IRC
reg msgs 0..1000 0
tbl clients cap 16 cols 1
rel members cap 64 arity 2

fn bonus (x:i64) -> i64
add x 1

tx CONNECT (cid:0..15)
tbl_put clients cid 1

tx JOIN (cid:0..15, ch:0..3)
ok = tbl_has clients cid
guard ok
rel_add members cid ch

tx SEND (cid:0..15)
ok = tbl_has clients cid
guard ok
m = reg_get msgs
m2 = call bonus m
reg_set msgs m2

tx DROP (cid:0..15)
rel_del_where members 0 cid
tbl_del clients cid

inv no_ghosts no_dangling members 0 clients
"#;

        let (mut rt, boot_rep) = LiveRuntime::boot(v1, ModelCheckConfig::default()).unwrap();
        assert_eq!(boot_rep.epoch, 0);

        assert!(rt.step("CONNECT", &[1]).unwrap().committed);
        assert!(rt.step("JOIN", &[1, 0]).unwrap().committed);
        assert!(rt.step("SEND", &[1]).unwrap().committed);
        assert_eq!(rt.state().unwrap().regs[0], 1);

        let buggy = v1.replace("rel_del_where members 0 cid\n", "");
        let err = rt.hotswap(&buggy, ModelCheckConfig::default()).unwrap_err();
        assert!(matches!(err, RtError::ModelCheck(_)));
        assert_eq!(rt.epoch(), 0);

        let v2 = v1.replace("add x 1", "add x 10");
        let swap_rep = rt.hotswap(&v2, ModelCheckConfig::default()).unwrap();
        assert_eq!(swap_rep.epoch, 1);
        assert_eq!(swap_rep.newly_compiled_native, 1);

        assert!(rt.step("SEND", &[1]).unwrap().committed);
        assert_eq!(rt.state().unwrap().regs[0], 11);

        let rb = rt.rollback().unwrap();
        assert_eq!(rb.epoch, 2);
        assert!(rt.step("SEND", &[1]).unwrap().committed);
        assert_eq!(rt.state().unwrap().regs[0], 12);
    }

    #[test]
    fn additive_schema_hotswap_grows_live_state_from_empty() {
        let blank = r#"
state Galaga
reg tick 0..100000 0
tx TICK ()
t = reg_get tick
t2 = add t 1
reg_set tick t2
"#;
        let (mut rt, _) = LiveRuntime::boot(blank, ModelCheckConfig::default()).unwrap();
        rt.step("TICK", &[]).unwrap();
        rt.step("TICK", &[]).unwrap();
        assert_eq!(rt.state().unwrap().regs[0], 2);

        // Live-add a new register `player_x` and a new table `bullets` while keeping `tick == 2`!
        let grown = r#"
state Galaga
reg tick 0..100000 0
reg player_x 0..640 320
tbl bullets cap 16 cols 2
tx TICK ()
t = reg_get tick
t2 = add t 1
reg_set tick t2
"#;
        rt.hotswap(grown, ModelCheckConfig::default()).unwrap();
        assert_eq!(rt.state().unwrap().regs[0], 2);
        assert_eq!(rt.state().unwrap().regs[1], 320);
        assert_eq!(rt.state().unwrap().tables.len(), 1);
    }
}
