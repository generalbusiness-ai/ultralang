use crate::CheckedModule;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::time::Instant;
use ultra_ir::{
    Arg, BinOp, CmpOp, CountTarget, FnDef, InvDef, InvKind, Interval, Op, RegRhs, StateSchema,
    TxDef, TxOp, UnOp,
};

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
            max_param_domain: 6,
            max_cap: 8,
            max_states: 4_096,
        }
    }
}

/// Cap on Cartesian parameter combinations generated for a single high-arity `tx` during BFS.
const MAX_ARG_COMBOS_PER_TX: usize = 256;
/// Maximum array elements allocated while evaluating pure `fn` helpers inside model checking.
const MAX_MC_ARR_ELEMS: usize = 65_536;
/// Maximum call nesting depth when evaluating pure `fn` helpers inside model checking.
const MAX_MC_FN_DEPTH: usize = 64;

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

    /// Copies `src` into `self` reusing existing outer `Vec` allocations when possible.
    #[inline]
    pub fn copy_from(&mut self, src: &Self) {
        self.regs.clone_from(&src.regs);
        self.tables.clone_from(&src.tables);
        self.rels.clone_from(&src.rels);
        self.queues.clone_from(&src.queues);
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
    /// Transitions whose `require` guards never succeeded in any reachable state (when `exhaustive`).
    #[serde(default)]
    pub dead_transitions: Vec<String>,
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

/// Pre-resolved, index-addressed transaction op (zero string lookups during execution/BFS).
#[derive(Debug, Clone)]
pub enum CompiledTxOp {
    Id(Arg),
    Bin { op: BinOp, a: Arg, b: Arg },
    Un { op: UnOp, a: Arg },
    Sel { cond: Arg, t: Arg, f: Arg },
    RegGet { idx: usize },
    RegSet { idx: usize, name: String, range: Interval, val: Arg },
    TblHas { idx: usize, id: Arg },
    TblGet { idx: usize, id: Arg, col: usize },
    TblPut { idx: usize, cap: usize, id: Arg, cols: Vec<Arg> },
    TblDel { idx: usize, id: Arg },
    TblCount { idx: usize },
    RelHas { idx: usize, vals: Vec<Arg> },
    RelAdd { idx: usize, cap: usize, vals: Vec<Arg> },
    RelDel { idx: usize, vals: Vec<Arg> },
    RelDelWhere { idx: usize, col: usize, val: Arg },
    RelCount { idx: usize },
    QLen { idx: usize },
    QFull { idx: usize, cap: usize },
    QPush { idx: usize, cap: usize, val: Arg },
    QPeek { idx: usize },
    QPop { idx: usize },
    Guard(Arg),
    Emit { tag: i64, val: Arg },
    CallFn { func: String, args: Vec<Arg> },
    ConstGet { name: String, idx: Arg },
    ConstLen { name: String },
}

/// Pre-compiled transaction with pre-resolved schema indices and rollback fast-path flags.
#[derive(Debug, Clone)]
pub struct CompiledTx {
    pub name: String,
    pub param_count: usize,
    pub ops: Vec<CompiledTxOp>,
    pub can_mutate_in_place: bool,
    pub only_mutates_regs: bool,
}

/// Pre-compiled invariant with pre-resolved schema indices.
#[derive(Debug, Clone)]
enum CompiledInvKind {
    NoDangling {
        rel_idx: usize,
        rel_name: String,
        col: usize,
        tbl_idx: usize,
        tbl_name: String,
    },
    ColImpliesNoRel {
        tbl_idx: usize,
        tbl_name: String,
        col: usize,
        eq_val: i64,
        rel_idx: usize,
        rel_name: String,
        rel_col: usize,
    },
    CountEq {
        target: CompiledCountTarget,
        target_label: String,
        reg_idx: usize,
        reg_name: String,
    },
    RegBound {
        reg_idx: usize,
        reg_name: String,
        cmp: CmpOp,
        rhs: CompiledRegRhs,
    },
    CountBound {
        target: CompiledCountTarget,
        target_label: String,
        cmp: CmpOp,
        bound: i64,
    },
    Expr {
        ops: Vec<CompiledTxOp>,
    },
}

#[derive(Debug, Clone, Copy)]
enum CompiledCountTarget {
    Table(usize),
    Rel(usize),
    Queue(usize),
}

#[derive(Debug, Clone, Copy)]
enum CompiledRegRhs {
    Lit(i64),
    Reg(usize),
}

#[derive(Debug, Clone)]
struct CompiledInv {
    name: String,
    kind: CompiledInvKind,
}

/// Pre-compiles all transactions in `txs` against `schema` for O(1) index-addressed execution.
pub fn compile_txs(schema: &StateSchema, txs: &[TxDef]) -> Vec<CompiledTx> {
    let reg_map: HashMap<&str, usize> = schema
        .regs
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i))
        .collect();
    let tbl_map: HashMap<&str, usize> = schema
        .tables
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.as_str(), i))
        .collect();
    let rel_map: HashMap<&str, usize> = schema
        .rels
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i))
        .collect();
    let q_map: HashMap<&str, usize> = schema
        .queues
        .iter()
        .enumerate()
        .map(|(i, q)| (q.name.as_str(), i))
        .collect();

    txs.iter()
        .map(|tx| compile_single_tx(schema, tx, &reg_map, &tbl_map, &rel_map, &q_map))
        .collect()
}

fn compile_single_tx(
    schema: &StateSchema,
    tx: &TxDef,
    reg_map: &HashMap<&str, usize>,
    tbl_map: &HashMap<&str, usize>,
    rel_map: &HashMap<&str, usize>,
    q_map: &HashMap<&str, usize>,
) -> CompiledTx {
    let ops = tx
        .ops
        .iter()
        .map(|op| match op {
            TxOp::Id(a) => CompiledTxOp::Id(*a),
            TxOp::Bin { op, a, b } => CompiledTxOp::Bin {
                op: *op,
                a: *a,
                b: *b,
            },
            TxOp::Un { op, a } => CompiledTxOp::Un { op: *op, a: *a },
            TxOp::Sel { cond, t, f } => CompiledTxOp::Sel {
                cond: *cond,
                t: *t,
                f: *f,
            },
            TxOp::RegGet { reg } => CompiledTxOp::RegGet {
                idx: reg_map[reg.as_str()],
            },
            TxOp::RegSet { reg, val } => {
                let idx = reg_map[reg.as_str()];
                CompiledTxOp::RegSet {
                    idx,
                    name: reg.clone(),
                    range: schema.regs[idx].range,
                    val: *val,
                }
            }
            TxOp::TblHas { table, id } => CompiledTxOp::TblHas {
                idx: tbl_map[table.as_str()],
                id: *id,
            },
            TxOp::TblGet { table, id, col, .. } => CompiledTxOp::TblGet {
                idx: tbl_map[table.as_str()],
                id: *id,
                col: *col,
            },
            TxOp::TblPut { table, id, cols } => {
                let idx = tbl_map[table.as_str()];
                CompiledTxOp::TblPut {
                    idx,
                    cap: schema.tables[idx].cap,
                    id: *id,
                    cols: cols.clone(),
                }
            }
            TxOp::TblDel { table, id } => CompiledTxOp::TblDel {
                idx: tbl_map[table.as_str()],
                id: *id,
            },
            TxOp::TblCount { table } => CompiledTxOp::TblCount {
                idx: tbl_map[table.as_str()],
            },
            TxOp::RelHas { rel, vals } => CompiledTxOp::RelHas {
                idx: rel_map[rel.as_str()],
                vals: vals.clone(),
            },
            TxOp::RelAdd { rel, vals } => {
                let idx = rel_map[rel.as_str()];
                CompiledTxOp::RelAdd {
                    idx,
                    cap: schema.rels[idx].cap,
                    vals: vals.clone(),
                }
            }
            TxOp::RelDel { rel, vals } => CompiledTxOp::RelDel {
                idx: rel_map[rel.as_str()],
                vals: vals.clone(),
            },
            TxOp::RelDelWhere { rel, col, val } => CompiledTxOp::RelDelWhere {
                idx: rel_map[rel.as_str()],
                col: *col,
                val: *val,
            },
            TxOp::RelCount { rel } => CompiledTxOp::RelCount {
                idx: rel_map[rel.as_str()],
            },
            TxOp::QLen { queue } => CompiledTxOp::QLen {
                idx: q_map[queue.as_str()],
            },
            TxOp::QFull { queue } => {
                let idx = q_map[queue.as_str()];
                CompiledTxOp::QFull {
                    idx,
                    cap: schema.queues[idx].cap,
                }
            }
            TxOp::QPush { queue, val } => {
                let idx = q_map[queue.as_str()];
                CompiledTxOp::QPush {
                    idx,
                    cap: schema.queues[idx].cap,
                    val: *val,
                }
            }
            TxOp::QPeek { queue } => CompiledTxOp::QPeek {
                idx: q_map[queue.as_str()],
            },
            TxOp::QPop { queue } => CompiledTxOp::QPop {
                idx: q_map[queue.as_str()],
            },
            TxOp::Guard(cond) => CompiledTxOp::Guard(*cond),
            TxOp::Emit { tag, val } => CompiledTxOp::Emit {
                tag: *tag,
                val: *val,
            },
            TxOp::CallFn { func, args } => CompiledTxOp::CallFn {
                func: func.clone(),
                args: args.clone(),
            },
            TxOp::ConstGet { name, idx } => CompiledTxOp::ConstGet {
                name: name.clone(),
                idx: *idx,
            },
            TxOp::ConstLen { name } => CompiledTxOp::ConstLen {
                name: name.clone(),
            },
        })
        .collect();

    CompiledTx {
        name: tx.name.clone(),
        param_count: tx.params.len(),
        ops,
        can_mutate_in_place: tx_can_mutate_in_place(tx),
        only_mutates_regs: tx_only_mutates_regs(tx),
    }
}

fn compile_invs(schema: &StateSchema, invs: &[InvDef]) -> Vec<CompiledInv> {
    let reg_map: HashMap<&str, usize> = schema
        .regs
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i))
        .collect();
    let tbl_map: HashMap<&str, usize> = schema
        .tables
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.as_str(), i))
        .collect();
    let rel_map: HashMap<&str, usize> = schema
        .rels
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i))
        .collect();
    let q_map: HashMap<&str, usize> = schema
        .queues
        .iter()
        .enumerate()
        .map(|(i, q)| (q.name.as_str(), i))
        .collect();

    let resolve_target = |t: &CountTarget| -> Option<CompiledCountTarget> {
        match t {
            CountTarget::Table(n) => tbl_map.get(n.as_str()).copied().map(CompiledCountTarget::Table),
            CountTarget::Rel(n) => rel_map.get(n.as_str()).copied().map(CompiledCountTarget::Rel),
            CountTarget::Queue(n) => q_map.get(n.as_str()).copied().map(CompiledCountTarget::Queue),
        }
    };

    let mut out = Vec::with_capacity(invs.len());
    for inv in invs {
        let kind = match &inv.kind {
            InvKind::NoDangling { rel, col, table } => {
                let (Some(&rel_idx), Some(&tbl_idx)) =
                    (rel_map.get(rel.as_str()), tbl_map.get(table.as_str()))
                else {
                    continue;
                };
                CompiledInvKind::NoDangling {
                    rel_idx,
                    rel_name: rel.clone(),
                    col: *col,
                    tbl_idx,
                    tbl_name: table.clone(),
                }
            }
            InvKind::ColImpliesNoRel {
                table,
                col,
                eq_val,
                rel,
                rel_col,
                ..
            } => {
                let (Some(&tbl_idx), Some(&rel_idx)) =
                    (tbl_map.get(table.as_str()), rel_map.get(rel.as_str()))
                else {
                    continue;
                };
                CompiledInvKind::ColImpliesNoRel {
                    tbl_idx,
                    tbl_name: table.clone(),
                    col: *col,
                    eq_val: *eq_val,
                    rel_idx,
                    rel_name: rel.clone(),
                    rel_col: *rel_col,
                }
            }
            InvKind::CountEq { target, reg } => {
                let (Some(ct), Some(&reg_idx)) = (resolve_target(target), reg_map.get(reg.as_str()))
                else {
                    continue;
                };
                CompiledInvKind::CountEq {
                    target: ct,
                    target_label: format!("{target:?}"),
                    reg_idx,
                    reg_name: reg.clone(),
                }
            }
            InvKind::RegBound { reg, cmp, rhs } => {
                let Some(&reg_idx) = reg_map.get(reg.as_str()) else {
                    continue;
                };
                let rhs = match rhs {
                    RegRhs::Lit(v) => CompiledRegRhs::Lit(*v),
                    RegRhs::Reg(r2) => {
                        let Some(&i2) = reg_map.get(r2.as_str()) else {
                            continue;
                        };
                        CompiledRegRhs::Reg(i2)
                    }
                };
                CompiledInvKind::RegBound {
                    reg_idx,
                    reg_name: reg.clone(),
                    cmp: *cmp,
                    rhs,
                }
            }
            InvKind::CountBound { target, cmp, bound } => {
                let Some(ct) = resolve_target(target) else {
                    continue;
                };
                CompiledInvKind::CountBound {
                    target: ct,
                    target_label: format!("{target:?}"),
                    cmp: *cmp,
                    bound: *bound,
                }
            }
            InvKind::Expr { ops } => {
                let c_ops: Vec<CompiledTxOp> = ops
                    .iter()
                    .filter_map(|op| match op {
                        TxOp::Id(a) => Some(CompiledTxOp::Id(*a)),
                        TxOp::Bin { op, a, b } => Some(CompiledTxOp::Bin {
                            op: *op,
                            a: *a,
                            b: *b,
                        }),
                        TxOp::Un { op, a } => Some(CompiledTxOp::Un { op: *op, a: *a }),
                        TxOp::Sel { cond, t, f } => Some(CompiledTxOp::Sel {
                            cond: *cond,
                            t: *t,
                            f: *f,
                        }),
                        TxOp::RegGet { reg } => Some(CompiledTxOp::RegGet {
                            idx: *reg_map.get(reg.as_str())?,
                        }),
                        TxOp::TblHas { table, id } => Some(CompiledTxOp::TblHas {
                            idx: *tbl_map.get(table.as_str())?,
                            id: *id,
                        }),
                        TxOp::TblGet { table, id, col, .. } => Some(CompiledTxOp::TblGet {
                            idx: *tbl_map.get(table.as_str())?,
                            id: *id,
                            col: *col,
                        }),
                        TxOp::TblCount { table } => Some(CompiledTxOp::TblCount {
                            idx: *tbl_map.get(table.as_str())?,
                        }),
                        TxOp::RelHas { rel, vals } => Some(CompiledTxOp::RelHas {
                            idx: *rel_map.get(rel.as_str())?,
                            vals: vals.clone(),
                        }),
                        TxOp::RelCount { rel } => Some(CompiledTxOp::RelCount {
                            idx: *rel_map.get(rel.as_str())?,
                        }),
                        TxOp::QLen { queue } => Some(CompiledTxOp::QLen {
                            idx: *q_map.get(queue.as_str())?,
                        }),
                        TxOp::QFull { queue } => {
                            let idx = *q_map.get(queue.as_str())?;
                            Some(CompiledTxOp::QFull {
                                idx,
                                cap: schema.queues[idx].cap,
                            })
                        }
                        TxOp::QPeek { queue } => Some(CompiledTxOp::QPeek {
                            idx: *q_map.get(queue.as_str())?,
                        }),
                        TxOp::CallFn { func, args } => Some(CompiledTxOp::CallFn {
                            func: func.clone(),
                            args: args.clone(),
                        }),
                        TxOp::ConstGet { name, idx } => Some(CompiledTxOp::ConstGet {
                            name: name.clone(),
                            idx: *idx,
                        }),
                        TxOp::ConstLen { name } => Some(CompiledTxOp::ConstLen {
                            name: name.clone(),
                        }),
                        _ => None,
                    })
                    .collect();
                CompiledInvKind::Expr { ops: c_ops }
            }
        };
        out.push(CompiledInv {
            name: inv.name.clone(),
            kind,
        });
    }
    out
}

/// Returns true if `tx` can safely execute directly in-place on `state` without cloning
/// `tables`/`rels`/`queues`.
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

/// Returns true if `tx` only mutates `regs` (never touches `tables`/`rels`/`queues`).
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

/// Executes a pre-compiled transaction atomically on `state` reusing caller-provided `slots`.
pub fn exec_compiled_tx(
    tx: &CompiledTx,
    args: &[i64],
    state: &mut StateSnapshot,
    cap_override: Option<usize>,
    slots: &mut Vec<i64>,
    call_fn: impl FnMut(&str, &[i64]) -> i64,
) -> Result<StepOutcome, String> {
    if args.len() != tx.param_count {
        return Err(format!(
            "tx `{}` expects {} args, got {}",
            tx.name,
            tx.param_count,
            args.len()
        ));
    }

    if tx.can_mutate_in_place {
        return exec_compiled_inner(tx, args, state, cap_override, slots, call_fn);
    }

    if tx.only_mutates_regs {
        let saved_regs = state.regs.clone();
        match exec_compiled_inner(tx, args, state, cap_override, slots, call_fn) {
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
        let outcome = exec_compiled_inner(tx, args, &mut working, cap_override, slots, call_fn)?;
        if outcome.committed {
            *state = working;
        }
        Ok(outcome)
    }
}

fn exec_compiled_inner(
    tx: &CompiledTx,
    args: &[i64],
    working: &mut StateSnapshot,
    cap_override: Option<usize>,
    slots: &mut Vec<i64>,
    mut call_fn: impl FnMut(&str, &[i64]) -> i64,
) -> Result<StepOutcome, String> {
    slots.clear();
    let needed = args.len() + tx.ops.len();
    if slots.capacity() < needed {
        slots.reserve(needed - slots.capacity());
    }
    slots.extend_from_slice(args);
    let mut emitted = Vec::new();

    for op in &tx.ops {
        let val = match op {
            CompiledTxOp::Id(a) => eval_arg(*a, slots),
            CompiledTxOp::Bin { op, a, b } => {
                eval_bin(*op, eval_arg(*a, slots), eval_arg(*b, slots))
            }
            CompiledTxOp::Un { op, a } => eval_un(*op, eval_arg(*a, slots)),
            CompiledTxOp::Sel { cond, t, f } => {
                if eval_arg(*cond, slots) != 0 {
                    eval_arg(*t, slots)
                } else {
                    eval_arg(*f, slots)
                }
            }
            CompiledTxOp::RegGet { idx } => working.regs[*idx],
            CompiledTxOp::RegSet {
                idx,
                name,
                range,
                val,
            } => {
                let v = eval_arg(*val, slots);
                if !range.contains(v) {
                    return Err(format!(
                        "reg `{name}` write {v} violates declared range {range}"
                    ));
                }
                working.regs[*idx] = v;
                1
            }
            CompiledTxOp::TblHas { idx, id } => {
                i64::from(working.tables[*idx].contains_key(&eval_arg(*id, slots)))
            }
            CompiledTxOp::TblGet { idx, id, col } => working.tables[*idx]
                .get(&eval_arg(*id, slots))
                .and_then(|row| row.get(*col))
                .copied()
                .unwrap_or(0),
            CompiledTxOp::TblPut { idx, cap, id, cols } => {
                let cap = cap_override.map_or(*cap, |c| c.min(*cap));
                let key = eval_arg(*id, slots);
                let exists = working.tables[*idx].contains_key(&key);
                if !exists && working.tables[*idx].len() >= cap {
                    0
                } else {
                    let row: Vec<i64> = cols.iter().map(|c| eval_arg(*c, slots)).collect();
                    working.tables[*idx].insert(key, row);
                    1
                }
            }
            CompiledTxOp::TblDel { idx, id } => {
                i64::from(working.tables[*idx].remove(&eval_arg(*id, slots)).is_some())
            }
            CompiledTxOp::TblCount { idx } => working.tables[*idx].len() as i64,
            CompiledTxOp::RelHas { idx, vals } => {
                let tuple: Vec<i64> = vals.iter().map(|v| eval_arg(*v, slots)).collect();
                i64::from(working.rels[*idx].contains(&tuple))
            }
            CompiledTxOp::RelAdd { idx, cap, vals } => {
                let cap = cap_override.map_or(*cap, |c| c.min(*cap));
                let tuple: Vec<i64> = vals.iter().map(|v| eval_arg(*v, slots)).collect();
                if working.rels[*idx].contains(&tuple) {
                    1
                } else if working.rels[*idx].len() >= cap {
                    0
                } else {
                    working.rels[*idx].insert(tuple);
                    1
                }
            }
            CompiledTxOp::RelDel { idx, vals } => {
                let tuple: Vec<i64> = vals.iter().map(|v| eval_arg(*v, slots)).collect();
                i64::from(working.rels[*idx].remove(&tuple))
            }
            CompiledTxOp::RelDelWhere { idx, col, val } => {
                let needle = eval_arg(*val, slots);
                let before = working.rels[*idx].len();
                working.rels[*idx].retain(|t| t[*col] != needle);
                (before - working.rels[*idx].len()) as i64
            }
            CompiledTxOp::RelCount { idx } => working.rels[*idx].len() as i64,
            CompiledTxOp::QLen { idx } => working.queues[*idx].len() as i64,
            CompiledTxOp::QFull { idx, cap } => {
                let cap = cap_override.map_or(*cap, |c| c.min(*cap));
                i64::from(working.queues[*idx].len() >= cap)
            }
            CompiledTxOp::QPush { idx, cap, val } => {
                let cap = cap_override.map_or(*cap, |c| c.min(*cap));
                if working.queues[*idx].len() >= cap {
                    0
                } else {
                    working.queues[*idx].push_back(eval_arg(*val, slots));
                    1
                }
            }
            CompiledTxOp::QPeek { idx } => working.queues[*idx].front().copied().unwrap_or(0),
            CompiledTxOp::QPop { idx } => working.queues[*idx].pop_front().unwrap_or(0),
            CompiledTxOp::Guard(cond) => {
                if eval_arg(*cond, slots) == 0 {
                    return Ok(StepOutcome {
                        committed: false,
                        return_val: 0,
                        emitted: Vec::new(),
                    });
                }
                1
            }
            CompiledTxOp::Emit { tag, val } => {
                emitted.push((*tag, eval_arg(*val, slots)));
                1
            }
            CompiledTxOp::CallFn { func, args } => {
                let a: Vec<i64> = args.iter().map(|x| eval_arg(*x, slots)).collect();
                call_fn(func, &a)
            }
            CompiledTxOp::ConstGet { name, idx } => {
                let i = eval_arg(*idx, slots);
                call_fn(&format!("__const_get:{name}"), &[i])
            }
            CompiledTxOp::ConstLen { name } => call_fn(&format!("__const_len:{name}"), &[]),
        };
        slots.push(val);
    }

    Ok(StepOutcome {
        committed: true,
        return_val: slots.last().copied().unwrap_or(0),
        emitted,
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
    let reg_map: HashMap<&str, usize> = schema
        .regs
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i))
        .collect();
    let tbl_map: HashMap<&str, usize> = schema
        .tables
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.as_str(), i))
        .collect();
    let rel_map: HashMap<&str, usize> = schema
        .rels
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i))
        .collect();
    let q_map: HashMap<&str, usize> = schema
        .queues
        .iter()
        .enumerate()
        .map(|(i, q)| (q.name.as_str(), i))
        .collect();
    let compiled = compile_single_tx(schema, tx, &reg_map, &tbl_map, &rel_map, &q_map);
    let mut slots = Vec::with_capacity(args.len() + tx.ops.len());
    exec_compiled_tx(&compiled, args, state, cap_override, &mut slots, call_fn)
}

/// Pure runtime value for faithful evaluation of `fn` helpers during model checking.
#[derive(Debug, Clone)]
enum FnVal {
    Scalar(i64),
    Vec1(Vec<i64>),
    Mat2 {
        rows: usize,
        cols: usize,
        data: Vec<i64>,
    },
}

impl FnVal {
    #[inline]
    fn as_scalar(&self) -> Option<i64> {
        match self {
            Self::Scalar(v) => Some(*v),
            _ => None,
        }
    }

    #[inline]
    fn as_vec1(&self) -> Option<&[i64]> {
        match self {
            Self::Vec1(v) => Some(v),
            _ => None,
        }
    }

    #[inline]
    fn as_mat2(&self) -> Option<(usize, usize, &[i64])> {
        match self {
            Self::Mat2 { rows, cols, data } => Some((*rows, *cols, data)),
            _ => None,
        }
    }
}

fn resolve_fn_val<'a>(arg: Arg, slots: &'a [FnVal]) -> Option<std::borrow::Cow<'a, FnVal>> {
    match arg {
        Arg::Lit(v) => Some(std::borrow::Cow::Owned(FnVal::Scalar(v))),
        Arg::Ref(r) => slots.get(r.0 as usize).map(std::borrow::Cow::Borrowed),
    }
}

fn fn_broadcast_bin(op: BinOp, a: &FnVal, b: &FnVal) -> Option<FnVal> {
    match (a, b) {
        (FnVal::Scalar(x), FnVal::Scalar(y)) => Some(FnVal::Scalar(eval_bin(op, *x, *y))),
        (FnVal::Vec1(xs), FnVal::Scalar(y)) => Some(FnVal::Vec1(
            xs.iter().map(|&x| eval_bin(op, x, *y)).collect(),
        )),
        (FnVal::Scalar(x), FnVal::Vec1(ys)) => Some(FnVal::Vec1(
            ys.iter().map(|&y| eval_bin(op, *x, y)).collect(),
        )),
        (FnVal::Vec1(xs), FnVal::Vec1(ys)) if xs.len() == ys.len() => Some(FnVal::Vec1(
            xs.iter()
                .zip(ys.iter())
                .map(|(&x, &y)| eval_bin(op, x, y))
                .collect(),
        )),
        (FnVal::Mat2 { rows, cols, data }, FnVal::Scalar(y)) => Some(FnVal::Mat2 {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|&x| eval_bin(op, x, *y)).collect(),
        }),
        (FnVal::Scalar(x), FnVal::Mat2 { rows, cols, data }) => Some(FnVal::Mat2 {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|&y| eval_bin(op, *x, y)).collect(),
        }),
        (
            FnVal::Mat2 {
                rows: r1,
                cols: c1,
                data: d1,
            },
            FnVal::Mat2 {
                rows: r2,
                cols: c2,
                data: d2,
            },
        ) if r1 == r2 && c1 == c2 => Some(FnVal::Mat2 {
            rows: *r1,
            cols: *c1,
            data: d1
                .iter()
                .zip(d2.iter())
                .map(|(&x, &y)| eval_bin(op, x, y))
                .collect(),
        }),
        _ => None,
    }
}

fn fn_broadcast_un(op: UnOp, a: &FnVal) -> FnVal {
    match a {
        FnVal::Scalar(x) => FnVal::Scalar(eval_un(op, *x)),
        FnVal::Vec1(xs) => FnVal::Vec1(xs.iter().map(|&x| eval_un(op, x)).collect()),
        FnVal::Mat2 { rows, cols, data } => FnVal::Mat2 {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|&x| eval_un(op, x)).collect(),
        },
    }
}

fn fn_broadcast_sel(c: &FnVal, t: &FnVal, f: &FnVal) -> Option<FnVal> {
    if let Some((rows, cols)) = [c, t, f].iter().find_map(|v| match v {
        FnVal::Mat2 { rows, cols, .. } => Some((*rows, *cols)),
        _ => None,
    }) {
        let n = rows.checked_mul(cols)?;
        let get = |v: &FnVal, i: usize| -> Option<i64> {
            match v {
                FnVal::Scalar(x) => Some(*x),
                FnVal::Mat2 {
                    rows: r,
                    cols: c2,
                    data,
                } if *r == rows && *c2 == cols => Some(data[i]),
                _ => None,
            }
        };
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(if get(c, i)? != 0 {
                get(t, i)?
            } else {
                get(f, i)?
            });
        }
        return Some(FnVal::Mat2 {
            rows,
            cols,
            data: out,
        });
    }
    if let Some(len) = [c, t, f].iter().find_map(|v| match v {
        FnVal::Vec1(xs) => Some(xs.len()),
        _ => None,
    }) {
        let get = |v: &FnVal, i: usize| -> Option<i64> {
            match v {
                FnVal::Scalar(x) => Some(*x),
                FnVal::Vec1(xs) if xs.len() == len => Some(xs[i]),
                _ => None,
            }
        };
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(if get(c, i)? != 0 {
                get(t, i)?
            } else {
                get(f, i)?
            });
        }
        return Some(FnVal::Vec1(out));
    }
    let cv = c.as_scalar()?;
    Some(FnVal::Scalar(if cv != 0 {
        t.as_scalar()?
    } else {
        f.as_scalar()?
    }))
}

fn eval_fn_val(
    fns: &[FnDef],
    fn_map: &HashMap<&str, usize>,
    consts: &HashMap<&str, &[i64]>,
    name: &str,
    args: &[FnVal],
    depth: usize,
) -> Option<FnVal> {
    if depth >= MAX_MC_FN_DEPTH {
        return None;
    }
    let &idx = fn_map.get(name)?;
    let f = &fns[idx];
    if args.len() != f.params.len() {
        return None;
    }
    let mut slots: Vec<FnVal> = Vec::with_capacity(args.len() + f.ops.len());
    slots.extend_from_slice(args);
    for op in &f.ops {
        let v = match op {
            Op::Id(a) => resolve_fn_val(*a, &slots)?.into_owned(),
            Op::Bin { op, a, b } => {
                let va = resolve_fn_val(*a, &slots)?;
                let vb = resolve_fn_val(*b, &slots)?;
                fn_broadcast_bin(*op, &va, &vb)?
            }
            Op::Un { op, a } => {
                let va = resolve_fn_val(*a, &slots)?;
                fn_broadcast_un(*op, &va)
            }
            Op::Sel { cond, t, f } => {
                let vc = resolve_fn_val(*cond, &slots)?;
                let vt = resolve_fn_val(*t, &slots)?;
                let vf = resolve_fn_val(*f, &slots)?;
                fn_broadcast_sel(&vc, &vt, &vf)?
            }
            Op::Iota(n) => {
                let len = resolve_fn_val(*n, &slots)?.as_scalar()?.max(0) as usize;
                if len > MAX_MC_ARR_ELEMS {
                    return None;
                }
                FnVal::Vec1((0..len as i64).collect())
            }
            Op::Fill { len, val } => {
                let n = resolve_fn_val(*len, &slots)?.as_scalar()?.max(0) as usize;
                if n > MAX_MC_ARR_ELEMS {
                    return None;
                }
                let v = resolve_fn_val(*val, &slots)?.as_scalar()?;
                FnVal::Vec1(vec![v; n])
            }
            Op::Len(a) => FnVal::Scalar(resolve_fn_val(*a, &slots)?.as_vec1()?.len() as i64),
            Op::Rows(a) => FnVal::Scalar(resolve_fn_val(*a, &slots)?.as_mat2()?.0 as i64),
            Op::Cols(a) => FnVal::Scalar(resolve_fn_val(*a, &slots)?.as_mat2()?.1 as i64),
            Op::At { arr, idx, default } => {
                let a = resolve_fn_val(*arr, &slots)?;
                let xs = a.as_vec1()?;
                let i = resolve_fn_val(*idx, &slots)?.as_scalar()?;
                let d = resolve_fn_val(*default, &slots)?.as_scalar()?;
                if i >= 0 && (i as usize) < xs.len() {
                    FnVal::Scalar(xs[i as usize])
                } else {
                    FnVal::Scalar(d)
                }
            }
            Op::At2 {
                arr,
                r,
                c,
                default,
            } => {
                let a = resolve_fn_val(*arr, &slots)?;
                let (rows, cols, data) = a.as_mat2()?;
                let rv = resolve_fn_val(*r, &slots)?.as_scalar()?;
                let cv = resolve_fn_val(*c, &slots)?.as_scalar()?;
                let d = resolve_fn_val(*default, &slots)?.as_scalar()?;
                if rv >= 0 && cv >= 0 && (rv as usize) < rows && (cv as usize) < cols {
                    FnVal::Scalar(data[(rv as usize) * cols + (cv as usize)])
                } else {
                    FnVal::Scalar(d)
                }
            }
            Op::Slice { arr, start, len } => {
                let a = resolve_fn_val(*arr, &slots)?;
                let xs = a.as_vec1()?;
                let s = resolve_fn_val(*start, &slots)?.as_scalar()?.max(0) as usize;
                let l = resolve_fn_val(*len, &slots)?.as_scalar()?.max(0) as usize;
                let s_clamped = s.min(xs.len());
                let e_clamped = s_clamped.saturating_add(l).min(xs.len());
                FnVal::Vec1(xs[s_clamped..e_clamped].to_vec())
            }
            Op::Shift1 { arr, delta, fill } => {
                let a = resolve_fn_val(*arr, &slots)?;
                let xs = a.as_vec1()?;
                let fv = resolve_fn_val(*fill, &slots)?.as_scalar()?;
                let n = xs.len() as i64;
                let mut out = vec![fv; xs.len()];
                for (i, slot) in out.iter_mut().enumerate() {
                    let src = (i as i64) - *delta;
                    if src >= 0 && src < n {
                        *slot = xs[src as usize];
                    }
                }
                FnVal::Vec1(out)
            }
            Op::Shift2 { arr, dr, dc, fill } => {
                let a = resolve_fn_val(*arr, &slots)?;
                let (rows, cols, data) = a.as_mat2()?;
                let fv = resolve_fn_val(*fill, &slots)?.as_scalar()?;
                let mut out = vec![fv; rows * cols];
                for r in 0..rows {
                    let sr = (r as i64) - *dr;
                    if sr < 0 || sr >= rows as i64 {
                        continue;
                    }
                    let sr = sr as usize;
                    for c in 0..cols {
                        let sc = (c as i64) - *dc;
                        if sc >= 0 && sc < cols as i64 {
                            out[r * cols + c] = data[sr * cols + sc as usize];
                        }
                    }
                }
                FnVal::Mat2 {
                    rows,
                    cols,
                    data: out,
                }
            }
            Op::WinSum1 { width, arr } => {
                let a = resolve_fn_val(*arr, &slots)?;
                let xs = a.as_vec1()?;
                let n = xs.len();
                let half = (*width / 2) as isize;
                let mut out = vec![0i64; n];
                for (i, slot) in out.iter_mut().enumerate() {
                    let mut acc = 0i64;
                    for k in 0..*width {
                        let idx = (i as isize) + (k as isize) - half;
                        if idx >= 0 && (idx as usize) < n {
                            acc = acc.wrapping_add(xs[idx as usize]);
                        }
                    }
                    *slot = acc;
                }
                FnVal::Vec1(out)
            }
            Op::WinSum2 { kh, kw, arr } => {
                let a = resolve_fn_val(*arr, &slots)?;
                let (rows, cols, data) = a.as_mat2()?;
                let hr = (*kh / 2) as isize;
                let hc = (*kw / 2) as isize;
                let mut out = vec![0i64; rows * cols];
                for r in 0..rows {
                    for c in 0..cols {
                        let mut acc = 0i64;
                        for kr in 0..*kh {
                            let rr = (r as isize) + (kr as isize) - hr;
                            if rr < 0 || (rr as usize) >= rows {
                                continue;
                            }
                            let rr = rr as usize;
                            for kc in 0..*kw {
                                let cc = (c as isize) + (kc as isize) - hc;
                                if cc >= 0 && (cc as usize) < cols {
                                    acc = acc.wrapping_add(data[rr * cols + (cc as usize)]);
                                }
                            }
                        }
                        out[r * cols + c] = acc;
                    }
                }
                FnVal::Mat2 {
                    rows,
                    cols,
                    data: out,
                }
            }
            Op::Rev(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let mut v = av.as_vec1()?.to_vec();
                v.reverse();
                FnVal::Vec1(v)
            }
            Op::Sort(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let mut v = av.as_vec1()?.to_vec();
                v.sort_unstable();
                FnVal::Vec1(v)
            }
            Op::Keep { mask, arr } => {
                let mv = resolve_fn_val(*mask, &slots)?;
                let av = resolve_fn_val(*arr, &slots)?;
                let m = mv.as_vec1()?;
                let a = av.as_vec1()?;
                if m.len() != a.len() {
                    return None;
                }
                FnVal::Vec1(
                    m.iter()
                        .zip(a.iter())
                        .filter_map(|(&k, &x)| if k != 0 { Some(x) } else { None })
                        .collect(),
                )
            }
            Op::Where(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let xs = av.as_vec1()?;
                FnVal::Vec1(
                    xs.iter()
                        .enumerate()
                        .filter_map(|(i, &x)| if x != 0 { Some(i as i64) } else { None })
                        .collect(),
                )
            }
            Op::Hist { arr, bins } => {
                let av = resolve_fn_val(*arr, &slots)?;
                let xs = av.as_vec1()?;
                let nb = resolve_fn_val(*bins, &slots)?.as_scalar()?.max(0) as usize;
                if nb > MAX_MC_ARR_ELEMS {
                    return None;
                }
                let mut counts = vec![0i64; nb];
                for &x in xs {
                    if x >= 0 && (x as usize) < nb {
                        counts[x as usize] += 1;
                    }
                }
                FnVal::Vec1(counts)
            }
            Op::Sum(a) => match &*resolve_fn_val(*a, &slots)? {
                FnVal::Vec1(xs) => FnVal::Scalar(xs.iter().copied().fold(0i64, i64::wrapping_add)),
                FnVal::Mat2 { data, .. } => {
                    FnVal::Scalar(data.iter().copied().fold(0i64, i64::wrapping_add))
                }
                FnVal::Scalar(v) => FnVal::Scalar(*v),
            },
            Op::SumRows(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let (rows, cols, data) = av.as_mat2()?;
                let mut out = Vec::with_capacity(rows);
                for r in 0..rows {
                    let s = data[r * cols..(r + 1) * cols]
                        .iter()
                        .copied()
                        .fold(0i64, i64::wrapping_add);
                    out.push(s);
                }
                FnVal::Vec1(out)
            }
            Op::SumCols(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let (rows, cols, data) = av.as_mat2()?;
                let mut out = vec![0i64; cols];
                for r in 0..rows {
                    for c in 0..cols {
                        out[c] = out[c].wrapping_add(data[r * cols + c]);
                    }
                }
                FnVal::Vec1(out)
            }
            Op::Prod(a) => match &*resolve_fn_val(*a, &slots)? {
                FnVal::Vec1(xs) => FnVal::Scalar(xs.iter().copied().fold(1i64, i64::wrapping_mul)),
                FnVal::Mat2 { data, .. } => {
                    FnVal::Scalar(data.iter().copied().fold(1i64, i64::wrapping_mul))
                }
                FnVal::Scalar(v) => FnVal::Scalar(*v),
            },
            Op::Amin(a) => match &*resolve_fn_val(*a, &slots)? {
                FnVal::Vec1(xs) => FnVal::Scalar(xs.iter().copied().min().unwrap_or(0)),
                FnVal::Mat2 { data, .. } => FnVal::Scalar(data.iter().copied().min().unwrap_or(0)),
                FnVal::Scalar(v) => FnVal::Scalar(*v),
            },
            Op::Amax(a) => match &*resolve_fn_val(*a, &slots)? {
                FnVal::Vec1(xs) => FnVal::Scalar(xs.iter().copied().max().unwrap_or(0)),
                FnVal::Mat2 { data, .. } => FnVal::Scalar(data.iter().copied().max().unwrap_or(0)),
                FnVal::Scalar(v) => FnVal::Scalar(*v),
            },
            Op::ScanAdd(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let xs = av.as_vec1()?;
                let mut acc = 0i64;
                let mut out = Vec::with_capacity(xs.len());
                for &x in xs {
                    acc = acc.wrapping_add(x);
                    out.push(acc);
                }
                FnVal::Vec1(out)
            }
            Op::ScanMax(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let xs = av.as_vec1()?;
                let mut acc = i64::MIN;
                let mut out = Vec::with_capacity(xs.len());
                for &x in xs {
                    acc = acc.max(x);
                    out.push(acc);
                }
                FnVal::Vec1(out)
            }
            Op::ScanMin(a) => {
                let av = resolve_fn_val(*a, &slots)?;
                let xs = av.as_vec1()?;
                let mut acc = i64::MAX;
                let mut out = Vec::with_capacity(xs.len());
                for &x in xs {
                    acc = acc.min(x);
                    out.push(acc);
                }
                FnVal::Vec1(out)
            }
            Op::Dot { a, b } => {
                let av = resolve_fn_val(*a, &slots)?;
                let bv = resolve_fn_val(*b, &slots)?;
                let xs = av.as_vec1()?;
                let ys = bv.as_vec1()?;
                if xs.len() != ys.len() {
                    return None;
                }
                let s = xs
                    .iter()
                    .zip(ys.iter())
                    .fold(0i64, |acc, (&x, &y)| acc.wrapping_add(x.wrapping_mul(y)));
                FnVal::Scalar(s)
            }
            Op::Matmul { a, b } => {
                let av = resolve_fn_val(*a, &slots)?;
                let bv = resolve_fn_val(*b, &slots)?;
                let (m, k, ad) = av.as_mat2()?;
                let (k2, n, bd) = bv.as_mat2()?;
                if k != k2 {
                    return None;
                }
                let out_len = m.checked_mul(n)?;
                if out_len > MAX_MC_ARR_ELEMS {
                    return None;
                }
                let mut out = vec![0i64; out_len];
                for i in 0..m {
                    for j in 0..n {
                        let mut acc = 0i64;
                        for kk in 0..k {
                            acc = acc.wrapping_add(ad[i * k + kk].wrapping_mul(bd[kk * n + j]));
                        }
                        out[i * n + j] = acc;
                    }
                }
                FnVal::Mat2 {
                    rows: m,
                    cols: n,
                    data: out,
                }
            }
            Op::Map { func, arr } => match &*resolve_fn_val(*arr, &slots)? {
                FnVal::Vec1(xs) => {
                    let mut out = Vec::with_capacity(xs.len());
                    for &x in xs {
                        out.push(
                            eval_fn_val(fns, fn_map, consts, func, &[FnVal::Scalar(x)], depth + 1)?
                                .as_scalar()?,
                        );
                    }
                    FnVal::Vec1(out)
                }
                FnVal::Mat2 { rows, cols, data } => {
                    let mut out = Vec::with_capacity(data.len());
                    for &x in data {
                        out.push(
                            eval_fn_val(fns, fn_map, consts, func, &[FnVal::Scalar(x)], depth + 1)?
                                .as_scalar()?,
                        );
                    }
                    FnVal::Mat2 {
                        rows: *rows,
                        cols: *cols,
                        data: out,
                    }
                }
                FnVal::Scalar(x) => FnVal::Scalar(
                    eval_fn_val(fns, fn_map, consts, func, &[FnVal::Scalar(*x)], depth + 1)?
                        .as_scalar()?,
                ),
            },
            Op::Zip { func, a, b } => {
                let va = resolve_fn_val(*a, &slots)?;
                let vb = resolve_fn_val(*b, &slots)?;
                let call2 = |x: i64, y: i64| -> Option<i64> {
                    eval_fn_val(
                        fns,
                        fn_map,
                        consts,
                        func,
                        &[FnVal::Scalar(x), FnVal::Scalar(y)],
                        depth + 1,
                    )?
                    .as_scalar()
                };
                match (&*va, &*vb) {
                    (FnVal::Vec1(xs), FnVal::Vec1(ys)) if xs.len() == ys.len() => {
                        let mut out = Vec::with_capacity(xs.len());
                        for (&x, &y) in xs.iter().zip(ys.iter()) {
                            out.push(call2(x, y)?);
                        }
                        FnVal::Vec1(out)
                    }
                    (FnVal::Vec1(xs), FnVal::Scalar(y)) => {
                        let mut out = Vec::with_capacity(xs.len());
                        for &x in xs {
                            out.push(call2(x, *y)?);
                        }
                        FnVal::Vec1(out)
                    }
                    (FnVal::Scalar(x), FnVal::Vec1(ys)) => {
                        let mut out = Vec::with_capacity(ys.len());
                        for &y in ys {
                            out.push(call2(*x, y)?);
                        }
                        FnVal::Vec1(out)
                    }
                    (
                        FnVal::Mat2 {
                            rows: r1,
                            cols: c1,
                            data: d1,
                        },
                        FnVal::Mat2 {
                            rows: r2,
                            cols: c2,
                            data: d2,
                        },
                    ) if r1 == r2 && c1 == c2 => {
                        let mut out = Vec::with_capacity(d1.len());
                        for (&x, &y) in d1.iter().zip(d2.iter()) {
                            out.push(call2(x, y)?);
                        }
                        FnVal::Mat2 {
                            rows: *r1,
                            cols: *c1,
                            data: out,
                        }
                    }
                    _ => return None,
                }
            }
            Op::Fold { func, init, arr } => {
                let mut acc = resolve_fn_val(*init, &slots)?.as_scalar()?;
                let av = resolve_fn_val(*arr, &slots)?;
                for &x in av.as_vec1()? {
                    acc = eval_fn_val(
                        fns,
                        fn_map,
                        consts,
                        func,
                        &[FnVal::Scalar(acc), FnVal::Scalar(x)],
                        depth + 1,
                    )?
                    .as_scalar()?;
                }
                FnVal::Scalar(acc)
            }
            Op::Scan { func, init, arr } => {
                let mut acc = resolve_fn_val(*init, &slots)?.as_scalar()?;
                let av = resolve_fn_val(*arr, &slots)?;
                let xs = av.as_vec1()?;
                let mut out = Vec::with_capacity(xs.len());
                for &x in xs {
                    acc = eval_fn_val(
                        fns,
                        fn_map,
                        consts,
                        func,
                        &[FnVal::Scalar(acc), FnVal::Scalar(x)],
                        depth + 1,
                    )?
                    .as_scalar()?;
                    out.push(acc);
                }
                FnVal::Vec1(out)
            }
            Op::Gen { func, len } => {
                let n = resolve_fn_val(*len, &slots)?.as_scalar()?.max(0) as usize;
                if n > MAX_MC_ARR_ELEMS {
                    return None;
                }
                let mut out = Vec::with_capacity(n);
                for i in 0..n as i64 {
                    out.push(
                        eval_fn_val(fns, fn_map, consts, func, &[FnVal::Scalar(i)], depth + 1)?
                            .as_scalar()?,
                    );
                }
                FnVal::Vec1(out)
            }
            Op::Gen2 { func, rows, cols } => {
                let rn = resolve_fn_val(*rows, &slots)?.as_scalar()?.max(0) as usize;
                let cn = resolve_fn_val(*cols, &slots)?.as_scalar()?.max(0) as usize;
                let total = rn.checked_mul(cn)?;
                if total > MAX_MC_ARR_ELEMS {
                    return None;
                }
                let mut out = Vec::with_capacity(total);
                for r in 0..rn as i64 {
                    for c in 0..cn as i64 {
                        out.push(
                            eval_fn_val(
                                fns,
                                fn_map,
                                consts,
                                func,
                                &[FnVal::Scalar(r), FnVal::Scalar(c)],
                                depth + 1,
                            )?
                            .as_scalar()?,
                        );
                    }
                }
                FnVal::Mat2 {
                    rows: rn,
                    cols: cn,
                    data: out,
                }
            }
            Op::Fix {
                max_steps,
                func,
                init,
            } => {
                let mut cur = resolve_fn_val(*init, &slots)?.as_scalar()?;
                for _ in 0..*max_steps {
                    let next = eval_fn_val(
                        fns,
                        fn_map,
                        consts,
                        func,
                        &[FnVal::Scalar(cur)],
                        depth + 1,
                    )?
                    .as_scalar()?;
                    if next == cur {
                        break;
                    }
                    cur = next;
                }
                FnVal::Scalar(cur)
            }
            Op::Call { func, args } => {
                let mut sub = Vec::with_capacity(args.len());
                for x in args {
                    sub.push(resolve_fn_val(*x, &slots)?.into_owned());
                }
                eval_fn_val(fns, fn_map, consts, func, &sub, depth + 1)?
            }
            Op::ConstGet { name, idx } => {
                let vals = consts.get(name.as_str())?;
                if vals.is_empty() {
                    return None;
                }
                let i = resolve_fn_val(*idx, &slots)?
                    .as_scalar()?
                    .clamp(0, (vals.len() - 1) as i64) as usize;
                FnVal::Scalar(vals[i])
            }
            Op::ConstLen { name } => FnVal::Scalar(consts.get(name.as_str())?.len() as i64),
        };
        slots.push(v);
    }
    slots.pop()
}

/// Evaluates a pure `FnDef` (including pure 1D/2D array ops) directly during model checking.
/// Returns `None` if evaluation cannot be completed faithfully (e.g. recursion depth or array cap
/// exceeded, or unknown function) so the caller never silently substitutes `0` and claims
/// `exhaustive: true`.
fn eval_scalar_fn(
    fns: &[FnDef],
    fn_map: &HashMap<&str, usize>,
    consts: &HashMap<&str, &[i64]>,
    name: &str,
    args: &[i64],
    depth: usize,
) -> Option<i64> {
    if let Some(cname) = name.strip_prefix("__const_get:") {
        let vals = consts.get(cname)?;
        if vals.is_empty() {
            return None;
        }
        let i = args
            .first()
            .copied()
            .unwrap_or(0)
            .clamp(0, (vals.len() - 1) as i64) as usize;
        return Some(vals[i]);
    }
    if let Some(cname) = name.strip_prefix("__const_len:") {
        return consts.get(cname).map(|v| v.len() as i64);
    }
    let fn_args: Vec<FnVal> = args.iter().copied().map(FnVal::Scalar).collect();
    eval_fn_val(fns, fn_map, consts, name, &fn_args, depth)?.as_scalar()
}

struct TxArgDomain {
    combos: Vec<Vec<i64>>,
    truncated: bool,
}

struct BfsNode {
    parent: Option<usize>,
    tx_idx: usize,
    args_idx: usize,
}

fn reconstruct_trace(
    nodes: &[BfsNode],
    mut cur_node: usize,
    last_tx_idx: usize,
    last_args_idx: usize,
    compiled_txs: &[CompiledTx],
    tx_domains: &[TxArgDomain],
) -> Vec<TraceStep> {
    let mut steps = vec![TraceStep {
        tx: compiled_txs[last_tx_idx].name.clone(),
        args: tx_domains[last_tx_idx].combos[last_args_idx].clone(),
    }];
    while let Some(p) = nodes[cur_node].parent {
        let n = &nodes[cur_node];
        steps.push(TraceStep {
            tx: compiled_txs[n.tx_idx].name.clone(),
            args: tx_domains[n.tx_idx].combos[n.args_idx].clone(),
        });
        cur_node = p;
    }
    steps.reverse();
    steps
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
            dead_transitions: Vec::new(),
        });
    };
    if checked.module.invs.is_empty() || cfg.max_states == 0 {
        return Ok(ModelCheckProof {
            states_explored: 0,
            transitions_fired: 0,
            invariants_checked: 0,
            exhaustive: cfg.max_states > 0,
            elapsed_us: start.elapsed().as_micros() as u64,
            dead_transitions: Vec::new(),
        });
    }

    let compiled_txs = compile_txs(schema, &checked.module.txs);
    let compiled_invs = compile_invs(schema, &checked.module.invs);
    let fn_map: HashMap<&str, usize> = checked
        .module
        .fns
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.as_str(), i))
        .collect();
    let consts_map: HashMap<&str, &[i64]> = checked
        .module
        .consts
        .iter()
        .map(|c| (c.name.as_str(), c.values.as_slice()))
        .collect();

    let init = StateSnapshot::initial(schema);
    let fns_ref_init = &checked.module.fns;
    let init_fn_incomplete = Cell::new(false);
    for inv in &compiled_invs {
        let step_inc = Cell::new(false);
        let step_eval = |fn_name: &str, fn_args: &[i64]| {
            match eval_scalar_fn(fns_ref_init, &fn_map, &consts_map, fn_name, fn_args, 0) {
                Some(v) => v,
                None => {
                    step_inc.set(true);
                    init_fn_incomplete.set(true);
                    0
                }
            }
        };
        if let Some(reason) = check_single_compiled_inv(&inv.kind, &init, &step_eval)
            && !step_inc.get()
        {
            return Err(ModelCheckFailure {
                invariant: inv.name.clone(),
                reason,
                trace: Vec::new(),
                failing_state: init.format_compact(schema),
                states_explored: 1,
                elapsed_us: start.elapsed().as_micros() as u64,
            });
        }
    }

    // Exact Cone-of-Influence (COI) reduction per invariant with SSA backward dataflow
    // column slicing: proves each independent protocol slice exhaustively while ignoring
    // cosmetic registers (`tick`, `score`, pointers) and unobservable pass-through columns.
    let mut groups: Vec<(CoiSlice, Vec<usize>, Vec<usize>)> = Vec::new();
    for (inv_idx, inv) in compiled_invs.iter().enumerate() {
        if is_statically_discharged(inv, schema) {
            continue;
        }
        let (slice, active_txs) = compute_coi_slice(inv, schema, &compiled_txs);
        if let Some(existing) = groups
            .iter_mut()
            .find(|(s, txs, _)| *s == slice && *txs == active_txs)
        {
            existing.2.push(inv_idx);
        } else {
            groups.push((slice, active_txs, vec![inv_idx]));
        }
    }

    let mut total_states = 0usize;
    let mut total_transitions = 0usize;
    let mut all_exhaustive = !init_fn_incomplete.get();
    let mut covered_txs = vec![false; compiled_txs.len()];
    let mut tx_committed = vec![false; compiled_txs.len()];
    let fns_ref = &checked.module.fns;

    for (slice, active_txs, inv_indices) in &groups {
        for &t in active_txs {
            covered_txs[t] = true;
        }
        let group_invs: Vec<&CompiledInv> = inv_indices.iter().map(|&i| &compiled_invs[i]).collect();
        let (states, fired, exh) = run_coi_bfs(
            schema,
            &init,
            slice,
            active_txs,
            &group_invs,
            &checked.module.txs,
            &compiled_txs,
            fns_ref,
            &fn_map,
            &consts_map,
            cfg,
            start,
            &mut tx_committed,
        )?;
        total_states += states;
        total_transitions += fired;
        all_exhaustive &= exh;
    }

    // Preserve `reg_range_safety` for any `tx` that was not part of any invariant's COI slice
    // (e.g. a cosmetic register setter that writes outside its declared range).
    let mut next = init.clone();
    let mut slots: Vec<i64> = Vec::with_capacity(64);
    for (tx_idx, tx) in compiled_txs.iter().enumerate() {
        if covered_txs[tx_idx] {
            continue;
        }
        let domain = enumerate_tx_args(&checked.module.txs[tx_idx], None, cfg.max_param_domain);
        for (args_idx, args) in domain.combos.iter().enumerate() {
            next.copy_from(&init);
            total_transitions += 1;
            let step_inc = Cell::new(false);
            match exec_compiled_tx(
                tx,
                args,
                &mut next,
                Some(cfg.max_cap),
                &mut slots,
                |fn_name, fn_args| {
                    match eval_scalar_fn(fns_ref, &fn_map, &consts_map, fn_name, fn_args, 0) {
                        Some(v) => v,
                        None => {
                            step_inc.set(true);
                            0
                        }
                    }
                },
            ) {
                Ok(outcome) => {
                    if !step_inc.get() && outcome.committed {
                        tx_committed[tx_idx] = true;
                    }
                }
                Err(runtime_err) if !step_inc.get() => {
                    return Err(ModelCheckFailure {
                        invariant: "reg_range_safety".into(),
                        reason: runtime_err,
                        trace: vec![TraceStep {
                            tx: tx.name.clone(),
                            args: domain.combos[args_idx].clone(),
                        }],
                        failing_state: init.format_compact(schema),
                        states_explored: total_states.max(1),
                        elapsed_us: start.elapsed().as_micros() as u64,
                    });
                }
                Err(_) => {}
            }
        }
    }

    let dead_transitions = if all_exhaustive {
        compiled_txs
            .iter()
            .enumerate()
            .filter(|(i, _)| covered_txs[*i] && !tx_committed[*i])
            .map(|(_, tx)| tx.name.clone())
            .collect()
    } else {
        Vec::new()
    };

    Ok(ModelCheckProof {
        states_explored: total_states,
        transitions_fired: total_transitions,
        invariants_checked: checked.module.invs.len(),
        exhaustive: all_exhaustive,
        elapsed_us: start.elapsed().as_micros() as u64,
        dead_transitions,
    })
}

/// Returns `true` when `inv` is already mathematically guaranteed for ALL states by the schema's
/// structural register ranges (`lo..=hi`) or container capacities (`0..=cap`).
/// (`reg_range_safety` still verifies all `tx` writes stay within declared register ranges.)
fn is_statically_discharged(inv: &CompiledInv, schema: &StateSchema) -> bool {
    match &inv.kind {
        CompiledInvKind::RegBound {
            reg_idx,
            cmp,
            rhs: CompiledRegRhs::Lit(k),
            ..
        } => {
            let r = schema.regs[*reg_idx].range;
            match cmp {
                CmpOp::Ge => r.lo() >= *k,
                CmpOp::Gt => r.lo() > *k,
                CmpOp::Le => r.hi() <= *k,
                CmpOp::Lt => r.hi() < *k,
                CmpOp::Eq => r.lo() == *k && r.hi() == *k,
                CmpOp::Ne => !r.contains(*k),
            }
        }
        CompiledInvKind::CountBound {
            target, cmp, bound, ..
        } => {
            let cap = match *target {
                CompiledCountTarget::Table(i) => schema.tables[i].cap as i64,
                CompiledCountTarget::Rel(i) => schema.rels[i].cap as i64,
                CompiledCountTarget::Queue(i) => schema.queues[i].cap as i64,
            };
            match cmp {
                CmpOp::Ge => 0 >= *bound,
                CmpOp::Gt => 0 > *bound,
                CmpOp::Le => cap <= *bound,
                CmpOp::Lt => cap < *bound,
                CmpOp::Eq => cap == 0 && *bound == 0,
                CmpOp::Ne => *bound < 0 || *bound > cap,
            }
        }
        _ => false,
    }
}

/// Exact Cone-of-Influence (COI) state projection mask (registers, tables + read columns,
/// relations, and queues).
#[derive(Debug, Clone, PartialEq, Eq)]
struct CoiSlice {
    regs: Vec<bool>,
    tables: Vec<bool>,
    /// Per-table column observability mask: columns never read by the invariant or active txs
    /// are zeroed in projected states (sound & complete column-level COI).
    tbl_cols: Vec<Vec<bool>>,
    rels: Vec<bool>,
    queues: Vec<bool>,
}

impl CoiSlice {
    fn empty(schema: &StateSchema) -> Self {
        Self {
            regs: vec![false; schema.regs.len()],
            tables: vec![false; schema.tables.len()],
            tbl_cols: schema.tables.iter().map(|t| vec![false; t.cols]).collect(),
            rels: vec![false; schema.rels.len()],
            queues: vec![false; schema.queues.len()],
        }
    }

    /// Projects `state` onto this COI slice (resetting non-COI components to `init` and zeroing
    /// unobservable table columns) so BFS deduplicates only observable state.
    fn project(&self, state: &mut StateSnapshot, init: &StateSnapshot) {
        for (i, &keep) in self.regs.iter().enumerate() {
            if !keep {
                state.regs[i] = init.regs[i];
            }
        }
        for (i, &keep) in self.tables.iter().enumerate() {
            if !keep {
                state.tables[i].clear();
            } else {
                let col_mask = &self.tbl_cols[i];
                for row in state.tables[i].values_mut() {
                    for (c, val) in row.iter_mut().enumerate() {
                        if !col_mask.get(c).copied().unwrap_or(false) {
                            *val = 0;
                        }
                    }
                }
            }
        }
        for (i, &keep) in self.rels.iter().enumerate() {
            if !keep {
                state.rels[i].clear();
            }
        }
        for (i, &keep) in self.queues.iter().enumerate() {
            if !keep {
                state.queues[i].clear();
            }
        }
    }
}

/// Checks whether `tx` writes to any state component currently inside `slice`.
fn tx_writes_slice(tx: &CompiledTx, slice: &CoiSlice) -> bool {
    for op in &tx.ops {
        let hits = match op {
            CompiledTxOp::RegSet { idx, .. } => slice.regs[*idx],
            CompiledTxOp::TblPut { idx, .. } | CompiledTxOp::TblDel { idx, .. } => {
                slice.tables[*idx]
            }
            CompiledTxOp::RelAdd { idx, .. }
            | CompiledTxOp::RelDel { idx, .. }
            | CompiledTxOp::RelDelWhere { idx, .. } => slice.rels[*idx],
            CompiledTxOp::QPush { idx, .. } | CompiledTxOp::QPop { idx } => slice.queues[*idx],
            _ => false,
        };
        if hits {
            return true;
        }
    }
    false
}

fn mark_arg_obs(arg: Arg, obs: &mut [bool]) {
    if let Arg::Ref(r) = arg
        && let Some(slot) = obs.get_mut(r.0 as usize)
    {
        *slot = true;
    }
}

/// Backward SSA dataflow pass over `tx`: marks only the state reads (and specific table columns)
/// that actually influence a `guard` or a write to `slice`.
fn collect_tx_observable_reads(tx: &CompiledTx, slice: &mut CoiSlice) -> bool {
    let total_slots = tx.param_count + tx.ops.len();
    let mut obs = vec![false; total_slots];
    let mut changed = false;

    // Seed observable SSA values from guards and writes targeting `slice`.
    for op in &tx.ops {
        match op {
            CompiledTxOp::Guard(cond) => mark_arg_obs(*cond, &mut obs),
            CompiledTxOp::RegSet { idx, val, .. } if slice.regs[*idx] => {
                mark_arg_obs(*val, &mut obs);
            }
            CompiledTxOp::TblPut { idx, id, cols, .. } if slice.tables[*idx] => {
                mark_arg_obs(*id, &mut obs);
                for (c, a) in cols.iter().enumerate() {
                    if slice.tbl_cols[*idx].get(c).copied().unwrap_or(false) {
                        mark_arg_obs(*a, &mut obs);
                    }
                }
            }
            CompiledTxOp::TblDel { idx, id } if slice.tables[*idx] => {
                mark_arg_obs(*id, &mut obs);
            }
            CompiledTxOp::RelAdd { idx, vals, .. } | CompiledTxOp::RelDel { idx, vals }
                if slice.rels[*idx] =>
            {
                for v in vals {
                    mark_arg_obs(*v, &mut obs);
                }
            }
            CompiledTxOp::RelDelWhere { idx, val, .. } if slice.rels[*idx] => {
                mark_arg_obs(*val, &mut obs);
            }
            CompiledTxOp::QPush { idx, val, .. } if slice.queues[*idx] => {
                mark_arg_obs(*val, &mut obs);
            }
            _ => {}
        }
    }

    // Propagate observability backward through pure SSA ops and record observable state reads.
    for (op_idx, op) in tx.ops.iter().enumerate().rev() {
        let slot_idx = tx.param_count + op_idx;
        if !obs[slot_idx] {
            continue;
        }
        match op {
            CompiledTxOp::Id(a) | CompiledTxOp::Un { a, .. } => mark_arg_obs(*a, &mut obs),
            CompiledTxOp::Bin { a, b, .. } => {
                mark_arg_obs(*a, &mut obs);
                mark_arg_obs(*b, &mut obs);
            }
            CompiledTxOp::Sel { cond, t, f } => {
                mark_arg_obs(*cond, &mut obs);
                mark_arg_obs(*t, &mut obs);
                mark_arg_obs(*f, &mut obs);
            }
            CompiledTxOp::CallFn { args, .. } => {
                for a in args {
                    mark_arg_obs(*a, &mut obs);
                }
            }
            CompiledTxOp::ConstGet { idx, .. } => {
                mark_arg_obs(*idx, &mut obs);
            }
            CompiledTxOp::RegGet { idx } if !slice.regs[*idx] => {
                slice.regs[*idx] = true;
                changed = true;
            }
            CompiledTxOp::TblHas { idx, id } => {
                mark_arg_obs(*id, &mut obs);
                if !slice.tables[*idx] {
                    slice.tables[*idx] = true;
                    changed = true;
                }
            }
            CompiledTxOp::TblGet { idx, id, col } => {
                mark_arg_obs(*id, &mut obs);
                if !slice.tables[*idx] {
                    slice.tables[*idx] = true;
                    changed = true;
                }
                if let Some(c) = slice.tbl_cols[*idx].get_mut(*col)
                    && !*c
                {
                    *c = true;
                    changed = true;
                }
            }
            CompiledTxOp::TblCount { idx } if !slice.tables[*idx] => {
                slice.tables[*idx] = true;
                changed = true;
            }
            CompiledTxOp::RelHas { idx, vals } => {
                for v in vals {
                    mark_arg_obs(*v, &mut obs);
                }
                if !slice.rels[*idx] {
                    slice.rels[*idx] = true;
                    changed = true;
                }
            }
            CompiledTxOp::RelCount { idx } if !slice.rels[*idx] => {
                slice.rels[*idx] = true;
                changed = true;
            }
            CompiledTxOp::QLen { idx }
            | CompiledTxOp::QFull { idx, .. }
            | CompiledTxOp::QPeek { idx }
                if !slice.queues[*idx] =>
            {
                slice.queues[*idx] = true;
                changed = true;
            }
            // Mutation ops whose return value feeds an observable value also read their target.
            CompiledTxOp::TblPut { idx, id, .. } | CompiledTxOp::TblDel { idx, id } => {
                mark_arg_obs(*id, &mut obs);
                if !slice.tables[*idx] {
                    slice.tables[*idx] = true;
                    changed = true;
                }
            }
            CompiledTxOp::RelAdd { idx, vals, .. } | CompiledTxOp::RelDel { idx, vals } => {
                for v in vals {
                    mark_arg_obs(*v, &mut obs);
                }
                if !slice.rels[*idx] {
                    slice.rels[*idx] = true;
                    changed = true;
                }
            }
            CompiledTxOp::RelDelWhere { idx, val, .. } => {
                mark_arg_obs(*val, &mut obs);
                if !slice.rels[*idx] {
                    slice.rels[*idx] = true;
                    changed = true;
                }
            }
            CompiledTxOp::QPush { idx, .. } | CompiledTxOp::QPop { idx }
                if !slice.queues[*idx] =>
            {
                slice.queues[*idx] = true;
                changed = true;
            }
            _ => {}
        }
    }
    changed
}

fn seed_slice_from_inv(inv: &CompiledInv, schema: &StateSchema) -> CoiSlice {
    let mut s = CoiSlice::empty(schema);
    match &inv.kind {
        CompiledInvKind::NoDangling {
            rel_idx, tbl_idx, ..
        } => {
            s.rels[*rel_idx] = true;
            s.tables[*tbl_idx] = true;
        }
        CompiledInvKind::ColImpliesNoRel {
            tbl_idx,
            col,
            rel_idx,
            ..
        } => {
            s.tables[*tbl_idx] = true;
            if let Some(slot) = s.tbl_cols[*tbl_idx].get_mut(*col) {
                *slot = true;
            }
            s.rels[*rel_idx] = true;
        }
        CompiledInvKind::CountEq {
            target, reg_idx, ..
        } => {
            s.regs[*reg_idx] = true;
            match *target {
                CompiledCountTarget::Table(i) => s.tables[i] = true,
                CompiledCountTarget::Rel(i) => s.rels[i] = true,
                CompiledCountTarget::Queue(i) => s.queues[i] = true,
            }
        }
        CompiledInvKind::RegBound { reg_idx, rhs, .. } => {
            s.regs[*reg_idx] = true;
            if let CompiledRegRhs::Reg(r2) = *rhs {
                s.regs[r2] = true;
            }
        }
        CompiledInvKind::CountBound { target, .. } => match *target {
            CompiledCountTarget::Table(i) => s.tables[i] = true,
            CompiledCountTarget::Rel(i) => s.rels[i] = true,
            CompiledCountTarget::Queue(i) => s.queues[i] = true,
        },
        CompiledInvKind::Expr { ops } => {
            for op in ops {
                match op {
                    CompiledTxOp::RegGet { idx } => s.regs[*idx] = true,
                    CompiledTxOp::TblHas { idx, .. } | CompiledTxOp::TblCount { idx } => {
                        s.tables[*idx] = true;
                    }
                    CompiledTxOp::TblGet { idx, col, .. } => {
                        s.tables[*idx] = true;
                        if *col < s.tbl_cols[*idx].len() {
                            s.tbl_cols[*idx][*col] = true;
                        }
                    }
                    CompiledTxOp::RelHas { idx, .. } | CompiledTxOp::RelCount { idx } => {
                        s.rels[*idx] = true;
                    }
                    CompiledTxOp::QLen { idx }
                    | CompiledTxOp::QFull { idx, .. }
                    | CompiledTxOp::QPeek { idx } => {
                        s.queues[*idx] = true;
                    }
                    _ => {}
                }
            }
        }
    }
    s
}

fn compute_coi_slice(
    inv: &CompiledInv,
    schema: &StateSchema,
    compiled_txs: &[CompiledTx],
) -> (CoiSlice, Vec<usize>) {
    let mut slice = seed_slice_from_inv(inv, schema);
    loop {
        let mut changed = false;
        for tx in compiled_txs {
            if tx_writes_slice(tx, &slice) && collect_tx_observable_reads(tx, &mut slice) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let active_txs: Vec<usize> = compiled_txs
        .iter()
        .enumerate()
        .filter_map(|(i, tx)| tx_writes_slice(tx, &slice).then_some(i))
        .collect();
    (slice, active_txs)
}

/// Computes which parameters (`0..tx.param_count`) of `tx` can influence a guard, a write to
/// `slice`, or any `RegSet` range check. Parameters with `false` are provably irrelevant to this
/// COI slice and can be instantiated at a single representative value without losing completeness.
fn compute_tx_obs_params(tx: &CompiledTx, slice: &CoiSlice) -> Vec<bool> {
    let total_slots = tx.param_count + tx.ops.len();
    let mut obs = vec![false; total_slots];

    for op in &tx.ops {
        match op {
            CompiledTxOp::Guard(cond) => mark_arg_obs(*cond, &mut obs),
            CompiledTxOp::RegSet { val, .. } => mark_arg_obs(*val, &mut obs),
            CompiledTxOp::TblPut { idx, id, cols, .. } if slice.tables[*idx] => {
                mark_arg_obs(*id, &mut obs);
                for (c, a) in cols.iter().enumerate() {
                    if slice.tbl_cols[*idx].get(c).copied().unwrap_or(false) {
                        mark_arg_obs(*a, &mut obs);
                    }
                }
            }
            CompiledTxOp::TblDel { idx, id } if slice.tables[*idx] => {
                mark_arg_obs(*id, &mut obs);
            }
            CompiledTxOp::RelAdd { idx, vals, .. } | CompiledTxOp::RelDel { idx, vals }
                if slice.rels[*idx] =>
            {
                for v in vals {
                    mark_arg_obs(*v, &mut obs);
                }
            }
            CompiledTxOp::RelDelWhere { idx, val, .. } if slice.rels[*idx] => {
                mark_arg_obs(*val, &mut obs);
            }
            CompiledTxOp::QPush { idx, val, .. } if slice.queues[*idx] => {
                mark_arg_obs(*val, &mut obs);
            }
            _ => {}
        }
    }

    for (op_idx, op) in tx.ops.iter().enumerate().rev() {
        let slot_idx = tx.param_count + op_idx;
        if !obs[slot_idx] {
            continue;
        }
        match op {
            CompiledTxOp::Id(a) | CompiledTxOp::Un { a, .. } => mark_arg_obs(*a, &mut obs),
            CompiledTxOp::Bin { a, b, .. } => {
                mark_arg_obs(*a, &mut obs);
                mark_arg_obs(*b, &mut obs);
            }
            CompiledTxOp::Sel { cond, t, f } => {
                mark_arg_obs(*cond, &mut obs);
                mark_arg_obs(*t, &mut obs);
                mark_arg_obs(*f, &mut obs);
            }
            CompiledTxOp::CallFn { args, .. } => {
                for a in args {
                    mark_arg_obs(*a, &mut obs);
                }
            }
            CompiledTxOp::ConstGet { idx, .. } => mark_arg_obs(*idx, &mut obs),
            CompiledTxOp::TblHas { id, .. }
            | CompiledTxOp::TblGet { id, .. }
            | CompiledTxOp::TblPut { id, .. }
            | CompiledTxOp::TblDel { id, .. } => mark_arg_obs(*id, &mut obs),
            CompiledTxOp::RelHas { vals, .. }
            | CompiledTxOp::RelAdd { vals, .. }
            | CompiledTxOp::RelDel { vals, .. } => {
                for v in vals {
                    mark_arg_obs(*v, &mut obs);
                }
            }
            CompiledTxOp::RelDelWhere { val, .. } => mark_arg_obs(*val, &mut obs),
            _ => {}
        }
    }

    obs[..tx.param_count].to_vec()
}

#[allow(clippy::too_many_arguments)]
fn run_coi_bfs(
    schema: &StateSchema,
    init: &StateSnapshot,
    slice: &CoiSlice,
    active_txs: &[usize],
    group_invs: &[&CompiledInv],
    tx_defs: &[TxDef],
    compiled_txs: &[CompiledTx],
    fns_ref: &[FnDef],
    fn_map: &HashMap<&str, usize>,
    consts_map: &HashMap<&str, &[i64]>,
    cfg: ModelCheckConfig,
    start: Instant,
    tx_committed: &mut [bool],
) -> Result<(usize, usize, bool), ModelCheckFailure> {
    if active_txs.is_empty() {
        return Ok((1, 0, true));
    }

    // Track whether ANY relevant (post-COI) container had its capacity shrunk below declared `cap`.
    let cap_shrunk = schema
        .tables
        .iter()
        .enumerate()
        .any(|(i, t)| slice.tables[i] && t.cap > cfg.max_cap)
        || schema
            .rels
            .iter()
            .enumerate()
            .any(|(i, r)| slice.rels[i] && r.cap > cfg.max_cap)
        || schema
            .queues
            .iter()
            .enumerate()
            .any(|(i, q)| slice.queues[i] && q.cap > cfg.max_cap);

    // Precompute COI-exact parameter domains for every active tx, recording any truncation.
    let mut slice_tx_domains: Vec<TxArgDomain> = (0..compiled_txs.len())
        .map(|_| TxArgDomain {
            combos: Vec::new(),
            truncated: false,
        })
        .collect();
    let mut params_truncated = false;
    for &tx_idx in active_txs {
        let obs_params = compute_tx_obs_params(&compiled_txs[tx_idx], slice);
        let dom = enumerate_tx_args(&tx_defs[tx_idx], Some(&obs_params), cfg.max_param_domain);
        params_truncated |= dom.truncated;
        slice_tx_domains[tx_idx] = dom;
    }

    let mut visited: HashSet<StateSnapshot> = HashSet::with_capacity(cfg.max_states.min(1024));
    let mut nodes: Vec<BfsNode> = Vec::with_capacity(cfg.max_states.min(1024));
    let mut queue: VecDeque<(StateSnapshot, usize)> = VecDeque::new();
    let mut init_proj = init.clone();
    slice.project(&mut init_proj, init);
    visited.insert(init_proj.clone());
    nodes.push(BfsNode {
        parent: None,
        tx_idx: 0,
        args_idx: 0,
    });
    queue.push_back((init_proj.clone(), 0));

    let mut transitions_fired = 0usize;
    let mut bfs_complete = true;
    let mut fn_incomplete = false;
    let mut next = init_proj;
    let mut slots: Vec<i64> = Vec::with_capacity(64);

    while let Some((cur_state, cur_node)) = queue.pop_front() {
        for &tx_idx in active_txs {
            let tx = &compiled_txs[tx_idx];
            let arg_combos = &slice_tx_domains[tx_idx].combos;
            for (args_idx, args) in arg_combos.iter().enumerate() {
                next.copy_from(&cur_state);
                let step_fn_inc = Cell::new(false);
                let res = exec_compiled_tx(
                    tx,
                    args,
                    &mut next,
                    Some(cfg.max_cap),
                    &mut slots,
                    |fn_name, fn_args| {
                        match eval_scalar_fn(fns_ref, fn_map, consts_map, fn_name, fn_args, 0) {
                            Some(v) => v,
                            None => {
                                step_fn_inc.set(true);
                                0
                            }
                        }
                    },
                );
                transitions_fired += 1;

                if step_fn_inc.get() {
                    fn_incomplete = true;
                    continue;
                }

                match res {
                    Err(runtime_err) => {
                        let trace = reconstruct_trace(
                            &nodes,
                            cur_node,
                            tx_idx,
                            args_idx,
                            compiled_txs,
                            &slice_tx_domains,
                        );
                        return Err(ModelCheckFailure {
                            invariant: "reg_range_safety".into(),
                            reason: runtime_err,
                            trace,
                            failing_state: cur_state.format_compact(schema),
                            states_explored: visited.len(),
                            elapsed_us: start.elapsed().as_micros() as u64,
                        });
                    }
                    Ok(outcome) if !outcome.committed => continue,
                    Ok(_) => {
                        tx_committed[tx_idx] = true;
                    }
                }

                // Project onto COI before checking invariants & deduplicating visited states.
                slice.project(&mut next, init);

                for inv in group_invs {
                    let inv_fn_inc = Cell::new(false);
                    let eval_fn = |fn_name: &str, fn_args: &[i64]| {
                        match eval_scalar_fn(fns_ref, fn_map, consts_map, fn_name, fn_args, 0) {
                            Some(v) => v,
                            None => {
                                inv_fn_inc.set(true);
                                0
                            }
                        }
                    };
                    if let Some(reason) = check_single_compiled_inv(&inv.kind, &next, &eval_fn) {
                        if inv_fn_inc.get() {
                            fn_incomplete = true;
                        } else {
                            let trace = reconstruct_trace(
                                &nodes,
                                cur_node,
                                tx_idx,
                                args_idx,
                                compiled_txs,
                                &slice_tx_domains,
                            );
                            return Err(ModelCheckFailure {
                                invariant: inv.name.clone(),
                                reason,
                                trace,
                                failing_state: next.format_compact(schema),
                                states_explored: visited.len(),
                                elapsed_us: start.elapsed().as_micros() as u64,
                            });
                        }
                    } else if inv_fn_inc.get() {
                        fn_incomplete = true;
                    }
                }

                if !visited.contains(&next) {
                    let inserted = next.clone();
                    visited.insert(inserted.clone());
                    if visited.len() >= cfg.max_states {
                        bfs_complete = false;
                        break;
                    }
                    let child_node = nodes.len();
                    nodes.push(BfsNode {
                        parent: Some(cur_node),
                        tx_idx,
                        args_idx,
                    });
                    queue.push_back((inserted, child_node));
                }
            }
            if !bfs_complete {
                break;
            }
        }
        if !bfs_complete {
            break;
        }
    }

    let bounded_abstraction = cap_shrunk || params_truncated;
    let exhaustive = bfs_complete && !bounded_abstraction && !fn_incomplete;
    Ok((visited.len(), transitions_fired, exhaustive))
}

fn enumerate_tx_args(
    tx: &TxDef,
    obs_params: Option<&[bool]>,
    max_domain: i64,
) -> TxArgDomain {
    let mut combos = vec![Vec::with_capacity(tx.params.len())];
    let mut truncated = false;
    let eff_max = max_domain.max(1);
    for (pi, p) in tx.params.iter().enumerate() {
        let lo = p.range.lo();
        let hi = if obs_params.is_some_and(|obs| !obs[pi]) {
            // Provably dead parameter in this COI slice: a single representative is exact.
            lo
        } else {
            let full_span: i128 = (p.range.hi() as i128) - (lo as i128) + 1;
            if max_domain <= 0 || full_span > eff_max as i128 {
                truncated = true;
            }
            p.range.hi().min(lo.saturating_add(eff_max - 1))
        };
        let count = ((hi as i128) - (lo as i128) + 1) as usize;
        if combos.len().saturating_mul(count) > MAX_ARG_COMBOS_PER_TX {
            truncated = true;
        }
        let mut next = Vec::with_capacity(
            combos.len().saturating_mul(count).min(MAX_ARG_COMBOS_PER_TX),
        );
        'outer: for c in &combos {
            for v in lo..=hi {
                let mut row = c.clone();
                row.push(v);
                next.push(row);
                if next.len() >= MAX_ARG_COMBOS_PER_TX {
                    break 'outer;
                }
            }
        }
        combos = next;
    }
    TxArgDomain { combos, truncated }
}

fn check_compiled_invs_with<F>(
    invs: &[CompiledInv],
    state: &StateSnapshot,
    call_fn: &F,
) -> Option<(String, String)>
where
    F: Fn(&str, &[i64]) -> i64,
{
    for inv in invs {
        if let Some(reason) = check_single_compiled_inv(&inv.kind, state, call_fn) {
            return Some((inv.name.clone(), reason));
        }
    }
    None
}

fn check_compiled_invs(invs: &[CompiledInv], state: &StateSnapshot) -> Option<(String, String)> {
    check_compiled_invs_with(invs, state, &|_, _| 0)
}

fn compiled_target_count(target: CompiledCountTarget, state: &StateSnapshot) -> i64 {
    match target {
        CompiledCountTarget::Table(i) => state.tables[i].len() as i64,
        CompiledCountTarget::Rel(i) => state.rels[i].len() as i64,
        CompiledCountTarget::Queue(i) => state.queues[i].len() as i64,
    }
}

fn check_single_compiled_inv<F>(
    kind: &CompiledInvKind,
    state: &StateSnapshot,
    call_fn: &F,
) -> Option<String>
where
    F: Fn(&str, &[i64]) -> i64,
{
    match kind {
        CompiledInvKind::NoDangling {
            rel_idx,
            rel_name,
            col,
            tbl_idx,
            tbl_name,
        } => {
            for tuple in &state.rels[*rel_idx] {
                let key = tuple[*col];
                if !state.tables[*tbl_idx].contains_key(&key) {
                    return Some(format!(
                        "tuple {:?} in `{rel_name}` references missing key {key} in `{tbl_name}`",
                        tuple
                    ));
                }
            }
            None
        }
        CompiledInvKind::ColImpliesNoRel {
            tbl_idx,
            tbl_name,
            col,
            eq_val,
            rel_idx,
            rel_name,
            rel_col,
        } => {
            for (id, row) in &state.tables[*tbl_idx] {
                if row[*col] == *eq_val {
                    for tuple in &state.rels[*rel_idx] {
                        if tuple[*rel_col] == *id {
                            return Some(format!(
                                "row {id} in `{tbl_name}` has col{col}=={eq_val} yet appears in `{rel_name}` tuple {:?}",
                                tuple
                            ));
                        }
                    }
                }
            }
            None
        }
        CompiledInvKind::CountEq {
            target,
            target_label,
            reg_idx,
            reg_name,
        } => {
            let actual = compiled_target_count(*target, state);
            let reg_val = state.regs[*reg_idx];
            if actual != reg_val {
                Some(format!(
                    "count({target_label})={actual} != reg `{reg_name}`={reg_val}"
                ))
            } else {
                None
            }
        }
        CompiledInvKind::RegBound {
            reg_idx,
            reg_name,
            cmp,
            rhs,
        } => {
            let lhs = state.regs[*reg_idx];
            let rhs_v = match *rhs {
                CompiledRegRhs::Lit(v) => v,
                CompiledRegRhs::Reg(i2) => state.regs[i2],
            };
            if !eval_cmp(*cmp, lhs, rhs_v) {
                Some(format!("reg `{reg_name}` ({lhs}) failed {cmp:?} {rhs_v}"))
            } else {
                None
            }
        }
        CompiledInvKind::CountBound {
            target,
            target_label,
            cmp,
            bound,
        } => {
            let actual = compiled_target_count(*target, state);
            if !eval_cmp(*cmp, actual, *bound) {
                Some(format!(
                    "count({target_label}) ({actual}) failed {cmp:?} {bound}"
                ))
            } else {
                None
            }
        }
        CompiledInvKind::Expr { ops } => {
            let mut slots: Vec<i64> = Vec::with_capacity(ops.len());
            for op in ops {
                let v = match op {
                    CompiledTxOp::Id(a) => eval_arg(*a, &slots),
                    CompiledTxOp::Bin { op, a, b } => {
                        eval_bin(*op, eval_arg(*a, &slots), eval_arg(*b, &slots))
                    }
                    CompiledTxOp::Un { op, a } => eval_un(*op, eval_arg(*a, &slots)),
                    CompiledTxOp::Sel { cond, t, f } => {
                        if eval_arg(*cond, &slots) != 0 {
                            eval_arg(*t, &slots)
                        } else {
                            eval_arg(*f, &slots)
                        }
                    }
                    CompiledTxOp::RegGet { idx } => state.regs[*idx],
                    CompiledTxOp::TblHas { idx, id } => {
                        let k = eval_arg(*id, &slots);
                        i64::from(state.tables[*idx].contains_key(&k))
                    }
                    CompiledTxOp::TblGet { idx, id, col } => {
                        let k = eval_arg(*id, &slots);
                        state.tables[*idx]
                            .get(&k)
                            .and_then(|r| r.get(*col))
                            .copied()
                            .unwrap_or(0)
                    }
                    CompiledTxOp::TblCount { idx } => state.tables[*idx].len() as i64,
                    CompiledTxOp::RelHas { idx, vals } => {
                        let tup: Vec<i64> = vals.iter().map(|a| eval_arg(*a, &slots)).collect();
                        i64::from(state.rels[*idx].contains(&tup))
                    }
                    CompiledTxOp::RelCount { idx } => state.rels[*idx].len() as i64,
                    CompiledTxOp::QLen { idx } => state.queues[*idx].len() as i64,
                    CompiledTxOp::QFull { idx, cap } => i64::from(state.queues[*idx].len() >= *cap),
                    CompiledTxOp::QPeek { idx } => {
                        state.queues[*idx].front().copied().unwrap_or(0)
                    }
                    CompiledTxOp::CallFn { func, args } => {
                        let av: Vec<i64> = args.iter().map(|a| eval_arg(*a, &slots)).collect();
                        call_fn(func, &av)
                    }
                    CompiledTxOp::ConstGet { name, idx } => {
                        let i = eval_arg(*idx, &slots);
                        call_fn(&format!("__const_get:{name}"), &[i])
                    }
                    CompiledTxOp::ConstLen { name } => {
                        call_fn(&format!("__const_len:{name}"), &[])
                    }
                    _ => 0,
                };
                slots.push(v);
            }
            let ok = slots.last().copied().unwrap_or(0) != 0;
            if !ok {
                Some("invariant expr evaluated to 0 (false)".to_string())
            } else {
                None
            }
        }
    }
}

pub fn check_all_invs(
    schema: &StateSchema,
    invs: &[InvDef],
    state: &StateSnapshot,
) -> Option<(String, String)> {
    let compiled = compile_invs(schema, invs);
    check_compiled_invs(&compiled, state)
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

#[inline]
fn eval_arg(arg: Arg, slots: &[i64]) -> i64 {
    match arg {
        Arg::Lit(v) => v,
        Arg::Ref(r) => slots[r.0 as usize],
    }
}

#[inline]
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
        BinOp::Ushr => ((a as u64).wrapping_shr((b & 63) as u32)) as i64,
        BinOp::Ult => i64::from((a as u64) < (b as u64)),
        BinOp::Ule => i64::from((a as u64) <= (b as u64)),
        BinOp::Ugt => i64::from((a as u64) > (b as u64)),
        BinOp::Uge => i64::from((a as u64) >= (b as u64)),
    }
}

#[inline]
fn eval_un(op: UnOp, a: i64) -> i64 {
    match op {
        UnOp::Neg => a.wrapping_neg(),
        UnOp::Abs => a.wrapping_abs(),
        UnOp::Not => i64::from(a == 0),
    }
}
