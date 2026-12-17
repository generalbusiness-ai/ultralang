use crate::CheckedModule;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fmt;
use std::time::Instant;
use ultra_ir::{Arg, BinOp, CmpOp, CountTarget, InvKind, RegRhs, StateSchema, TxDef, TxOp, UnOp};

/// Bounded model checking parameters (downscaled finite domain).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ModelCheckConfig {
    /// Maximum parameter domain size explored per transition param (e.g. 2 => values 0..2).
    pub max_param_domain: i64,
    /// Maximum capacity cap for tables/rels/queues during bounded exploration.
    pub max_cap: usize,
    /// Maximum BFS states explored before reporting bounded exploration complete.
    pub max_states: usize,
}

impl Default for ModelCheckConfig {
    fn default() -> Self {
        Self {
            max_param_domain: 2,
            max_cap: 2,
            max_states: 4_096,
        }
    }
}

/// Deterministic, hashable snapshot of a bounded state arena.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StateSnapshot {
    pub regs: Vec<i64>,
    pub tables: Vec<BTreeMap<i64, Vec<i64>>>,
    pub rels: Vec<BTreeSet<Vec<i64>>>,
    pub queues: Vec<VecDeque<i64>>,
}

impl StateSnapshot {
    pub fn initial(schema: &StateSchema) -> Self {
        Self {
            regs: schema.regs.iter().map(|r| r.init).collect(),
            tables: vec![BTreeMap::new(); schema.tables.len()],
            rels: vec![BTreeSet::new(); schema.rels.len()],
            queues: vec![VecDeque::new(); schema.queues.len()],
        }
    }

    pub fn format_compact(&self, schema: &StateSchema) -> String {
        let mut parts = Vec::new();
        for (r, v) in schema.regs.iter().zip(&self.regs) {
            parts.push(format!("{}={}", r.name, v));
        }
        for (t, rows) in schema.tables.iter().zip(&self.tables) {
            parts.push(format!("{}={:?}", t.name, rows));
        }
        for (r, tuples) in schema.rels.iter().zip(&self.rels) {
            let list: Vec<&Vec<i64>> = tuples.iter().collect();
            parts.push(format!("{}={:?}", r.name, list));
        }
        for (q, items) in schema.queues.iter().zip(&self.queues) {
            parts.push(format!("{}={:?}", q.name, items));
        }
        parts.join(", ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceStep {
    pub tx: String,
    pub args: Vec<i64>,
}

impl fmt::Display for TraceStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let args: Vec<String> = self.args.iter().map(ToString::to_string).collect();
        write!(f, "{}({})", self.tx, args.join(", "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCheckProof {
    pub states_explored: usize,
    pub transitions_fired: usize,
    pub invariants_checked: usize,
    pub exhaustive: bool,
    pub elapsed_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCheckFailure {
    pub invariant: String,
    pub reason: String,
    pub trace: Vec<TraceStep>,
    pub failing_state: String,
    pub states_explored: usize,
    pub elapsed_us: u64,
}

/// Output of executing a single transaction step on a `StateSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepOutcome {
    pub committed: bool,
    pub return_val: i64,
    pub emitted: Vec<(i64, i64)>,
}

/// Returns true if `tx` can safely execute directly in-place on `state` without cloning
/// `tables`/`rels`/`queues` (all `Guard`s and range-checked `RegSet`s precede any table/rel/queue
/// mutation, and no `Guard` follows any mutation).
fn tx_can_mutate_in_place(tx: &TxDef) -> bool {
    let mut mutated_any = false;
    let mut mutated_collection = false;
    for op in &tx.ops {
        match op {
            TxOp::Guard(_) => {
                if mutated_any {
                    return false;
                }
            }
            TxOp::RegSet { .. } => {
                if mutated_collection || mutated_any {
                    // Multiple reg_sets or reg_set after collection mutation: could fail range check
                    // after an earlier write.
                    return false;
                }
                mutated_any = true;
            }
            TxOp::TblPut { .. }
            | TxOp::TblDel { .. }
            | TxOp::RelAdd { .. }
            | TxOp::RelDel { .. }
            | TxOp::RelDelWhere { .. }
            | TxOp::QPush { .. }
            | TxOp::QPop { .. } => {
                mutated_any = true;
                mutated_collection = true;
            }
            _ => {}
        }
    }
    true
}

/// Returns true if `tx` only mutates `regs` (never touches `tables`/`rels`/`queues`), so only
/// `state.regs` needs to be saved for rollback instead of cloning every BTreeMap.
fn tx_only_mutates_regs(tx: &TxDef) -> bool {
    tx.ops.iter().all(|op| {
        !matches!(
            op,
            TxOp::TblPut { .. }
                | TxOp::TblDel { .. }
                | TxOp::RelAdd { .. }
                | TxOp::RelDel { .. }
                | TxOp::RelDelWhere { .. }
                | TxOp::QPush { .. }
                | TxOp::QPop { .. }
        )
    })
}

/// Executes one bounded transition atomically on `state` (rolls back cleanly if a `guard` fails
/// or a register write would exceed its declared range).
pub fn exec_tx_on_snapshot(
    schema: &StateSchema,
    tx: &TxDef,
    args: &[i64],
    state: &mut StateSnapshot,
    cap_override: Option<usize>,
    call_fn: impl FnMut(&str, &[i64]) -> i64,
) -> Result<StepOutcome, String> {
    if args.len() != tx.params.len() {
        return Err(format!(
            "tx `{}` expects {} args, got {}",
            tx.name,
            tx.params.len(),
            args.len()
        ));
    }

    if tx_can_mutate_in_place(tx) {
        return exec_tx_inner(schema, tx, args, state, cap_override, call_fn);
    }

    if tx_only_mutates_regs(tx) {
        let saved_regs = state.regs.clone();
        match exec_tx_inner(schema, tx, args, state, cap_override, call_fn) {
            Ok(outcome) if outcome.committed => Ok(outcome),
            Ok(outcome) => {
                state.regs = saved_regs;
                Ok(outcome)
            }
            Err(e) => {
                state.regs = saved_regs;
                Err(e)
            }
        }
    } else {
        let mut working = state.clone();
        let outcome = exec_tx_inner(schema, tx, args, &mut working, cap_override, call_fn)?;
        if outcome.committed {
            *state = working;
        }
        Ok(outcome)
    }
}

fn exec_tx_inner(
    schema: &StateSchema,
    tx: &TxDef,
    args: &[i64],
    working: &mut StateSnapshot,
    cap_override: Option<usize>,
    mut call_fn: impl FnMut(&str, &[i64]) -> i64,
) -> Result<StepOutcome, String> {
    let mut slots: Vec<i64> = Vec::with_capacity(args.len() + tx.ops.len());
    slots.extend_from_slice(args);
    let mut emitted = Vec::new();

    for op in &tx.ops {
        let val = match op {
            TxOp::Id(a) => eval_arg(*a, &slots),
            TxOp::Bin { op, a, b } => eval_bin(*op, eval_arg(*a, &slots), eval_arg(*b, &slots)),
            TxOp::Un { op, a } => eval_un(*op, eval_arg(*a, &slots)),
            TxOp::Sel { cond, t, f } => {
                if eval_arg(*cond, &slots) != 0 {
                    eval_arg(*t, &slots)
                } else {
                    eval_arg(*f, &slots)
                }
            }
            TxOp::RegGet { reg } => {
                let idx = schema.regs.iter().position(|r| r.name == *reg).unwrap();
                working.regs[idx]
            }
            TxOp::RegSet { reg, val } => {
                let idx = schema.regs.iter().position(|r| r.name == *reg).unwrap();
                let v = eval_arg(*val, &slots);
                if !schema.regs[idx].range.contains(v) {
                    return Err(format!(
                        "reg `{reg}` write {v} violates declared range {}",
                        schema.regs[idx].range
                    ));
                }
                working.regs[idx] = v;
                1
            }
            TxOp::TblHas { table, id } => {
                let idx = schema.tables.iter().position(|t| t.name == *table).unwrap();
                i64::from(working.tables[idx].contains_key(&eval_arg(*id, &slots)))
            }
            TxOp::TblGet { table, id, col, .. } => {
                let idx = schema.tables.iter().position(|t| t.name == *table).unwrap();
                working.tables[idx]
                    .get(&eval_arg(*id, &slots))
                    .and_then(|row| row.get(*col))
                    .copied()
                    .unwrap_or(0)
            }
            TxOp::TblPut { table, id, cols } => {
                let idx = schema.tables.iter().position(|t| t.name == *table).unwrap();
                let cap = cap_override.map_or(schema.tables[idx].cap, |c| c.min(schema.tables[idx].cap));
                let key = eval_arg(*id, &slots);
                let exists = working.tables[idx].contains_key(&key);
                if !exists && working.tables[idx].len() >= cap {
                    0
                } else {
                    let row: Vec<i64> = cols.iter().map(|c| eval_arg(*c, &slots)).collect();
                    working.tables[idx].insert(key, row);
                    1
                }
            }
            TxOp::TblDel { table, id } => {
                let idx = schema.tables.iter().position(|t| t.name == *table).unwrap();
                i64::from(working.tables[idx].remove(&eval_arg(*id, &slots)).is_some())
            }
            TxOp::TblCount { table } => {
                let idx = schema.tables.iter().position(|t| t.name == *table).unwrap();
                working.tables[idx].len() as i64
            }
            TxOp::RelHas { rel, vals } => {
                let idx = schema.rels.iter().position(|r| r.name == *rel).unwrap();
                let tuple: Vec<i64> = vals.iter().map(|v| eval_arg(*v, &slots)).collect();
                i64::from(working.rels[idx].contains(&tuple))
            }
            TxOp::RelAdd { rel, vals } => {
                let idx = schema.rels.iter().position(|r| r.name == *rel).unwrap();
                let cap = cap_override.map_or(schema.rels[idx].cap, |c| c.min(schema.rels[idx].cap));
                let tuple: Vec<i64> = vals.iter().map(|v| eval_arg(*v, &slots)).collect();
                if working.rels[idx].contains(&tuple) {
                    1
                } else if working.rels[idx].len() >= cap {
                    0
                } else {
                    working.rels[idx].insert(tuple);
                    1
                }
            }
            TxOp::RelDel { rel, vals } => {
                let idx = schema.rels.iter().position(|r| r.name == *rel).unwrap();
                let tuple: Vec<i64> = vals.iter().map(|v| eval_arg(*v, &slots)).collect();
                i64::from(working.rels[idx].remove(&tuple))
            }
            TxOp::RelDelWhere { rel, col, val } => {
                let idx = schema.rels.iter().position(|r| r.name == *rel).unwrap();
                let needle = eval_arg(*val, &slots);
                let before = working.rels[idx].len();
                working.rels[idx].retain(|t| t[*col] != needle);
                (before - working.rels[idx].len()) as i64
            }
            TxOp::RelCount { rel } => {
                let idx = schema.rels.iter().position(|r| r.name == *rel).unwrap();
                working.rels[idx].len() as i64
            }
            TxOp::QLen { queue } => {
                let idx = schema.queues.iter().position(|q| q.name == *queue).unwrap();
                working.queues[idx].len() as i64
            }
            TxOp::QFull { queue } => {
                let idx = schema.queues.iter().position(|q| q.name == *queue).unwrap();
                let cap = cap_override.map_or(schema.queues[idx].cap, |c| c.min(schema.queues[idx].cap));
                i64::from(working.queues[idx].len() >= cap)
            }
            TxOp::QPush { queue, val } => {
                let idx = schema.queues.iter().position(|q| q.name == *queue).unwrap();
                let cap = cap_override.map_or(schema.queues[idx].cap, |c| c.min(schema.queues[idx].cap));
                if working.queues[idx].len() >= cap {
                    0
                } else {
                    working.queues[idx].push_back(eval_arg(*val, &slots));
                    1
                }
            }
            TxOp::QPeek { queue } => {
                let idx = schema.queues.iter().position(|q| q.name == *queue).unwrap();
                working.queues[idx].front().copied().unwrap_or(0)
            }
            TxOp::QPop { queue } => {
                let idx = schema.queues.iter().position(|q| q.name == *queue).unwrap();
                working.queues[idx].pop_front().unwrap_or(0)
            }
            TxOp::Guard(cond) => {
                if eval_arg(*cond, &slots) == 0 {
                    return Ok(StepOutcome {
                        committed: false,
                        return_val: 0,
                        emitted: Vec::new(),
                    });
                }
                1
            }
            TxOp::Emit { tag, val } => {
                emitted.push((*tag, eval_arg(*val, &slots)));
                1
            }
            TxOp::CallFn { func, args } => {
                let a: Vec<i64> = args.iter().map(|x| eval_arg(*x, &slots)).collect();
                call_fn(func, &a)
            }
        };
        slots.push(val);
    }

    Ok(StepOutcome {
        committed: true,
        return_val: slots.last().copied().unwrap_or(0),
        emitted,
    })
}

/// Exhaustively BFS model-checks all declared invariants (`inv`) over reachable states.
pub fn model_check(
    checked: &CheckedModule,
    cfg: ModelCheckConfig,
) -> Result<ModelCheckProof, ModelCheckFailure> {
    let start = Instant::now();
    let Some(schema) = &checked.module.state else {
        return Ok(ModelCheckProof {
            states_explored: 0,
            transitions_fired: 0,
            invariants_checked: 0,
            exhaustive: true,
            elapsed_us: start.elapsed().as_micros() as u64,
        });
    };
    if checked.module.invs.is_empty() || cfg.max_states == 0 {
        return Ok(ModelCheckProof {
            states_explored: 0,
            transitions_fired: 0,
            invariants_checked: 0,
            exhaustive: cfg.max_states > 0,
            elapsed_us: start.elapsed().as_micros() as u64,
        });
    }

    let init = StateSnapshot::initial(schema);
    if let Some((inv_name, reason)) = check_all_invs(schema, &checked.module.invs, &init) {
        return Err(ModelCheckFailure {
            invariant: inv_name,
            reason,
            trace: Vec::new(),
            failing_state: init.format_compact(schema),
            states_explored: 1,
            elapsed_us: start.elapsed().as_micros() as u64,
        });
    }

    let mut visited: HashSet<StateSnapshot> = HashSet::new();
    let mut queue: VecDeque<(StateSnapshot, Vec<TraceStep>)> = VecDeque::new();
    visited.insert(init.clone());
    queue.push_back((init, Vec::new()));

    let mut transitions_fired = 0usize;
    let mut exhaustive = true;

    // Precompute downscaled parameter combinations per tx.
    let tx_domains: Vec<Vec<Vec<i64>>> = checked
        .module
        .txs
        .iter()
        .map(|tx| enumerate_tx_args(tx, cfg.max_param_domain))
        .collect();

    while let Some((cur_state, trace)) = queue.pop_front() {
        for (tx, arg_combos) in checked.module.txs.iter().zip(&tx_domains) {
            for args in arg_combos {
                let mut next = cur_state.clone();
                let res = exec_tx_on_snapshot(
                    schema,
                    tx,
                    args,
                    &mut next,
                    Some(cfg.max_cap),
                    |_fn_name, _a| 0,
                );
                transitions_fired += 1;

                let step = TraceStep {
                    tx: tx.name.clone(),
                    args: args.clone(),
                };
                let mut next_trace = trace.clone();
                next_trace.push(step);

                match res {
                    Err(runtime_err) => {
                        return Err(ModelCheckFailure {
                            invariant: "reg_range_safety".into(),
                            reason: runtime_err,
                            trace: next_trace,
                            failing_state: cur_state.format_compact(schema),
                            states_explored: visited.len(),
                            elapsed_us: start.elapsed().as_micros() as u64,
                        });
                    }
                    Ok(outcome) if !outcome.committed => continue,
                    Ok(_) => {}
                }

                if let Some((inv_name, reason)) =
                    check_all_invs(schema, &checked.module.invs, &next)
                {
                    return Err(ModelCheckFailure {
                        invariant: inv_name,
                        reason,
                        trace: next_trace,
                        failing_state: next.format_compact(schema),
                        states_explored: visited.len(),
                        elapsed_us: start.elapsed().as_micros() as u64,
                    });
                }

                if visited.insert(next.clone()) {
                    if visited.len() >= cfg.max_states {
                        exhaustive = false;
                        break;
                    }
                    queue.push_back((next, next_trace));
                }
            }
            if !exhaustive {
                break;
            }
        }
        if !exhaustive {
            break;
        }
    }

    Ok(ModelCheckProof {
        states_explored: visited.len(),
        transitions_fired,
        invariants_checked: checked.module.invs.len(),
        exhaustive,
        elapsed_us: start.elapsed().as_micros() as u64,
    })
}

fn enumerate_tx_args(tx: &TxDef, max_domain: i64) -> Vec<Vec<i64>> {
    let mut combos = vec![Vec::new()];
    for p in &tx.params {
        let lo = p.range.lo();
        let hi = p.range.hi().min(lo.saturating_add(max_domain - 1));
        let mut next = Vec::new();
        for c in &combos {
            for v in lo..=hi {
                let mut row = c.clone();
                row.push(v);
                next.push(row);
            }
        }
        combos = next;
    }
    combos
}

pub fn check_all_invs(
    schema: &StateSchema,
    invs: &[ultra_ir::InvDef],
    state: &StateSnapshot,
) -> Option<(String, String)> {
    for inv in invs {
        if let Some(reason) = check_single_inv(schema, &inv.kind, state) {
            return Some((inv.name.clone(), reason));
        }
    }
    None
}

fn check_single_inv(schema: &StateSchema, kind: &InvKind, state: &StateSnapshot) -> Option<String> {
    match kind {
        InvKind::NoDangling { rel, col, table } => {
            let r_idx = schema.rels.iter().position(|r| r.name == *rel)?;
            let t_idx = schema.tables.iter().position(|t| t.name == *table)?;
            for tuple in &state.rels[r_idx] {
                let key = tuple[*col];
                if !state.tables[t_idx].contains_key(&key) {
                    return Some(format!(
                        "tuple {:?} in `{rel}` references missing key {key} in `{table}`",
                        tuple
                    ));
                }
            }
            None
        }
        InvKind::ColImpliesNoRel {
            table,
            col,
            eq_val,
            rel,
            rel_col,
        } => {
            let t_idx = schema.tables.iter().position(|t| t.name == *table)?;
            let r_idx = schema.rels.iter().position(|r| r.name == *rel)?;
            for (id, row) in &state.tables[t_idx] {
                if row[*col] == *eq_val {
                    for tuple in &state.rels[r_idx] {
                        if tuple[*rel_col] == *id {
                            return Some(format!(
                                "row {id} in `{table}` has col{col}=={eq_val} yet appears in `{rel}` tuple {:?}",
                                tuple
                            ));
                        }
                    }
                }
            }
            None
        }
        InvKind::CountEq { target, reg } => {
            let actual = target_count(schema, target, state);
            let r_idx = schema.regs.iter().position(|r| r.name == *reg)?;
            let reg_val = state.regs[r_idx];
            if actual != reg_val {
                Some(format!("count({target:?})={actual} != reg `{reg}`={reg_val}"))
            } else {
                None
            }
        }
        InvKind::RegBound { reg, cmp, rhs } => {
            let r_idx = schema.regs.iter().position(|r| r.name == *reg)?;
            let lhs = state.regs[r_idx];
            let rhs_v = match rhs {
                RegRhs::Lit(v) => *v,
                RegRhs::Reg(r2) => {
                    let i2 = schema.regs.iter().position(|r| r.name == *r2)?;
                    state.regs[i2]
                }
            };
            if !eval_cmp(*cmp, lhs, rhs_v) {
                Some(format!("reg `{reg}` ({lhs}) failed {cmp:?} {rhs_v}"))
            } else {
                None
            }
        }
        InvKind::CountBound { target, cmp, bound } => {
            let actual = target_count(schema, target, state);
            if !eval_cmp(*cmp, actual, *bound) {
                Some(format!("count({target:?}) ({actual}) failed {cmp:?} {bound}"))
            } else {
                None
            }
        }
    }
}

fn target_count(schema: &StateSchema, target: &CountTarget, state: &StateSnapshot) -> i64 {
    match target {
        CountTarget::Table(name) => {
            let i = schema.tables.iter().position(|t| t.name == *name).unwrap();
            state.tables[i].len() as i64
        }
        CountTarget::Rel(name) => {
            let i = schema.rels.iter().position(|r| r.name == *name).unwrap();
            state.rels[i].len() as i64
        }
        CountTarget::Queue(name) => {
            let i = schema.queues.iter().position(|q| q.name == *name).unwrap();
            state.queues[i].len() as i64
        }
    }
}

fn eval_cmp(cmp: CmpOp, a: i64, b: i64) -> bool {
    match cmp {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
    }
}

fn eval_arg(arg: Arg, slots: &[i64]) -> i64 {
    match arg {
        Arg::Lit(v) => v,
        Arg::Ref(r) => slots[r.0 as usize],
    }
}

fn eval_bin(op: BinOp, a: i64, b: i64) -> i64 {
    match op {
        BinOp::Add => a.wrapping_add(b),
        BinOp::Sub => a.wrapping_sub(b),
        BinOp::Mul => a.wrapping_mul(b),
        BinOp::Div => if b == 0 { 0 } else { a.wrapping_div(b) },
        BinOp::Divz => if b == 0 { 0 } else { a.wrapping_div(b) },
        BinOp::Rem => if b == 0 { 0 } else { a.wrapping_rem(b) },
        BinOp::Mod => if b == 0 { 0 } else { a.rem_euclid(b) },
        BinOp::Min => a.min(b),
        BinOp::Max => a.max(b),
        BinOp::Eq => i64::from(a == b),
        BinOp::Ne => i64::from(a != b),
        BinOp::Lt => i64::from(a < b),
        BinOp::Le => i64::from(a <= b),
        BinOp::Gt => i64::from(a > b),
        BinOp::Ge => i64::from(a >= b),
        BinOp::And => a & b,
        BinOp::Or => a | b,
        BinOp::Xor => a ^ b,
        BinOp::Shl => a.wrapping_shl((b & 63) as u32),
        BinOp::Shr => a.wrapping_shr((b & 63) as u32),
    }
}

fn eval_un(op: UnOp, a: i64) -> i64 {
    match op {
        UnOp::Neg => a.wrapping_neg(),
        UnOp::Abs => a.wrapping_abs(),
        UnOp::Not => i64::from(a == 0),
    }
}
