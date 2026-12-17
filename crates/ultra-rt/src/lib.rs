//! Live, atomic hot-swappable runtime for ultralang programs.
//!
//! Keeps bounded live state (`StateSnapshot`) strictly separated from immutable,
//! content-addressed compiled code (`UltraJit`). Agents can hot-swap pure kernels,
//! patch transitions, verify invariants against both the reachable state space and
//! the live state, and roll back atomically at step boundaries.

use serde::{Deserialize, Serialize};
use std::time::Instant;
use thiserror::Error;
use ultra_check::{
    CheckError, CheckedModule, ModelCheckConfig, ModelCheckFailure, ModelCheckProof, StateSnapshot,
    StepOutcome, check_all_invs, check_module, exec_tx_on_snapshot, model_check,
};
use ultra_ir::{ContentHash, ParseError, parse_module};
use ultra_jit::{CompileStats, EvalError, UltraJit, Value};

#[derive(Debug, Error)]
pub enum RtError {
    #[error("parse error: {0}")]
    Parse(#[from] ParseError),
    #[error("check error: {0}")]
    Check(#[from] CheckError),
    #[error("model check failed on `{}`: {} (trace: {:?})", .0.invariant, .0.reason, .0.trace)]
    ModelCheck(ModelCheckFailure),
    #[error("live state violates new invariant `{invariant}`: {reason}")]
    LiveInvariantViolation { invariant: String, reason: String },
    #[error("schema mismatch on code-only hotswap: {0}")]
    SchemaMismatch(String),
    #[error("eval/jit error: {0}")]
    Eval(#[from] EvalError),
    #[error("unknown transaction `{0}`")]
    UnknownTx(String),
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

/// Live running ultralang instance supporting sub-millisecond atomic hot-swaps and rollback.
pub struct LiveRuntime {
    active: CheckedModule,
    active_hash: ContentHash,
    state: Option<StateSnapshot>,
    jit: UltraJit,
    history: Vec<(ContentHash, CheckedModule)>,
    epoch: u64,
    steps_executed: u64,
}

impl LiveRuntime {
    /// Boots a new live runtime from source: parses, checks, model-checks, and JIT-compiles.
    pub fn boot(src: &str, mc_cfg: ModelCheckConfig) -> Result<(Self, SwapReport), RtError> {
        let start = Instant::now();
        let module = parse_module(src)?;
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
                history: Vec::new(),
                epoch: 0,
                steps_executed: 0,
            },
            report,
        ))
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

    /// Calls a pure `fn` kernel in the active revision using native JIT code.
    pub fn call_fn(&self, name: &str, args: &[Value]) -> Result<Value, RtError> {
        Ok(self.jit.run_fn(&self.active, name, args)?)
    }

    /// Executes one atomic bounded transaction step against the live state.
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

    /// Atomically hot-swaps a running program with a new revision while preserving live state.
    ///
    /// Rejects the update without touching live state if parsing, type/range checking,
    /// schema compatibility, bounded model checking, or live-state invariant checking fails.
    pub fn hotswap(
        &mut self,
        new_src: &str,
        mc_cfg: ModelCheckConfig,
    ) -> Result<SwapReport, RtError> {
        let start = Instant::now();
        let module = parse_module(new_src)?;
        let checked = check_module(module)?;

        // Ensure schema compatibility so existing live arena stays valid.
        match (&self.active.module.state, &checked.module.state) {
            (Some(old_s), Some(new_s)) => {
                if old_s.content_hash() != new_s.content_hash() {
                    return Err(RtError::SchemaMismatch(format!(
                        "old schema {} != new schema {} (schema migration required)",
                        old_s.content_hash(),
                        new_s.content_hash()
                    )));
                }
            }
            (None, None) => {}
            _ => {
                return Err(RtError::SchemaMismatch(
                    "cannot add or remove `state` block in a code-only hotswap".into(),
                ));
            }
        }

        // Verify all invariants over the reachable state space.
        let proof = model_check(&checked, mc_cfg).map_err(RtError::ModelCheck)?;

        // Also verify the CURRENT live state satisfies every new invariant!
        if let (Some(schema), Some(live_snap)) = (&checked.module.state, &self.state)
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

    /// Instantly rolls back dispatch to the previous verified revision (O(1), zero recompile).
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

fn bonus (i64) -> i64
add @0 1

tx CONNECT (cid:0..15)
tbl_put clients @0 1

tx JOIN (cid:0..15, ch:0..3)
tbl_has clients @0
guard @2
rel_add members @0 @1

tx SEND (cid:0..15)
tbl_has clients @0
guard @1
reg_get msgs
call bonus @3
reg_set msgs @4

tx DROP (cid:0..15)
rel_del_where members 0 @0
tbl_del clients @0

inv no_ghosts no_dangling members 0 clients
"#;

        let (mut rt, boot_rep) = LiveRuntime::boot(v1, ModelCheckConfig::default()).unwrap();
        assert_eq!(boot_rep.epoch, 0);

        // Run live traffic: client 1 connects, joins ch 0, sends 1 message (msgs -> 1).
        assert!(rt.step("CONNECT", &[1]).unwrap().committed);
        assert!(rt.step("JOIN", &[1, 0]).unwrap().committed);
        assert!(rt.step("SEND", &[1]).unwrap().committed);
        assert_eq!(rt.state().unwrap().regs[0], 1);

        // Attempt a BUGGY hot-swap (DROP forgets rel_del_where): MUST be rejected!
        let buggy = v1.replace("rel_del_where members 0 @0\n", "");
        let err = rt.hotswap(&buggy, ModelCheckConfig::default()).unwrap_err();
        assert!(matches!(err, RtError::ModelCheck(_)));
        assert_eq!(rt.epoch(), 0); // unchanged!

        // Now hot-swap `bonus` to add 10 instead of 1 WHILE RUNNING!
        let v2 = v1.replace("add @0 1", "add @0 10");
        let swap_rep = rt.hotswap(&v2, ModelCheckConfig::default()).unwrap();
        assert_eq!(swap_rep.epoch, 1);
        assert_eq!(swap_rep.newly_compiled_native, 1);

        // Existing client 1 is STILL connected & in ch 0, and next SEND adds 10 -> msgs == 11!
        assert!(rt.step("SEND", &[1]).unwrap().committed);
        assert_eq!(rt.state().unwrap().regs[0], 11);

        // Rollback instantaneously restores +1 behavior while keeping msgs == 11 -> 12!
        let rb = rt.rollback().unwrap();
        assert_eq!(rb.epoch, 2);
        assert!(rt.step("SEND", &[1]).unwrap().committed);
        assert_eq!(rt.state().unwrap().regs[0], 12);
    }
}
