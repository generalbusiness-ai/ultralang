//! Pre-compiled, flat slot-indexed VM for `io` routines.
//!
//! Eliminates all per-instruction `HashMap` lookups, AST cloning, linear schema scans,
//! repeated `dlsym` lookups, and per-call heap allocations on hot `io` loops.

use crate::RtError;
use crate::ffi::FfiRegistry;
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{CString, c_void};
use ultra_check::CheckedModule;
use ultra_ir::{BinOp, FfiTy, IoArg, IoDef, IoExpr, IoStmt, UnOp};
use ultra_jit::{NativeEffectfulIoFn, NativeIoFn, NativeScalarFn, UltraJit};

#[derive(Debug, Clone, Copy)]
pub enum FastArg {
    Lit(i64),
    Slot(u16),
    /// Index into `CompiledIoProgram::cstrings`.
    CStr(u32),
}

#[derive(Debug, Clone)]
pub enum FastExpr {
    Val(FastArg),
    Bin {
        op: BinOp,
        a: FastArg,
        b: FastArg,
    },
    Un {
        op: UnOp,
        a: FastArg,
    },
    Sel {
        cond: FastArg,
        t: FastArg,
        f: FastArg,
    },
    /// Pre-resolved C ABI function call (lazily resolved on first call if library wasn't loaded).
    ExtCall {
        ext_idx: usize,
        ret_ty: FfiTy,
        args: Vec<FastArg>,
    },
    /// Direct Cranelift native function call (0..=6 scalar args) or fallback array fn name.
    FnCall {
        native: Option<NativeScalarFn>,
        func_name: String,
        args: Vec<FastArg>,
    },
    StepTx {
        tx_idx: usize,
        tx_name: String,
        args: Vec<FastArg>,
    },
    IoCall {
        io_idx: usize,
        io_name: String,
        args: Vec<FastArg>,
    },
    BufAlloc {
        size: usize,
    },
    BufGetU32 {
        buf: FastArg,
        offset: FastArg,
    },
    BufGetI64 {
        buf: FastArg,
        offset: FastArg,
    },
    BufGetU8 {
        buf: FastArg,
        offset: FastArg,
    },
    PtrReadU8 {
        ptr: FastArg,
        offset: FastArg,
    },
    PtrReadU16 {
        ptr: FastArg,
        offset: FastArg,
    },
    PtrReadI32 {
        ptr: FastArg,
        offset: FastArg,
    },
    PtrReadU32 {
        ptr: FastArg,
        offset: FastArg,
    },
    PtrReadI64 {
        ptr: FastArg,
        offset: FastArg,
    },
    AtomicLoadI64 {
        ptr: FastArg,
        offset: FastArg,
    },
    AtomicLoadU32 {
        ptr: FastArg,
        offset: FastArg,
    },
    AtomicCasI64 {
        ptr: FastArg,
        offset: FastArg,
        expected: FastArg,
        desired: FastArg,
    },
    AtomicFetchAddI64 {
        ptr: FastArg,
        offset: FastArg,
        delta: FastArg,
    },
    ThreadSpawn {
        io_idx: usize,
        arg: FastArg,
    },
    ThreadJoin {
        tid: FastArg,
    },
    CpuCount,
    RegGet {
        reg_idx: usize,
    },
    TblHas {
        tbl_idx: usize,
        id: FastArg,
    },
    TblGet {
        tbl_idx: usize,
        id: FastArg,
        col: usize,
    },
    TblCount {
        tbl_idx: usize,
    },
    RelCount {
        rel_idx: usize,
    },
    ArgCount,
    ArgLen {
        index: FastArg,
    },
    ArgPtr {
        index: FastArg,
    },
    ConstGet {
        const_idx: usize,
        idx: FastArg,
    },
    ConstLen {
        len: i64,
    },
    MemEq {
        a: FastArg,
        b: FastArg,
        len: FastArg,
    },
    MemFind {
        hay: FastArg,
        hlen: FastArg,
        needle: FastArg,
        nlen: FastArg,
    },
    FmtI64 {
        val: FastArg,
        dst: FastArg,
        cap: FastArg,
    },
    ParseI64 {
        ptr: FastArg,
        len: FastArg,
    },
    MemFindU8 {
        ptr: FastArg,
        len: FastArg,
        byte: FastArg,
    },
    MemCountU8 {
        ptr: FastArg,
        len: FastArg,
        byte: FastArg,
    },
    MemCountClass {
        ptr: FastArg,
        len: FastArg,
        const_idx: usize,
    },
    MemCountRuns {
        ptr: FastArg,
        len: FastArg,
        const_idx: usize,
        init_in: FastArg,
    },
    ArrAlloc {
        elem_size: u8,
        len: FastArg,
    },
    ArrGet {
        arr: FastArg,
        idx: FastArg,
        elem_size: u8,
    },
    ArrLen {
        arr: FastArg,
    },
    MemFindClass {
        ptr: FastArg,
        len: FastArg,
        const_idx: usize,
    },
    MemHash {
        ptr: FastArg,
        len: FastArg,
    },
    MemCrc32 {
        ptr: FastArg,
        len: FastArg,
        seed: FastArg,
    },
    MemSha256 {
        ptr: FastArg,
        len: FastArg,
    },
    MemCompress {
        ptr: FastArg,
        len: FastArg,
        mode: FastArg,
    },
    MemDecompress {
        ptr: FastArg,
        len: FastArg,
        mode: FastArg,
    },
    BytesNew {
        cap: FastArg,
    },
    BytesPtr {
        buf: FastArg,
    },
    BytesLen {
        buf: FastArg,
    },
    BytesGet {
        buf: FastArg,
        idx: FastArg,
    },
    MapNew,
    MapGetPtr {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
    },
    MapGetLen {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
    },
    MapGetI64 {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
        default: FastArg,
    },
    MapHas {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
    },
    MapDel {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
    },
    MapLen {
        map: FastArg,
    },
    MapKeyPtr {
        map: FastArg,
        idx: FastArg,
    },
    MapKeyLen {
        map: FastArg,
        idx: FastArg,
    },
    MapValPtr {
        map: FastArg,
        idx: FastArg,
    },
    MapValLen {
        map: FastArg,
        idx: FastArg,
    },
    MapValI64 {
        map: FastArg,
        idx: FastArg,
    },
    IoWrite {
        fd: FastArg,
        ptr: FastArg,
        len: FastArg,
    },
    IoRead {
        fd: FastArg,
        ptr: FastArg,
        cap: FastArg,
    },
    IoReadAll {
        fd: FastArg,
    },
    IoClose {
        fd: FastArg,
    },
    IoSetNonblock {
        fd: FastArg,
        flag: FastArg,
    },
    IoPoll {
        fds: FastArg,
        ready: FastArg,
        timeout_ms: FastArg,
    },
    TcpListen {
        port: FastArg,
    },
    TcpPort {
        fd: FastArg,
    },
    TcpAccept {
        fd: FastArg,
    },
    TcpConnect {
        host_ptr: FastArg,
        host_len: FastArg,
        port: FastArg,
    },
    FileRead {
        path_ptr: FastArg,
        path_len: FastArg,
    },
    DirList {
        path_ptr: FastArg,
        path_len: FastArg,
    },
    DirListTyped {
        path_ptr: FastArg,
        path_len: FastArg,
    },
    PathStat {
        path_ptr: FastArg,
        path_len: FastArg,
    },
    DirCreate {
        path_ptr: FastArg,
        path_len: FastArg,
    },
    PathRemove {
        path_ptr: FastArg,
        path_len: FastArg,
    },
    PathRename {
        old_ptr: FastArg,
        old_len: FastArg,
        new_ptr: FastArg,
        new_len: FastArg,
    },
    EnvGet {
        name_ptr: FastArg,
        name_len: FastArg,
    },
    ProcExec {
        cmd_ptr: FastArg,
        cmd_len: FastArg,
        out_buf: FastArg,
    },
    ReCompile {
        pat_ptr: FastArg,
        pat_len: FastArg,
        flags: FastArg,
    },
    ReMatch {
        re: FastArg,
        ptr: FastArg,
        len: FastArg,
    },
    ReFind {
        re: FastArg,
        ptr: FastArg,
        len: FastArg,
    },
    FileWrite {
        path_ptr: FastArg,
        path_len: FastArg,
        data_ptr: FastArg,
        data_len: FastArg,
    },
    FileAppend {
        path_ptr: FastArg,
        path_len: FastArg,
        data_ptr: FastArg,
        data_len: FastArg,
    },
    MapAddI64 {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
        delta: FastArg,
    },
    ClockNs,
    SleepUs {
        us: FastArg,
    },
    MemCmp {
        a: FastArg,
        alen: FastArg,
        b: FastArg,
        blen: FastArg,
    },
    MemCmpCi {
        a: FastArg,
        alen: FastArg,
        b: FastArg,
        blen: FastArg,
    },
    VecNew {
        cap: FastArg,
    },
    VecGet {
        vec: FastArg,
        idx: FastArg,
    },
    VecPop {
        vec: FastArg,
    },
    VecLen {
        vec: FastArg,
    },
    VecPtr {
        vec: FastArg,
    },
    HotswapPoll,
}

#[derive(Debug, Clone)]
pub enum FastStmt {
    Assign {
        slot: u16,
        expr: FastExpr,
    },
    Expr(FastExpr),
    BufSetI32 {
        buf: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    BufSetI64 {
        buf: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    BufSetU8 {
        buf: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    PtrWriteU8 {
        ptr: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    PtrWriteU16 {
        ptr: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    PtrWriteI32 {
        ptr: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    PtrWriteU32 {
        ptr: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    PtrWriteI64 {
        ptr: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    AtomicStoreI64 {
        ptr: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    AtomicStoreU32 {
        ptr: FastArg,
        offset: FastArg,
        val: FastArg,
    },
    AtomicFence,
    ArrSet {
        arr: FastArg,
        idx: FastArg,
        val: FastArg,
        elem_size: u8,
    },
    MemCopy {
        dst: FastArg,
        src: FastArg,
        len: FastArg,
    },
    MemSet {
        dst: FastArg,
        byte: FastArg,
        len: FastArg,
    },
    BytesPush {
        buf: FastArg,
        ptr: FastArg,
        len: FastArg,
    },
    BytesPushU8 {
        buf: FastArg,
        byte: FastArg,
    },
    BytesPushI64 {
        buf: FastArg,
        val: FastArg,
    },
    BytesClear {
        buf: FastArg,
    },
    BytesSet {
        buf: FastArg,
        idx: FastArg,
        byte: FastArg,
    },
    MapSet {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
        vptr: FastArg,
        vlen: FastArg,
    },
    MapSetI64 {
        map: FastArg,
        kptr: FastArg,
        klen: FastArg,
        val: FastArg,
    },
    MapClear {
        map: FastArg,
    },
    MapSort {
        map: FastArg,
        mode: FastArg,
    },
    VecPush {
        vec: FastArg,
        val: FastArg,
    },
    VecSet {
        vec: FastArg,
        idx: FastArg,
        val: FastArg,
    },
    VecClear {
        vec: FastArg,
    },
    VecTrunc {
        vec: FastArg,
        new_len: FastArg,
    },
    VecSort {
        vec: FastArg,
    },
    If {
        cond: FastArg,
        body: Vec<FastStmt>,
        else_body: Vec<FastStmt>,
    },
    While {
        cond: FastArg,
        body: Vec<FastStmt>,
    },
    ForRange {
        slot: u16,
        start: FastArg,
        end: FastArg,
        body: Vec<FastStmt>,
    },
    ForTbl {
        tbl_idx: usize,
        slot: u16,
        body: Vec<FastStmt>,
    },
    Break,
    Continue,
    Return {
        expr: Option<FastExpr>,
    },
    Exit {
        code: FastArg,
    },
}

#[derive(Debug, Clone)]
pub struct CompiledIoFn {
    pub name: String,
    pub param_count: usize,
    pub num_slots: usize,
    pub body: Vec<FastStmt>,
    /// Native Cranelift machine code for eligible pure-compute `io` routines.
    pub native: Option<NativeIoFn>,
    /// Native Cranelift machine code for effectful `io` routines (eager or tiered-up lazily).
    pub native_eff: Cell<Option<NativeEffectfulIoFn>>,
    /// Call counter for lazy tier-up in fast-boot standalone binaries.
    pub call_count: Cell<u32>,
    /// True when static escape analysis proved locally-allocated handles may escape into
    /// caller-owned memory; frame reclamation is deferred to the caller frame.
    pub allocs_escape: bool,
}

#[derive(Debug)]
pub struct CompiledIoProgram {
    pub epoch: u64,
    pub routines: Vec<CompiledIoFn>,
    pub name_to_idx: HashMap<String, usize>,
    pub cstrings: Vec<CString>,
    /// Pre-resolved C symbol pointers indexed by `checked.module.externs` index (0 = unresolved).
    pub ext_ptrs: Vec<*mut c_void>,
    /// Return FFI types indexed by `checked.module.externs` index.
    pub ext_ret_tys: Vec<FfiTy>,
    /// Name tables captured at this epoch so a running native frame survives live hot-swaps.
    pub reg_names: Vec<String>,
    pub tbl_names: Vec<String>,
    pub rel_names: Vec<String>,
    pub tx_names: Vec<String>,
    pub fn_names: Vec<String>,
}

// SAFETY: CompiledIoProgram is only used on the thread owning `LiveRuntime`.
impl CompiledIoProgram {
    pub fn compile(
        epoch: u64,
        checked: &CheckedModule,
        jit: &UltraJit,
        ffi: &mut FfiRegistry,
    ) -> Result<Self, RtError> {
        let mut name_to_idx = HashMap::with_capacity(checked.module.ios.len());
        for (i, io) in checked.module.ios.iter().enumerate() {
            name_to_idx.insert(io.name.clone(), i);
        }

        let mut ext_name_to_idx = HashMap::with_capacity(checked.module.externs.len());
        let mut ext_ptrs = Vec::with_capacity(checked.module.externs.len());
        let mut ext_ret_tys = Vec::with_capacity(checked.module.externs.len());
        for (i, ext) in checked.module.externs.iter().enumerate() {
            ext_name_to_idx.insert(ext.alias.clone(), i);
            // Resolve eagerly if library is present; keep null on failure so unused externs
            // don't break headless checks/tests without that shared library.
            let ptr = ffi.resolve(ext).unwrap_or(std::ptr::null_mut());
            ext_ptrs.push(ptr);
            ext_ret_tys.push(ext.ret);
        }
        for (name, ptr) in ultra_jit::io_jit::builtin_net_ext_entries() {
            if !ext_name_to_idx.contains_key(name) {
                let idx = ext_ptrs.len();
                ext_name_to_idx.insert(name.to_string(), idx);
                ext_ptrs.push(ptr);
                ext_ret_tys.push(FfiTy::I64);
            }
        }

        let mut tx_name_to_idx = HashMap::with_capacity(checked.txs.len());
        for (i, tx) in checked.txs.iter().enumerate() {
            tx_name_to_idx.insert(tx.def.name.clone(), i);
        }

        let mut cstrings: Vec<CString> = Vec::new();
        let mut routines = Vec::with_capacity(checked.module.ios.len());

        let escaping_ios = ultra_ir::io_allocs_may_escape(&checked.module);
        let mod_hash = checked.module.content_hash();
        for io_def in &checked.module.ios {
            let mut compiled = compile_io_def(
                io_def,
                checked,
                jit,
                &name_to_idx,
                &ext_name_to_idx,
                &tx_name_to_idx,
                &mut cstrings,
            )?;
            compiled.allocs_escape = escaping_ios.contains(&io_def.name);
            compiled.native = jit.get_native_io(mod_hash, &io_def.name);
            compiled
                .native_eff
                .set(jit.get_native_effectful_io(mod_hash, &io_def.name));
            routines.push(compiled);
        }

        let (reg_names, tbl_names, rel_names) = match &checked.module.state {
            Some(s) => (
                s.regs.iter().map(|r| r.name.clone()).collect(),
                s.tables.iter().map(|t| t.name.clone()).collect(),
                s.rels.iter().map(|r| r.name.clone()).collect(),
            ),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        let tx_names = checked.txs.iter().map(|t| t.def.name.clone()).collect();
        let fn_names = checked.fns.iter().map(|f| f.def.name.clone()).collect();

        Ok(Self {
            epoch,
            routines,
            name_to_idx,
            cstrings,
            ext_ptrs,
            ext_ret_tys,
            reg_names,
            tbl_names,
            rel_names,
            tx_names,
            fn_names,
        })
    }

    #[inline]
    pub fn lookup_idx(&self, name: &str) -> Option<usize> {
        self.name_to_idx.get(name).copied()
    }
}

struct SlotCompiler<'a> {
    checked: &'a CheckedModule,
    jit: &'a UltraJit,
    io_map: &'a HashMap<String, usize>,
    ext_map: &'a HashMap<String, usize>,
    tx_map: &'a HashMap<String, usize>,
    cstrings: &'a mut Vec<CString>,
    slots: HashMap<String, u16>,
    next_slot: u16,
}

impl<'a> SlotCompiler<'a> {
    fn intern_slot(&mut self, name: &str) -> u16 {
        if let Some(&s) = self.slots.get(name) {
            return s;
        }
        let s = self.next_slot;
        self.next_slot += 1;
        self.slots.insert(name.to_string(), s);
        s
    }

    fn resolve_arg(&mut self, arg: &IoArg) -> Result<FastArg, RtError> {
        match arg {
            IoArg::Lit(v) => Ok(FastArg::Lit(*v)),
            IoArg::Var(name) => {
                let s = self
                    .slots
                    .get(name)
                    .copied()
                    .ok_or_else(|| RtError::Io(format!("undefined io var `{name}`")))?;
                Ok(FastArg::Slot(s))
            }
            IoArg::Str(s) => {
                let cs = CString::new(s.as_str())
                    .map_err(|e| RtError::Io(format!("invalid cstr literal: {e}")))?;
                let idx = self.cstrings.len() as u32;
                self.cstrings.push(cs);
                Ok(FastArg::CStr(idx))
            }
        }
    }

    fn resolve_int_arg(&mut self, arg: &IoArg) -> Result<FastArg, RtError> {
        // String literals are interned into the module's CString table so they can be passed
        // freely to `io_call`, bound to local vars, or inspected with `ptr_read_u8`.
        self.resolve_arg(arg)
    }

    fn compile_stmts(&mut self, stmts: &[IoStmt]) -> Result<Vec<FastStmt>, RtError> {
        let mut out = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            match stmt {
                IoStmt::Break => out.push(FastStmt::Break),
                IoStmt::Continue => out.push(FastStmt::Continue),
                IoStmt::Return { expr } => {
                    let fe = match expr {
                        Some(e) => Some(self.compile_expr(e)?),
                        None => None,
                    };
                    out.push(FastStmt::Return { expr: fe });
                }
                IoStmt::Exit { code } => {
                    out.push(FastStmt::Exit {
                        code: self.resolve_int_arg(code)?,
                    });
                }
                IoStmt::Probe { .. } => {}
                IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                    let fe = self.compile_expr(expr)?;
                    let slot = self.intern_slot(name);
                    out.push(FastStmt::Assign { slot, expr: fe });
                }
                IoStmt::Expr(expr) => {
                    out.push(FastStmt::Expr(self.compile_expr(expr)?));
                }
                IoStmt::BufSetI32 { buf, offset, val } => {
                    out.push(FastStmt::BufSetI32 {
                        buf: self.resolve_int_arg(buf)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::BufSetI64 { buf, offset, val } => {
                    out.push(FastStmt::BufSetI64 {
                        buf: self.resolve_int_arg(buf)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::BufSetU8 { buf, offset, val } => {
                    out.push(FastStmt::BufSetU8 {
                        buf: self.resolve_int_arg(buf)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::PtrWriteU8 { ptr, offset, val } => {
                    out.push(FastStmt::PtrWriteU8 {
                        ptr: self.resolve_int_arg(ptr)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::PtrWriteU16 { ptr, offset, val } => {
                    out.push(FastStmt::PtrWriteU16 {
                        ptr: self.resolve_int_arg(ptr)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::PtrWriteI32 { ptr, offset, val } => {
                    out.push(FastStmt::PtrWriteI32 {
                        ptr: self.resolve_int_arg(ptr)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::PtrWriteU32 { ptr, offset, val } => {
                    out.push(FastStmt::PtrWriteU32 {
                        ptr: self.resolve_int_arg(ptr)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::PtrWriteI64 { ptr, offset, val } => {
                    out.push(FastStmt::PtrWriteI64 {
                        ptr: self.resolve_int_arg(ptr)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::AtomicStoreI64 { ptr, offset, val } => {
                    out.push(FastStmt::AtomicStoreI64 {
                        ptr: self.resolve_int_arg(ptr)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                    out.push(FastStmt::AtomicStoreU32 {
                        ptr: self.resolve_int_arg(ptr)?,
                        offset: self.resolve_int_arg(offset)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::AtomicFence => {
                    out.push(FastStmt::AtomicFence);
                }
                IoStmt::ArrSet {
                    arr,
                    idx,
                    val,
                    elem_size,
                } => {
                    out.push(FastStmt::ArrSet {
                        arr: self.resolve_int_arg(arr)?,
                        idx: self.resolve_int_arg(idx)?,
                        val: self.resolve_int_arg(val)?,
                        elem_size: *elem_size,
                    });
                }
                IoStmt::MemCopy { dst, src, len } => {
                    out.push(FastStmt::MemCopy {
                        dst: self.resolve_int_arg(dst)?,
                        src: self.resolve_int_arg(src)?,
                        len: self.resolve_int_arg(len)?,
                    });
                }
                IoStmt::MemSet { dst, byte, len } => {
                    out.push(FastStmt::MemSet {
                        dst: self.resolve_int_arg(dst)?,
                        byte: self.resolve_int_arg(byte)?,
                        len: self.resolve_int_arg(len)?,
                    });
                }
                IoStmt::BytesPush { buf, ptr, len } => {
                    out.push(FastStmt::BytesPush {
                        buf: self.resolve_int_arg(buf)?,
                        ptr: self.resolve_int_arg(ptr)?,
                        len: self.resolve_int_arg(len)?,
                    });
                }
                IoStmt::BytesPushU8 { buf, byte } => {
                    out.push(FastStmt::BytesPushU8 {
                        buf: self.resolve_int_arg(buf)?,
                        byte: self.resolve_int_arg(byte)?,
                    });
                }
                IoStmt::BytesPushI64 { buf, val } => {
                    out.push(FastStmt::BytesPushI64 {
                        buf: self.resolve_int_arg(buf)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::BytesClear { buf } => {
                    out.push(FastStmt::BytesClear {
                        buf: self.resolve_int_arg(buf)?,
                    });
                }
                IoStmt::BytesSet { buf, idx, byte } => {
                    out.push(FastStmt::BytesSet {
                        buf: self.resolve_int_arg(buf)?,
                        idx: self.resolve_int_arg(idx)?,
                        byte: self.resolve_int_arg(byte)?,
                    });
                }
                IoStmt::MapSet {
                    map,
                    kptr,
                    klen,
                    vptr,
                    vlen,
                } => {
                    out.push(FastStmt::MapSet {
                        map: self.resolve_int_arg(map)?,
                        kptr: self.resolve_int_arg(kptr)?,
                        klen: self.resolve_int_arg(klen)?,
                        vptr: self.resolve_int_arg(vptr)?,
                        vlen: self.resolve_int_arg(vlen)?,
                    });
                }
                IoStmt::MapSetI64 {
                    map,
                    kptr,
                    klen,
                    val,
                } => {
                    out.push(FastStmt::MapSetI64 {
                        map: self.resolve_int_arg(map)?,
                        kptr: self.resolve_int_arg(kptr)?,
                        klen: self.resolve_int_arg(klen)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::MapClear { map } => {
                    out.push(FastStmt::MapClear {
                        map: self.resolve_int_arg(map)?,
                    });
                }
                IoStmt::MapSort { map, mode } => {
                    out.push(FastStmt::MapSort {
                        map: self.resolve_int_arg(map)?,
                        mode: self.resolve_int_arg(mode)?,
                    });
                }
                IoStmt::VecPush { vec, val } => {
                    out.push(FastStmt::VecPush {
                        vec: self.resolve_int_arg(vec)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::VecSet { vec, idx, val } => {
                    out.push(FastStmt::VecSet {
                        vec: self.resolve_int_arg(vec)?,
                        idx: self.resolve_int_arg(idx)?,
                        val: self.resolve_int_arg(val)?,
                    });
                }
                IoStmt::VecClear { vec } => {
                    out.push(FastStmt::VecClear {
                        vec: self.resolve_int_arg(vec)?,
                    });
                }
                IoStmt::VecTrunc { vec, new_len } => {
                    out.push(FastStmt::VecTrunc {
                        vec: self.resolve_int_arg(vec)?,
                        new_len: self.resolve_int_arg(new_len)?,
                    });
                }
                IoStmt::VecSort { vec } => {
                    out.push(FastStmt::VecSort {
                        vec: self.resolve_int_arg(vec)?,
                    });
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    let c = self.resolve_int_arg(cond)?;
                    let b = self.compile_stmts(body)?;
                    let eb = self.compile_stmts(else_body)?;
                    out.push(FastStmt::If {
                        cond: c,
                        body: b,
                        else_body: eb,
                    });
                }
                IoStmt::While { cond, body } => {
                    let c = self.resolve_int_arg(cond)?;
                    let b = self.compile_stmts(body)?;
                    out.push(FastStmt::While { cond: c, body: b });
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    let s = self.resolve_int_arg(start)?;
                    let e = self.resolve_int_arg(end)?;
                    let slot = self.intern_slot(var);
                    let b = self.compile_stmts(body)?;
                    out.push(FastStmt::ForRange {
                        slot,
                        start: s,
                        end: e,
                        body: b,
                    });
                }
                IoStmt::ForTbl {
                    table,
                    id_var,
                    body,
                } => {
                    let schema = self
                        .checked
                        .module
                        .state
                        .as_ref()
                        .ok_or(RtError::NoState)?;
                    let tbl_idx = schema
                        .tables
                        .iter()
                        .position(|t| t.name == *table)
                        .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                    let slot = self.intern_slot(id_var);
                    let b = self.compile_stmts(body)?;
                    out.push(FastStmt::ForTbl {
                        tbl_idx,
                        slot,
                        body: b,
                    });
                }
            }
        }
        Ok(out)
    }

    fn compile_expr(&mut self, expr: &IoExpr) -> Result<FastExpr, RtError> {
        match expr {
            IoExpr::Val(a) => Ok(FastExpr::Val(self.resolve_int_arg(a)?)),
            IoExpr::Bin { op, a, b } => Ok(FastExpr::Bin {
                op: *op,
                a: self.resolve_int_arg(a)?,
                b: self.resolve_int_arg(b)?,
            }),
            IoExpr::Un { op, a } => Ok(FastExpr::Un {
                op: *op,
                a: self.resolve_int_arg(a)?,
            }),
            IoExpr::Sel { cond, t, f } => Ok(FastExpr::Sel {
                cond: self.resolve_int_arg(cond)?,
                t: self.resolve_int_arg(t)?,
                f: self.resolve_int_arg(f)?,
            }),
            IoExpr::ExtCall { name, args } => {
                if let Some(&ext_idx) = self.ext_map.get(name) {
                    let ret_ty = self
                        .checked
                        .module
                        .externs
                        .get(ext_idx)
                        .map_or(FfiTy::I64, |e| e.ret);
                    let mut fargs = Vec::with_capacity(args.len());
                    for a in args {
                        fargs.push(self.resolve_arg(a)?);
                    }
                    Ok(FastExpr::ExtCall {
                        ext_idx,
                        ret_ty,
                        args: fargs,
                    })
                } else if (name == "tcp_close" || name == "net_poll_close") && args.len() == 1 {
                    Ok(FastExpr::IoClose {
                        fd: self.resolve_int_arg(&args[0])?,
                    })
                } else if name == "net_set_nonblock" && args.len() == 1 {
                    Ok(FastExpr::IoSetNonblock {
                        fd: self.resolve_int_arg(&args[0])?,
                        flag: FastArg::Lit(1),
                    })
                } else {
                    Err(RtError::Io(format!("unknown extern `{name}`")))
                }
            }
            IoExpr::FnCall { func, args } => {
                let f = self
                    .checked
                    .get_fn(func)
                    .ok_or_else(|| RtError::Io(format!("unknown fn `{func}`")))?;
                let native = self.jit.get_native_scalar(f.content_hash);
                let mut fargs = Vec::with_capacity(args.len());
                for a in args {
                    fargs.push(self.resolve_int_arg(a)?);
                }
                Ok(FastExpr::FnCall {
                    native,
                    func_name: func.clone(),
                    args: fargs,
                })
            }
            IoExpr::StepTx { tx, args } => {
                let &tx_idx = self
                    .tx_map
                    .get(tx)
                    .ok_or_else(|| RtError::UnknownTx(tx.clone()))?;
                let mut fargs = Vec::with_capacity(args.len());
                for a in args {
                    fargs.push(self.resolve_int_arg(a)?);
                }
                Ok(FastExpr::StepTx {
                    tx_idx,
                    tx_name: tx.clone(),
                    args: fargs,
                })
            }
            IoExpr::IoCall { func, args } => {
                let &io_idx = self
                    .io_map
                    .get(func)
                    .ok_or_else(|| RtError::UnknownIo(func.clone()))?;
                let mut fargs = Vec::with_capacity(args.len());
                for a in args {
                    fargs.push(self.resolve_int_arg(a)?);
                }
                Ok(FastExpr::IoCall {
                    io_idx,
                    io_name: func.clone(),
                    args: fargs,
                })
            }
            IoExpr::BufAlloc { size } => Ok(FastExpr::BufAlloc { size: *size }),
            IoExpr::BufGetU32 { buf, offset } => Ok(FastExpr::BufGetU32 {
                buf: self.resolve_int_arg(buf)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::BufGetI64 { buf, offset } => Ok(FastExpr::BufGetI64 {
                buf: self.resolve_int_arg(buf)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::BufGetU8 { buf, offset } => Ok(FastExpr::BufGetU8 {
                buf: self.resolve_int_arg(buf)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::PtrReadU8 { ptr, offset } => Ok(FastExpr::PtrReadU8 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::PtrReadU16 { ptr, offset } => Ok(FastExpr::PtrReadU16 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::PtrReadI32 { ptr, offset } => Ok(FastExpr::PtrReadI32 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::PtrReadU32 { ptr, offset } => Ok(FastExpr::PtrReadU32 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::PtrReadI64 { ptr, offset } => Ok(FastExpr::PtrReadI64 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::AtomicLoadI64 { ptr, offset } => Ok(FastExpr::AtomicLoadI64 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::AtomicLoadU32 { ptr, offset } => Ok(FastExpr::AtomicLoadU32 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
            }),
            IoExpr::AtomicCasI64 {
                ptr,
                offset,
                expected,
                desired,
            } => Ok(FastExpr::AtomicCasI64 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
                expected: self.resolve_int_arg(expected)?,
                desired: self.resolve_int_arg(desired)?,
            }),
            IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => Ok(FastExpr::AtomicFetchAddI64 {
                ptr: self.resolve_int_arg(ptr)?,
                offset: self.resolve_int_arg(offset)?,
                delta: self.resolve_int_arg(delta)?,
            }),
            IoExpr::ThreadSpawn { func, arg } => {
                let &io_idx = self
                    .io_map
                    .get(func)
                    .ok_or_else(|| RtError::UnknownIo(func.clone()))?;
                Ok(FastExpr::ThreadSpawn {
                    io_idx,
                    arg: self.resolve_int_arg(arg)?,
                })
            }
            IoExpr::ThreadJoin { tid } => Ok(FastExpr::ThreadJoin {
                tid: self.resolve_int_arg(tid)?,
            }),
            IoExpr::CpuCount => Ok(FastExpr::CpuCount),
            IoExpr::RegGet { reg } => {
                let schema = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .ok_or(RtError::NoState)?;
                let reg_idx = schema
                    .regs
                    .iter()
                    .position(|r| r.name == *reg)
                    .ok_or_else(|| RtError::Io(format!("unknown reg `{reg}`")))?;
                Ok(FastExpr::RegGet { reg_idx })
            }
            IoExpr::TblHas { table, id } => {
                let schema = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .ok_or(RtError::NoState)?;
                let tbl_idx = schema
                    .tables
                    .iter()
                    .position(|t| t.name == *table)
                    .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                Ok(FastExpr::TblHas {
                    tbl_idx,
                    id: self.resolve_int_arg(id)?,
                })
            }
            IoExpr::TblGet { table, id, col, .. } => {
                let schema = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .ok_or(RtError::NoState)?;
                let tbl_idx = schema
                    .tables
                    .iter()
                    .position(|t| t.name == *table)
                    .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                Ok(FastExpr::TblGet {
                    tbl_idx,
                    id: self.resolve_int_arg(id)?,
                    col: *col,
                })
            }
            IoExpr::TblCount { table } => {
                let schema = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .ok_or(RtError::NoState)?;
                let tbl_idx = schema
                    .tables
                    .iter()
                    .position(|t| t.name == *table)
                    .ok_or_else(|| RtError::Io(format!("unknown table `{table}`")))?;
                Ok(FastExpr::TblCount { tbl_idx })
            }
            IoExpr::RelCount { rel } => {
                let schema = self
                    .checked
                    .module
                    .state
                    .as_ref()
                    .ok_or(RtError::NoState)?;
                let rel_idx = schema
                    .rels
                    .iter()
                    .position(|r| r.name == *rel)
                    .ok_or_else(|| RtError::Io(format!("unknown rel `{rel}`")))?;
                Ok(FastExpr::RelCount { rel_idx })
            }
            IoExpr::ArgCount => Ok(FastExpr::ArgCount),
            IoExpr::ArgLen { index } => Ok(FastExpr::ArgLen {
                index: self.resolve_int_arg(index)?,
            }),
            IoExpr::ArgPtr { index } => Ok(FastExpr::ArgPtr {
                index: self.resolve_int_arg(index)?,
            }),
            IoExpr::ConstGet { name, idx } => {
                let const_idx = self
                    .checked
                    .module
                    .consts
                    .iter()
                    .position(|c| c.name == *name)
                    .ok_or_else(|| RtError::Io(format!("unknown const `{name}`")))?;
                Ok(FastExpr::ConstGet {
                    const_idx,
                    idx: self.resolve_int_arg(idx)?,
                })
            }
            IoExpr::ConstLen { name } => {
                let c = self
                    .checked
                    .module
                    .consts
                    .iter()
                    .find(|c| c.name == *name)
                    .ok_or_else(|| RtError::Io(format!("unknown const `{name}`")))?;
                Ok(FastExpr::ConstLen {
                    len: c.values.len() as i64,
                })
            }
            IoExpr::MemEq { a, b, len } => Ok(FastExpr::MemEq {
                a: self.resolve_int_arg(a)?,
                b: self.resolve_int_arg(b)?,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::MemFind {
                hay,
                hlen,
                needle,
                nlen,
            } => Ok(FastExpr::MemFind {
                hay: self.resolve_int_arg(hay)?,
                hlen: self.resolve_int_arg(hlen)?,
                needle: self.resolve_int_arg(needle)?,
                nlen: self.resolve_int_arg(nlen)?,
            }),
            IoExpr::FmtI64 { val, dst, cap } => Ok(FastExpr::FmtI64 {
                val: self.resolve_int_arg(val)?,
                dst: self.resolve_int_arg(dst)?,
                cap: self.resolve_int_arg(cap)?,
            }),
            IoExpr::ParseI64 { ptr, len } => Ok(FastExpr::ParseI64 {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::MemFindU8 { ptr, len, byte } => Ok(FastExpr::MemFindU8 {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
                byte: self.resolve_int_arg(byte)?,
            }),
            IoExpr::MemCountU8 { ptr, len, byte } => Ok(FastExpr::MemCountU8 {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
                byte: self.resolve_int_arg(byte)?,
            }),
            IoExpr::MemCountClass { ptr, len, lut } => {
                let const_idx = self
                    .checked
                    .module
                    .consts
                    .iter()
                    .position(|c| c.name == *lut)
                    .ok_or_else(|| RtError::Io(format!("unknown const `{lut}`")))?;
                Ok(FastExpr::MemCountClass {
                    ptr: self.resolve_int_arg(ptr)?,
                    len: self.resolve_int_arg(len)?,
                    const_idx,
                })
            }
            IoExpr::MemCountRuns {
                ptr,
                len,
                lut,
                init_in,
            } => {
                let const_idx = self
                    .checked
                    .module
                    .consts
                    .iter()
                    .position(|c| c.name == *lut)
                    .ok_or_else(|| RtError::Io(format!("unknown const `{lut}`")))?;
                Ok(FastExpr::MemCountRuns {
                    ptr: self.resolve_int_arg(ptr)?,
                    len: self.resolve_int_arg(len)?,
                    const_idx,
                    init_in: self.resolve_int_arg(init_in)?,
                })
            }
            IoExpr::ArrAlloc { elem_size, len } => Ok(FastExpr::ArrAlloc {
                elem_size: *elem_size,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::ArrGet {
                arr,
                idx,
                elem_size,
            } => Ok(FastExpr::ArrGet {
                arr: self.resolve_int_arg(arr)?,
                idx: self.resolve_int_arg(idx)?,
                elem_size: *elem_size,
            }),
            IoExpr::ArrLen { arr } => Ok(FastExpr::ArrLen {
                arr: self.resolve_int_arg(arr)?,
            }),
            IoExpr::MemFindClass { ptr, len, lut } => {
                let const_idx = self
                    .checked
                    .module
                    .consts
                    .iter()
                    .position(|c| c.name == *lut)
                    .ok_or_else(|| RtError::Io(format!("unknown const `{lut}`")))?;
                Ok(FastExpr::MemFindClass {
                    ptr: self.resolve_int_arg(ptr)?,
                    len: self.resolve_int_arg(len)?,
                    const_idx,
                })
            }
            IoExpr::MemHash { ptr, len } => Ok(FastExpr::MemHash {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::MemCrc32 { ptr, len, seed } => Ok(FastExpr::MemCrc32 {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
                seed: self.resolve_int_arg(seed)?,
            }),
            IoExpr::MemSha256 { ptr, len } => Ok(FastExpr::MemSha256 {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::MemCompress { ptr, len, mode } => Ok(FastExpr::MemCompress {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
                mode: self.resolve_int_arg(mode)?,
            }),
            IoExpr::MemDecompress { ptr, len, mode } => Ok(FastExpr::MemDecompress {
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
                mode: self.resolve_int_arg(mode)?,
            }),
            IoExpr::BytesNew { cap } => Ok(FastExpr::BytesNew {
                cap: self.resolve_int_arg(cap)?,
            }),
            IoExpr::BytesPtr { buf } => Ok(FastExpr::BytesPtr {
                buf: self.resolve_int_arg(buf)?,
            }),
            IoExpr::BytesLen { buf } => Ok(FastExpr::BytesLen {
                buf: self.resolve_int_arg(buf)?,
            }),
            IoExpr::BytesGet { buf, idx } => Ok(FastExpr::BytesGet {
                buf: self.resolve_int_arg(buf)?,
                idx: self.resolve_int_arg(idx)?,
            }),
            IoExpr::MapNew => Ok(FastExpr::MapNew),
            IoExpr::MapGetPtr { map, kptr, klen } => Ok(FastExpr::MapGetPtr {
                map: self.resolve_int_arg(map)?,
                kptr: self.resolve_int_arg(kptr)?,
                klen: self.resolve_int_arg(klen)?,
            }),
            IoExpr::MapGetLen { map, kptr, klen } => Ok(FastExpr::MapGetLen {
                map: self.resolve_int_arg(map)?,
                kptr: self.resolve_int_arg(kptr)?,
                klen: self.resolve_int_arg(klen)?,
            }),
            IoExpr::MapGetI64 {
                map,
                kptr,
                klen,
                default,
            } => Ok(FastExpr::MapGetI64 {
                map: self.resolve_int_arg(map)?,
                kptr: self.resolve_int_arg(kptr)?,
                klen: self.resolve_int_arg(klen)?,
                default: self.resolve_int_arg(default)?,
            }),
            IoExpr::MapHas { map, kptr, klen } => Ok(FastExpr::MapHas {
                map: self.resolve_int_arg(map)?,
                kptr: self.resolve_int_arg(kptr)?,
                klen: self.resolve_int_arg(klen)?,
            }),
            IoExpr::MapDel { map, kptr, klen } => Ok(FastExpr::MapDel {
                map: self.resolve_int_arg(map)?,
                kptr: self.resolve_int_arg(kptr)?,
                klen: self.resolve_int_arg(klen)?,
            }),
            IoExpr::MapLen { map } => Ok(FastExpr::MapLen {
                map: self.resolve_int_arg(map)?,
            }),
            IoExpr::MapKeyPtr { map, idx } => Ok(FastExpr::MapKeyPtr {
                map: self.resolve_int_arg(map)?,
                idx: self.resolve_int_arg(idx)?,
            }),
            IoExpr::MapKeyLen { map, idx } => Ok(FastExpr::MapKeyLen {
                map: self.resolve_int_arg(map)?,
                idx: self.resolve_int_arg(idx)?,
            }),
            IoExpr::MapValPtr { map, idx } => Ok(FastExpr::MapValPtr {
                map: self.resolve_int_arg(map)?,
                idx: self.resolve_int_arg(idx)?,
            }),
            IoExpr::MapValLen { map, idx } => Ok(FastExpr::MapValLen {
                map: self.resolve_int_arg(map)?,
                idx: self.resolve_int_arg(idx)?,
            }),
            IoExpr::MapValI64 { map, idx } => Ok(FastExpr::MapValI64 {
                map: self.resolve_int_arg(map)?,
                idx: self.resolve_int_arg(idx)?,
            }),
            IoExpr::IoWrite { fd, ptr, len } => Ok(FastExpr::IoWrite {
                fd: self.resolve_int_arg(fd)?,
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::IoRead { fd, ptr, cap } => Ok(FastExpr::IoRead {
                fd: self.resolve_int_arg(fd)?,
                ptr: self.resolve_int_arg(ptr)?,
                cap: self.resolve_int_arg(cap)?,
            }),
            IoExpr::IoReadAll { fd } => Ok(FastExpr::IoReadAll {
                fd: self.resolve_int_arg(fd)?,
            }),
            IoExpr::IoClose { fd } => Ok(FastExpr::IoClose {
                fd: self.resolve_int_arg(fd)?,
            }),
            IoExpr::IoSetNonblock { fd, flag } => Ok(FastExpr::IoSetNonblock {
                fd: self.resolve_int_arg(fd)?,
                flag: self.resolve_int_arg(flag)?,
            }),
            IoExpr::IoPoll {
                fds,
                ready,
                timeout_ms,
            } => Ok(FastExpr::IoPoll {
                fds: self.resolve_int_arg(fds)?,
                ready: self.resolve_int_arg(ready)?,
                timeout_ms: self.resolve_int_arg(timeout_ms)?,
            }),
            IoExpr::TcpListen { port } => Ok(FastExpr::TcpListen {
                port: self.resolve_int_arg(port)?,
            }),
            IoExpr::TcpPort { fd } => Ok(FastExpr::TcpPort {
                fd: self.resolve_int_arg(fd)?,
            }),
            IoExpr::TcpAccept { fd } => Ok(FastExpr::TcpAccept {
                fd: self.resolve_int_arg(fd)?,
            }),
            IoExpr::TcpConnect {
                host_ptr,
                host_len,
                port,
            } => Ok(FastExpr::TcpConnect {
                host_ptr: self.resolve_int_arg(host_ptr)?,
                host_len: self.resolve_int_arg(host_len)?,
                port: self.resolve_int_arg(port)?,
            }),
            IoExpr::FileRead { path_ptr, path_len } => Ok(FastExpr::FileRead {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
            }),
            IoExpr::DirList { path_ptr, path_len } => Ok(FastExpr::DirList {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
            }),
            IoExpr::DirListTyped { path_ptr, path_len } => Ok(FastExpr::DirListTyped {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
            }),
            IoExpr::PathStat { path_ptr, path_len } => Ok(FastExpr::PathStat {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
            }),
            IoExpr::DirCreate { path_ptr, path_len } => Ok(FastExpr::DirCreate {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
            }),
            IoExpr::PathRemove { path_ptr, path_len } => Ok(FastExpr::PathRemove {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
            }),
            IoExpr::PathRename {
                old_ptr,
                old_len,
                new_ptr,
                new_len,
            } => Ok(FastExpr::PathRename {
                old_ptr: self.resolve_int_arg(old_ptr)?,
                old_len: self.resolve_int_arg(old_len)?,
                new_ptr: self.resolve_int_arg(new_ptr)?,
                new_len: self.resolve_int_arg(new_len)?,
            }),
            IoExpr::EnvGet { name_ptr, name_len } => Ok(FastExpr::EnvGet {
                name_ptr: self.resolve_int_arg(name_ptr)?,
                name_len: self.resolve_int_arg(name_len)?,
            }),
            IoExpr::ProcExec {
                cmd_ptr,
                cmd_len,
                out_buf,
            } => Ok(FastExpr::ProcExec {
                cmd_ptr: self.resolve_int_arg(cmd_ptr)?,
                cmd_len: self.resolve_int_arg(cmd_len)?,
                out_buf: self.resolve_int_arg(out_buf)?,
            }),
            IoExpr::ReCompile { pat_ptr, pat_len, flags } => Ok(FastExpr::ReCompile {
                pat_ptr: self.resolve_int_arg(pat_ptr)?,
                pat_len: self.resolve_int_arg(pat_len)?,
                flags: self.resolve_int_arg(flags)?,
            }),
            IoExpr::ReMatch { re, ptr, len } => Ok(FastExpr::ReMatch {
                re: self.resolve_int_arg(re)?,
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::ReFind { re, ptr, len } => Ok(FastExpr::ReFind {
                re: self.resolve_int_arg(re)?,
                ptr: self.resolve_int_arg(ptr)?,
                len: self.resolve_int_arg(len)?,
            }),
            IoExpr::FileWrite {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => Ok(FastExpr::FileWrite {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
                data_ptr: self.resolve_int_arg(data_ptr)?,
                data_len: self.resolve_int_arg(data_len)?,
            }),
            IoExpr::FileAppend {
                path_ptr,
                path_len,
                data_ptr,
                data_len,
            } => Ok(FastExpr::FileAppend {
                path_ptr: self.resolve_int_arg(path_ptr)?,
                path_len: self.resolve_int_arg(path_len)?,
                data_ptr: self.resolve_int_arg(data_ptr)?,
                data_len: self.resolve_int_arg(data_len)?,
            }),
            IoExpr::MapAddI64 {
                map,
                kptr,
                klen,
                delta,
            } => Ok(FastExpr::MapAddI64 {
                map: self.resolve_int_arg(map)?,
                kptr: self.resolve_int_arg(kptr)?,
                klen: self.resolve_int_arg(klen)?,
                delta: self.resolve_int_arg(delta)?,
            }),
            IoExpr::ClockNs => Ok(FastExpr::ClockNs),
            IoExpr::SleepUs { us } => Ok(FastExpr::SleepUs {
                us: self.resolve_int_arg(us)?,
            }),
            IoExpr::MemCmp { a, alen, b, blen } => Ok(FastExpr::MemCmp {
                a: self.resolve_int_arg(a)?,
                alen: self.resolve_int_arg(alen)?,
                b: self.resolve_int_arg(b)?,
                blen: self.resolve_int_arg(blen)?,
            }),
            IoExpr::MemCmpCi { a, alen, b, blen } => Ok(FastExpr::MemCmpCi {
                a: self.resolve_int_arg(a)?,
                alen: self.resolve_int_arg(alen)?,
                b: self.resolve_int_arg(b)?,
                blen: self.resolve_int_arg(blen)?,
            }),
            IoExpr::VecNew { cap } => Ok(FastExpr::VecNew {
                cap: self.resolve_int_arg(cap)?,
            }),
            IoExpr::VecGet { vec, idx } => Ok(FastExpr::VecGet {
                vec: self.resolve_int_arg(vec)?,
                idx: self.resolve_int_arg(idx)?,
            }),
            IoExpr::VecPop { vec } => Ok(FastExpr::VecPop {
                vec: self.resolve_int_arg(vec)?,
            }),
            IoExpr::VecLen { vec } => Ok(FastExpr::VecLen {
                vec: self.resolve_int_arg(vec)?,
            }),
            IoExpr::VecPtr { vec } => Ok(FastExpr::VecPtr {
                vec: self.resolve_int_arg(vec)?,
            }),
            IoExpr::HotswapPoll => Ok(FastExpr::HotswapPoll),
        }
    }
}

fn compile_io_def(
    io_def: &IoDef,
    checked: &CheckedModule,
    jit: &UltraJit,
    io_map: &HashMap<String, usize>,
    ext_map: &HashMap<String, usize>,
    tx_map: &HashMap<String, usize>,
    cstrings: &mut Vec<CString>,
) -> Result<CompiledIoFn, RtError> {
    let mut compiler = SlotCompiler {
        checked,
        jit,
        io_map,
        ext_map,
        tx_map,
        cstrings,
        slots: HashMap::with_capacity(io_def.params.len() + 16),
        next_slot: 0,
    };
    for p in &io_def.params {
        compiler.intern_slot(p);
    }
    let body = compiler.compile_stmts(&io_def.body)?;
    Ok(CompiledIoFn {
        name: io_def.name.clone(),
        param_count: io_def.params.len(),
        num_slots: compiler.next_slot as usize,
        body,
        native: None,
        native_eff: Cell::new(None),
        call_count: Cell::new(0),
        allocs_escape: false,
    })
}

/// O(1) MRU-cached buffer pool with automatic frame-scoped temporary buffer reclamation.
#[derive(Default)]
pub struct BufPool {
    buffers: Vec<Box<[u8]>>,
    ptr_to_idx: HashMap<usize, usize>,
    last_ptr: usize,
    last_idx: usize,
}

impl BufPool {
    #[inline]
    pub fn len(&self) -> usize {
        self.buffers.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.buffers.is_empty()
    }

    #[inline]
    pub fn alloc(&mut self, size: usize) -> i64 {
        let buf = vec![0u8; size].into_boxed_slice();
        let ptr = buf.as_ptr() as usize;
        let idx = self.buffers.len();
        self.buffers.push(buf);
        self.ptr_to_idx.insert(ptr, idx);
        self.last_ptr = ptr;
        self.last_idx = idx;
        ptr as i64
    }

    /// Allocates a zero-initialized bounds-checked typed array with a 16-byte `(len, elem_size)`
    /// header right before the returned data pointer (`raw + 16`).
    #[inline]
    pub fn alloc_array(&mut self, elem_size: usize, len: i64) -> i64 {
        let count = len.max(0) as usize;
        let esz = elem_size.max(1);
        let data_bytes = count.saturating_mul(esz);
        let mut buf = vec![0u8; 16 + data_bytes.max(1)].into_boxed_slice();
        buf[0..8].copy_from_slice(&(count as i64).to_le_bytes());
        buf[8..16].copy_from_slice(&(esz as i64).to_le_bytes());
        let data_ptr = buf.as_ptr() as usize + 16;
        let idx = self.buffers.len();
        self.buffers.push(buf);
        self.ptr_to_idx.insert(data_ptr, idx);
        data_ptr as i64
    }

    #[inline]
    fn find_idx(&mut self, ptr: usize) -> Option<usize> {
        if ptr == self.last_ptr && self.last_idx < self.buffers.len() {
            return Some(self.last_idx);
        }
        let idx = *self.ptr_to_idx.get(&ptr)?;
        self.last_ptr = ptr;
        self.last_idx = idx;
        Some(idx)
    }

    #[inline]
    pub fn set_i32(&mut self, ptr: usize, offset: usize, val: i32) -> Result<(), RtError> {
        let idx = self
            .find_idx(ptr)
            .ok_or_else(|| RtError::Io("buf_set_i32: unknown buffer handle".into()))?;
        let buf = &mut self.buffers[idx];
        if offset + 4 > buf.len() {
            return Err(RtError::Io(format!(
                "buf_set_i32 offset {offset} out of bounds for len {}",
                buf.len()
            )));
        }
        buf[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    #[inline]
    pub fn set_i64(&mut self, ptr: usize, offset: usize, val: i64) -> Result<(), RtError> {
        let idx = self
            .find_idx(ptr)
            .ok_or_else(|| RtError::Io("buf_set_i64: unknown buffer handle".into()))?;
        let buf = &mut self.buffers[idx];
        if offset + 8 > buf.len() {
            return Err(RtError::Io(format!(
                "buf_set_i64 offset {offset} out of bounds for len {}",
                buf.len()
            )));
        }
        buf[offset..offset + 8].copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    #[inline]
    pub fn get_i64(&mut self, ptr: usize, offset: usize) -> Result<i64, RtError> {
        let idx = self
            .find_idx(ptr)
            .ok_or_else(|| RtError::Io("buf_get_i64: unknown buffer handle".into()))?;
        let buf = &self.buffers[idx];
        if offset + 8 > buf.len() {
            return Err(RtError::Io("buf_get_i64 out of bounds".into()));
        }
        Ok(i64::from_le_bytes([
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
            buf[offset + 4],
            buf[offset + 5],
            buf[offset + 6],
            buf[offset + 7],
        ]))
    }

    #[inline]
    pub fn set_u8(&mut self, ptr: usize, offset: usize, val: u8) -> Result<(), RtError> {
        let idx = self
            .find_idx(ptr)
            .ok_or_else(|| RtError::Io("buf_set_u8: unknown buffer handle".into()))?;
        let buf = &mut self.buffers[idx];
        if offset >= buf.len() {
            return Err(RtError::Io(format!(
                "buf_set_u8 offset {offset} out of bounds for len {}",
                buf.len()
            )));
        }
        buf[offset] = val;
        Ok(())
    }

    #[inline]
    pub fn get_u8(&mut self, ptr: usize, offset: usize) -> Result<i64, RtError> {
        let idx = self
            .find_idx(ptr)
            .ok_or_else(|| RtError::Io("buf_get_u8: unknown buffer handle".into()))?;
        let buf = &self.buffers[idx];
        if offset >= buf.len() {
            return Err(RtError::Io(format!(
                "buf_get_u8 offset {offset} out of bounds for len {}",
                buf.len()
            )));
        }
        Ok(i64::from(buf[offset]))
    }

    #[inline]
    pub fn get_u32(&mut self, ptr: usize, offset: usize) -> Result<i64, RtError> {
        let idx = self
            .find_idx(ptr)
            .ok_or_else(|| RtError::Io("buf_get_u32: unknown buffer handle".into()))?;
        let buf = &self.buffers[idx];
        if offset + 4 > buf.len() {
            return Err(RtError::Io("buf_get_u32 out of bounds".into()));
        }
        Ok(u32::from_le_bytes([
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ]) as i64)
    }

    /// Reclaims buffers allocated in a helper `io` call unless the routine returned one of them.
    #[inline]
    pub fn reclaim_since(&mut self, mark: usize, returned_val: i64) {
        if self.buffers.len() <= mark {
            return;
        }
        let ret_ptr = returned_val as usize;
        for b in &self.buffers[mark..] {
            let p = b.as_ptr() as usize;
            if p == ret_ptr || p + 16 == ret_ptr {
                return;
            }
        }
        while self.buffers.len() > mark {
            if let Some(b) = self.buffers.pop() {
                let p = b.as_ptr() as usize;
                self.ptr_to_idx.remove(&p);
                self.ptr_to_idx.remove(&(p + 16));
                if self.last_ptr == p || self.last_ptr == p + 16 {
                    self.last_ptr = 0;
                    self.last_idx = usize::MAX;
                }
            }
        }
    }
}
