//! Canonical flat SSA intermediate representation for ultralang.

pub mod binary;
pub mod fiber_lower;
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
pub use parser::{
    BUILTIN_LIBS, ModuleGraph, ParseError, STD_MODULES, parse_module, parse_module_from_path,
    parse_module_from_path_in_graph, parse_module_with_std,
};
pub use patch::{
    PatchError, PatchKind, check_protocol_compatible, check_protocols_compatible,
};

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
    Ushr,
    Ult,
    Ule,
    Ugt,
    Uge,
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
    /// Clamped O(1) lookup in a top-level `const` table (`0..len-1`).
    ConstGet { name: String, idx: Arg },
    /// Length of a top-level `const` table.
    ConstLen { name: String },
}

/// Top-level immutable integer lookup table (`const NAME = [v0, v1, ...]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConstDef {
    pub name: String,
    pub values: Vec<i64>,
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
    /// True when this schema was inherited transitively from an imported library (`use <pkg>`).
    /// Allows an application's own local `state` block to override a library's internal
    /// self-verification schema (e.g., `lib/actor`'s `ActorLifecycle`) without conflict.
    #[serde(skip)]
    pub from_import: bool,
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
    /// Clamped O(1) lookup in a top-level `const` table.
    ConstGet { name: String, idx: Arg },
    /// Length of a top-level `const` table.
    ConstLen { name: String },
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
    /// General read-only boolean expression over state registers, counts, consts, and pure `fn`s.
    /// Holds iff the final `TxOp` evaluates to non-zero (`!= 0`).
    Expr { ops: Vec<TxOp> },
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
    PtrReadU16 { ptr: IoArg, offset: IoArg },
    PtrReadI32 { ptr: IoArg, offset: IoArg },
    PtrReadU32 { ptr: IoArg, offset: IoArg },
    PtrReadI64 { ptr: IoArg, offset: IoArg },
    /// RFD0018: Sequentially-consistent 64-bit atomic load from `ptr + offset` (8B-aligned).
    AtomicLoadI64 { ptr: IoArg, offset: IoArg },
    /// RFD0018: Sequentially-consistent 32-bit unsigned atomic load from `ptr + offset` (4B-aligned), zero-extended to `i64`.
    AtomicLoadU32 { ptr: IoArg, offset: IoArg },
    /// RFD0018: Sequentially-consistent 64-bit atomic CAS at `ptr + offset`; returns PREVIOUS `i64` value.
    AtomicCasI64 {
        ptr: IoArg,
        offset: IoArg,
        expected: IoArg,
        desired: IoArg,
    },
    /// RFD0018: Sequentially-consistent 64-bit atomic fetch-add at `ptr + offset`; returns PREVIOUS `i64` value.
    AtomicFetchAddI64 {
        ptr: IoArg,
        offset: IoArg,
        delta: IoArg,
    },
    /// RFD0018: Spawn an OS thread executing `func(arg: i64) -> i64`; returns positive thread handle or `0` on error.
    ThreadSpawn { func: String, arg: IoArg },
    /// RFD0018: Join an OS thread handle and return its `i64` result (`-1` on invalid/double-join).
    ThreadJoin { tid: IoArg },
    /// RFD0018: Hardware logical CPU count (`>= 1`; `1` on single-threaded targets).
    CpuCount,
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
    ConstGet { name: String, idx: IoArg },
    ConstLen { name: String },
    MemEq { a: IoArg, b: IoArg, len: IoArg },
    MemFind {
        hay: IoArg,
        hlen: IoArg,
        needle: IoArg,
        nlen: IoArg,
    },
    FmtI64 { val: IoArg, dst: IoArg, cap: IoArg },
    ParseI64 { ptr: IoArg, len: IoArg },
    MemFindU8 { ptr: IoArg, len: IoArg, byte: IoArg },
    MemCountU8 { ptr: IoArg, len: IoArg, byte: IoArg },
    MemCountClass { ptr: IoArg, len: IoArg, lut: String },
    MemCountRuns {
        ptr: IoArg,
        len: IoArg,
        lut: String,
        init_in: IoArg,
    },
    /// ARM64 NEON `vqtbl4q_u8` + `ctz`: index of first byte in `ptr[0..len]` where `lut[b] != 0`, or `-1`.
    MemFindClass { ptr: IoArg, len: IoArg, lut: String },
    /// Fast native 64-bit hash of `ptr[0..len]`.
    MemHash { ptr: IoArg, len: IoArg },
    /// IEEE 802.3 CRC-32 of `ptr[0..len]` with optional `seed` (low 32 bits of i64).
    MemCrc32 { ptr: IoArg, len: IoArg, seed: IoArg },
    /// FIPS 180-4 SHA-256 of `ptr[0..len]`, returning a frame-reclaimed 64-byte lowercase hex `bytes` handle.
    MemSha256 { ptr: IoArg, len: IoArg },
    /// Portable compression of `ptr[0..len]` (`mode & 0xF`: 0=raw DEFLATE, 1=zlib, 2=gzip; `(mode >> 4) & 0xF`: level 0=default, 1..9), returning a frame-reclaimed `bytes` handle or `0` on error.
    MemCompress { ptr: IoArg, len: IoArg, mode: IoArg },
    /// Portable decompression of `ptr[0..len]` (`mode & 0xF`: 0=raw DEFLATE, 1=zlib, 2=gzip), returning a frame-reclaimed `bytes` handle or `0` on error.
    MemDecompress { ptr: IoArg, len: IoArg, mode: IoArg },
    /// Safe auto-growing byte builder (`bytes_new cap` -> handle; frame-reclaimed unless returned).
    BytesNew { cap: IoArg },
    /// Current backing byte pointer of a `bytes` builder (valid until next push/clear).
    BytesPtr { buf: IoArg },
    /// Current byte length of a `bytes` builder.
    BytesLen { buf: IoArg },
    /// Safe bounds-checked unsigned byte read `b[idx]` -> `0..=255` (returns `0` if `buf == 0` or OOB).
    BytesGet { buf: IoArg, idx: IoArg },
    /// Safe O(1) native byte-key hash map (`map_new` -> handle; frame-reclaimed unless returned).
    MapNew,
    /// Value byte pointer for `kptr[0..klen]` (or `0` if absent).
    MapGetPtr { map: IoArg, kptr: IoArg, klen: IoArg },
    /// Value byte length for `kptr[0..klen]` (or `-1` if absent).
    MapGetLen { map: IoArg, kptr: IoArg, klen: IoArg },
    /// `i64` value for `kptr[0..klen]` (or `default` if absent).
    MapGetI64 { map: IoArg, kptr: IoArg, klen: IoArg, default: IoArg },
    /// `1` if key exists in map, else `0`.
    MapHas { map: IoArg, kptr: IoArg, klen: IoArg },
    /// Removes key from map; returns `1` if it existed, else `0`.
    MapDel { map: IoArg, kptr: IoArg, klen: IoArg },
    /// Number of live entries in map.
    MapLen { map: IoArg },
    /// O(1) key pointer of live map entry `idx` (`0 <= idx < map_len m`, else `0`).
    MapKeyPtr { map: IoArg, idx: IoArg },
    /// O(1) key length of live map entry `idx` (`0 <= idx < map_len m`, else `-1`).
    MapKeyLen { map: IoArg, idx: IoArg },
    /// O(1) byte-value pointer of live map entry `idx` (or `0`).
    MapValPtr { map: IoArg, idx: IoArg },
    /// O(1) byte-value length of live map entry `idx` (or `-1`).
    MapValLen { map: IoArg, idx: IoArg },
    /// O(1) `i64` value of live map entry `idx` (or `0`).
    MapValI64 { map: IoArg, idx: IoArg },
    /// Portable write to file descriptor (`1`=stdout, `2`=stderr, or socket/file fd).
    IoWrite { fd: IoArg, ptr: IoArg, len: IoArg },
    /// Portable read from file descriptor into buffer; returns bytes read (`0`=EOF, `-2`=EAGAIN/EWOULDBLOCK, `-1`=err).
    IoRead { fd: IoArg, ptr: IoArg, cap: IoArg },
    /// Reads all remaining bytes from `fd` (e.g. `0`=stdin) into a frame-reclaimed `bytes` handle (`0` on err).
    IoReadAll { fd: IoArg },
    /// Closes POSIX file descriptor `fd`; returns `0` on success, `-1` on error.
    IoClose { fd: IoArg },
    /// Sets (`flag != 0`) or clears (`flag == 0`) POSIX `O_NONBLOCK` on `fd`; returns `0` or `-1`.
    IoSetNonblock { fd: IoArg, flag: IoArg },
    /// Polls POSIX fds in `fds` vec (`POLLIN`) for `timeout_ms` (`-1`=inf, `0`=imm, `>0`=ms), clears `ready` vec and pushes ready indices; returns count `>=0` or `-1`.
    IoPoll {
        fds: IoArg,
        ready: IoArg,
        timeout_ms: IoArg,
    },
    /// Binds IPv4 `0.0.0.0:<port>` (`0` = ephemeral OS port) with `SO_REUSEADDR` and `listen(fd, 128)`; returns listening fd `>= 0` or `-1`.
    TcpListen { port: IoArg },
    /// Returns bound IPv4 port (`1..=65535`) of socket `fd` via `getsockname`, or `-1`.
    TcpPort { fd: IoArg },
    /// Accepts next connection on listening `fd` (retrying `EINTR`), sets `TCP_NODELAY=1`, returns client fd `>= 0`, `-2` on EAGAIN/EWOULDBLOCK, or `-1`.
    TcpAccept { fd: IoArg },
    /// Connects to IPv4 or hostname `host_ptr[0..host_len]:port`, sets `TCP_NODELAY=1`, returns connected fd `>= 0` or `-1`.
    TcpConnect {
        host_ptr: IoArg,
        host_len: IoArg,
        port: IoArg,
    },
    /// Reads entire file into a frame-reclaimed `bytes` handle, or returns `0` on error.
    FileRead { path_ptr: IoArg, path_len: IoArg },
    /// Portable POSIX directory listing into a `\n`-delimited `bytes` handle (skips `.`/`..`, `0` on error).
    DirList { path_ptr: IoArg, path_len: IoArg },
    /// Zero-`lstat` typed directory listing (`f\tname\n`, `d\tname\n`, `l\tname\n`, `?\tname\n`, skips `.`/`..`).
    DirListTyped { path_ptr: IoArg, path_len: IoArg },
    /// Portable POSIX `lstat`: `>= 0` regular file byte size, `-2` directory, `-3` symlink/other, `-1` error/missing.
    PathStat { path_ptr: IoArg, path_len: IoArg },
    /// Portable recursive `mkdir -p` (mode 0755; succeeds if directory already exists); returns `0` or `-1`.
    DirCreate { path_ptr: IoArg, path_len: IoArg },
    /// Portable POSIX file/empty-dir removal (`unlink` / `rmdir`); returns `0` or `-1`.
    PathRemove { path_ptr: IoArg, path_len: IoArg },
    /// Portable atomic POSIX `rename(old, new)`; returns `0` or `-1`.
    PathRename {
        old_ptr: IoArg,
        old_len: IoArg,
        new_ptr: IoArg,
        new_len: IoArg,
    },
    /// Portable environment variable read into a `bytes` handle (`0` if unset).
    EnvGet { name_ptr: IoArg, name_len: IoArg },
    /// Portable POSIX subprocess execution via `/bin/sh -c <cmd>` (`out_buf != 0` captures stdout into `bytes` handle; `out_buf == 0` inherits stdio). Returns exit code (`0..255`, `128+sig`, or `-1`).
    ProcExec {
        cmd_ptr: IoArg,
        cmd_len: IoArg,
        out_buf: IoArg,
    },
    /// Portable POSIX regex compile into a frame-reclaimed handle (`0` on error).
    /// `flags`: bit 0 (`1`)=ERE, bit 1 (`2`)=ICASE, bit 2 (`4`)=NEWLINE.
    ReCompile { pat_ptr: IoArg, pat_len: IoArg, flags: IoArg },
    /// Returns `1` if compiled regex `re` matches anywhere in `ptr[0..len]`, else `0`.
    ReMatch { re: IoArg, ptr: IoArg, len: IoArg },
    /// Finds first match of compiled regex `re` in `ptr[0..len]`: returns `(start << 32) | match_len`, or `-1`.
    ReFind { re: IoArg, ptr: IoArg, len: IoArg },
    /// Writes `data_ptr[0..data_len]` to file path (truncating); returns `0` on success, `-1` on error.
    FileWrite { path_ptr: IoArg, path_len: IoArg, data_ptr: IoArg, data_len: IoArg },
    /// Appends `data_ptr[0..data_len]` to file path (`O_CREAT|O_APPEND`); returns `0` on success, `-1` on error.
    FileAppend { path_ptr: IoArg, path_len: IoArg, data_ptr: IoArg, data_len: IoArg },
    /// Single-probe atomic integer upsert+add in `map`: adds `delta` (default 0 if absent) and returns new `i64`.
    MapAddI64 { map: IoArg, kptr: IoArg, klen: IoArg, delta: IoArg },
    /// Monotonic clock in nanoseconds (`i64`).
    ClockNs,
    /// Lexicographical byte-slice comparison (`memcmp`); returns `-1`, `0`, or `1`.
    MemCmp { a: IoArg, alen: IoArg, b: IoArg, blen: IoArg },
    /// Case-insensitive ASCII lexicographical byte-slice comparison; returns `-1`, `0`, or `1`.
    MemCmpCi { a: IoArg, alen: IoArg, b: IoArg, blen: IoArg },
    /// Safe auto-growing `Vec<i64>` (`vec_new [cap]` -> handle; frame-reclaimed unless returned).
    VecNew { cap: IoArg },
    /// Safe bounds-checked read `v[idx]` (returns `0` if out of bounds).
    VecGet { vec: IoArg, idx: IoArg },
    /// Pops and returns last element (or `0` if empty).
    VecPop { vec: IoArg },
    /// Current length of a `vec`.
    VecLen { vec: IoArg },
    /// Current backing `*const i64` pointer of a `vec`.
    VecPtr { vec: IoArg },
    /// Portable microsecond sleep; returns `0`.
    SleepUs { us: IoArg },
    ArrAlloc { elem_size: u8, len: IoArg },
    ArrGet {
        arr: IoArg,
        idx: IoArg,
        elem_size: u8,
    },
    ArrLen { arr: IoArg },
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
    PtrWriteU16 { ptr: IoArg, offset: IoArg, val: IoArg },
    PtrWriteI32 { ptr: IoArg, offset: IoArg, val: IoArg },
    PtrWriteU32 { ptr: IoArg, offset: IoArg, val: IoArg },
    PtrWriteI64 { ptr: IoArg, offset: IoArg, val: IoArg },
    /// RFD0018: Sequentially-consistent 64-bit atomic store to `ptr + offset` (8B-aligned).
    AtomicStoreI64 { ptr: IoArg, offset: IoArg, val: IoArg },
    /// RFD0018: Sequentially-consistent 32-bit atomic store to `ptr + offset` (4B-aligned, low 32 bits).
    AtomicStoreU32 { ptr: IoArg, offset: IoArg, val: IoArg },
    /// RFD0018: Full sequentially-consistent hardware memory barrier (`dmb ish` / `mfence`).
    AtomicFence,
    ArrSet {
        arr: IoArg,
        idx: IoArg,
        val: IoArg,
        elem_size: u8,
    },
    /// Safe overlapping memory copy (`memmove`).
    MemCopy { dst: IoArg, src: IoArg, len: IoArg },
    /// Fast memory fill (`memset`).
    MemSet { dst: IoArg, byte: IoArg, len: IoArg },
    /// Appends `ptr[0..len]` to a `bytes` builder (auto-growing, zero-overflow).
    BytesPush { buf: IoArg, ptr: IoArg, len: IoArg },
    /// Appends a single byte to a `bytes` builder.
    BytesPushU8 { buf: IoArg, byte: IoArg },
    /// Formats and appends decimal `i64` directly to a `bytes` builder.
    BytesPushI64 { buf: IoArg, val: IoArg },
    /// Resets a `bytes` builder length to 0 (keeping capacity).
    BytesClear { buf: IoArg },
    /// Safe bounds-checked + mmap-safe byte write `b[idx] = byte & 0xFF` (no-op if null/OOB/mmap).
    BytesSet { buf: IoArg, idx: IoArg, byte: IoArg },
    /// Stores owned byte value under byte key in a `map`.
    MapSet { map: IoArg, kptr: IoArg, klen: IoArg, vptr: IoArg, vlen: IoArg },
    /// Stores an `i64` value under byte key in a `map`.
    MapSetI64 { map: IoArg, kptr: IoArg, klen: IoArg, val: IoArg },
    /// Removes all entries from a `map`.
    MapClear { map: IoArg },
    /// Sorts dense `map` entries in-place and rebuilds the hash index.
    /// `mode`: 0 = key asc (default), 1 = key desc, 2 = val_i64 asc + key asc, 3 = val_i64 desc + key asc.
    MapSort { map: IoArg, mode: IoArg },
    /// Appends `val` to an auto-growing `vec`.
    VecPush { vec: IoArg, val: IoArg },
    /// Bounds-checked write `v[idx] = val` (no-op if out of bounds).
    VecSet { vec: IoArg, idx: IoArg, val: IoArg },
    /// Clears a `vec` to length 0 (keeping capacity).
    VecClear { vec: IoArg },
    /// Truncates a `vec` in O(1) to `min(len, max(0, new_len))` (keeping capacity).
    VecTrunc { vec: IoArg, new_len: IoArg },
    /// Sorts a `vec` of signed `i64` values ascending in-place (O(N log N) native sort).
    VecSort { vec: IoArg },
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
    Continue,
    Return {
        expr: Option<IoExpr>,
    },
    /// Terminate the process immediately with the given POSIX exit status code (`0..255`).
    Exit {
        code: IoArg,
    },
    /// First-class UltraTrace USDT / flight-recorder probe (`probe "name" [a0] [a1]`).
    /// Zero runtime cost when untraced; missing args canonicalize to `0`.
    Probe {
        name: String,
        a0: IoArg,
        a1: IoArg,
    },
}

/// Field storage width inside a typed `struct` layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FieldTy {
    U8,
    I32,
    I64,
}

impl FieldTy {
    pub const fn size(self) -> usize {
        match self {
            FieldTy::U8 => 1,
            FieldTy::I32 => 4,
            FieldTy::I64 => 8,
        }
    }

    pub const fn align(self) -> usize {
        self.size()
    }
}

/// Named field inside a `struct` layout with compile-time computed natural byte offset.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructField {
    pub name: String,
    pub ty: FieldTy,
    pub offset: usize,
}

/// Top-level typed memory layout (`struct WcState (lines, words, bytes)`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<StructField>,
    pub size: usize,
}

/// Type of a field or reply payload in a nominal `protocol` message variant.
/// All variants erase to 64-bit `i64` words in the bounded actor mailbox envelope.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProtoTy {
    I64,
    Bool,
    Bytes,
    Vec,
    Map,
    ActorRef(String),
}

impl fmt::Display for ProtoTy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtoTy::I64 => write!(f, "i64"),
            ProtoTy::Bool => write!(f, "bool"),
            ProtoTy::Bytes => write!(f, "bytes"),
            ProtoTy::Vec => write!(f, "vec"),
            ProtoTy::Map => write!(f, "map"),
            ProtoTy::ActorRef(proto) => write!(f, "ActorRef<{proto}>"),
        }
    }
}

/// Named field in a `protocol` message variant (`acct:i64`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProtocolField {
    pub name: String,
    pub ty: ProtoTy,
}

/// Single message variant inside a `protocol` declaration.
/// Variants receive deterministic sequential tags `0, 1, 2, ...` in declaration order.
/// Optional `ret_ty` marks a synchronous request-reply (`pcall`) variant; `None` is fire-and-forget (`psend`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProtocolVariant {
    pub name: String,
    pub tag: i64,
    pub fields: Vec<ProtocolField>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ret_ty: Option<ProtoTy>,
}

/// Zero-cost nominal actor message protocol (`protocol BankMsg ... end`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProtocolDef {
    pub name: String,
    pub variants: Vec<ProtocolVariant>,
    pub schema_hash: u64,
}

impl ProtocolDef {
    /// Computes the deterministic 64-bit BLAKE3-derived schema hash for a protocol
    /// over its name, variant names, field types, and optional reply return types.
    pub fn compute_schema_hash(name: &str, variants: &[ProtocolVariant]) -> u64 {
        let mut canonical = String::with_capacity(64 + variants.len() * 32);
        canonical.push_str(name);
        for v in variants {
            canonical.push('|');
            canonical.push_str(&v.name);
            canonical.push(':');
            for (idx, f) in v.fields.iter().enumerate() {
                if idx > 0 {
                    canonical.push(',');
                }
                canonical.push_str(&f.ty.to_string());
            }
            if let Some(rt) = &v.ret_ty {
                canonical.push_str("->");
                canonical.push_str(&rt.to_string());
            }
        }
        let h = blake3::hash(canonical.as_bytes());
        let b = h.as_bytes();
        u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
    }

    pub fn new(name: String, mut variants: Vec<ProtocolVariant>) -> Self {
        for (idx, v) in variants.iter_mut().enumerate() {
            v.tag = idx as i64;
        }
        let schema_hash = Self::compute_schema_hash(&name, &variants);
        Self {
            name,
            variants,
            schema_hash,
        }
    }

    pub fn find_variant(&self, name: &str) -> Option<&ProtocolVariant> {
        self.variants.iter().find(|v| v.name == name)
    }
}

/// Parses `ActorRef<Proto>` or compact shorthand `Ref<Proto>`, returning `Some("Proto")`
/// when `Proto` is a valid identifier.
pub fn parse_actor_ref_type(ty: &str) -> Option<&str> {
    let trimmed = ty.trim();
    let inner = trimmed
        .strip_prefix("ActorRef<")
        .or_else(|| trimmed.strip_prefix("Ref<"))?
        .strip_suffix('>')?
        .trim();
    let mut chars = inner.chars();
    let first = chars.next()?;
    if (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        Some(inner)
    } else {
        None
    }
}

/// Effectful entry point or live-swappable frame/render routine (`io <name> (p0, ...)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoDef {
    pub name: String,
    pub params: Vec<String>,
    #[serde(default)]
    pub param_structs: Vec<Option<String>>,
    #[serde(default)]
    pub param_arrays: Vec<Option<u8>>,
    pub body: Vec<IoStmt>,
}

/// Complete parsed ultralang module.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Module {
    pub state: Option<StateSchema>,
    #[serde(default)]
    pub consts: Vec<ConstDef>,
    #[serde(default)]
    pub structs: Vec<StructDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocols: Vec<ProtocolDef>,
    pub externs: Vec<ExtFnDef>,
    pub fns: Vec<FnDef>,
    pub txs: Vec<TxDef>,
    pub invs: Vec<InvDef>,
    pub ios: Vec<IoDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<IoDef>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protocols_resolved: bool,
}

impl Module {
    /// Merges another module file into `self` (used when loading a multi-file project directory).
    /// Supports additive `state` merging across files (disjoint regs/tables/rels/queues, or
    /// identical re-declarations) and deduplicates identical `ext` declarations.
    pub fn merge(&mut self, other: Module) -> Result<(), String> {
        let mut skip_other_state_items = false;
        if let Some(os) = other.state {
            if let Some(cur) = &mut self.state {
                if cur.name != os.name && cur.from_import && !os.from_import {
                    // Local application `state` overrides an imported library's internal `state`.
                    self.state = Some(os);
                    self.txs.clear();
                    self.invs.clear();
                } else if cur.name != os.name && !cur.from_import && os.from_import {
                    // Existing local application `state` takes precedence over an imported library's.
                    skip_other_state_items = true;
                } else {
                    let both_imported = cur.from_import && os.from_import;
                    merge_state_additive(cur, os)?;
                    cur.from_import = both_imported;
                }
            } else {
                self.state = Some(os);
            }
        }
        for c in other.consts {
            if let Some(existing) = self.consts.iter().find(|x| x.name == c.name) {
                if existing != &c {
                    return Err(format!(
                        "conflicting `const` definition `{}` across files",
                        c.name
                    ));
                }
            } else {
                self.consts.push(c);
            }
        }
        for s in other.structs {
            if let Some(existing) = self.structs.iter().find(|x| x.name == s.name) {
                if existing != &s {
                    return Err(format!(
                        "conflicting `struct` definition `{}` across files",
                        s.name
                    ));
                }
            } else {
                self.structs.push(s);
            }
        }
        for p in other.protocols {
            if let Some(existing) = self.protocols.iter().find(|x| x.name == p.name) {
                if existing != &p {
                    return Err(format!(
                        "conflicting `protocol` definition `{}` across files",
                        p.name
                    ));
                }
            } else {
                self.protocols.push(p);
            }
        }
        if !other.protocols_resolved {
            self.protocols_resolved = false;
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
        if !skip_other_state_items {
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
        }
        let mut merged_fiber_dispatch = false;
        for io in other.ios {
            if io.name == "__fiber_dispatch"
                && self.ios.iter().any(|x| x.name == "__fiber_dispatch")
            {
                merged_fiber_dispatch = true;
                continue;
            }
            if self.ios.iter().any(|x| x.name == io.name) {
                return Err(format!("duplicate `io` definition `{}` across files", io.name));
            }
            self.ios.push(io);
        }
        if merged_fiber_dispatch {
            fiber_lower::rebuild_fiber_dispatch_in_module(self);
        }
        for t in other.tests {
            if self.tests.iter().any(|x| x.name == t.name) {
                return Err(format!(
                    "duplicate `test` definition `{}` across files",
                    t.name
                ));
            }
            self.tests.push(t);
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
        for c in patch.consts {
            if let Some(existing) = out.consts.iter_mut().find(|x| x.name == c.name) {
                *existing = c;
            } else {
                out.consts.push(c);
            }
        }
        for s in patch.structs {
            if let Some(existing) = out.structs.iter_mut().find(|x| x.name == s.name) {
                *existing = s;
            } else {
                out.structs.push(s);
            }
        }
        for p in patch.protocols {
            if let Some(existing) = out.protocols.iter_mut().find(|x| x.name == p.name) {
                check_protocol_compatible(existing, &p)?;
                *existing = p;
            } else {
                out.protocols.push(p);
            }
        }
        let patched_io_names: std::collections::HashSet<String> =
            patch.ios.iter().map(|i| i.name.clone()).collect();
        let patched_test_names: std::collections::HashSet<String> =
            patch.tests.iter().map(|t| t.name.clone()).collect();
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
        for t in patch.tests {
            if let Some(existing) = out.tests.iter_mut().find(|x| x.name == t.name) {
                *existing = t;
            } else {
                out.tests.push(t);
            }
        }
        if self.protocols_resolved {
            // Existing ios/tests in `self` were already protocol-checked & lowered;
            // validate and lower only the newly patched ios/tests against the merged protocol schema.
            out.resolve_protocols_filtered(Some(&patched_io_names), Some(&patched_test_names))?;
            if !out.protocols.is_empty() {
                out.protocols_resolved = true;
            }
        } else {
            out.protocols_resolved = false;
        }
        out.finalize()?;
        Ok(out)
    }

    /// Checks whether upgrading live actor code from `self` to `new` preserves protocol
    /// wire compatibility (additive new variants at the end of a protocol are allowed;
    /// removing protocols/variants or changing existing variant tags/arity/signatures is rejected).
    pub fn check_protocol_compat(&self, new: &Module) -> Result<(), String> {
        check_protocols_compatible(&self.protocols, &new.protocols)
    }

    /// Runs post-parse/post-merge resolution:
    /// 1. Validates & lowers typed actor `protocol` ops (`ActorRef<P>`, `actor_ref`, `actor_id`, `Proto.Variant`, `psend`, `pcall`, exhaustive `pmatch`).
    /// 2. Resolves typed `struct` ops (`alloc`, `sizeof`, `offsetof`, `st.field`, `st.field = v`).
    /// 3. Resolves unified calls in `io` (`foo a b` -> `io_call`/`call`/`step`/`ext`) and 0-arg calls.
    /// 4. Resolves named table columns (`tbl_get enemies eid bx`) to dense column indices.
    pub fn finalize(&mut self) -> Result<(), String> {
        self.resolve_protocols()?;
        self.resolve_structs()?;
        self.resolve_unified_io_calls();
        self.resolve_named_columns()
    }

    /// Validates all declared `protocol` schemas and proves compile-time protocol safety
    /// (`ActorRef<P>`/`Ref<P>`, `actor_ref`, `actor_id`, `Proto.Variant`, `psend`, `pcall`,
    /// exhaustive `pmatch`), lowering them with zero runtime overhead into standard `i64` /
    /// `asys_send` / `asys_call` / `if` IR.
    pub fn resolve_protocols(&mut self) -> Result<(), String> {
        if self.protocols_resolved {
            // Re-validate declared protocols table integrity, skip re-lowering already-erased bodies.
            validate_protocol_defs(&self.protocols)?;
            return Ok(());
        }
        self.resolve_protocols_filtered(None, None)?;
        if !self.protocols.is_empty() {
            self.protocols_resolved = true;
        }
        Ok(())
    }

    fn resolve_protocols_filtered(
        &mut self,
        only_ios: Option<&std::collections::HashSet<String>>,
        only_tests: Option<&std::collections::HashSet<String>>,
    ) -> Result<(), String> {
        let proto_map = validate_protocol_defs(&self.protocols)?;

        // Collect every `io` routine's `ActorRef<P>` parameter expectations.
        let mut io_param_protos: std::collections::HashMap<String, Vec<Option<String>>> =
            std::collections::HashMap::with_capacity(self.ios.len());
        for io in &self.ios {
            let mut pprotos = Vec::with_capacity(io.params.len());
            for (idx, p) in io.params.iter().enumerate() {
                if let Some(Some(ty)) = io.param_structs.get(idx)
                    && let Some(proto_name) = parse_actor_ref_type(ty)
                {
                    if !proto_map.contains_key(proto_name) {
                        return Err(format!(
                            "io `{}` param `{p}` references unknown protocol `{proto_name}`",
                            io.name
                        ));
                    }
                    pprotos.push(Some(proto_name.to_string()));
                } else {
                    pprotos.push(None);
                }
            }
            io_param_protos.insert(io.name.clone(), pprotos);
        }

        // Fixed-point inference of `ActorRef<P>` return types for `io` helpers
        // (e.g. `io spawn_bank (sys:ActorSystem) -> Ref<BankMsg> ... return actor_ref BankMsg pid`).
        let io_ret_protos = infer_io_return_protos(&self.ios, &proto_map);

        for io in &mut self.ios {
            if let Some(filter) = only_ios
                && !filter.contains(&io.name)
            {
                continue;
            }
            let mut proto_vars: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            let mut struct_vars: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for (idx, p) in io.params.iter().enumerate() {
                if let Some(Some(ty)) = io.param_structs.get(idx) {
                    if let Some(proto_name) = parse_actor_ref_type(ty) {
                        proto_vars.insert(p.clone(), proto_name.to_string());
                    } else {
                        struct_vars.insert(p.clone());
                    }
                }
            }
            let ctx = ProtoResolveCtx {
                io_name: &io.name,
                protocols: &proto_map,
                io_param_protos: &io_param_protos,
                io_ret_protos: &io_ret_protos,
            };
            resolve_proto_stmts(&mut io.body, &ctx, &mut proto_vars, &mut struct_vars)?;
        }

        for t in &mut self.tests {
            if let Some(filter) = only_tests
                && !filter.contains(&t.name)
            {
                continue;
            }
            let test_label = format!("test {}", t.name);
            let mut proto_vars = std::collections::HashMap::new();
            let mut struct_vars = std::collections::HashSet::new();
            let ctx = ProtoResolveCtx {
                io_name: &test_label,
                protocols: &proto_map,
                io_param_protos: &io_param_protos,
                io_ret_protos: &io_ret_protos,
            };
            resolve_proto_stmts(&mut t.body, &ctx, &mut proto_vars, &mut struct_vars)?;
        }
        Ok(())
    }

    /// Lowers typed `struct` allocations, `sizeof`/`offsetof`, and `var.field` reads/writes into
    /// canonical `BufAlloc` / `Lit` / `PtrRead*` / `PtrWrite*` IR with compile-time type & field checks.
    pub fn resolve_structs(&mut self) -> Result<(), String> {
        let struct_map: std::collections::HashMap<String, StructDef> = self
            .structs
            .iter()
            .map(|s| (s.name.clone(), s.clone()))
            .collect();
        for io in self.ios.iter_mut().chain(self.tests.iter_mut()) {
            let mut var_types: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for (p, ps) in io.params.iter().zip(io.param_structs.iter()) {
                if let Some(sname) = ps {
                    if parse_actor_ref_type(sname).is_some() {
                        continue;
                    }
                    if !struct_map.contains_key(sname) {
                        return Err(format!(
                            "io `{}` param `{p}` references unknown struct `{sname}`",
                            io.name
                        ));
                    }
                    var_types.insert(p.clone(), sname.clone());
                }
            }
            let mut arr_types: std::collections::HashMap<String, u8> =
                std::collections::HashMap::new();
            for (p, pa) in io.params.iter().zip(io.param_arrays.iter()) {
                if let Some(esz) = *pa {
                    arr_types.insert(p.clone(), esz);
                }
            }
            resolve_struct_stmts(
                &mut io.body,
                &io.name,
                &struct_map,
                &mut var_types,
                &mut arr_types,
            )?;
        }
        Ok(())
    }

    /// Resolves bare calls in `io` (`foo a b` or 0-arg `foo` when `foo` is not a local variable)
    /// into canonical `IoCall`, `FnCall`, `StepTx`, or `ExtCall` nodes so agents never have to
    /// remember separate `io_call` / `call` / `step` dispatch prefixes.
    pub fn resolve_unified_io_calls(&mut self) {
        let ext_names: std::collections::HashSet<String> =
            self.externs.iter().map(|e| e.alias.clone()).collect();
        let io_names: std::collections::HashSet<String> =
            self.ios.iter().map(|i| i.name.clone()).collect();
        let fn_names: std::collections::HashSet<String> =
            self.fns.iter().map(|f| f.name.clone()).collect();
        let tx_names: std::collections::HashSet<String> =
            self.txs.iter().map(|t| t.name.clone()).collect();
        let syms = CallSymTables {
            ext_names: &ext_names,
            io_names: &io_names,
            fn_names: &fn_names,
            tx_names: &tx_names,
        };
        for io in self.ios.iter_mut().chain(self.tests.iter_mut()) {
            let mut locals: std::collections::HashSet<String> =
                io.params.iter().cloned().collect();
            rewrite_io_stmts(&mut io.body, &syms, &mut locals);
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
        for io in self.ios.iter_mut().chain(self.tests.iter_mut()) {
            resolve_io_col_names(&mut io.body, &lookup)?;
        }
        if let Some(st) = &mut self.state {
            st.from_import = false;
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
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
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
            | IoStmt::PtrWriteU16 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteU32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::AtomicStoreI64 { .. }
            | IoStmt::AtomicStoreU32 { .. }
            | IoStmt::AtomicFence
            | IoStmt::ArrSet { .. }
            | IoStmt::MemCopy { .. }
            | IoStmt::MemSet { .. }
            | IoStmt::BytesPush { .. }
            | IoStmt::BytesPushU8 { .. }
            | IoStmt::BytesPushI64 { .. }
            | IoStmt::BytesClear { .. }
            | IoStmt::BytesSet { .. }
            | IoStmt::MapSet { .. }
            | IoStmt::MapSetI64 { .. }
            | IoStmt::MapClear { .. }
            | IoStmt::MapSort { .. }
            | IoStmt::VecPush { .. }
            | IoStmt::VecSet { .. }
            | IoStmt::VecClear { .. }
            | IoStmt::VecTrunc { .. }
            | IoStmt::VecSort { .. }
            | IoStmt::Break
            | IoStmt::Continue
            | IoStmt::Return { expr: None }
            | IoStmt::Exit { .. }
            | IoStmt::Probe { .. } => {}
        }
    }
    Ok(())
}

struct CallSymTables<'a> {
    ext_names: &'a std::collections::HashSet<String>,
    io_names: &'a std::collections::HashSet<String>,
    fn_names: &'a std::collections::HashSet<String>,
    tx_names: &'a std::collections::HashSet<String>,
}

fn rewrite_io_expr_call(expr: &mut IoExpr, syms: &CallSymTables<'_>, locals: &std::collections::HashSet<String>) {
    match expr {
        IoExpr::ExtCall { name, args } => {
            if syms.ext_names.contains(name.as_str()) {
                return;
            }
            let n = std::mem::take(name);
            let a = std::mem::take(args);
            if syms.io_names.contains(n.as_str()) {
                *expr = IoExpr::IoCall { func: n, args: a };
            } else if syms.fn_names.contains(n.as_str()) {
                *expr = IoExpr::FnCall { func: n, args: a };
            } else if syms.tx_names.contains(n.as_str()) {
                *expr = IoExpr::StepTx { tx: n, args: a };
            } else {
                // Restore so typecheck reports a clear error on unknown symbols.
                *expr = IoExpr::ExtCall { name: n, args: a };
            }
        }
        IoExpr::Val(IoArg::Var(name)) if !locals.contains(name.as_str()) => {
            let n = name.clone();
            if syms.ext_names.contains(n.as_str()) {
                *expr = IoExpr::ExtCall { name: n, args: Vec::new() };
            } else if syms.io_names.contains(n.as_str()) {
                *expr = IoExpr::IoCall { func: n, args: Vec::new() };
            } else if syms.fn_names.contains(n.as_str()) {
                *expr = IoExpr::FnCall { func: n, args: Vec::new() };
            } else if syms.tx_names.contains(n.as_str()) {
                *expr = IoExpr::StepTx { tx: n, args: Vec::new() };
            }
        }
        _ => {}
    }
}

fn rewrite_io_stmts(
    stmts: &mut [IoStmt],
    syms: &CallSymTables<'_>,
    locals: &mut std::collections::HashSet<String>,
) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } => {
                rewrite_io_expr_call(expr, syms, locals);
                locals.insert(name.clone());
            }
            IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                rewrite_io_expr_call(expr, syms, locals);
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut b_locals = locals.clone();
                rewrite_io_stmts(body, syms, &mut b_locals);
                let mut e_locals = locals.clone();
                rewrite_io_stmts(else_body, syms, &mut e_locals);
            }
            IoStmt::While { body, .. } => {
                let mut b_locals = locals.clone();
                rewrite_io_stmts(body, syms, &mut b_locals);
            }
            IoStmt::ForRange { var, body, .. } => {
                let mut b_locals = locals.clone();
                b_locals.insert(var.clone());
                rewrite_io_stmts(body, syms, &mut b_locals);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                let mut b_locals = locals.clone();
                b_locals.insert(id_var.clone());
                rewrite_io_stmts(body, syms, &mut b_locals);
            }
            IoStmt::BufSetI32 { .. }
            | IoStmt::BufSetI64 { .. }
            | IoStmt::BufSetU8 { .. }
            | IoStmt::PtrWriteU8 { .. }
            | IoStmt::PtrWriteU16 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteU32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::AtomicStoreI64 { .. }
            | IoStmt::AtomicStoreU32 { .. }
            | IoStmt::AtomicFence
            | IoStmt::ArrSet { .. }
            | IoStmt::MemCopy { .. }
            | IoStmt::MemSet { .. }
            | IoStmt::BytesPush { .. }
            | IoStmt::BytesPushU8 { .. }
            | IoStmt::BytesPushI64 { .. }
            | IoStmt::BytesClear { .. }
            | IoStmt::BytesSet { .. }
            | IoStmt::MapSet { .. }
            | IoStmt::MapSetI64 { .. }
            | IoStmt::MapClear { .. }
            | IoStmt::MapSort { .. }
            | IoStmt::VecPush { .. }
            | IoStmt::VecSet { .. }
            | IoStmt::VecClear { .. }
            | IoStmt::VecTrunc { .. }
            | IoStmt::VecSort { .. }
            | IoStmt::Break
            | IoStmt::Continue
            | IoStmt::Return { expr: None }
            | IoStmt::Exit { .. }
            | IoStmt::Probe { .. } => {}
        }
    }
}

fn lookup_struct_field<'a>(
    io_name: &str,
    var: &str,
    field: &str,
    structs: &'a std::collections::HashMap<String, StructDef>,
    var_types: &std::collections::HashMap<String, String>,
) -> Result<&'a StructField, String> {
    let Some(sname) = var_types.get(var) else {
        if var.starts_with(|c: char| c.is_ascii_uppercase()) {
            return Err(format!(
                "in io `{io_name}`: `{var}.{field}` references unknown protocol `{var}` or untyped struct variable"
            ));
        }
        return Err(format!(
            "in io `{io_name}`: `{var}.{field}` requires a typed struct variable (use `{var} = alloc MyStruct`, `{var}:MyStruct = ...`, or annotate param `{var}:MyStruct`)"
        ));
    };
    let Some(sdef) = structs.get(sname) else {
        return Err(format!(
            "in io `{io_name}`: unknown struct `{sname}` for variable `{var}`"
        ));
    };
    sdef.fields.iter().find(|f| f.name == field).ok_or_else(|| {
        let valid: Vec<&str> = sdef.fields.iter().map(|f| f.name.as_str()).collect();
        format!(
            "in io `{io_name}`: struct `{sname}` has no field `{field}` (valid fields: {})",
            valid.join(", ")
        )
    })
}

enum InferredVarTy {
    Struct(String),
    Array(u8),
}

fn resolve_struct_expr(
    expr: &mut IoExpr,
    io_name: &str,
    structs: &std::collections::HashMap<String, StructDef>,
    var_types: &std::collections::HashMap<String, String>,
    arr_types: &std::collections::HashMap<String, u8>,
) -> Result<Option<InferredVarTy>, String> {
    if let IoExpr::ExtCall { name, args } = expr {
        match name.as_str() {
            "__struct_alloc" => {
                let Some(IoArg::Str(sname)) = args.first() else {
                    return Err(format!("in io `{io_name}`: `alloc` expects a struct name"));
                };
                let Some(sdef) = structs.get(sname) else {
                    return Err(format!("in io `{io_name}`: unknown struct `{sname}` in `alloc`"));
                };
                let sname_owned = sname.clone();
                let sz = sdef.size.max(1);
                *expr = IoExpr::BufAlloc { size: sz };
                return Ok(Some(InferredVarTy::Struct(sname_owned)));
            }
            "__arr_alloc" => {
                let (Some(IoArg::Lit(esz)), Some(len_arg)) = (args.first(), args.get(1)) else {
                    return Err(format!(
                        "in io `{io_name}`: `array` expects `array u8|i32|i64 <len>`"
                    ));
                };
                let elem_size = *esz as u8;
                let len = len_arg.clone();
                *expr = IoExpr::ArrAlloc { elem_size, len };
                return Ok(Some(InferredVarTy::Array(elem_size)));
            }
            "__arr_get" => {
                let (Some(IoArg::Var(var)), Some(idx_arg)) = (args.first(), args.get(1)) else {
                    return Err(format!("in io `{io_name}`: invalid array index read"));
                };
                let Some(&elem_size) = arr_types.get(var) else {
                    return Err(format!(
                        "in io `{io_name}`: `{var}[...]` requires a typed array, vec, or bytes (use `{var} = array i64 N`, `{var} = vec_new`, `{var} = bytes_new`, or annotate param `{var}:i64[]` / `{var}:vec` / `{var}:bytes`)"
                    ));
                };
                let arr = IoArg::Var(var.clone());
                let idx = idx_arg.clone();
                if elem_size == 9 {
                    *expr = IoExpr::VecGet { vec: arr, idx };
                } else if elem_size == 10 {
                    *expr = IoExpr::BytesGet { buf: arr, idx };
                } else {
                    *expr = IoExpr::ArrGet {
                        arr,
                        idx,
                        elem_size,
                    };
                }
                return Ok(None);
            }
            "__struct_sizeof" => {
                let Some(IoArg::Str(sname)) = args.first() else {
                    return Err(format!("in io `{io_name}`: `sizeof` expects a struct name"));
                };
                let Some(sdef) = structs.get(sname) else {
                    return Err(format!("in io `{io_name}`: unknown struct `{sname}` in `sizeof`"));
                };
                *expr = IoExpr::Val(IoArg::Lit(sdef.size as i64));
                return Ok(None);
            }
            "__struct_offsetof" => {
                let (Some(IoArg::Str(sname)), Some(IoArg::Str(fname))) =
                    (args.first(), args.get(1))
                else {
                    return Err(format!(
                        "in io `{io_name}`: `offsetof` expects `offsetof <Struct> <field>`"
                    ));
                };
                let Some(sdef) = structs.get(sname) else {
                    return Err(format!(
                        "in io `{io_name}`: unknown struct `{sname}` in `offsetof`"
                    ));
                };
                let Some(f) = sdef.fields.iter().find(|f| f.name == *fname) else {
                    let valid: Vec<&str> = sdef.fields.iter().map(|f| f.name.as_str()).collect();
                    return Err(format!(
                        "in io `{io_name}`: struct `{sname}` has no field `{fname}` (valid: {})",
                        valid.join(", ")
                    ));
                };
                *expr = IoExpr::Val(IoArg::Lit(f.offset as i64));
                return Ok(None);
            }
            "__struct_get" => {
                let (Some(IoArg::Var(var)), Some(IoArg::Str(field))) = (args.first(), args.get(1))
                else {
                    return Err(format!("in io `{io_name}`: invalid struct field access"));
                };
                let f = lookup_struct_field(io_name, var, field, structs, var_types)?;
                let ptr = IoArg::Var(var.clone());
                let off = IoArg::Lit(f.offset as i64);
                *expr = match f.ty {
                    FieldTy::U8 => IoExpr::PtrReadU8 { ptr, offset: off },
                    FieldTy::I32 => IoExpr::PtrReadI32 { ptr, offset: off },
                    FieldTy::I64 => IoExpr::PtrReadI64 { ptr, offset: off },
                };
                return Ok(None);
            }
            "__struct_cast" => {
                let (Some(IoArg::Str(sname)), Some(val_arg)) = (args.first(), args.get(1)) else {
                    return Err(format!("in io `{io_name}`: invalid type annotation"));
                };
                let v = val_arg.clone();
                if sname == "vec" {
                    *expr = IoExpr::Val(v);
                    return Ok(Some(InferredVarTy::Array(9)));
                }
                if sname == "bytes" {
                    *expr = IoExpr::Val(v);
                    return Ok(Some(InferredVarTy::Array(10)));
                }
                if let Some(elem) = sname.strip_suffix("[]") {
                    let esz = match elem {
                        "u8" => 1u8,
                        "i32" | "u32" => 4u8,
                        "i64" | "int" | "ptr" => 8u8,
                        _ => {
                            return Err(format!(
                                "in io `{io_name}`: unknown array type `{sname}` in type annotation"
                            ));
                        }
                    };
                    *expr = IoExpr::Val(v);
                    return Ok(Some(InferredVarTy::Array(esz)));
                }
                if !structs.contains_key(sname) {
                    return Err(format!(
                        "in io `{io_name}`: unknown struct `{sname}` in type annotation"
                    ));
                }
                let sname_owned = sname.clone();
                *expr = IoExpr::Val(v);
                return Ok(Some(InferredVarTy::Struct(sname_owned)));
            }
            _ => {}
        }
    }
    if matches!(expr, IoExpr::VecNew { .. }) {
        return Ok(Some(InferredVarTy::Array(9)));
    }
    if matches!(
        expr,
        IoExpr::BytesNew { .. }
            | IoExpr::FileRead { .. }
            | IoExpr::IoReadAll { .. }
            | IoExpr::DirList { .. }
            | IoExpr::DirListTyped { .. }
            | IoExpr::EnvGet { .. }
            | IoExpr::MemSha256 { .. }
            | IoExpr::MemCompress { .. }
            | IoExpr::MemDecompress { .. }
    ) {
        return Ok(Some(InferredVarTy::Array(10)));
    }
    if let IoExpr::Val(IoArg::Var(src)) = expr {
        if let Some(s) = var_types.get(src) {
            return Ok(Some(InferredVarTy::Struct(s.clone())));
        }
        if let Some(&e) = arr_types.get(src) {
            return Ok(Some(InferredVarTy::Array(e)));
        }
    }
    Ok(None)
}

fn resolve_struct_stmts(
    stmts: &mut [IoStmt],
    io_name: &str,
    structs: &std::collections::HashMap<String, StructDef>,
    var_types: &mut std::collections::HashMap<String, String>,
    arr_types: &mut std::collections::HashMap<String, u8>,
) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                let inferred = resolve_struct_expr(expr, io_name, structs, var_types, arr_types)?;
                match inferred {
                    Some(InferredVarTy::Struct(sname)) => {
                        var_types.insert(name.clone(), sname);
                    }
                    Some(InferredVarTy::Array(esz)) => {
                        arr_types.insert(name.clone(), esz);
                    }
                    None => {}
                }
            }
            IoStmt::Expr(expr) => {
                if let IoExpr::ExtCall { name, args } = expr {
                    if name == "__struct_set" {
                        let (Some(IoArg::Var(var)), Some(IoArg::Str(field)), Some(val)) =
                            (args.first(), args.get(1), args.get(2))
                        else {
                            return Err(format!("in io `{io_name}`: invalid struct field write"));
                        };
                        let f = lookup_struct_field(io_name, var, field, structs, var_types)?;
                        let ptr = IoArg::Var(var.clone());
                        let off = IoArg::Lit(f.offset as i64);
                        let v = val.clone();
                        *stmt = match f.ty {
                            FieldTy::U8 => IoStmt::PtrWriteU8 {
                                ptr,
                                offset: off,
                                val: v,
                            },
                            FieldTy::I32 => IoStmt::PtrWriteI32 {
                                ptr,
                                offset: off,
                                val: v,
                            },
                            FieldTy::I64 => IoStmt::PtrWriteI64 {
                                ptr,
                                offset: off,
                                val: v,
                            },
                        };
                        continue;
                    }
                    if name == "__arr_set" {
                        let (Some(IoArg::Var(var)), Some(idx_arg), Some(val_arg)) =
                            (args.first(), args.get(1), args.get(2))
                        else {
                            return Err(format!("in io `{io_name}`: invalid array index write"));
                        };
                        let Some(&elem_size) = arr_types.get(var) else {
                            return Err(format!(
                                "in io `{io_name}`: `{var}[...] = ...` requires a typed array, vec, or bytes (use `{var} = array i64 N`, `{var} = vec_new`, `{var} = bytes_new`, or annotate param `{var}:i64[]` / `{var}:vec` / `{var}:bytes`)"
                            ));
                        };
                        let arr = IoArg::Var(var.clone());
                        let idx = idx_arg.clone();
                        let val = val_arg.clone();
                        if elem_size == 9 {
                            *stmt = IoStmt::VecSet { vec: arr, idx, val };
                        } else if elem_size == 10 {
                            *stmt = IoStmt::BytesSet {
                                buf: arr,
                                idx,
                                byte: val,
                            };
                        } else {
                            *stmt = IoStmt::ArrSet {
                                arr,
                                idx,
                                val,
                                elem_size,
                            };
                        }
                        continue;
                    }
                }
                let _ = resolve_struct_expr(expr, io_name, structs, var_types, arr_types)?;
            }
            IoStmt::Return { expr: Some(expr) } => {
                let _ = resolve_struct_expr(expr, io_name, structs, var_types, arr_types)?;
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut b_types = var_types.clone();
                let mut b_arr = arr_types.clone();
                resolve_struct_stmts(body, io_name, structs, &mut b_types, &mut b_arr)?;
                let mut e_types = var_types.clone();
                let mut e_arr = arr_types.clone();
                resolve_struct_stmts(else_body, io_name, structs, &mut e_types, &mut e_arr)?;
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                let mut b_types = var_types.clone();
                let mut b_arr = arr_types.clone();
                resolve_struct_stmts(body, io_name, structs, &mut b_types, &mut b_arr)?;
            }
            IoStmt::BufSetI32 { .. }
            | IoStmt::BufSetI64 { .. }
            | IoStmt::BufSetU8 { .. }
            | IoStmt::PtrWriteU8 { .. }
            | IoStmt::PtrWriteU16 { .. }
            | IoStmt::PtrWriteI32 { .. }
            | IoStmt::PtrWriteU32 { .. }
            | IoStmt::PtrWriteI64 { .. }
            | IoStmt::AtomicStoreI64 { .. }
            | IoStmt::AtomicStoreU32 { .. }
            | IoStmt::AtomicFence
            | IoStmt::ArrSet { .. }
            | IoStmt::MemCopy { .. }
            | IoStmt::MemSet { .. }
            | IoStmt::BytesPush { .. }
            | IoStmt::BytesPushU8 { .. }
            | IoStmt::BytesPushI64 { .. }
            | IoStmt::BytesClear { .. }
            | IoStmt::BytesSet { .. }
            | IoStmt::MapSet { .. }
            | IoStmt::MapSetI64 { .. }
            | IoStmt::MapClear { .. }
            | IoStmt::MapSort { .. }
            | IoStmt::VecPush { .. }
            | IoStmt::VecSet { .. }
            | IoStmt::VecClear { .. }
            | IoStmt::VecTrunc { .. }
            | IoStmt::VecSort { .. }
            | IoStmt::Break
            | IoStmt::Continue
            | IoStmt::Return { expr: None }
            | IoStmt::Exit { .. }
            | IoStmt::Probe { .. } => {}
        }
    }
    Ok(())
}

/// Static escape analysis for frame-scoped arena reclamation (`buf`/`array`/`bytes`/`map`/`vec`/`file_read`).
///
/// Returns the set of `io` routine names whose locally-allocated handles may escape into
/// caller-owned memory (e.g. a struct initializer `st.field = vec_new 16`, or a factory
/// returning a struct that points to locally allocated handles). Frame-scoped reclamation
/// MUST be skipped on escaping routines so their allocations remain alive in the caller's frame.
pub fn io_allocs_may_escape(module: &Module) -> std::collections::HashSet<String> {
    use std::collections::HashSet;

    fn expr_is_alloc(e: &IoExpr) -> bool {
        matches!(
            e,
            IoExpr::BufAlloc { .. }
                | IoExpr::ArrAlloc { .. }
                | IoExpr::BytesNew { .. }
                | IoExpr::MapNew
                | IoExpr::VecNew { .. }
                | IoExpr::FileRead { .. }
                | IoExpr::DirList { .. }
                | IoExpr::DirListTyped { .. }
                | IoExpr::EnvGet { .. }
                | IoExpr::ReCompile { .. }
                | IoExpr::IoReadAll { .. }
                | IoExpr::MemSha256 { .. }
                | IoExpr::MemCompress { .. }
                | IoExpr::MemDecompress { .. }
        )
    }

    fn arg_is_handle(a: &IoArg, handles: &HashSet<String>) -> bool {
        matches!(a, IoArg::Var(v) if handles.contains(v))
    }

    fn expr_produces_handle(
        e: &IoExpr,
        handles: &HashSet<String>,
        returns_handle: &HashSet<String>,
    ) -> bool {
        expr_is_alloc(e)
            || match e {
                IoExpr::IoCall { func, .. } => returns_handle.contains(func),
                IoExpr::Val(a) => arg_is_handle(a, handles),
                IoExpr::Sel { t, f, .. } => {
                    arg_is_handle(t, handles) || arg_is_handle(f, handles)
                }
                IoExpr::BytesPtr { buf } => arg_is_handle(buf, handles),
                IoExpr::VecPtr { vec } => arg_is_handle(vec, handles),
                _ => false,
            }
    }

    fn collect_local_handles(
        stmts: &[IoStmt],
        handles: &mut HashSet<String>,
        returns_handle: &HashSet<String>,
    ) {
        for s in stmts {
            match s {
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    if expr_produces_handle(expr, handles, returns_handle) {
                        handles.insert(name.clone());
                    }
                }
                IoStmt::If {
                    body, else_body, ..
                } => {
                    collect_local_handles(body, handles, returns_handle);
                    collect_local_handles(else_body, handles, returns_handle);
                }
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. } => {
                    collect_local_handles(body, handles, returns_handle);
                }
                _ => {}
            }
        }
    }

    fn collect_alias_vars(stmts: &[IoStmt], vars: &mut HashSet<String>) {
        for s in stmts {
            match s {
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    let is_alias = match expr {
                        IoExpr::Val(a) => arg_is_handle(a, vars),
                        IoExpr::Sel { t, f, .. } => {
                            arg_is_handle(t, vars) || arg_is_handle(f, vars)
                        }
                        IoExpr::BytesPtr { buf } => arg_is_handle(buf, vars),
                        IoExpr::VecPtr { vec } => arg_is_handle(vec, vars),
                        _ => false,
                    };
                    if is_alias {
                        vars.insert(name.clone());
                    }
                }
                IoStmt::If {
                    body, else_body, ..
                } => {
                    collect_alias_vars(body, vars);
                    collect_alias_vars(else_body, vars);
                }
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. } => collect_alias_vars(body, vars),
                _ => {}
            }
        }
    }

    fn stmts_store_handle(stmts: &[IoStmt], handles: &HashSet<String>) -> bool {
        for s in stmts {
            let escaped = match s {
                IoStmt::PtrWriteI64 { val, .. }
                | IoStmt::AtomicStoreI64 { val, .. }
                | IoStmt::BufSetI64 { val, .. }
                | IoStmt::ArrSet { val, .. }
                | IoStmt::VecPush { val, .. }
                | IoStmt::VecSet { val, .. }
                | IoStmt::MapSetI64 { val, .. } => arg_is_handle(val, handles),
                IoStmt::If {
                    body, else_body, ..
                } => stmts_store_handle(body, handles) || stmts_store_handle(else_body, handles),
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. } => stmts_store_handle(body, handles),
                _ => false,
            };
            if escaped {
                return true;
            }
        }
        false
    }

    fn expr_passes_handle_to_storing_call(
        e: &IoExpr,
        handles: &HashSet<String>,
        stores_param: &HashSet<String>,
    ) -> bool {
        match e {
            IoExpr::IoCall { func, args } => {
                stores_param.contains(func) && args.iter().any(|a| arg_is_handle(a, handles))
            }
            IoExpr::ExtCall { args, .. } => args.iter().any(|a| arg_is_handle(a, handles)),
            IoExpr::ThreadSpawn { arg, .. } => arg_is_handle(arg, handles),
            IoExpr::AtomicCasI64 { desired, .. } => arg_is_handle(desired, handles),
            _ => false,
        }
    }

    fn stmts_pass_handle_to_storing_call(
        stmts: &[IoStmt],
        handles: &HashSet<String>,
        stores_param: &HashSet<String>,
    ) -> bool {
        for s in stmts {
            let escaped = match s {
                IoStmt::Let { expr, .. }
                | IoStmt::Set { expr, .. }
                | IoStmt::Expr(expr)
                | IoStmt::Return { expr: Some(expr) } => {
                    expr_passes_handle_to_storing_call(expr, handles, stores_param)
                }
                IoStmt::If {
                    body, else_body, ..
                } => {
                    stmts_pass_handle_to_storing_call(body, handles, stores_param)
                        || stmts_pass_handle_to_storing_call(else_body, handles, stores_param)
                }
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. } => {
                    stmts_pass_handle_to_storing_call(body, handles, stores_param)
                }
                _ => false,
            };
            if escaped {
                return true;
            }
        }
        false
    }

    fn stmts_call_any_in(stmts: &[IoStmt], set: &HashSet<String>) -> bool {
        for s in stmts {
            let hit = match s {
                IoStmt::Let {
                    expr: IoExpr::IoCall { func, .. },
                    ..
                }
                | IoStmt::Set {
                    expr: IoExpr::IoCall { func, .. },
                    ..
                }
                | IoStmt::Expr(IoExpr::IoCall { func, .. })
                | IoStmt::Return {
                    expr: Some(IoExpr::IoCall { func, .. }),
                } => set.contains(func),
                IoStmt::If {
                    body, else_body, ..
                } => stmts_call_any_in(body, set) || stmts_call_any_in(else_body, set),
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. } => stmts_call_any_in(body, set),
                _ => false,
            };
            if hit {
                return true;
            }
        }
        false
    }

    fn tail_returns_handle(
        stmts: &[IoStmt],
        handles: &HashSet<String>,
        returns_handle: &HashSet<String>,
    ) -> bool {
        for s in stmts {
            match s {
                IoStmt::Return { expr: Some(e) }
                    if expr_produces_handle(e, handles, returns_handle) =>
                {
                    return true;
                }
                IoStmt::If {
                    body, else_body, ..
                } if tail_returns_handle(body, handles, returns_handle)
                    || tail_returns_handle(else_body, handles, returns_handle) =>
                {
                    return true;
                }
                IoStmt::While { body, .. }
                | IoStmt::ForRange { body, .. }
                | IoStmt::ForTbl { body, .. }
                    if tail_returns_handle(body, handles, returns_handle) =>
                {
                    return true;
                }
                _ => {}
            }
        }
        match stmts.last() {
            Some(IoStmt::Expr(e)) => expr_produces_handle(e, handles, returns_handle),
            Some(IoStmt::Let { expr, .. }) | Some(IoStmt::Set { expr, .. }) => {
                expr_produces_handle(expr, handles, returns_handle)
            }
            _ => false,
        }
    }

    // Pass 1: Fixed-point of routines that may return a newly allocated handle (directly or transitively).
    let mut returns_handle: HashSet<String> = HashSet::new();
    let mut handle_sets: Vec<HashSet<String>> = vec![HashSet::new(); module.ios.len()];
    loop {
        let before = returns_handle.len();
        for (io, handles) in module.ios.iter().zip(handle_sets.iter_mut()) {
            loop {
                let h_before = handles.len();
                collect_local_handles(&io.body, handles, &returns_handle);
                if handles.len() == h_before {
                    break;
                }
            }
            if !returns_handle.contains(&io.name)
                && tail_returns_handle(&io.body, handles, &returns_handle)
            {
                returns_handle.insert(io.name.clone());
            }
        }
        if returns_handle.len() == before {
            break;
        }
    }

    // Pass 2: Fixed-point of routines that may store a parameter into memory/collections (or pass it to one).
    let mut param_sets: Vec<HashSet<String>> = Vec::with_capacity(module.ios.len());
    for io in &module.ios {
        let mut pvars: HashSet<String> = io.params.iter().cloned().collect();
        loop {
            let before = pvars.len();
            collect_alias_vars(&io.body, &mut pvars);
            if pvars.len() == before {
                break;
            }
        }
        param_sets.push(pvars);
    }
    let mut stores_param: HashSet<String> = HashSet::new();
    loop {
        let before = stores_param.len();
        for (io, pvars) in module.ios.iter().zip(param_sets.iter()) {
            if stores_param.contains(&io.name) || pvars.is_empty() {
                continue;
            }
            if stmts_store_handle(&io.body, pvars)
                || stmts_pass_handle_to_storing_call(&io.body, pvars, &stores_param)
            {
                stores_param.insert(io.name.clone());
            }
        }
        if stores_param.len() == before {
            break;
        }
    }

    // Pass 3: Routines that store a local handle (or pass it to a param-storing callee) escape.
    let mut escaping: HashSet<String> = HashSet::new();
    for (io, handles) in module.ios.iter().zip(handle_sets.iter()) {
        if io.name != "main"
            && (stmts_store_handle(&io.body, handles)
                || stmts_pass_handle_to_storing_call(&io.body, handles, &stores_param))
        {
            escaping.insert(io.name.clone());
        }
    }

    // Pass 4: Call-graph fixed-point: propagate to non-`main` callers that pass params or return handles.
    loop {
        let before = escaping.len();
        for (io, handles) in module.ios.iter().zip(handle_sets.iter()) {
            if io.name == "main" || escaping.contains(&io.name) {
                continue;
            }
            if stmts_call_any_in(&io.body, &escaping)
                && (!io.params.is_empty()
                    || tail_returns_handle(&io.body, handles, &returns_handle))
            {
                escaping.insert(io.name.clone());
            }
        }
        if escaping.len() == before {
            break;
        }
    }

    escaping
}

// =============================================================================
// Typed Actor Protocol Validation & Zero-Cost Lowering
// =============================================================================

fn validate_protocol_defs(
    protocols: &[ProtocolDef],
) -> Result<std::collections::HashMap<String, ProtocolDef>, String> {
    use std::collections::{HashMap, HashSet};
    let mut map: HashMap<String, ProtocolDef> = HashMap::with_capacity(protocols.len());
    for p in protocols {
        if p.variants.is_empty() {
            return Err(format!(
                "protocol `{}` must declare at least one message variant",
                p.name
            ));
        }
        if map.contains_key(&p.name) {
            return Err(format!("duplicate `protocol` definition `{}`", p.name));
        }
        let mut seen_variants = HashSet::with_capacity(p.variants.len());
        for (idx, v) in p.variants.iter().enumerate() {
            if !seen_variants.insert(v.name.as_str()) {
                return Err(format!(
                    "protocol `{}` declares duplicate variant `{}`",
                    p.name, v.name
                ));
            }
            if v.fields.len() > 2 {
                return Err(format!(
                    "protocol `{}.{}` declares {} fields; actor mailboxes carry at most 2 payload words",
                    p.name,
                    v.name,
                    v.fields.len()
                ));
            }
            if v.tag != idx as i64 {
                return Err(format!(
                    "protocol `{}.{}` has non-sequential tag {} (expected {idx})",
                    p.name, v.name, v.tag
                ));
            }
        }
        map.insert(p.name.clone(), p.clone());
    }
    // Validate any `ActorRef<TargetProto>` references inside variant field/return types.
    for p in protocols {
        for v in &p.variants {
            for f in &v.fields {
                if let ProtoTy::ActorRef(target) = &f.ty
                    && !map.contains_key(target)
                {
                    return Err(format!(
                        "protocol `{}.{}` field `{}` references unknown protocol `{target}`",
                        p.name, v.name, f.name
                    ));
                }
            }
            if let Some(ProtoTy::ActorRef(target)) = &v.ret_ty
                && !map.contains_key(target)
            {
                return Err(format!(
                    "protocol `{}.{}` return type references unknown protocol `{target}`",
                    p.name, v.name
                ));
            }
        }
    }
    Ok(map)
}

fn infer_proto_of_arg(
    arg: &IoArg,
    proto_vars: &std::collections::HashMap<String, String>,
) -> Option<String> {
    match arg {
        IoArg::Var(v) => proto_vars.get(v).cloned(),
        _ => None,
    }
}

fn infer_proto_of_expr_readonly(
    expr: &IoExpr,
    proto_vars: &std::collections::HashMap<String, String>,
    io_ret_protos: &std::collections::HashMap<String, String>,
) -> Option<String> {
    match expr {
        IoExpr::ExtCall { name, args } => match name.as_str() {
            "__actor_ref" | "__proto_cast" => match args.first() {
                Some(IoArg::Str(p)) => Some(p.clone()),
                _ => None,
            },
            "__actor_id" | "__proto_tag" | "__proto_send" | "__proto_call" | "__pmatch_check" => {
                None
            }
            other => io_ret_protos.get(other).cloned(),
        },
        IoExpr::IoCall { func, .. } => io_ret_protos.get(func).cloned(),
        IoExpr::Val(arg) => infer_proto_of_arg(arg, proto_vars),
        IoExpr::Sel { t, f, .. } => {
            let pt = infer_proto_of_arg(t, proto_vars)?;
            let pf = infer_proto_of_arg(f, proto_vars)?;
            if pt == pf { Some(pt) } else { None }
        }
        _ => None,
    }
}

fn collect_return_protos(
    stmts: &[IoStmt],
    proto_vars: &mut std::collections::HashMap<String, String>,
    io_ret_protos: &std::collections::HashMap<String, String>,
    rets: &mut Vec<Option<String>>,
    is_top: bool,
) {
    for (idx, stmt) in stmts.iter().enumerate() {
        let is_last = is_top && idx + 1 == stmts.len();
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                if let Some(p) = infer_proto_of_expr_readonly(expr, proto_vars, io_ret_protos) {
                    proto_vars.insert(name.clone(), p);
                } else {
                    proto_vars.remove(name);
                }
            }
            IoStmt::Return { expr } => {
                let p = expr
                    .as_ref()
                    .and_then(|e| infer_proto_of_expr_readonly(e, proto_vars, io_ret_protos));
                rets.push(p);
            }
            IoStmt::Expr(e) if is_last => {
                rets.push(infer_proto_of_expr_readonly(e, proto_vars, io_ret_protos));
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut b_vars = proto_vars.clone();
                collect_return_protos(body, &mut b_vars, io_ret_protos, rets, false);
                let mut e_vars = proto_vars.clone();
                collect_return_protos(else_body, &mut e_vars, io_ret_protos, rets, false);
                merge_branch_proto_vars(proto_vars, &b_vars, &e_vars);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                let mut b_vars = proto_vars.clone();
                collect_return_protos(body, &mut b_vars, io_ret_protos, rets, false);
                proto_vars.retain(|k, v| b_vars.get(k) == Some(v));
            }
            _ => {}
        }
    }
}

fn infer_io_return_protos(
    ios: &[IoDef],
    proto_map: &std::collections::HashMap<String, ProtocolDef>,
) -> std::collections::HashMap<String, String> {
    use std::collections::HashMap;
    let mut ret_protos: HashMap<String, String> = HashMap::new();
    if proto_map.is_empty() {
        return ret_protos;
    }
    loop {
        let mut changed = false;
        for io in ios {
            let mut vars: HashMap<String, String> = HashMap::new();
            for (idx, p) in io.params.iter().enumerate() {
                if let Some(Some(ty)) = io.param_structs.get(idx)
                    && let Some(pn) = parse_actor_ref_type(ty)
                    && proto_map.contains_key(pn)
                {
                    vars.insert(p.clone(), pn.to_string());
                }
            }
            let mut rets = Vec::new();
            collect_return_protos(&io.body, &mut vars, &ret_protos, &mut rets, true);
            if !rets.is_empty()
                && let Some(first) = rets[0].as_ref()
                && proto_map.contains_key(first)
                && rets.iter().all(|r| r.as_ref() == Some(first))
                && ret_protos.get(&io.name) != Some(first)
            {
                ret_protos.insert(io.name.clone(), first.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    ret_protos
}

fn merge_branch_proto_vars(
    out: &mut std::collections::HashMap<String, String>,
    b_vars: &std::collections::HashMap<String, String>,
    e_vars: &std::collections::HashMap<String, String>,
) {
    out.retain(|k, v| b_vars.get(k) == Some(v) && e_vars.get(k) == Some(v));
    for (k, bv) in b_vars {
        if !out.contains_key(k) && e_vars.get(k) == Some(bv) {
            out.insert(k.clone(), bv.clone());
        }
    }
}

struct ProtoResolveCtx<'a> {
    io_name: &'a str,
    protocols: &'a std::collections::HashMap<String, ProtocolDef>,
    io_param_protos: &'a std::collections::HashMap<String, Vec<Option<String>>>,
    io_ret_protos: &'a std::collections::HashMap<String, String>,
}

fn describe_actual_ref_type(
    arg: &IoArg,
    proto_vars: &std::collections::HashMap<String, String>,
) -> String {
    match arg {
        IoArg::Var(v) => match proto_vars.get(v) {
            Some(p) => format!("`ActorRef<{p}>` (via `{v}`)"),
            None => format!("raw `i64` (via `{v}`)"),
        },
        IoArg::Lit(n) => format!("raw `i64` literal `{n}`"),
        IoArg::Str(_) => "string literal".to_string(),
    }
}

fn require_actor_ref_proto(
    ctx: &ProtoResolveCtx<'_>,
    op_desc: &str,
    expected_proto: &str,
    arg: &IoArg,
    proto_vars: &std::collections::HashMap<String, String>,
) -> Result<(), String> {
    if let IoArg::Var(v) = arg
        && let Some(actual) = proto_vars.get(v)
    {
        if actual == expected_proto {
            return Ok(());
        }
        return Err(format!(
            "in io `{}`: {op_desc} protocol mismatch: expected `ActorRef<{expected_proto}>`, got `ActorRef<{actual}>` (via `{v}`)",
            ctx.io_name
        ));
    }
    Err(format!(
        "in io `{}`: {op_desc} requires `ActorRef<{expected_proto}>`, got {} (wrap PIDs with `actor_ref {expected_proto} <pid>`)",
        ctx.io_name,
        describe_actual_ref_type(arg, proto_vars)
    ))
}

fn lookup_protocol<'a>(
    ctx: &'a ProtoResolveCtx<'a>,
    proto_name: &str,
    where_desc: &str,
) -> Result<&'a ProtocolDef, String> {
    ctx.protocols.get(proto_name).ok_or_else(|| {
        if ctx.protocols.is_empty() {
            format!(
                "in io `{}`: unknown protocol `{proto_name}` in {where_desc} (no protocols declared)",
                ctx.io_name
            )
        } else {
            let mut valid: Vec<&str> = ctx.protocols.keys().map(String::as_str).collect();
            valid.sort_unstable();
            format!(
                "in io `{}`: unknown protocol `{proto_name}` in {where_desc} (declared: {})",
                ctx.io_name,
                valid.join(", ")
            )
        }
    })
}

fn lookup_protocol_variant<'a>(
    ctx: &ProtoResolveCtx<'_>,
    pdef: &'a ProtocolDef,
    variant_name: &str,
    where_desc: &str,
) -> Result<&'a ProtocolVariant, String> {
    pdef.find_variant(variant_name).ok_or_else(|| {
        let valid: Vec<&str> = pdef.variants.iter().map(|v| v.name.as_str()).collect();
        format!(
            "in io `{}`: protocol `{}` has no variant `{variant_name}` in {where_desc} (valid variants: {})",
            ctx.io_name,
            pdef.name,
            valid.join(", ")
        )
    })
}

fn check_callee_actor_ref_args(
    ctx: &ProtoResolveCtx<'_>,
    callee: &str,
    args: &[IoArg],
    proto_vars: &std::collections::HashMap<String, String>,
) -> Result<(), String> {
    if let Some(param_protos) = ctx.io_param_protos.get(callee) {
        for (idx, expected) in param_protos.iter().enumerate() {
            if let Some(exp_proto) = expected
                && let Some(arg) = args.get(idx)
            {
                require_actor_ref_proto(
                    ctx,
                    &format!("call to `{callee}` arg #{idx}"),
                    exp_proto,
                    arg,
                    proto_vars,
                )?;
            }
        }
    }
    Ok(())
}

fn resolve_proto_expr(
    expr: &mut IoExpr,
    ctx: &ProtoResolveCtx<'_>,
    proto_vars: &std::collections::HashMap<String, String>,
    struct_vars: &std::collections::HashSet<String>,
) -> Result<Option<String>, String> {
    match expr {
        IoExpr::ExtCall { name, args } => match name.as_str() {
            "__actor_ref" => {
                let (Some(IoArg::Str(proto_name)), Some(pid_arg)) = (args.first(), args.get(1))
                else {
                    return Err(format!(
                        "in io `{}`: `actor_ref` expects `actor_ref <Proto> <pid_expr>`",
                        ctx.io_name
                    ));
                };
                let pdef = lookup_protocol(ctx, proto_name, "`actor_ref`")?;
                let pname = pdef.name.clone();
                if let IoArg::Var(v) = pid_arg
                    && let Some(actual) = proto_vars.get(v)
                    && actual != &pname
                {
                    return Err(format!(
                        "in io `{}`: `actor_ref {pname}` cannot directly wrap `ActorRef<{actual}>` (via `{v}`); extract PID with `actor_id` first if intentional",
                        ctx.io_name
                    ));
                }
                let val = pid_arg.clone();
                *expr = IoExpr::Val(val);
                return Ok(Some(pname));
            }
            "__actor_id" => {
                let Some(ref_arg) = args.first() else {
                    return Err(format!(
                        "in io `{}`: `actor_id` expects `actor_id <ref_expr>`",
                        ctx.io_name
                    ));
                };
                let is_ref = matches!(ref_arg, IoArg::Var(v) if proto_vars.contains_key(v));
                if !is_ref {
                    return Err(format!(
                        "in io `{}`: `actor_id` expects an `ActorRef<Proto>`, got {}",
                        ctx.io_name,
                        describe_actual_ref_type(ref_arg, proto_vars)
                    ));
                }
                let val = ref_arg.clone();
                *expr = IoExpr::Val(val);
                return Ok(None);
            }
            "__proto_cast" => {
                let (Some(IoArg::Str(proto_name)), Some(val_arg)) = (args.first(), args.get(1))
                else {
                    return Err(format!(
                        "in io `{}`: invalid `ActorRef`/`Ref` type annotation",
                        ctx.io_name
                    ));
                };
                let pdef = lookup_protocol(ctx, proto_name, "type annotation")?;
                let pname = pdef.name.clone();
                require_actor_ref_proto(
                    ctx,
                    &format!("typed binding `ActorRef<{pname}>`"),
                    &pname,
                    val_arg,
                    proto_vars,
                )?;
                let val = val_arg.clone();
                *expr = IoExpr::Val(val);
                return Ok(Some(pname));
            }
            "__proto_tag" => {
                let (Some(IoArg::Str(proto_name)), Some(IoArg::Str(variant_name))) =
                    (args.first(), args.get(1))
                else {
                    return Err(format!(
                        "in io `{}`: invalid protocol tag lookup",
                        ctx.io_name
                    ));
                };
                let pdef = lookup_protocol(ctx, proto_name, "`pmatch`")?;
                let vdef = lookup_protocol_variant(ctx, pdef, variant_name, "`pmatch`")?;
                *expr = IoExpr::Val(IoArg::Lit(vdef.tag));
                return Ok(None);
            }
            "__struct_get" => {
                if let (Some(IoArg::Var(lhs)), Some(IoArg::Str(rhs))) = (args.first(), args.get(1))
                    && !struct_vars.contains(lhs)
                    && let Some(pdef) = ctx.protocols.get(lhs)
                {
                    let vdef =
                        lookup_protocol_variant(ctx, pdef, rhs, &format!("`{lhs}.{rhs}`"))?;
                    *expr = IoExpr::Val(IoArg::Lit(vdef.tag));
                    return Ok(None);
                }
                return Ok(None);
            }
            "__proto_send" => {
                if args.len() < 4 {
                    return Err(format!(
                        "in io `{}`: `psend` expects `psend <sys> <ref> <Proto>.<Variant> [arg0] [arg1]`",
                        ctx.io_name
                    ));
                }
                let sys_arg = args[0].clone();
                let ref_arg = args[1].clone();
                let (IoArg::Str(proto_name), IoArg::Str(variant_name)) = (&args[2], &args[3])
                else {
                    return Err(format!(
                        "in io `{}`: `psend` expects `<Proto>.<Variant>` message tag",
                        ctx.io_name
                    ));
                };
                let pdef = lookup_protocol(ctx, proto_name, "`psend`")?;
                let vdef = lookup_protocol_variant(ctx, pdef, variant_name, "`psend`")?;
                require_actor_ref_proto(
                    ctx,
                    &format!("`psend` for `{}.{}`", pdef.name, vdef.name),
                    &pdef.name,
                    &ref_arg,
                    proto_vars,
                )?;
                let payload = &args[4..];
                if payload.len() != vdef.fields.len() {
                    return Err(format!(
                        "in io `{}`: `psend` for `{}.{}` expects {} field argument(s), got {}",
                        ctx.io_name,
                        pdef.name,
                        vdef.name,
                        vdef.fields.len(),
                        payload.len()
                    ));
                }
                for (idx, (field, arg)) in vdef.fields.iter().zip(payload.iter()).enumerate() {
                    if let ProtoTy::ActorRef(exp_proto) = &field.ty {
                        require_actor_ref_proto(
                            ctx,
                            &format!(
                                "`psend` for `{}.{}` field `{}` (#{idx})",
                                pdef.name, vdef.name, field.name
                            ),
                            exp_proto,
                            arg,
                            proto_vars,
                        )?;
                    }
                }
                let arg0 = payload.first().cloned().unwrap_or(IoArg::Lit(0));
                let arg1 = payload.get(1).cloned().unwrap_or(IoArg::Lit(0));
                *expr = IoExpr::ExtCall {
                    name: "asys_send".to_string(),
                    args: vec![sys_arg, ref_arg, IoArg::Lit(vdef.tag), arg0, arg1],
                };
                return Ok(None);
            }
            "__proto_call" => {
                if args.len() < 5 {
                    return Err(format!(
                        "in io `{}`: `pcall` expects `pcall <sys> <from> <ref> <Proto>.<Variant> [arg0] [arg1]`",
                        ctx.io_name
                    ));
                }
                let sys_arg = args[0].clone();
                let from_arg = args[1].clone();
                let ref_arg = args[2].clone();
                let (IoArg::Str(proto_name), IoArg::Str(variant_name)) = (&args[3], &args[4])
                else {
                    return Err(format!(
                        "in io `{}`: `pcall` expects `<Proto>.<Variant>` message tag",
                        ctx.io_name
                    ));
                };
                let pdef = lookup_protocol(ctx, proto_name, "`pcall`")?;
                let vdef = lookup_protocol_variant(ctx, pdef, variant_name, "`pcall`")?;
                require_actor_ref_proto(
                    ctx,
                    &format!("`pcall` for `{}.{}`", pdef.name, vdef.name),
                    &pdef.name,
                    &ref_arg,
                    proto_vars,
                )?;
                if vdef.ret_ty.is_none() {
                    return Err(format!(
                        "in io `{}`: `pcall` cannot call fire-and-forget variant `{}.{}` (declare `-> <ret_type>` or use `psend`)",
                        ctx.io_name, pdef.name, vdef.name
                    ));
                }
                let payload = &args[5..];
                if payload.len() != vdef.fields.len() {
                    return Err(format!(
                        "in io `{}`: `pcall` for `{}.{}` expects {} field argument(s), got {}",
                        ctx.io_name,
                        pdef.name,
                        vdef.name,
                        vdef.fields.len(),
                        payload.len()
                    ));
                }
                for (idx, (field, arg)) in vdef.fields.iter().zip(payload.iter()).enumerate() {
                    if let ProtoTy::ActorRef(exp_proto) = &field.ty {
                        require_actor_ref_proto(
                            ctx,
                            &format!(
                                "`pcall` for `{}.{}` field `{}` (#{idx})",
                                pdef.name, vdef.name, field.name
                            ),
                            exp_proto,
                            arg,
                            proto_vars,
                        )?;
                    }
                }
                let arg0 = payload.first().cloned().unwrap_or(IoArg::Lit(0));
                let arg1 = payload.get(1).cloned().unwrap_or(IoArg::Lit(0));
                *expr = IoExpr::ExtCall {
                    name: "asys_call".to_string(),
                    args: vec![sys_arg, from_arg, ref_arg, IoArg::Lit(vdef.tag), arg0, arg1],
                };
                return Ok(None);
            }
            "__struct_alloc" | "__struct_cast" => return Ok(None),
            other => {
                check_callee_actor_ref_args(ctx, other, args, proto_vars)?;
                return Ok(ctx.io_ret_protos.get(other).cloned());
            }
        },
        IoExpr::IoCall { func, args } => {
            check_callee_actor_ref_args(ctx, func, args, proto_vars)?;
            return Ok(ctx.io_ret_protos.get(func).cloned());
        }
        IoExpr::Val(arg) => return Ok(infer_proto_of_arg(arg, proto_vars)),
        IoExpr::Sel { t, f, .. } => {
            if let (Some(pt), Some(pf)) = (
                infer_proto_of_arg(t, proto_vars),
                infer_proto_of_arg(f, proto_vars),
            ) && pt == pf
            {
                return Ok(Some(pt));
            }
        }
        _ => {}
    }
    Ok(None)
}

fn validate_pmatch_check(ctx: &ProtoResolveCtx<'_>, args: &[IoArg]) -> Result<(), String> {
    use std::collections::HashSet;
    let (Some(IoArg::Str(proto_name)), Some(IoArg::Lit(has_wild))) = (args.first(), args.get(1))
    else {
        return Err(format!("in io `{}`: malformed `pmatch` check", ctx.io_name));
    };
    let pdef = lookup_protocol(ctx, proto_name, "`pmatch`")?;
    let mut seen: HashSet<&str> = HashSet::new();
    for arm_arg in &args[2..] {
        let IoArg::Str(arm_raw) = arm_arg else {
            return Err(format!(
                "in io `{}`: invalid variant arm in `pmatch` on protocol `{}`",
                ctx.io_name, pdef.name
            ));
        };
        let vname = if let Some((p, v)) = arm_raw.split_once('.') {
            if p != pdef.name {
                return Err(format!(
                    "in io `{}`: `pmatch` on protocol `{}` cannot match variant `{arm_raw}` from protocol `{p}`",
                    ctx.io_name, pdef.name
                ));
            }
            v
        } else {
            arm_raw.as_str()
        };
        let vdef = lookup_protocol_variant(ctx, pdef, vname, "`pmatch`")?;
        if !seen.insert(vdef.name.as_str()) {
            return Err(format!(
                "in io `{}`: duplicate arm `{}` in `pmatch` on protocol `{}`",
                ctx.io_name, vdef.name, pdef.name
            ));
        }
    }
    if *has_wild == 0 {
        let missing: Vec<&str> = pdef
            .variants
            .iter()
            .filter(|v| !seen.contains(v.name.as_str()))
            .map(|v| v.name.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "in io `{}`: non-exhaustive `pmatch` on protocol `{}`: missing variant(s): {}",
                ctx.io_name,
                pdef.name,
                missing.join(", ")
            ));
        }
    }
    Ok(())
}

fn resolve_proto_stmts(
    stmts: &mut Vec<IoStmt>,
    ctx: &ProtoResolveCtx<'_>,
    proto_vars: &mut std::collections::HashMap<String, String>,
    struct_vars: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    let mut kept = Vec::with_capacity(stmts.len());
    for mut stmt in std::mem::take(stmts) {
        match &mut stmt {
            IoStmt::Expr(IoExpr::ExtCall { name, args }) if name == "__pmatch_check" => {
                validate_pmatch_check(ctx, args)?;
                continue;
            }
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                if let IoExpr::ExtCall { name: ename, .. } = expr
                    && matches!(ename.as_str(), "__struct_alloc" | "__struct_cast")
                {
                    struct_vars.insert(name.clone());
                }
                let inferred = resolve_proto_expr(expr, ctx, proto_vars, struct_vars)?;
                if let Some(p) = inferred {
                    proto_vars.insert(name.clone(), p);
                } else {
                    proto_vars.remove(name);
                }
            }
            IoStmt::Expr(expr) => {
                let _ = resolve_proto_expr(expr, ctx, proto_vars, struct_vars)?;
            }
            IoStmt::Return { expr: Some(expr) } => {
                let _ = resolve_proto_expr(expr, ctx, proto_vars, struct_vars)?;
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                let mut b_protos = proto_vars.clone();
                let mut b_structs = struct_vars.clone();
                resolve_proto_stmts(body, ctx, &mut b_protos, &mut b_structs)?;
                let mut e_protos = proto_vars.clone();
                let mut e_structs = struct_vars.clone();
                resolve_proto_stmts(else_body, ctx, &mut e_protos, &mut e_structs)?;
                merge_branch_proto_vars(proto_vars, &b_protos, &e_protos);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                let mut b_protos = proto_vars.clone();
                let mut b_structs = struct_vars.clone();
                resolve_proto_stmts(body, ctx, &mut b_protos, &mut b_structs)?;
                proto_vars.retain(|k, v| b_protos.get(k) == Some(v));
            }
            _ => {}
        }
        kept.push(stmt);
    }
    *stmts = kept;
    Ok(())
}

