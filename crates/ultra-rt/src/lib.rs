//! Live, atomic hot-swappable runtime for ultralang programs with direct C FFI (`io`).
//!
//! Keeps bounded live state (`StateSnapshot`) strictly separated from immutable,
//! content-addressed compiled code (`UltraJit`). Agents can hot-swap pure kernels,
//! transitions, additive schemas, and `io` frame routines atomically while running.

pub mod control;
pub mod ffi;
pub mod io_vm;

#[cfg(unix)]
use control::ControlSocket;
use ffi::FfiRegistry;
use io_vm::{BufPool, CompiledIoProgram, FastArg, FastExpr, FastStmt};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::time::{Instant, SystemTime};
use thiserror::Error;
use ultra_check::{
    CheckError, CheckedModule, CompiledTx, ModelCheckConfig, ModelCheckFailure, ModelCheckProof,
    StateSnapshot, StepOutcome, check_all_invs, check_module, compile_txs, exec_compiled_tx,
    model_check,
};
use ultra_ir::{
    BinaryError, ContentHash, Module, ParseError, StateSchema, load_module_bytes,
    load_module_bytes_raw, load_module_path,
};
use ultra_jit::{CompileStats, EvalError, IoHostVtable, UltraJit, Value, runtime_ops};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IoFlow {
    Next,
    Break,
    Continue,
    Return(i64),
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
    compiled_io: Rc<CompiledIoProgram>,
    compiled_txs: Vec<CompiledTx>,
    tx_slots: Vec<i64>,
    history: Vec<(ContentHash, CheckedModule)>,
    epoch: u64,
    steps_executed: u64,
    cli_args: Vec<std::ffi::CString>,
}

impl LiveRuntime {
    /// Boots a new live runtime from UTF-8 text or binary (`ULTR`) `.ultra` bytes.
    pub fn boot_bytes(bytes: &[u8], mc_cfg: ModelCheckConfig) -> Result<(Self, SwapReport), RtError> {
        let (module, _) = load_module_bytes(bytes)?;
        Self::boot_module(module, mc_cfg, false)
    }

    /// Fast-boot mode for standalone `ultra build` binaries: compiles pure compute kernels eagerly
    /// and tiers up hot effectful `io` routines to native ARM64 on demand (instant CLI startup!).
    pub fn boot_bytes_lazy(
        bytes: &[u8],
        mc_cfg: ModelCheckConfig,
    ) -> Result<(Self, SwapReport), RtError> {
        let (module, _) = load_module_bytes(bytes)?;
        Self::boot_module(module, mc_cfg, true)
    }

    /// Boots from a single `.ultra` file or a project directory containing `main.ultra`.
    pub fn boot_path(path: &Path, mc_cfg: ModelCheckConfig) -> Result<(Self, SwapReport), RtError> {
        let (module, _) = load_module_path(path)?;
        Self::boot_module(module, mc_cfg, false)
    }

    fn boot_module(
        module: Module,
        mc_cfg: ModelCheckConfig,
        lazy_effectful: bool,
    ) -> Result<(Self, SwapReport), RtError> {
        let start = Instant::now();
        let checked = check_module(module)?;
        let proof = model_check(&checked, mc_cfg).map_err(RtError::ModelCheck)?;
        let mut jit = UltraJit::new()?;
        let compile_stats: CompileStats = if lazy_effectful {
            jit.compile_module_lazy(&checked)?
        } else {
            jit.compile_module(&checked)?
        };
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

        let mut ffi = FfiRegistry::new();
        let compiled_io = Rc::new(CompiledIoProgram::compile(0, &checked, &jit, &mut ffi)?);
        let compiled_txs = checked
            .module
            .state
            .as_ref()
            .map(|s| compile_txs(s, &checked.module.txs))
            .unwrap_or_default();

        Ok((
            Self {
                active: checked,
                active_hash: hash,
                state,
                jit,
                ffi,
                compiled_io,
                compiled_txs,
                tx_slots: Vec::with_capacity(64),
                history: Vec::new(),
                epoch: 0,
                steps_executed: 0,
                cli_args: Vec::new(),
            },
            report,
        ))
    }

    fn boot_worker_from_checked(
        checked: CheckedModule,
        cli_args: Vec<std::ffi::CString>,
    ) -> Result<Self, RtError> {
        let mut jit = UltraJit::new()?;
        jit.compile_module_lazy(&checked)?;
        let hash = checked.module.content_hash();
        let state = checked.module.state.as_ref().map(StateSnapshot::initial);
        let mut ffi = FfiRegistry::new();
        let compiled_io = Rc::new(CompiledIoProgram::compile(0, &checked, &jit, &mut ffi)?);
        let compiled_txs = checked
            .module
            .state
            .as_ref()
            .map(|s| compile_txs(s, &checked.module.txs))
            .unwrap_or_default();
        Ok(Self {
            active: checked,
            active_hash: hash,
            state,
            jit,
            ffi,
            compiled_io,
            compiled_txs,
            tx_slots: Vec::with_capacity(64),
            history: Vec::new(),
            epoch: 0,
            steps_executed: 0,
            cli_args,
        })
    }

    fn spawn_thread_by_idx(&self, io_idx: usize, arg: i64) -> i64 {
        let Some(routine) = self.compiled_io.routines.get(io_idx) else {
            return 0;
        };
        if let Some(native_fn) = routine.native {
            return ultra_jit::io_jit::ultra_thread_spawn_native(native_fn, arg);
        }
        let checked = self.active.clone();
        let worker_name = routine.name.clone();
        let cli_args = self.cli_args.clone();
        match std::thread::Builder::new().spawn(move || {
            let Ok(mut rt) = Self::boot_worker_from_checked(checked, cli_args) else {
                return -1;
            };
            rt.run_io(&worker_name, &[arg], None).unwrap_or(-1)
        }) {
            Ok(handle) => ultra_jit::io_jit::ultra_thread_register(handle),
            Err(_) => 0,
        }
    }

    /// Sets user CLI arguments exposed to `io` routines via `arg_count`, `arg_len`, and `arg_ptr`.
    pub fn set_cli_args<S: AsRef<str>>(&mut self, args: &[S]) {
        self.cli_args = args
            .iter()
            .map(|a| {
                let mut bytes = a.as_ref().as_bytes().to_vec();
                bytes.retain(|&b| b != 0);
                std::ffi::CString::new(bytes).expect("nul stripped")
            })
            .collect();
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

    pub fn active_module(&self) -> &Module {
        &self.active.module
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
        let tx_idx = self
            .compiled_txs
            .iter()
            .position(|t| t.name == tx_name)
            .ok_or_else(|| RtError::UnknownTx(tx_name.to_string()))?;
        let state = self.state.as_mut().ok_or(RtError::NoState)?;

        let tx_def = &self.active.module.txs[tx_idx];
        if args.len() != tx_def.params.len() {
            return Err(RtError::TxRuntime(format!(
                "tx `{}` expects {} args, got {}",
                tx_def.name,
                tx_def.params.len(),
                args.len()
            )));
        }
        // Soundness: enforce declared tx parameter domain bounds (matching model checker).
        if args
            .iter()
            .zip(&tx_def.params)
            .any(|(&v, p)| v < p.range.lo() || v > p.range.hi())
        {
            self.steps_executed += 1;
            return Ok(StepReport {
                epoch: self.epoch,
                committed: false,
                return_val: 0,
                emitted: Vec::new(),
                elapsed_us: start.elapsed().as_micros() as u64,
            });
        }

        let active_ref = &self.active;
        let jit_ref = &self.jit;
        let tx = &self.compiled_txs[tx_idx];
        let outcome: StepOutcome = exec_compiled_tx(
            tx,
            args,
            state,
            None,
            &mut self.tx_slots,
            |fn_name, fn_args| eval_tx_callee(active_ref, jit_ref, fn_name, fn_args),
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
        let (module, _) = load_module_bytes(new_bytes)?;
        self.hotswap_module(module, mc_cfg)
    }

    pub fn hotswap_path(
        &mut self,
        path: &Path,
        mc_cfg: ModelCheckConfig,
    ) -> Result<SwapReport, RtError> {
        let (module, _) = load_module_path(path)?;
        self.hotswap_module(module, mc_cfg)
    }

    /// Applies a single-file live patch (`fn`/`tx`/`io`/`inv` upsert + additive `state`/`extern`)
    /// directly onto the currently running module without disturbing other components.
    pub fn patch_bytes(
        &mut self,
        patch_bytes: &[u8],
        mc_cfg: ModelCheckConfig,
    ) -> Result<SwapReport, RtError> {
        let (patch_mod, _) = load_module_bytes_raw(patch_bytes)?;
        let merged = self
            .active
            .module
            .apply_patch(patch_mod)
            .map_err(RtError::SchemaMismatch)?;
        self.hotswap_module(merged, mc_cfg)
    }

    fn hotswap_module(
        &mut self,
        module: Module,
        mc_cfg: ModelCheckConfig,
    ) -> Result<SwapReport, RtError> {
        let start = Instant::now();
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
        let next_epoch = self.epoch + 1;
        let new_compiled_io = Rc::new(CompiledIoProgram::compile(
            next_epoch,
            &checked,
            &self.jit,
            &mut self.ffi,
        )?);
        let new_compiled_txs = checked
            .module
            .state
            .as_ref()
            .map(|s| compile_txs(s, &checked.module.txs))
            .unwrap_or_default();

        // Atomic step-boundary swap!
        let old_module = std::mem::replace(&mut self.active, checked);
        self.state = migrated_state;
        self.compiled_io = new_compiled_io;
        self.compiled_txs = new_compiled_txs;
        self.history.push((prev_hash, old_module));
        self.active_hash = new_hash;
        self.epoch = next_epoch;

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
        let next_epoch = self.epoch + 1;
        let new_compiled_io = Rc::new(CompiledIoProgram::compile(
            next_epoch,
            &prev_module,
            &self.jit,
            &mut self.ffi,
        )?);
        let new_compiled_txs = prev_module
            .module
            .state
            .as_ref()
            .map(|s| compile_txs(s, &prev_module.module.txs))
            .unwrap_or_default();
        self.active = prev_module;
        self.active_hash = prev_hash;
        self.compiled_io = new_compiled_io;
        self.compiled_txs = new_compiled_txs;
        self.epoch = next_epoch;
        Ok(RollbackReport {
            from_hash: from_hash.to_string(),
            restored_hash: prev_hash.to_string(),
            epoch: self.epoch,
        })
    }

    /// Fast index-addressed transaction execution for pre-compiled `io` calls (zero name lookup).
    #[inline]
    fn step_by_idx(&mut self, tx_idx: usize, args: &[i64]) -> Result<i64, RtError> {
        let state = self.state.as_mut().ok_or(RtError::NoState)?;
        let tx = self
            .compiled_txs
            .get(tx_idx)
            .ok_or_else(|| RtError::UnknownTx(format!("tx#{tx_idx}")))?;
        let tx_def = &self.active.module.txs[tx_idx];
        if args.len() != tx_def.params.len() {
            return Err(RtError::TxRuntime(format!(
                "tx `{}` expects {} args, got {}",
                tx_def.name,
                tx_def.params.len(),
                args.len()
            )));
        }
        // Soundness: enforce declared tx parameter domain bounds (matching model checker).
        if args
            .iter()
            .zip(&tx_def.params)
            .any(|(&v, p)| v < p.range.lo() || v > p.range.hi())
        {
            self.steps_executed += 1;
            return Ok(0);
        }
        let active_ref = &self.active;
        let jit_ref = &self.jit;
        let outcome = exec_compiled_tx(
            tx,
            args,
            state,
            None,
            &mut self.tx_slots,
            |fn_name, fn_args| eval_tx_callee(active_ref, jit_ref, fn_name, fn_args),
        )
        .map_err(RtError::TxRuntime)?;
        self.steps_executed += 1;
        Ok(outcome.return_val)
    }

    /// Runs an `io` entry routine (e.g. `main`), watching `watch_path` for live hot-swaps
    /// whenever `hotswap_poll` executes.
    pub fn run_io(
        &mut self,
        io_name: &str,
        args: &[i64],
        watch_path: Option<&Path>,
    ) -> Result<i64, RtError> {
        self.run_io_with_control(io_name, args, watch_path, None)
    }

    /// Runs an `io` entry routine with optional filesystem watch path AND optional Unix control
    /// socket path (for live `ultra swap` / `ultra pull` / `ultra rollback` / `ultra inspect`).
    pub fn run_io_with_control(
        &mut self,
        io_name: &str,
        args: &[i64],
        watch_path: Option<&Path>,
        control_sock_path: Option<&Path>,
    ) -> Result<i64, RtError> {
        let mut watch_state = watch_path.map(|p| {
            let stamp = path_watch_stamp(p);
            (p.to_path_buf(), stamp, Instant::now())
        });
        #[cfg(unix)]
        let control_sock = match control_sock_path {
            Some(p) => Some(ControlSocket::bind(p)?),
            None => None,
        };
        #[cfg(not(unix))]
        let control_sock: Option<()> = {
            let _ = control_sock_path;
            None
        };
        let mut buffers = BufPool::default();
        let mut stack: Vec<i64> = Vec::with_capacity(256);
        let io_idx = self
            .compiled_io
            .lookup_idx(io_name)
            .ok_or_else(|| RtError::UnknownIo(io_name.to_string()))?;
        self.exec_io_by_idx(
            io_idx,
            args,
            &mut stack,
            &mut buffers,
            &mut watch_state,
            control_sock.as_ref(),
        )
    }

    fn exec_io_by_idx(
        &mut self,
        io_idx: usize,
        args: &[i64],
        stack: &mut Vec<i64>,
        buffers: &mut BufPool,
        watch_state: &mut Option<(std::path::PathBuf, Option<SystemTime>, Instant)>,
        #[cfg(unix)] control_sock: Option<&ControlSocket>,
        #[cfg(not(unix))] control_sock: Option<&()>,
    ) -> Result<i64, RtError> {
        let prog = Rc::clone(&self.compiled_io);
        let routine = prog
            .routines
            .get(io_idx)
            .ok_or_else(|| RtError::UnknownIo(format!("io#{io_idx}")))?;
        if args.len() != routine.param_count {
            return Err(RtError::Io(format!(
                "io `{}` expects {} args, got {}",
                routine.name,
                routine.param_count,
                args.len()
            )));
        }

        // Fast path 1: 100% Cranelift native machine code for pure-compute `io` routines!
        if let Some(native_fn) = routine.native {
            return Ok(native_fn(args.as_ptr()));
        }

        // Tier-up: in fast-boot lazy mode, compile hot effectful `io` routines to native ARM64 on 3rd call.
        let mut eff_fn = routine.native_eff.get();
        if eff_fn.is_none() {
            let calls = routine.call_count.get().saturating_add(1);
            routine.call_count.set(calls);
            if calls >= 256
                && let Some(compiled) = self
                    .jit
                    .compile_single_effectful_io(&self.active, &routine.name)
            {
                routine.native_eff.set(Some(compiled));
                eff_fn = Some(compiled);
            }
        }

        // Fast path 2: 100% Cranelift native machine code for effectful `io` routines (vtable trampolines)!
        if let Some(native_eff) = eff_fn {
            let reclaim = !routine.allocs_escape;
            let buf_mark = buffers.len();
            let col_mark = ultra_jit::io_jit::ultra_collections_mark();
            let mut host_ctx = NativeHostCtx {
                rt: self,
                prog: Rc::clone(&prog),
                stack,
                buffers,
                watch_state,
                control_sock,
                for_tbl_stack: Vec::new(),
                err: None,
            };
            let ret = native_eff(
                (&mut host_ctx as *mut NativeHostCtx<'_>).cast(),
                &HOST_VTABLE,
                args.as_ptr(),
            );
            let err = host_ctx.err.take();
            let buffers_ref = host_ctx.buffers;
            return match err {
                Some(e) => {
                    if reclaim {
                        buffers_ref.reclaim_since(buf_mark, 0);
                        ultra_jit::io_jit::ultra_collections_reclaim(col_mark, 0);
                    }
                    Err(e)
                }
                None => {
                    if reclaim {
                        buffers_ref.reclaim_since(buf_mark, ret);
                        ultra_jit::io_jit::ultra_collections_reclaim(col_mark, ret);
                    }
                    Ok(ret)
                }
            };
        }

        let base = stack.len();
        stack.resize(base + routine.num_slots, 0);
        for (i, &v) in args.iter().enumerate() {
            stack[base + i] = v;
        }
        let reclaim = !routine.allocs_escape;
        let buf_mark = buffers.len();
        let col_mark = ultra_jit::io_jit::ultra_collections_mark();

        let res = self.exec_fast_stmts(
            &prog,
            &routine.body,
            base,
            stack,
            buffers,
            watch_state,
            control_sock,
        );
        stack.truncate(base);

        match res {
            Ok((last, flow)) => {
                let ret = match flow {
                    IoFlow::Return(v) => v,
                    _ => last,
                };
                if reclaim {
                    buffers.reclaim_since(buf_mark, ret);
                    ultra_jit::io_jit::ultra_collections_reclaim(col_mark, ret);
                }
                Ok(ret)
            }
            Err(e) => {
                if reclaim {
                    buffers.reclaim_since(buf_mark, 0);
                    ultra_jit::io_jit::ultra_collections_reclaim(col_mark, 0);
                }
                Err(e)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_fast_stmts(
        &mut self,
        prog: &Rc<CompiledIoProgram>,
        stmts: &[FastStmt],
        base: usize,
        stack: &mut Vec<i64>,
        buffers: &mut BufPool,
        watch_state: &mut Option<(std::path::PathBuf, Option<SystemTime>, Instant)>,
        #[cfg(unix)] control_sock: Option<&ControlSocket>,
        #[cfg(not(unix))] control_sock: Option<&()>,
    ) -> Result<(i64, IoFlow), RtError> {
        let mut last = 0i64;
        for stmt in stmts {
            match stmt {
                FastStmt::Break => return Ok((last, IoFlow::Break)),
                FastStmt::Continue => return Ok((last, IoFlow::Continue)),
                FastStmt::Return { expr } => {
                    let v = match expr {
                        Some(e) => self.eval_fast_expr(
                            prog,
                            e,
                            base,
                            stack,
                            buffers,
                            watch_state,
                            control_sock,
                        )?,
                        None => 0,
                    };
                    return Ok((v, IoFlow::Return(v)));
                }
                FastStmt::Exit { code } => {
                    let vc = resolve_fast_int(*code, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_proc_exit(vc);
                }
                FastStmt::Assign { slot, expr } => {
                    let v = self.eval_fast_expr(
                        prog,
                        expr,
                        base,
                        stack,
                        buffers,
                        watch_state,
                        control_sock,
                    )?;
                    stack[base + (*slot as usize)] = v;
                    last = v;
                }
                FastStmt::Expr(expr) => {
                    last = self.eval_fast_expr(
                        prog,
                        expr,
                        base,
                        stack,
                        buffers,
                        watch_state,
                        control_sock,
                    )?;
                }
                FastStmt::BufSetI32 { buf, offset, val } => {
                    let ptr = resolve_fast_int(*buf, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if off < 0 {
                        return Err(RtError::Io(format!("buf_set_i32 negative offset {off}")));
                    }
                    let v = resolve_fast_int(*val, base, stack, &prog.cstrings) as i32;
                    buffers.set_i32(ptr, off as usize, v)?;
                }
                FastStmt::BufSetI64 { buf, offset, val } => {
                    let ptr = resolve_fast_int(*buf, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if off < 0 {
                        return Err(RtError::Io(format!("buf_set_i64 negative offset {off}")));
                    }
                    let v = resolve_fast_int(*val, base, stack, &prog.cstrings);
                    buffers.set_i64(ptr, off as usize, v)?;
                }
                FastStmt::BufSetU8 { buf, offset, val } => {
                    let ptr = resolve_fast_int(*buf, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if off < 0 {
                        return Err(RtError::Io(format!("buf_set_u8 negative offset {off}")));
                    }
                    let v = (resolve_fast_int(*val, base, stack, &prog.cstrings) & 0xFF) as u8;
                    buffers.set_u8(ptr, off as usize, v)?;
                }
                FastStmt::PtrWriteU8 { ptr, offset, val } => {
                    let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if ptr_base != 0 && off >= 0 {
                        let v = (resolve_fast_int(*val, base, stack, &prog.cstrings) & 0xFF) as u8;
                        // SAFETY: Caller passes writable pointer from C FFI (e.g. malloc) or buf_alloc.
                        #[allow(unsafe_code)]
                        unsafe {
                            *((ptr_base as *mut u8).add(off as usize)) = v;
                        }
                    }
                }
                FastStmt::PtrWriteU16 { ptr, offset, val } => {
                    let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if ptr_base != 0 && off >= 0 {
                        let v = resolve_fast_int(*val, base, stack, &prog.cstrings) as u16;
                        // SAFETY: Caller passes writable pointer from C FFI or buf_alloc; unaligned write is safe.
                        #[allow(unsafe_code)]
                        unsafe {
                            ((ptr_base as *mut u8).add(off as usize) as *mut u16)
                                .write_unaligned(v);
                        }
                    }
                }
                FastStmt::PtrWriteI32 { ptr, offset, val } => {
                    let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if ptr_base != 0 && off >= 0 {
                        let v = resolve_fast_int(*val, base, stack, &prog.cstrings) as i32;
                        // SAFETY: Caller passes writable pointer from C FFI or buf_alloc; unaligned write is safe.
                        #[allow(unsafe_code)]
                        unsafe {
                            ((ptr_base as *mut u8).add(off as usize) as *mut i32)
                                .write_unaligned(v);
                        }
                    }
                }
                FastStmt::PtrWriteU32 { ptr, offset, val } => {
                    let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if ptr_base != 0 && off >= 0 {
                        let v = resolve_fast_int(*val, base, stack, &prog.cstrings) as u32;
                        // SAFETY: Caller passes writable pointer from C FFI or buf_alloc; unaligned write is safe.
                        #[allow(unsafe_code)]
                        unsafe {
                            ((ptr_base as *mut u8).add(off as usize) as *mut u32)
                                .write_unaligned(v);
                        }
                    }
                }
                FastStmt::PtrWriteI64 { ptr, offset, val } => {
                    let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    if ptr_base != 0 && off >= 0 {
                        let v = resolve_fast_int(*val, base, stack, &prog.cstrings);
                        // SAFETY: Caller passes writable pointer from C FFI or buf_alloc; unaligned write is safe.
                        #[allow(unsafe_code)]
                        unsafe {
                            ((ptr_base as *mut u8).add(off as usize) as *mut i64)
                                .write_unaligned(v);
                        }
                    }
                }
                FastStmt::AtomicStoreI64 { ptr, offset, val } => {
                    let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    let addr = ptr_base.wrapping_add(off as usize);
                    if ptr_base == 0 || (addr & 7) != 0 {
                        return Err(RtError::Io(format!(
                            "atomic_store_i64 requires non-null 8-byte aligned pointer, got 0x{addr:x}"
                        )));
                    }
                    let v = resolve_fast_int(*val, base, stack, &prog.cstrings);
                    #[allow(unsafe_code)]
                    unsafe {
                        let a = std::sync::atomic::AtomicI64::from_ptr(addr as *mut i64);
                        a.store(v, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                FastStmt::AtomicStoreU32 { ptr, offset, val } => {
                    let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                    let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                    let addr = ptr_base.wrapping_add(off as usize);
                    if ptr_base == 0 || (addr & 3) != 0 {
                        return Err(RtError::Io(format!(
                            "atomic_store_u32 requires non-null 4-byte aligned pointer, got 0x{addr:x}"
                        )));
                    }
                    let v = resolve_fast_int(*val, base, stack, &prog.cstrings) as u32;
                    #[allow(unsafe_code)]
                    unsafe {
                        let a = std::sync::atomic::AtomicU32::from_ptr(addr as *mut u32);
                        a.store(v, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                FastStmt::AtomicFence => {
                    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
                }
                FastStmt::ArrSet {
                    arr,
                    idx,
                    val,
                    elem_size,
                } => {
                    let a = resolve_fast_int(*arr, base, stack, &prog.cstrings) as usize;
                    let i = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                    let v = resolve_fast_int(*val, base, stack, &prog.cstrings);
                    if a != 0 && i >= 0 {
                        #[allow(unsafe_code)]
                        unsafe {
                            let len = std::ptr::read_unaligned((a - 16) as *const i64);
                            if i < len {
                                let addr = a + (i as usize) * (*elem_size as usize);
                                match *elem_size {
                                    1 => *(addr as *mut u8) = (v & 0xFF) as u8,
                                    4 => std::ptr::write_unaligned(addr as *mut i32, v as i32),
                                    _ => std::ptr::write_unaligned(addr as *mut i64, v),
                                }
                            }
                        }
                    }
                }
                FastStmt::MemCopy { dst, src, len } => {
                    let vd = resolve_fast_int(*dst, base, stack, &prog.cstrings);
                    let vs = resolve_fast_int(*src, base, stack, &prog.cstrings);
                    let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_mem_copy(vd, vs, vl);
                }
                FastStmt::MemSet { dst, byte, len } => {
                    let vd = resolve_fast_int(*dst, base, stack, &prog.cstrings);
                    let vb = resolve_fast_int(*byte, base, stack, &prog.cstrings);
                    let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_mem_set(vd, vb, vl);
                }
                FastStmt::BytesPush { buf, ptr, len } => {
                    let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                    let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                    let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_bytes_push(vb, vp, vl);
                }
                FastStmt::BytesPushU8 { buf, byte } => {
                    let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                    let vc = resolve_fast_int(*byte, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_bytes_push_u8(vb, vc);
                }
                FastStmt::BytesPushI64 { buf, val } => {
                    let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                    let vv = resolve_fast_int(*val, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_bytes_push_i64(vb, vv);
                }
                FastStmt::BytesClear { buf } => {
                    let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_bytes_clear(vb);
                }
                FastStmt::BytesSet { buf, idx, byte } => {
                    let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                    let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                    let vc = resolve_fast_int(*byte, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_bytes_set(vb, vi, vc);
                }
                FastStmt::MapSet {
                    map,
                    kptr,
                    klen,
                    vptr,
                    vlen,
                } => {
                    let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                    let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                    let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                    let vvp = resolve_fast_int(*vptr, base, stack, &prog.cstrings);
                    let vvl = resolve_fast_int(*vlen, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_map_set(vm, vkp, vkl, vvp, vvl);
                }
                FastStmt::MapSetI64 {
                    map,
                    kptr,
                    klen,
                    val,
                } => {
                    let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                    let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                    let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                    let vv = resolve_fast_int(*val, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_map_set_i64(vm, vkp, vkl, vv);
                }
                FastStmt::MapClear { map } => {
                    let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_map_clear(vm);
                }
                FastStmt::MapSort { map, mode } => {
                    let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                    let vmode = resolve_fast_int(*mode, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_map_sort(vm, vmode);
                }
                FastStmt::VecPush { vec, val } => {
                    let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                    let vx = resolve_fast_int(*val, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_vec_push(vv, vx);
                }
                FastStmt::VecSet { vec, idx, val } => {
                    let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                    let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                    let vx = resolve_fast_int(*val, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_vec_set(vv, vi, vx);
                }
                FastStmt::VecClear { vec } => {
                    let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_vec_clear(vv);
                }
                FastStmt::VecTrunc { vec, new_len } => {
                    let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                    let vn = resolve_fast_int(*new_len, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_vec_trunc(vv, vn);
                }
                FastStmt::VecSort { vec } => {
                    let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                    ultra_jit::io_jit::ultra_vec_sort(vv);
                }
                FastStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    let branch = if resolve_fast_int(*cond, base, stack, &prog.cstrings) != 0 {
                        body
                    } else {
                        else_body
                    };
                    if !branch.is_empty() {
                        let (v, flow) = self.exec_fast_stmts(
                            prog,
                            branch,
                            base,
                            stack,
                            buffers,
                            watch_state,
                            control_sock,
                        )?;
                        last = v;
                        if !matches!(flow, IoFlow::Next) {
                            return Ok((last, flow));
                        }
                    }
                }
                FastStmt::While { cond, body } => {
                    while resolve_fast_int(*cond, base, stack, &prog.cstrings) != 0 {
                        let (v, flow) = self.exec_fast_stmts(
                            prog,
                            body,
                            base,
                            stack,
                            buffers,
                            watch_state,
                            control_sock,
                        )?;
                        last = v;
                        match flow {
                            IoFlow::Next | IoFlow::Continue => {}
                            IoFlow::Break => break,
                            IoFlow::Return(rv) => return Ok((rv, IoFlow::Return(rv))),
                        }
                    }
                }
                FastStmt::ForRange {
                    slot,
                    start,
                    end,
                    body,
                } => {
                    let s = resolve_fast_int(*start, base, stack, &prog.cstrings);
                    let e = resolve_fast_int(*end, base, stack, &prog.cstrings);
                    let idx = base + (*slot as usize);
                    for i in s..e {
                        stack[idx] = i;
                        let (v, flow) = self.exec_fast_stmts(
                            prog,
                            body,
                            base,
                            stack,
                            buffers,
                            watch_state,
                            control_sock,
                        )?;
                        last = v;
                        match flow {
                            IoFlow::Next | IoFlow::Continue => {}
                            IoFlow::Break => break,
                            IoFlow::Return(rv) => return Ok((rv, IoFlow::Return(rv))),
                        }
                    }
                }
                FastStmt::ForTbl {
                    tbl_idx,
                    slot,
                    body,
                } => {
                    let keys: Vec<i64> = {
                        let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                        snap.tables[*tbl_idx].keys().copied().collect()
                    };
                    let idx = base + (*slot as usize);
                    for k in keys {
                        stack[idx] = k;
                        let (v, flow) = self.exec_fast_stmts(
                            prog,
                            body,
                            base,
                            stack,
                            buffers,
                            watch_state,
                            control_sock,
                        )?;
                        last = v;
                        match flow {
                            IoFlow::Next | IoFlow::Continue => {}
                            IoFlow::Break => break,
                            IoFlow::Return(rv) => return Ok((rv, IoFlow::Return(rv))),
                        }
                    }
                }
            }
        }
        Ok((last, IoFlow::Next))
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn eval_fast_expr(
        &mut self,
        prog: &Rc<CompiledIoProgram>,
        expr: &FastExpr,
        base: usize,
        stack: &mut Vec<i64>,
        buffers: &mut BufPool,
        watch_state: &mut Option<(std::path::PathBuf, Option<SystemTime>, Instant)>,
        #[cfg(unix)] control_sock: Option<&ControlSocket>,
        #[cfg(not(unix))] control_sock: Option<&()>,
    ) -> Result<i64, RtError> {
        match expr {
            FastExpr::Val(a) => Ok(resolve_fast_int(*a, base, stack, &prog.cstrings)),
            FastExpr::Bin { op, a, b } => Ok(runtime_ops::eval_scalar_bin(
                *op,
                resolve_fast_int(*a, base, stack, &prog.cstrings),
                resolve_fast_int(*b, base, stack, &prog.cstrings),
            )),
            FastExpr::Un { op, a } => Ok(runtime_ops::eval_scalar_un(
                *op,
                resolve_fast_int(*a, base, stack, &prog.cstrings),
            )),
            FastExpr::Sel { cond, t, f } => {
                if resolve_fast_int(*cond, base, stack, &prog.cstrings) != 0 {
                    Ok(resolve_fast_int(*t, base, stack, &prog.cstrings))
                } else {
                    Ok(resolve_fast_int(*f, base, stack, &prog.cstrings))
                }
            }
            FastExpr::ExtCall {
                ext_idx,
                ret_ty,
                args,
            } => {
                let mut raw = [0u64; 6];
                let n = args.len();
                if n > 6 {
                    return Err(RtError::Io("FFI calls support at most 6 arguments".into()));
                }
                for (i, a) in args.iter().enumerate() {
                    raw[i] = match *a {
                        FastArg::Lit(v) => v as u64,
                        FastArg::Slot(s) => stack[base + (s as usize)] as u64,
                        FastArg::CStr(ci) => prog.cstrings[ci as usize].as_ptr() as u64,
                    };
                }
                let ptr = prog.ext_ptrs[*ext_idx];
                if !ptr.is_null() {
                    // SAFETY: `ptr` was resolved by `FfiRegistry::resolve` for this `ExtFnDef`.
                    #[allow(unsafe_code)]
                    unsafe {
                        FfiRegistry::call_resolved(ptr, *ret_ty, &raw[..n]).map_err(RtError::Io)
                    }
                } else {
                    let ext = self.active.module.externs[*ext_idx].clone();
                    self.ffi.call(&ext, &raw[..n]).map_err(RtError::Io)
                }
            }
            FastExpr::FnCall {
                native,
                func_name,
                args,
            } => {
                if let Some(nf) = *native {
                    let mut raw = [0i64; 6];
                    for (i, a) in args.iter().enumerate() {
                        raw[i] = resolve_fast_int(*a, base, stack, &prog.cstrings);
                    }
                    Ok(nf.call(&raw[..args.len()])?)
                } else {
                    let mut vals = Vec::with_capacity(args.len());
                    for a in args {
                        vals.push(Value::Scalar(resolve_fast_int(*a, base, stack, &prog.cstrings)));
                    }
                    Ok(self.call_fn(func_name, &vals)?.as_scalar()?)
                }
            }
            FastExpr::StepTx {
                tx_idx,
                tx_name,
                args,
            } => {
                let mut raw = [0i64; 16];
                let n = args.len();
                if n <= raw.len() {
                    for (i, a) in args.iter().enumerate() {
                        raw[i] = resolve_fast_int(*a, base, stack, &prog.cstrings);
                    }
                    if prog.epoch == self.compiled_io.epoch {
                        self.step_by_idx(*tx_idx, &raw[..n])
                    } else {
                        Ok(self.step(tx_name, &raw[..n])?.return_val)
                    }
                } else {
                    let a_vals: Vec<i64> = args
                        .iter()
                        .map(|a| resolve_fast_int(*a, base, stack, &prog.cstrings))
                        .collect();
                    Ok(self.step(tx_name, &a_vals)?.return_val)
                }
            }
            FastExpr::IoCall {
                io_idx,
                io_name,
                args,
            } => {
                let target_idx = if prog.epoch == self.compiled_io.epoch {
                    *io_idx
                } else {
                    self.compiled_io
                        .lookup_idx(io_name)
                        .ok_or_else(|| RtError::UnknownIo(io_name.clone()))?
                };
                let mut raw = [0i64; 16];
                let n = args.len();
                if n <= raw.len() {
                    for (i, a) in args.iter().enumerate() {
                        raw[i] = resolve_fast_int(*a, base, stack, &prog.cstrings);
                    }
                    self.exec_io_by_idx(
                        target_idx,
                        &raw[..n],
                        stack,
                        buffers,
                        watch_state,
                        control_sock,
                    )
                } else {
                    let a_vals: Vec<i64> = args
                        .iter()
                        .map(|a| resolve_fast_int(*a, base, stack, &prog.cstrings))
                        .collect();
                    self.exec_io_by_idx(
                        target_idx,
                        &a_vals,
                        stack,
                        buffers,
                        watch_state,
                        control_sock,
                    )
                }
            }
            FastExpr::BufAlloc { size } => Ok(buffers.alloc(*size)),
            FastExpr::BufGetU32 { buf, offset } => {
                let ptr = resolve_fast_int(*buf, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if off < 0 {
                    return Err(RtError::Io(format!("buf_get_u32 negative offset {off}")));
                }
                buffers.get_u32(ptr, off as usize)
            }
            FastExpr::BufGetI64 { buf, offset } => {
                let ptr = resolve_fast_int(*buf, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if off < 0 {
                    return Err(RtError::Io(format!("buf_get_i64 negative offset {off}")));
                }
                buffers.get_i64(ptr, off as usize)
            }
            FastExpr::BufGetU8 { buf, offset } => {
                let ptr = resolve_fast_int(*buf, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if off < 0 {
                    return Err(RtError::Io(format!("buf_get_u8 negative offset {off}")));
                }
                buffers.get_u8(ptr, off as usize)
            }
            FastExpr::PtrReadU8 { ptr, offset } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if ptr_base == 0 || off < 0 {
                    return Ok(0);
                }
                // SAFETY: Caller passes pointer returned from C FFI (e.g. keyboard state array).
                #[allow(unsafe_code)]
                let byte = unsafe { *((ptr_base as *const u8).add(off as usize)) };
                Ok(i64::from(byte))
            }
            FastExpr::PtrReadU16 { ptr, offset } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if ptr_base == 0 || off < 0 {
                    return Ok(0);
                }
                // SAFETY: Caller passes pointer returned from C FFI or buf_alloc; unaligned read is safe.
                #[allow(unsafe_code)]
                let v = unsafe {
                    ((ptr_base as *const u8).add(off as usize) as *const u16).read_unaligned()
                };
                Ok(i64::from(v))
            }
            FastExpr::PtrReadI32 { ptr, offset } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if ptr_base == 0 || off < 0 {
                    return Ok(0);
                }
                // SAFETY: Caller passes pointer returned from C FFI or buf_alloc; unaligned read is safe.
                #[allow(unsafe_code)]
                let v = unsafe {
                    ((ptr_base as *const u8).add(off as usize) as *const i32).read_unaligned()
                };
                Ok(i64::from(v))
            }
            FastExpr::PtrReadU32 { ptr, offset } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if ptr_base == 0 || off < 0 {
                    return Ok(0);
                }
                // SAFETY: Caller passes pointer returned from C FFI or buf_alloc; unaligned read is safe.
                #[allow(unsafe_code)]
                let v = unsafe {
                    ((ptr_base as *const u8).add(off as usize) as *const u32).read_unaligned()
                };
                Ok(i64::from(v))
            }
            FastExpr::PtrReadI64 { ptr, offset } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                if ptr_base == 0 || off < 0 {
                    return Ok(0);
                }
                // SAFETY: Caller passes pointer returned from C FFI or buf_alloc; unaligned read is safe.
                #[allow(unsafe_code)]
                let v = unsafe {
                    ((ptr_base as *const u8).add(off as usize) as *const i64).read_unaligned()
                };
                Ok(v)
            }
            FastExpr::AtomicLoadI64 { ptr, offset } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                let addr = ptr_base.wrapping_add(off as usize);
                if ptr_base == 0 || (addr & 7) != 0 {
                    return Err(RtError::Io(format!(
                        "atomic_load_i64 requires non-null 8-byte aligned pointer, got 0x{addr:x}"
                    )));
                }
                #[allow(unsafe_code)]
                let v = unsafe {
                    std::sync::atomic::AtomicI64::from_ptr(addr as *mut i64)
                        .load(std::sync::atomic::Ordering::SeqCst)
                };
                Ok(v)
            }
            FastExpr::AtomicLoadU32 { ptr, offset } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                let addr = ptr_base.wrapping_add(off as usize);
                if ptr_base == 0 || (addr & 3) != 0 {
                    return Err(RtError::Io(format!(
                        "atomic_load_u32 requires non-null 4-byte aligned pointer, got 0x{addr:x}"
                    )));
                }
                #[allow(unsafe_code)]
                let v = unsafe {
                    std::sync::atomic::AtomicU32::from_ptr(addr as *mut u32)
                        .load(std::sync::atomic::Ordering::SeqCst)
                };
                Ok(i64::from(v))
            }
            FastExpr::AtomicCasI64 {
                ptr,
                offset,
                expected,
                desired,
            } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                let addr = ptr_base.wrapping_add(off as usize);
                if ptr_base == 0 || (addr & 7) != 0 {
                    return Err(RtError::Io(format!(
                        "atomic_cas_i64 requires non-null 8-byte aligned pointer, got 0x{addr:x}"
                    )));
                }
                let exp = resolve_fast_int(*expected, base, stack, &prog.cstrings);
                let des = resolve_fast_int(*desired, base, stack, &prog.cstrings);
                #[allow(unsafe_code)]
                let prev = unsafe {
                    match std::sync::atomic::AtomicI64::from_ptr(addr as *mut i64)
                        .compare_exchange(
                            exp,
                            des,
                            std::sync::atomic::Ordering::SeqCst,
                            std::sync::atomic::Ordering::SeqCst,
                        ) {
                        Ok(p) | Err(p) => p,
                    }
                };
                Ok(prev)
            }
            FastExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
                let ptr_base = resolve_fast_int(*ptr, base, stack, &prog.cstrings) as usize;
                let off = resolve_fast_int(*offset, base, stack, &prog.cstrings);
                let addr = ptr_base.wrapping_add(off as usize);
                if ptr_base == 0 || (addr & 7) != 0 {
                    return Err(RtError::Io(format!(
                        "atomic_fetch_add_i64 requires non-null 8-byte aligned pointer, got 0x{addr:x}"
                    )));
                }
                let d = resolve_fast_int(*delta, base, stack, &prog.cstrings);
                #[allow(unsafe_code)]
                let prev = unsafe {
                    std::sync::atomic::AtomicI64::from_ptr(addr as *mut i64)
                        .fetch_add(d, std::sync::atomic::Ordering::SeqCst)
                };
                Ok(prev)
            }
            FastExpr::ThreadSpawn { io_idx, arg } => {
                let a = resolve_fast_int(*arg, base, stack, &prog.cstrings);
                Ok(self.spawn_thread_by_idx(*io_idx, a))
            }
            FastExpr::ThreadJoin { tid } => {
                let t = resolve_fast_int(*tid, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_thread_join(t))
            }
            FastExpr::CpuCount => Ok(ultra_jit::io_jit::ultra_cpu_count()),
            FastExpr::RegGet { reg_idx } => {
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                Ok(snap.regs[*reg_idx])
            }
            FastExpr::TblHas { tbl_idx, id } => {
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                let key = resolve_fast_int(*id, base, stack, &prog.cstrings);
                Ok(i64::from(snap.tables[*tbl_idx].contains_key(&key)))
            }
            FastExpr::TblGet { tbl_idx, id, col } => {
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                let key = resolve_fast_int(*id, base, stack, &prog.cstrings);
                Ok(snap.tables[*tbl_idx]
                    .get(&key)
                    .and_then(|row| row.get(*col))
                    .copied()
                    .unwrap_or(0))
            }
            FastExpr::TblCount { tbl_idx } => {
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                Ok(snap.tables[*tbl_idx].len() as i64)
            }
            FastExpr::RelCount { rel_idx } => {
                let snap = self.state.as_ref().ok_or(RtError::NoState)?;
                Ok(snap.rels[*rel_idx].len() as i64)
            }
            FastExpr::ArgCount => Ok(self.cli_args.len() as i64),
            FastExpr::ArgLen { index } => {
                let idx = resolve_fast_int(*index, base, stack, &prog.cstrings);
                if idx < 0 {
                    return Ok(0);
                }
                Ok(self
                    .cli_args
                    .get(idx as usize)
                    .map_or(0, |s| s.as_bytes().len() as i64))
            }
            FastExpr::ArgPtr { index } => {
                let idx = resolve_fast_int(*index, base, stack, &prog.cstrings);
                if idx < 0 {
                    return Ok(0);
                }
                Ok(self
                    .cli_args
                    .get(idx as usize)
                    .map_or(0, |s| s.as_ptr() as usize as i64))
            }
            FastExpr::ConstGet { const_idx, idx } => {
                let i = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                let vals = &self.active.module.consts[*const_idx].values;
                let clamped = i.clamp(0, (vals.len().saturating_sub(1)) as i64) as usize;
                Ok(vals[clamped])
            }
            FastExpr::ConstLen { len } => Ok(*len),
            FastExpr::MemEq { a, b, len } => {
                let va = resolve_fast_int(*a, base, stack, &prog.cstrings);
                let vb = resolve_fast_int(*b, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_eq(va, vb, vl))
            }
            FastExpr::MemFind {
                hay,
                hlen,
                needle,
                nlen,
            } => {
                let vh = resolve_fast_int(*hay, base, stack, &prog.cstrings);
                let vhl = resolve_fast_int(*hlen, base, stack, &prog.cstrings);
                let vn = resolve_fast_int(*needle, base, stack, &prog.cstrings);
                let vnl = resolve_fast_int(*nlen, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_find(vh, vhl, vn, vnl))
            }
            FastExpr::FmtI64 { val, dst, cap } => {
                let vv = resolve_fast_int(*val, base, stack, &prog.cstrings);
                let vd = resolve_fast_int(*dst, base, stack, &prog.cstrings);
                let vc = resolve_fast_int(*cap, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_fmt_i64(vv, vd, vc))
            }
            FastExpr::ParseI64 { ptr, len } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_parse_i64(vp, vl))
            }
            FastExpr::MemFindU8 { ptr, len, byte } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let vb = resolve_fast_int(*byte, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_find_u8(vp, vl, vb))
            }
            FastExpr::MemCountU8 { ptr, len, byte } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let vb = resolve_fast_int(*byte, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_count_u8(vp, vl, vb))
            }
            FastExpr::MemCountClass {
                ptr,
                len,
                const_idx,
            } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let lut_ptr = self.active.module.consts[*const_idx].values.as_ptr() as usize as i64;
                Ok(ultra_jit::io_jit::ultra_mem_count_class(vp, vl, lut_ptr))
            }
            FastExpr::MemCountRuns {
                ptr,
                len,
                const_idx,
                init_in,
            } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let lut_ptr = self.active.module.consts[*const_idx].values.as_ptr() as usize as i64;
                let vin = resolve_fast_int(*init_in, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_count_runs(vp, vl, lut_ptr, vin))
            }
            FastExpr::ArrAlloc { elem_size, len } => {
                let lv = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(buffers.alloc_array(usize::from(*elem_size), lv))
            }
            FastExpr::ArrGet {
                arr,
                idx,
                elem_size,
            } => {
                let a = resolve_fast_int(*arr, base, stack, &prog.cstrings) as usize;
                let i = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                if a == 0 || i < 0 {
                    return Ok(0);
                }
                #[allow(unsafe_code)]
                let val = unsafe {
                    let len = std::ptr::read_unaligned((a - 16) as *const i64);
                    if i >= len {
                        0
                    } else {
                        let addr = a + (i as usize) * (*elem_size as usize);
                        match *elem_size {
                            1 => i64::from(*(addr as *const u8)),
                            4 => i64::from(std::ptr::read_unaligned(addr as *const i32)),
                            _ => std::ptr::read_unaligned(addr as *const i64),
                        }
                    }
                };
                Ok(val)
            }
            FastExpr::ArrLen { arr } => {
                let a = resolve_fast_int(*arr, base, stack, &prog.cstrings) as usize;
                if a == 0 {
                    return Ok(0);
                }
                #[allow(unsafe_code)]
                let len = unsafe { std::ptr::read_unaligned((a - 16) as *const i64) };
                Ok(len)
            }
            FastExpr::MemFindClass {
                ptr,
                len,
                const_idx,
            } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let lut_ptr = self.active.module.consts[*const_idx].values.as_ptr() as usize as i64;
                Ok(ultra_jit::io_jit::ultra_mem_find_class(vp, vl, lut_ptr))
            }
            FastExpr::MemHash { ptr, len } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_hash(vp, vl))
            }
            FastExpr::MemCrc32 { ptr, len, seed } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let vs = resolve_fast_int(*seed, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_crc32(vp, vl, vs))
            }
            FastExpr::MemSha256 { ptr, len } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_sha256(vp, vl))
            }
            FastExpr::MemCompress { ptr, len, mode } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let vm = resolve_fast_int(*mode, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_compress(vp, vl, vm))
            }
            FastExpr::MemDecompress { ptr, len, mode } => {
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                let vm = resolve_fast_int(*mode, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_decompress(vp, vl, vm))
            }
            FastExpr::BytesNew { cap } => {
                let vc = resolve_fast_int(*cap, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_bytes_new(vc))
            }
            FastExpr::BytesPtr { buf } => {
                let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_bytes_ptr(vb))
            }
            FastExpr::BytesLen { buf } => {
                let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_bytes_len(vb))
            }
            FastExpr::BytesGet { buf, idx } => {
                let vb = resolve_fast_int(*buf, base, stack, &prog.cstrings);
                let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_bytes_get(vb, vi))
            }
            FastExpr::MapNew => Ok(ultra_jit::io_jit::ultra_map_new()),
            FastExpr::MapGetPtr { map, kptr, klen } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_get_ptr(vm, vkp, vkl))
            }
            FastExpr::MapGetLen { map, kptr, klen } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_get_len(vm, vkp, vkl))
            }
            FastExpr::MapGetI64 {
                map,
                kptr,
                klen,
                default,
            } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                let vd = resolve_fast_int(*default, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_get_i64(vm, vkp, vkl, vd))
            }
            FastExpr::MapHas { map, kptr, klen } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_has(vm, vkp, vkl))
            }
            FastExpr::MapDel { map, kptr, klen } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_del(vm, vkp, vkl))
            }
            FastExpr::MapLen { map } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_len(vm))
            }
            FastExpr::MapKeyPtr { map, idx } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_key_ptr(vm, vi))
            }
            FastExpr::MapKeyLen { map, idx } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_key_len(vm, vi))
            }
            FastExpr::MapValPtr { map, idx } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_val_ptr(vm, vi))
            }
            FastExpr::MapValLen { map, idx } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_val_len(vm, vi))
            }
            FastExpr::MapValI64 { map, idx } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_val_i64(vm, vi))
            }
            FastExpr::IoWrite { fd, ptr, len } => {
                let vf = resolve_fast_int(*fd, base, stack, &prog.cstrings);
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_io_write(vf, vp, vl))
            }
            FastExpr::IoRead { fd, ptr, cap } => {
                let vf = resolve_fast_int(*fd, base, stack, &prog.cstrings);
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vc = resolve_fast_int(*cap, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_io_read(vf, vp, vc))
            }
            FastExpr::IoReadAll { fd } => {
                let vf = resolve_fast_int(*fd, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_io_read_all(vf))
            }
            FastExpr::IoClose { fd } => {
                let vf = resolve_fast_int(*fd, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_io_close(vf))
            }
            FastExpr::IoSetNonblock { fd, flag } => {
                let vf = resolve_fast_int(*fd, base, stack, &prog.cstrings);
                let vflag = resolve_fast_int(*flag, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_io_set_nonblock(vf, vflag))
            }
            FastExpr::IoPoll {
                fds,
                ready,
                timeout_ms,
            } => {
                let vfds = resolve_fast_int(*fds, base, stack, &prog.cstrings);
                let vready = resolve_fast_int(*ready, base, stack, &prog.cstrings);
                let vto = resolve_fast_int(*timeout_ms, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_io_poll(vfds, vready, vto))
            }
            FastExpr::TcpListen { port } => {
                let vp = resolve_fast_int(*port, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_tcp_listen(vp))
            }
            FastExpr::TcpPort { fd } => {
                let vf = resolve_fast_int(*fd, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_tcp_port(vf))
            }
            FastExpr::TcpAccept { fd } => {
                let vf = resolve_fast_int(*fd, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_tcp_accept(vf))
            }
            FastExpr::TcpConnect {
                host_ptr,
                host_len,
                port,
            } => {
                let vhp = resolve_fast_int(*host_ptr, base, stack, &prog.cstrings);
                let vhl = resolve_fast_int(*host_len, base, stack, &prog.cstrings);
                let vp = resolve_fast_int(*port, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_tcp_connect(vhp, vhl, vp))
            }
            FastExpr::FileRead { path_ptr, path_len } => {
                let vp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_file_read(vp, vl))
            }
            FastExpr::DirList { path_ptr, path_len } => {
                let vp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_dir_list(vp, vl))
            }
            FastExpr::DirListTyped { path_ptr, path_len } => {
                let vp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_dir_list_typed(vp, vl))
            }
            FastExpr::PathStat { path_ptr, path_len } => {
                let vp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_path_stat(vp, vl))
            }
            FastExpr::DirCreate { path_ptr, path_len } => {
                let vp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_dir_create(vp, vl))
            }
            FastExpr::PathRemove { path_ptr, path_len } => {
                let vp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_path_remove(vp, vl))
            }
            FastExpr::PathRename {
                old_ptr,
                old_len,
                new_ptr,
                new_len,
            } => {
                let vop = resolve_fast_int(*old_ptr, base, stack, &prog.cstrings);
                let vol = resolve_fast_int(*old_len, base, stack, &prog.cstrings);
                let vnp = resolve_fast_int(*new_ptr, base, stack, &prog.cstrings);
                let vnl = resolve_fast_int(*new_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_path_rename(vop, vol, vnp, vnl))
            }
            FastExpr::EnvGet { name_ptr, name_len } => {
                let vp = resolve_fast_int(*name_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*name_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_env_get(vp, vl))
            }
            FastExpr::ProcExec {
                cmd_ptr,
                cmd_len,
                out_buf,
            } => {
                let vp = resolve_fast_int(*cmd_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*cmd_len, base, stack, &prog.cstrings);
                let vo = resolve_fast_int(*out_buf, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_proc_exec(vp, vl, vo))
            }
            FastExpr::ReCompile { pat_ptr, pat_len, flags } => {
                let vp = resolve_fast_int(*pat_ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*pat_len, base, stack, &prog.cstrings);
                let vf = resolve_fast_int(*flags, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_re_compile(vp, vl, vf))
            }
            FastExpr::ReMatch { re, ptr, len } => {
                let vr = resolve_fast_int(*re, base, stack, &prog.cstrings);
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_re_match(vr, vp, vl))
            }
            FastExpr::ReFind { re, ptr, len } => {
                let vr = resolve_fast_int(*re, base, stack, &prog.cstrings);
                let vp = resolve_fast_int(*ptr, base, stack, &prog.cstrings);
                let vl = resolve_fast_int(*len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_re_find(vr, vp, vl))
            }
            FastExpr::FileWrite {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => {
                let vpp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vpl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                let vdp = resolve_fast_int(*data_ptr, base, stack, &prog.cstrings);
                let vdl = resolve_fast_int(*data_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_file_write(vpp, vpl, vdp, vdl))
            }
            FastExpr::FileAppend {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => {
                let vpp = resolve_fast_int(*path_ptr, base, stack, &prog.cstrings);
                let vpl = resolve_fast_int(*path_len, base, stack, &prog.cstrings);
                let vdp = resolve_fast_int(*data_ptr, base, stack, &prog.cstrings);
                let vdl = resolve_fast_int(*data_len, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_file_append(vpp, vpl, vdp, vdl))
            }
            FastExpr::MapAddI64 {
                map,
                kptr,
                klen,
                delta,
            } => {
                let vm = resolve_fast_int(*map, base, stack, &prog.cstrings);
                let vkp = resolve_fast_int(*kptr, base, stack, &prog.cstrings);
                let vkl = resolve_fast_int(*klen, base, stack, &prog.cstrings);
                let vd = resolve_fast_int(*delta, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_map_add_i64(vm, vkp, vkl, vd))
            }
            FastExpr::ClockNs => Ok(ultra_jit::io_jit::ultra_clock_ns()),
            FastExpr::SleepUs { us } => {
                let vu = resolve_fast_int(*us, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_sleep_us(vu))
            }
            FastExpr::MemCmp { a, alen, b, blen } => {
                let va = resolve_fast_int(*a, base, stack, &prog.cstrings);
                let val = resolve_fast_int(*alen, base, stack, &prog.cstrings);
                let vb = resolve_fast_int(*b, base, stack, &prog.cstrings);
                let vbl = resolve_fast_int(*blen, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_cmp(va, val, vb, vbl))
            }
            FastExpr::MemCmpCi { a, alen, b, blen } => {
                let va = resolve_fast_int(*a, base, stack, &prog.cstrings);
                let val = resolve_fast_int(*alen, base, stack, &prog.cstrings);
                let vb = resolve_fast_int(*b, base, stack, &prog.cstrings);
                let vbl = resolve_fast_int(*blen, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_mem_cmp_ci(va, val, vb, vbl))
            }
            FastExpr::VecNew { cap } => {
                let vc = resolve_fast_int(*cap, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_vec_new(vc))
            }
            FastExpr::VecGet { vec, idx } => {
                let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                let vi = resolve_fast_int(*idx, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_vec_get(vv, vi))
            }
            FastExpr::VecPop { vec } => {
                let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_vec_pop(vv))
            }
            FastExpr::VecLen { vec } => {
                let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_vec_len(vv))
            }
            FastExpr::VecPtr { vec } => {
                let vv = resolve_fast_int(*vec, base, stack, &prog.cstrings);
                Ok(ultra_jit::io_jit::ultra_vec_ptr(vv))
            }
            FastExpr::HotswapPoll => Ok(self.poll_hotswap(watch_state, control_sock)),
        }
    }

    fn poll_hotswap(
        &mut self,
        watch_state: &mut Option<(std::path::PathBuf, Option<SystemTime>, Instant)>,
        #[cfg(unix)] control_sock: Option<&ControlSocket>,
        #[cfg(not(unix))] control_sock: Option<&()>,
    ) -> i64 {
        let mut swapped = false;
        #[cfg(unix)]
        if let Some(sock) = control_sock
            && sock.poll(self)
        {
            swapped = true;
        }
        #[cfg(not(unix))]
        let _ = control_sock;
        if let Some((path, last_stamp, last_check)) = watch_state.as_mut()
            && last_check.elapsed().as_millis() >= 100
        {
            *last_check = Instant::now();
            let cur_stamp = path_watch_stamp(path);
            if cur_stamp != *last_stamp {
                *last_stamp = cur_stamp;
                match self.hotswap_path(path, ModelCheckConfig::default()) {
                    Ok(rep) => {
                        eprintln!(
                            "[ultra hotswap] OK epoch={} {} -> {} (mc:{} states, {}us)",
                            rep.epoch,
                            rep.prev_hash.unwrap_or_default(),
                            rep.new_hash,
                            rep.model_check.states_explored,
                            rep.total_us
                        );
                        swapped = true;
                    }
                    Err(e) => {
                        eprintln!(
                            "[ultra hotswap] REJECTED (kept live epoch {}): {e}",
                            self.epoch
                        );
                    }
                }
            }
        }
        i64::from(swapped)
    }
}

struct NativeHostCtx<'a> {
    rt: &'a mut LiveRuntime,
    prog: Rc<CompiledIoProgram>,
    stack: &'a mut Vec<i64>,
    buffers: &'a mut BufPool,
    watch_state: &'a mut Option<(std::path::PathBuf, Option<SystemTime>, Instant)>,
    #[cfg(unix)]
    control_sock: Option<&'a ControlSocket>,
    #[cfg(not(unix))]
    control_sock: Option<&'a ()>,
    for_tbl_stack: Vec<Vec<i64>>,
    err: Option<RtError>,
}

static HOST_VTABLE: IoHostVtable = IoHostVtable {
    reg_get: cb_reg_get,
    tbl_has: cb_tbl_has,
    tbl_get: cb_tbl_get,
    tbl_count: cb_tbl_count,
    rel_count: cb_rel_count,
    step_tx: cb_step_tx,
    ext_call: cb_ext_call,
    io_call: cb_io_call,
    fn_call: cb_fn_call,
    buf_alloc: cb_buf_alloc,
    buf_op: cb_buf_op,
    arg_op: cb_arg_op,
    hotswap_poll: cb_hotswap_poll,
    for_tbl_begin: cb_for_tbl_begin,
    for_tbl_end: cb_for_tbl_end,
};

#[inline]
#[allow(unsafe_code)]
unsafe fn host_ctx<'a>(raw: *mut std::ffi::c_void) -> &'a mut NativeHostCtx<'a> {
    unsafe { &mut *(raw.cast::<NativeHostCtx<'a>>()) }
}

extern "C" fn cb_reg_get(raw: *mut std::ffi::c_void, reg_idx: usize) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    let Some(snap) = ctx.rt.state.as_ref() else {
        ctx.err = Some(RtError::NoState);
        return 0;
    };
    if ctx.prog.epoch == ctx.rt.compiled_io.epoch {
        snap.regs[reg_idx]
    } else if let Some(schema) = ctx.rt.active.module.state.as_ref()
        && let Some(name) = ctx.prog.reg_names.get(reg_idx)
        && let Some(i) = schema.regs.iter().position(|r| r.name == *name)
    {
        snap.regs[i]
    } else {
        0
    }
}

#[inline]
fn resolve_live_tbl_idx(ctx: &NativeHostCtx<'_>, tbl_idx: usize) -> Option<usize> {
    if ctx.prog.epoch == ctx.rt.compiled_io.epoch {
        Some(tbl_idx)
    } else {
        let schema = ctx.rt.active.module.state.as_ref()?;
        let name = ctx.prog.tbl_names.get(tbl_idx)?;
        schema.tables.iter().position(|t| t.name == *name)
    }
}

extern "C" fn cb_tbl_has(raw: *mut std::ffi::c_void, tbl_idx: usize, id: i64) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    let Some(snap) = ctx.rt.state.as_ref() else {
        ctx.err = Some(RtError::NoState);
        return 0;
    };
    let Some(i) = resolve_live_tbl_idx(ctx, tbl_idx) else {
        return 0;
    };
    i64::from(snap.tables[i].contains_key(&id))
}

extern "C" fn cb_tbl_get(raw: *mut std::ffi::c_void, tbl_idx: usize, id: i64, col: usize) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    let Some(snap) = ctx.rt.state.as_ref() else {
        ctx.err = Some(RtError::NoState);
        return 0;
    };
    let Some(i) = resolve_live_tbl_idx(ctx, tbl_idx) else {
        return 0;
    };
    snap.tables[i]
        .get(&id)
        .and_then(|row| row.get(col))
        .copied()
        .unwrap_or(0)
}

extern "C" fn cb_tbl_count(raw: *mut std::ffi::c_void, tbl_idx: usize) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    let Some(snap) = ctx.rt.state.as_ref() else {
        ctx.err = Some(RtError::NoState);
        return 0;
    };
    let Some(i) = resolve_live_tbl_idx(ctx, tbl_idx) else {
        return 0;
    };
    snap.tables[i].len() as i64
}

extern "C" fn cb_rel_count(raw: *mut std::ffi::c_void, rel_idx: usize) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    let Some(snap) = ctx.rt.state.as_ref() else {
        ctx.err = Some(RtError::NoState);
        return 0;
    };
    let idx = if ctx.prog.epoch == ctx.rt.compiled_io.epoch {
        Some(rel_idx)
    } else {
        ctx.rt.active.module.state.as_ref().and_then(|s| {
            let name = ctx.prog.rel_names.get(rel_idx)?;
            s.rels.iter().position(|r| r.name == *name)
        })
    };
    idx.map_or(0, |i| snap.rels[i].len() as i64)
}

extern "C" fn cb_step_tx(
    raw: *mut std::ffi::c_void,
    tx_idx: usize,
    args_ptr: *const i64,
    nargs: usize,
) -> i64 {
    #[allow(unsafe_code)]
    let (ctx, args) = unsafe {
        (
            host_ctx(raw),
            if nargs == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(args_ptr, nargs)
            },
        )
    };
    if ctx.err.is_some() {
        return 0;
    }
    let res = if ctx.prog.epoch == ctx.rt.compiled_io.epoch {
        ctx.rt.step_by_idx(tx_idx, args)
    } else if let Some(name) = ctx.prog.tx_names.get(tx_idx).cloned() {
        ctx.rt.step(&name, args).map(|o| o.return_val)
    } else {
        Err(RtError::UnknownTx(format!("tx#{tx_idx}")))
    };
    match res {
        Ok(v) => v,
        Err(e) => {
            ctx.err = Some(e);
            0
        }
    }
}

extern "C" fn cb_ext_call(
    raw: *mut std::ffi::c_void,
    ext_idx: usize,
    args_ptr: *const i64,
    nargs: usize,
) -> i64 {
    #[allow(unsafe_code)]
    let (ctx, args) = unsafe {
        (
            host_ctx(raw),
            if nargs == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(args_ptr.cast::<u64>(), nargs)
            },
        )
    };
    if ctx.err.is_some() {
        return 0;
    }
    let ptr = ctx.prog.ext_ptrs[ext_idx];
    let ret_ty = ctx.prog.ext_ret_tys[ext_idx];
    let res = if !ptr.is_null() {
        #[allow(unsafe_code)]
        unsafe {
            FfiRegistry::call_resolved(ptr, ret_ty, args).map_err(RtError::Io)
        }
    } else {
        let ext = ctx.rt.active.module.externs[ext_idx].clone();
        ctx.rt.ffi.call(&ext, args).map_err(RtError::Io)
    };
    match res {
        Ok(v) => v,
        Err(e) => {
            ctx.err = Some(e);
            0
        }
    }
}

extern "C" fn cb_io_call(
    raw: *mut std::ffi::c_void,
    io_idx: usize,
    args_ptr: *const i64,
    nargs: usize,
) -> i64 {
    #[allow(unsafe_code)]
    let (ctx, args) = unsafe {
        (
            host_ctx(raw),
            if nargs == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(args_ptr, nargs)
            },
        )
    };
    if ctx.err.is_some() {
        return 0;
    }
    let target_idx = if ctx.prog.epoch == ctx.rt.compiled_io.epoch {
        io_idx
    } else {
        let name = &ctx.prog.routines[io_idx].name;
        match ctx.rt.compiled_io.lookup_idx(name) {
            Some(i) => i,
            None => {
                ctx.err = Some(RtError::UnknownIo(name.clone()));
                return 0;
            }
        }
    };
    let live_prog = Rc::clone(&ctx.rt.compiled_io);
    let routine = &live_prog.routines[target_idx];
    if let Some(native_fn) = routine.native {
        return native_fn(args.as_ptr());
    }
    let mut eff_fn = routine.native_eff.get();
    if eff_fn.is_none() {
        let calls = routine.call_count.get().saturating_add(1);
        routine.call_count.set(calls);
        if calls >= 256
            && let Some(compiled) = ctx
                .rt
                .jit
                .compile_single_effectful_io(&ctx.rt.active, &routine.name)
        {
            routine.native_eff.set(Some(compiled));
            eff_fn = Some(compiled);
        }
    }
    if let Some(native_eff) = eff_fn {
        let reclaim = !routine.allocs_escape;
        let buf_mark = ctx.buffers.len();
        let col_mark = ultra_jit::io_jit::ultra_collections_mark();
        let prev_prog = std::mem::replace(&mut ctx.prog, live_prog);
        let ret = native_eff(raw, &HOST_VTABLE, args.as_ptr());
        ctx.prog = prev_prog;
        if ctx.err.is_some() {
            if reclaim {
                ctx.buffers.reclaim_since(buf_mark, 0);
                ultra_jit::io_jit::ultra_collections_reclaim(col_mark, 0);
            }
            return 0;
        }
        if reclaim {
            ctx.buffers.reclaim_since(buf_mark, ret);
            ultra_jit::io_jit::ultra_collections_reclaim(col_mark, ret);
        }
        return ret;
    }
    match ctx.rt.exec_io_by_idx(
        target_idx,
        args,
        ctx.stack,
        ctx.buffers,
        ctx.watch_state,
        ctx.control_sock,
    ) {
        Ok(v) => v,
        Err(e) => {
            ctx.err = Some(e);
            0
        }
    }
}

extern "C" fn cb_fn_call(
    raw: *mut std::ffi::c_void,
    fn_idx: usize,
    args_ptr: *const i64,
    nargs: usize,
) -> i64 {
    #[allow(unsafe_code)]
    let (ctx, args) = unsafe {
        (
            host_ctx(raw),
            if nargs == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(args_ptr, nargs)
            },
        )
    };
    if ctx.err.is_some() {
        return 0;
    }
    let Some(name) = ctx.prog.fn_names.get(fn_idx).cloned() else {
        return 0;
    };
    let vals: Vec<Value> = args.iter().copied().map(Value::Scalar).collect();
    match ctx.rt.call_fn(&name, &vals).and_then(|v| Ok(v.as_scalar()?)) {
        Ok(v) => v,
        Err(e) => {
            ctx.err = Some(e);
            0
        }
    }
}

extern "C" fn cb_buf_alloc(raw: *mut std::ffi::c_void, size: usize) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    ctx.buffers.alloc(size)
}

extern "C" fn cb_buf_op(
    raw: *mut std::ffi::c_void,
    kind: u32,
    buf_ptr: i64,
    off: i64,
    val: i64,
) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    if kind == 6 {
        return ctx.buffers.alloc_array(buf_ptr.max(1) as usize, off);
    }
    if kind == 10 {
        let target_idx = if ctx.prog.epoch == ctx.rt.compiled_io.epoch {
            buf_ptr as usize
        } else {
            let name = &ctx.prog.routines[buf_ptr as usize].name;
            match ctx.rt.compiled_io.lookup_idx(name) {
                Some(i) => i,
                None => return 0,
            }
        };
        return ctx.rt.spawn_thread_by_idx(target_idx, off);
    }
    if off < 0 {
        ctx.err = Some(RtError::Io(format!("buf_op negative offset {off}")));
        return 0;
    }
    let ptr = buf_ptr as usize;
    let uoff = off as usize;
    let res = match kind {
        0 => ctx.buffers.set_i32(ptr, uoff, val as i32).map(|()| 0),
        1 => ctx.buffers.set_i64(ptr, uoff, val).map(|()| 0),
        2 => ctx.buffers.set_u8(ptr, uoff, (val & 0xFF) as u8).map(|()| 0),
        3 => ctx.buffers.get_u32(ptr, uoff),
        4 => ctx.buffers.get_i64(ptr, uoff),
        5 => ctx.buffers.get_u8(ptr, uoff),
        _ => Err(RtError::Io(format!("unknown buf_op kind {kind}"))),
    };
    match res {
        Ok(v) => v,
        Err(e) => {
            ctx.err = Some(e);
            0
        }
    }
}

extern "C" fn cb_arg_op(raw: *mut std::ffi::c_void, kind: u32, idx: i64) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    match kind {
        0 => ctx.rt.cli_args.len() as i64,
        1 => {
            if idx < 0 {
                0
            } else {
                ctx.rt
                    .cli_args
                    .get(idx as usize)
                    .map_or(0, |s| s.as_bytes().len() as i64)
            }
        }
        2 => {
            if idx < 0 {
                0
            } else {
                ctx.rt
                    .cli_args
                    .get(idx as usize)
                    .map_or(0, |s| s.as_ptr() as usize as i64)
            }
        }
        _ => 0,
    }
}

extern "C" fn cb_hotswap_poll(raw: *mut std::ffi::c_void) -> i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    if ctx.err.is_some() {
        return 0;
    }
    ctx.rt.poll_hotswap(ctx.watch_state, ctx.control_sock)
}

extern "C" fn cb_for_tbl_begin(
    raw: *mut std::ffi::c_void,
    tbl_idx: usize,
    out_len: *mut i64,
) -> *const i64 {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    let keys: Vec<i64> = if ctx.err.is_some() {
        Vec::new()
    } else if let (Some(snap), Some(i)) = (ctx.rt.state.as_ref(), resolve_live_tbl_idx(ctx, tbl_idx)) {
        snap.tables[i].keys().copied().collect()
    } else {
        Vec::new()
    };
    let len = keys.len() as i64;
    ctx.for_tbl_stack.push(keys);
    let ptr = ctx
        .for_tbl_stack
        .last()
        .map_or(std::ptr::null(), Vec::as_ptr);
    #[allow(unsafe_code)]
    unsafe {
        *out_len = len;
    }
    ptr
}

extern "C" fn cb_for_tbl_end(raw: *mut std::ffi::c_void) {
    #[allow(unsafe_code)]
    let ctx = unsafe { host_ctx(raw) };
    ctx.for_tbl_stack.pop();
}

fn path_watch_stamp(path: &Path) -> Option<SystemTime> {
    if path.is_dir() {
        let mut latest: Option<SystemTime> = None;
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension().and_then(|e| e.to_str()) == Some("ultra")
                    && let Ok(m) = p.metadata().and_then(|m| m.modified())
                {
                    latest = Some(latest.map_or(m, |prev| prev.max(m)));
                }
            }
        }
        latest
    } else {
        std::fs::metadata(path).and_then(|m| m.modified()).ok()
    }
}

#[inline]
fn resolve_fast_int(
    arg: FastArg,
    base: usize,
    stack: &[i64],
    cstrings: &[std::ffi::CString],
) -> i64 {
    match arg {
        FastArg::Lit(v) => v,
        FastArg::Slot(s) => stack[base + (s as usize)],
        FastArg::CStr(ci) => cstrings[ci as usize].as_ptr() as usize as i64,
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

fn eval_tx_callee(
    active: &CheckedModule,
    jit: &UltraJit,
    fn_name: &str,
    fn_args: &[i64],
) -> i64 {
    if let Some(cname) = fn_name.strip_prefix("__const_get:") {
        if let Some(c) = active.module.consts.iter().find(|c| c.name == cname)
            && !c.values.is_empty()
        {
            let i = fn_args
                .first()
                .copied()
                .unwrap_or(0)
                .clamp(0, (c.values.len() - 1) as i64) as usize;
            return c.values[i];
        }
        return 0;
    }
    if let Some(cname) = fn_name.strip_prefix("__const_len:") {
        return active
            .module
            .consts
            .iter()
            .find(|c| c.name == cname)
            .map_or(0, |c| c.values.len() as i64);
    }
    let vals: Vec<Value> = fn_args.iter().copied().map(Value::Scalar).collect();
    jit.run_fn(active, fn_name, &vals)
        .and_then(|v| v.as_scalar())
        .unwrap_or(0)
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
m3 = min m2 1000
reg_set msgs m3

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
