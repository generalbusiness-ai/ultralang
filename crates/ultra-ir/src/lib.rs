//! Canonical flat SSA intermediate representation for ultralang.

pub mod binary;
pub mod format;
pub mod hash;
pub mod interval;
pub mod io_parser;
pub mod parser;
pub mod patch;

pub use binary::{
    BinaryError, ULTRA_MAGIC, load_module_bytes, load_module_bytes_raw, load_module_path,
    pack_module, unpack_module,
};
pub use format::format_module;
pub use hash::ContentHash;
pub use interval::Interval;
pub use parser::{ParseError, parse_module};
pub use patch::{PatchError, PatchKind};

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Format version embedded into content hashes.
pub const IR_VERSION: u16 = 0;

/// Nominal UUID identity for domain entities (schemas, tables, registers, slots).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NominalId(Uuid);

impl NominalId {
    /// Deterministic v5-like UUID derived from BLAKE3(namespace, name) so parsed modules
    /// have stable nominal identities across parses unless explicitly assigned a UUID.
    pub fn from_label(namespace: &str, label: &str) -> Self {
        let mut h = blake3::Hasher::new();
        h.update(namespace.as_bytes());
        h.update(&[0]);
        h.update(label.as_bytes());
        let bytes = *h.finalize().as_bytes();
        let mut raw = [0u8; 16];
        raw.copy_from_slice(&bytes[..16]);
        Self(Uuid::from_bytes(raw))
    }

    pub fn random() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn short(&self) -> String {
        self.0.to_string()[..8].to_string()
    }
}

impl fmt::Display for NominalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "uuid:{}", self.short())
    }
}

/// Symbolic or constant array dimension.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dim {
    Const(usize),
    Sym(String),
    /// Dynamic bounded dimension (`<=N`), produced by `keep`/`where`.
    Dyn,
}

impl fmt::Display for Dim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Const(n) => write!(f, "{n}"),
            Self::Sym(s) => write!(f, "{s}"),
            Self::Dyn => write!(f, "*"),
        }
    }
}

/// Static value type carrying shape and integer interval.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ty {
    Int(Interval),
    Arr1(Dim, Interval),
    Arr2(Dim, Dim, Interval),
}

impl Ty {
    pub fn interval(&self) -> Interval {
        match self {
            Self::Int(iv) | Self::Arr1(_, iv) | Self::Arr2(_, _, iv) => *iv,
        }
    }

    pub fn with_interval(&self, iv: Interval) -> Self {
        match self {
            Self::Int(_) => Self::Int(iv),
            Self::Arr1(n, _) => Self::Arr1(n.clone(), iv),
            Self::Arr2(h, w, _) => Self::Arr2(h.clone(), w.clone(), iv),
        }
    }

    pub fn rank(&self) -> u8 {
        match self {
            Self::Int(_) => 0,
            Self::Arr1(_, _) => 1,
            Self::Arr2(_, _, _) => 2,
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(iv) => write!(f, "{iv}"),
            Self::Arr1(n, iv) => write!(f, "[{n}]{iv}"),
            Self::Arr2(h, w, iv) => write!(f, "[{h},{w}]{iv}"),
        }
    }
}

/// SSA value reference (`@0`, `@1`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ValRef(pub u16);

impl fmt::Display for ValRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}", self.0)
    }
}

/// Instruction operand: either an SSA ref `@n` or a signed 64-bit integer literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Arg {
    Ref(ValRef),
    Lit(i64),
}

impl fmt::Display for Arg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ref(r) => write!(f, "{r}"),
            Self::Lit(v) => write!(f, "{v}"),
        }
    }
}

/// Binary elementwise/broadcasting operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Divz,
    Rem,
    Mod,
    Min,
    Max,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Xor,
    Shl,
    Shr,
}

/// Unary elementwise operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnOp {
    Neg,
    Abs,
    Not,
}

/// Pure, total, flat SSA instruction inside a `fn` kernel.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Op {
    Id(Arg),
    Bin { op: BinOp, a: Arg, b: Arg },
    Un { op: UnOp, a: Arg },
    Sel { cond: Arg, t: Arg, f: Arg },

    // Array creation, shape queries, safe indexing
    Iota(Arg),
    Fill { len: Arg, val: Arg },
    Len(Arg),
    Rows(Arg),
    Cols(Arg),
    At { arr: Arg, idx: Arg, default: Arg },
    At2 { arr: Arg, r: Arg, c: Arg, default: Arg },
    Slice { arr: Arg, start: Arg, len: Arg },

    // Stencils, transforms, compaction
    Shift1 { arr: Arg, delta: i64, fill: Arg },
    Shift2 { arr: Arg, dr: i64, dc: i64, fill: Arg },
    WinSum1 { width: usize, arr: Arg },
    WinSum2 { kh: usize, kw: usize, arr: Arg },
    Rev(Arg),
    Sort(Arg),
    Keep { mask: Arg, arr: Arg },
    Where(Arg),
    Hist { arr: Arg, bins: Arg },

    // Reductions, scans, linear algebra
    Sum(Arg),
    SumRows(Arg),
    SumCols(Arg),
    Prod(Arg),
    Amin(Arg),
    Amax(Arg),
    ScanAdd(Arg),
    ScanMax(Arg),
    ScanMin(Arg),
    Dot { a: Arg, b: Arg },
    Matmul { a: Arg, b: Arg },

    // Higher-order total combinators (guaranteed terminating)
    Map { func: String, arr: Arg },
    Zip { func: String, a: Arg, b: Arg },
    Fold { func: String, init: Arg, arr: Arg },
    Scan { func: String, init: Arg, arr: Arg },
    Gen { func: String, len: Arg },
    Gen2 { func: String, rows: Arg, cols: Arg },
    Fix { max_steps: usize, func: String, init: Arg },
    Call { func: String, args: Vec<Arg> },
}

/// Pure, total kernel definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<Ty>,
    pub ret: Ty,
    pub ops: Vec<Op>,
}

/// Bounded scalar register inside a `state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegDef {
    pub id: NominalId,
    pub name: String,
    pub range: Interval,
    pub init: i64,
}

/// Bounded row-indexed table (`id in 0..cap`, storing `cols` i64 columns per row).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableDef {
    pub id: NominalId,
    pub name: String,
    pub cap: usize,
    pub cols: usize,
    #[serde(default)]
    pub col_names: Vec<String>,
}

/// Bounded set of fixed-arity i64 tuples.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelDef {
    pub id: NominalId,
    pub name: String,
    pub cap: usize,
    pub arity: usize,
}

/// Bounded FIFO ring queue of i64 values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueDef {
    pub id: NominalId,
    pub name: String,
    pub cap: usize,
}

/// Bounded state schema separating live state from immutable transition logic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateSchema {
    pub id: NominalId,
    pub name: String,
    pub regs: Vec<RegDef>,
    pub tables: Vec<TableDef>,
    pub rels: Vec<RelDef>,
    pub queues: Vec<QueueDef>,
}

/// Parameter to a state transition (`name:lo..hi`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxParam {
    pub name: String,
    pub range: Interval,
}

/// Flat SSA instruction inside a bounded state transition (`tx`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TxOp {
    Id(Arg),
    Bin { op: BinOp, a: Arg, b: Arg },
    Un { op: UnOp, a: Arg },
    Sel { cond: Arg, t: Arg, f: Arg },

    RegGet { reg: String },
    RegSet { reg: String, val: Arg },

    TblHas { table: String, id: Arg },
    TblGet {
        table: String,
        id: Arg,
        col: usize,
        #[serde(default)]
        col_name: Option<String>,
    },
    TblPut { table: String, id: Arg, cols: Vec<Arg> },
    TblDel { table: String, id: Arg },
    TblCount { table: String },

    RelHas { rel: String, vals: Vec<Arg> },
    RelAdd { rel: String, vals: Vec<Arg> },
    RelDel { rel: String, vals: Vec<Arg> },
    RelDelWhere { rel: String, col: usize, val: Arg },
    RelCount { rel: String },

    QLen { queue: String },
    QFull { queue: String },
    QPush { queue: String, val: Arg },
    QPeek { queue: String },
    QPop { queue: String },

    /// If `cond == 0`, aborts the transaction atomically (state unchanged).
    Guard(Arg),
    /// Emits a typed `(tag, val)` output event to the host runtime.
    Emit { tag: i64, val: Arg },
    /// Calls a pure scalar `fn` kernel.
    CallFn { func: String, args: Vec<Arg> },
}

/// Bounded atomic state transition definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxDef {
    pub id: NominalId,
    pub name: String,
    pub params: Vec<TxParam>,
    pub ops: Vec<TxOp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CountTarget {
    Table(String),
    Rel(String),
    Queue(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RegRhs {
    Lit(i64),
    Reg(String),
}

/// Compile-time model-checked state invariant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvKind {
    /// Every tuple in `rel` must have `tuple[col]` present in `table`.
    NoDangling {
        rel: String,
        col: usize,
        table: String,
    },
    /// For every row in `table`, if `row[col] == eq_val`, its `id` must not appear in `rel[rel_col]`.
    ColImpliesNoRel {
        table: String,
        col: usize,
        #[serde(default)]
        col_name: Option<String>,
        eq_val: i64,
        rel: String,
        rel_col: usize,
    },
    /// Count of `target` always equals register `reg`.
    CountEq { target: CountTarget, reg: String },
    /// Register comparison `reg <cmp> rhs` holds in all reachable states.
    RegBound {
        reg: String,
        cmp: CmpOp,
        rhs: RegRhs,
    },
    /// Collection count satisfies `count(target) <cmp> bound`.
    CountBound {
        target: CountTarget,
        cmp: CmpOp,
        bound: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvDef {
    pub name: String,
    pub kind: InvKind,
}

/// C ABI type for external FFI function declarations (`ext`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FfiTy {
    I32,
    U32,
    U8,
    I64,
    Ptr,
    CStr,
    Void,
}

/// External C FFI symbol imported from a shared library (`extern "<lib>"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExtFnDef {
    pub lib: String,
    pub alias: String,
    pub symbol: String,
    pub params: Vec<FfiTy>,
    pub ret: FfiTy,
}

/// Operand inside an `io` block (local variable, integer literal, or C string literal).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IoArg {
    Var(String),
    Lit(i64),
    Str(String),
}

/// Expression evaluated inside an `io` block.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IoExpr {
    Val(IoArg),
    Bin { op: BinOp, a: IoArg, b: IoArg },
    Un { op: UnOp, a: IoArg },
    Sel { cond: IoArg, t: IoArg, f: IoArg },
    ExtCall { name: String, args: Vec<IoArg> },
    FnCall { func: String, args: Vec<IoArg> },
    StepTx { tx: String, args: Vec<IoArg> },
    IoCall { func: String, args: Vec<IoArg> },
    BufAlloc { size: usize },
    BufGetU32 { buf: IoArg, offset: IoArg },
    BufGetI64 { buf: IoArg, offset: IoArg },
    BufGetU8 { buf: IoArg, offset: IoArg },
    PtrReadU8 { ptr: IoArg, offset: IoArg },
    PtrReadI32 { ptr: IoArg, offset: IoArg },
    PtrReadI64 { ptr: IoArg, offset: IoArg },
    RegGet { reg: String },
    TblHas { table: String, id: IoArg },
    TblGet {
        table: String,
        id: IoArg,
        col: usize,
        #[serde(default)]
        col_name: Option<String>,
    },
    TblCount { table: String },
    RelCount { rel: String },
    ArgCount,
    ArgLen { index: IoArg },
    ArgPtr { index: IoArg },
    HotswapPoll,
}

/// Statement inside an effectful `io` block (FFI, loops, live rendering, hot-swap polling).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IoStmt {
    Let { name: String, expr: IoExpr },
    Set { name: String, expr: IoExpr },
    Expr(IoExpr),
    BufSetI32 { buf: IoArg, offset: IoArg, val: IoArg },
    BufSetI64 { buf: IoArg, offset: IoArg, val: IoArg },
    BufSetU8 { buf: IoArg, offset: IoArg, val: IoArg },
    PtrWriteU8 { ptr: IoArg, offset: IoArg, val: IoArg },
    PtrWriteI32 { ptr: IoArg, offset: IoArg, val: IoArg },
    PtrWriteI64 { ptr: IoArg, offset: IoArg, val: IoArg },
    While { cond: IoArg, body: Vec<IoStmt> },
    If {
        cond: IoArg,
        body: Vec<IoStmt>,
        #[serde(default)]
        else_body: Vec<IoStmt>,
    },
    ForRange {
        var: String,
        start: IoArg,
        end: IoArg,
        body: Vec<IoStmt>,
    },
    ForTbl {
        table: String,
        id_var: String,
        body: Vec<IoStmt>,
    },
    Break,
}

/// Effectful entry point or live-swappable frame/render routine (`io <name> (p0, ...)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoDef {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<IoStmt>,
}

/// Complete parsed ultralang module.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Module {
    pub state: Option<StateSchema>,
    pub externs: Vec<ExtFnDef>,
    pub fns: Vec<FnDef>,
    pub txs: Vec<TxDef>,
    pub invs: Vec<InvDef>,
    pub ios: Vec<IoDef>,
}

impl Module {
    /// Merges another module file into `self` (used when loading a multi-file project directory).
    /// Supports additive `state` merging across files (disjoint regs/tables/rels/queues, or
    /// identical re-declarations) and deduplicates identical `ext` declarations.
    pub fn merge(&mut self, other: Module) -> Result<(), String> {
        if let Some(os) = other.state {
            if let Some(cur) = &mut self.state {
                merge_state_additive(cur, os)?;
            } else {
                self.state = Some(os);
            }
        }
        for ext in other.externs {
            if let Some(existing) = self.externs.iter().find(|e| e.alias == ext.alias) {
                if existing != &ext {
                    return Err(format!(
                        "conflicting `ext` declaration for `{}` across files",
                        ext.alias
                    ));
                }
            } else {
                self.externs.push(ext);
            }
        }
        for f in other.fns {
            if self.fns.iter().any(|x| x.name == f.name) {
                return Err(format!("duplicate `fn` definition `{}` across files", f.name));
            }
            self.fns.push(f);
        }
        for tx in other.txs {
            if self.txs.iter().any(|x| x.name == tx.name) {
                return Err(format!("duplicate `tx` definition `{}` across files", tx.name));
            }
            self.txs.push(tx);
        }
        for inv in other.invs {
            if self.invs.iter().any(|x| x.name == inv.name) {
                return Err(format!("duplicate `inv` definition `{}` across files", inv.name));
            }
            self.invs.push(inv);
        }
        for io in other.ios {
            if self.ios.iter().any(|x| x.name == io.name) {
                return Err(format!("duplicate `io` definition `{}` across files", io.name));
            }
            self.ios.push(io);
        }
        Ok(())
    }

    /// Applies a single-file live patch onto `self`: additively merges `externs` and `state`,
    /// and upserts (`replace by name` or `append`) `fns`, `txs`, `invs`, and `ios`.
    pub fn apply_patch(&self, patch: Module) -> Result<Module, String> {
        let mut out = self.clone();
        if let Some(ps) = patch.state {
            if let Some(cur) = &mut out.state {
                merge_state_additive(cur, ps)?;
            } else {
                out.state = Some(ps);
            }
        }
        for ext in patch.externs {
            if let Some(existing) = out.externs.iter_mut().find(|e| e.alias == ext.alias) {
                *existing = ext;
            } else {
                out.externs.push(ext);
            }
        }
        for f in patch.fns {
            if let Some(existing) = out.fns.iter_mut().find(|x| x.name == f.name) {
                *existing = f;
            } else {
                out.fns.push(f);
            }
        }
        for tx in patch.txs {
            if let Some(existing) = out.txs.iter_mut().find(|x| x.name == tx.name) {
                *existing = tx;
            } else {
                out.txs.push(tx);
            }
        }
        for inv in patch.invs {
            if let Some(existing) = out.invs.iter_mut().find(|x| x.name == inv.name) {
                *existing = inv;
            } else {
                out.invs.push(inv);
            }
        }
        for io in patch.ios {
            if let Some(existing) = out.ios.iter_mut().find(|x| x.name == io.name) {
                *existing = io;
            } else {
                out.ios.push(io);
            }
        }
        out.finalize()?;
        Ok(out)
    }

    /// Runs post-parse/post-merge resolution:
    /// 1. Rewrites 0-arg `ext` calls regardless of file ordering.
    /// 2. Resolves named table columns (`tbl_get enemies eid bx`) to dense column indices.
    pub fn finalize(&mut self) -> Result<(), String> {
        self.resolve_zero_arg_externs();
        self.resolve_named_columns()
    }

    /// Rewrites 0-arg `IoExpr::Val(IoArg::Var(name))` statements/expressions to `ExtCall`
    /// whenever `name` matches a declared `ext` symbol (makes `extern` declarations order-
    /// independent across single files and multi-file project directories).
    pub fn resolve_zero_arg_externs(&mut self) {
        if self.externs.is_empty() {
            return;
        }
        let ext_names: std::collections::HashSet<&str> =
            self.externs.iter().map(|e| e.alias.as_str()).collect();
        for io in &mut self.ios {
            rewrite_io_stmts(&mut io.body, &ext_names);
        }
    }

    /// Resolves any named `tbl_get` columns (`col_name: Some("bx")`) against `state.tables`.
    pub fn resolve_named_columns(&mut self) -> Result<(), String> {
        let Some(state) = &self.state else {
            return Ok(());
        };
        let lookup = |table: &str, cname: &str| -> Result<usize, String> {
            let tbl = state
                .tables
                .iter()
                .find(|t| t.name == table)
                .ok_or_else(|| format!("unknown table `{table}` in `tbl_get`"))?;
            tbl.col_names
                .iter()
                .position(|c| c == cname)
                .ok_or_else(|| {
                    if tbl.col_names.is_empty() {
                        format!(
                            "table `{table}` has unnamed columns; use index 0..{} or declare named columns",
                            tbl.cols
                        )
                    } else {
                        format!(
                            "table `{table}` has no column `{cname}` (valid columns: {})",
                            tbl.col_names.join(", ")
                        )
                    }
                })
        };

        for tx in &mut self.txs {
            for op in &mut tx.ops {
                if let TxOp::TblGet {
                    table,
                    col,
                    col_name,
                    ..
                } = op
                    && let Some(cname) = col_name.as_deref()
                {
                    *col = lookup(table, cname)?;
                }
            }
        }
        for inv in &mut self.invs {
            if let InvKind::ColImpliesNoRel {
                table,
                col,
                col_name,
                ..
            } = &mut inv.kind
                && let Some(cname) = col_name.as_deref()
            {
                *col = lookup(table, cname)?;
            }
        }
        for io in &mut self.ios {
            resolve_io_col_names(&mut io.body, &lookup)?;
        }
        Ok(())
    }
}

fn merge_state_additive(cur: &mut StateSchema, other: StateSchema) -> Result<(), String> {
    if cur.name != other.name {
        return Err(format!(
            "conflicting `state` names `{}` vs `{}` across files",
            cur.name, other.name
        ));
    }
    for r in other.regs {
        if let Some(ex) = cur.regs.iter().find(|x| x.name == r.name) {
            if ex.range != r.range || ex.init != r.init {
                return Err(format!(
                    "conflicting `reg {}` declaration across files",
                    r.name
                ));
            }
        } else {
            cur.regs.push(r);
        }
    }
    for t in other.tables {
        if let Some(ex) = cur.tables.iter().find(|x| x.name == t.name) {
            if ex.cap != t.cap || ex.cols != t.cols || (!t.col_names.is_empty() && !ex.col_names.is_empty() && ex.col_names != t.col_names) {
                return Err(format!(
                    "conflicting `tbl {}` declaration across files",
                    t.name
                ));
            }
        } else {
            cur.tables.push(t);
        }
    }
    for rel in other.rels {
        if let Some(ex) = cur.rels.iter().find(|x| x.name == rel.name) {
            if ex.cap != rel.cap || ex.arity != rel.arity {
                return Err(format!(
                    "conflicting `rel {}` declaration across files",
                    rel.name
                ));
            }
        } else {
            cur.rels.push(rel);
        }
    }
    for q in other.queues {
        if let Some(ex) = cur.queues.iter().find(|x| x.name == q.name) {
            if ex.cap != q.cap {
                return Err(format!(
                    "conflicting `queue {}` declaration across files",
                    q.name
                ));
            }
        } else {
            cur.queues.push(q);
        }
    }
    Ok(())
}

fn resolve_io_col_names<F>(stmts: &mut [IoStmt], lookup: &F) -> Result<(), String>
where
    F: Fn(&str, &str) -> Result<usize, String>,
{
    for stmt in stmts {
        match stmt {
            IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => {
                if let IoExpr::TblGet {
                    table,
                    col,
                    col_name,
                    ..
                } = expr
                    && let Some(cname) = col_name.as_deref()
                {
                    *col = lookup(table, cname)?;
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                resolve_io_col_names(body, lookup)?;
                resolve_io_col_names(else_body, lookup)?;
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => resolve_io_col_names(body, lookup)?,
            IoStmt::BufSetI32 { .. }
            | IoStmt::BufSetI64 { .. }
            | IoStmt::BufSetU8 { .. }
            | IoStmt::PtrWriteU8 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::Break => {}
        }
    }
    Ok(())
}

fn rewrite_io_stmts(stmts: &mut [IoStmt], ext_names: &std::collections::HashSet<&str>) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { expr, .. } | IoStmt::Set { expr, .. } | IoStmt::Expr(expr) => {
                if let IoExpr::Val(IoArg::Var(name)) = expr
                    && ext_names.contains(name.as_str())
                {
                    let n = name.clone();
                    *expr = IoExpr::ExtCall {
                        name: n,
                        args: Vec::new(),
                    };
                }
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                rewrite_io_stmts(body, ext_names);
                rewrite_io_stmts(else_body, ext_names);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => rewrite_io_stmts(body, ext_names),
            IoStmt::BufSetI32 { .. }
            | IoStmt::BufSetI64 { .. }
            | IoStmt::BufSetU8 { .. }
            | IoStmt::PtrWriteU8 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::Break => {}
        }
    }
}
