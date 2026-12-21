//! Lossless canonical `.ultra` source pretty-printer (`Module -> String`).
//!
//! Recovers valid, re-parseable `.ultra` source with the exact same BLAKE3 content hash
//! from any binary `ULTR` artifact, standalone built executable, or live running process.

use crate::{
    Arg, BinOp, CmpOp, CountTarget, ExtFnDef, FfiTy, FnDef, InvDef, InvKind, IoArg, IoDef, IoExpr,
    IoStmt, Module, Op, RegRhs, StateSchema, TxDef, TxOp, UnOp,
};
use std::fmt::Write;

/// Formats a `Module` IR into canonical, valid `.ultra` UTF-8 source text.
pub fn format_module(m: &Module) -> String {
    let mut out = String::new();

    // 1. Extern C FFI declarations grouped by shared library path.
    let mut current_lib: Option<&str> = None;
    for ext in &m.externs {
        if current_lib != Some(ext.lib.as_str()) {
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(out, "extern \"{}\"", escape_str(&ext.lib));
            current_lib = Some(ext.lib.as_str());
        }
        format_ext(&mut out, ext);
    }

    // 1.5. Top-level immutable `const` lookup tables & typed `struct` layouts.
    if !m.consts.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        for c in &m.consts {
            let vals: Vec<String> = c.values.iter().map(ToString::to_string).collect();
            let _ = writeln!(out, "const {} = [{}]", c.name, vals.join(", "));
        }
    }
    if !m.structs.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        for s in &m.structs {
            let fs: Vec<String> = s
                .fields
                .iter()
                .map(|f| match f.ty {
                    crate::FieldTy::I64 => f.name.clone(),
                    crate::FieldTy::I32 => format!("{}:i32", f.name),
                    crate::FieldTy::U8 => format!("{}:u8", f.name),
                })
                .collect();
            let _ = writeln!(out, "struct {} ({})", s.name, fs.join(", "));
        }
    }

    // 2. Bounded state schema.
    if let Some(s) = &m.state {
        if !out.is_empty() {
            out.push('\n');
        }
        format_state(&mut out, s);
    }

    // 3. Model-checked invariants.
    if !m.invs.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        for inv in &m.invs {
            format_inv(&mut out, inv);
        }
    }

    // 4. Pure functions (`fn`).
    for f in &m.fns {
        if !out.is_empty() {
            out.push('\n');
        }
        format_fn(&mut out, f);
    }

    // 5. Bounded atomic transitions (`tx`).
    for tx in &m.txs {
        if !out.is_empty() {
            out.push('\n');
        }
        format_tx(&mut out, tx);
    }

    // 6. Effectful routines (`io`).
    for io in &m.ios {
        if !out.is_empty() {
            out.push('\n');
        }
        format_io(&mut out, io);
    }

    // 7. Unit tests (`test`).
    for t in &m.tests {
        if !out.is_empty() {
            out.push('\n');
        }
        format_test(&mut out, t);
    }

    out
}

fn format_ext(out: &mut String, ext: &ExtFnDef) {
    let params: Vec<String> = ext
        .params
        .iter()
        .enumerate()
        .map(|(i, t)| format!("p{i}:{}", fmt_ffi_ty(*t)))
        .collect();
    if ext.alias == ext.symbol {
        let _ = writeln!(
            out,
            "ext {} ({}) -> {}",
            ext.alias,
            params.join(", "),
            fmt_ffi_ty(ext.ret)
        );
    } else {
        let _ = writeln!(
            out,
            "ext {} = {} ({}) -> {}",
            ext.alias,
            ext.symbol,
            params.join(", "),
            fmt_ffi_ty(ext.ret)
        );
    }
}

fn fmt_ffi_ty(t: FfiTy) -> &'static str {
    match t {
        FfiTy::I32 => "i32",
        FfiTy::U32 => "u32",
        FfiTy::U8 => "u8",
        FfiTy::I64 => "i64",
        FfiTy::Ptr => "ptr",
        FfiTy::CStr => "str",
        FfiTy::Void => "void",
    }
}

fn format_state(out: &mut String, s: &StateSchema) {
    let _ = writeln!(out, "state {}", s.name);
    for r in &s.regs {
        let _ = writeln!(out, "reg {} {} {}", r.name, r.range, r.init);
    }
    for t in &s.tables {
        if t.col_names.is_empty() {
            let _ = writeln!(out, "tbl {} cap {} cols {}", t.name, t.cap, t.cols);
        } else {
            let _ = writeln!(
                out,
                "tbl {} cap {} ({})",
                t.name,
                t.cap,
                t.col_names.join(", ")
            );
        }
    }
    for r in &s.rels {
        let _ = writeln!(out, "rel {} cap {} arity {}", r.name, r.cap, r.arity);
    }
    for q in &s.queues {
        let _ = writeln!(out, "queue {} cap {}", q.name, q.cap);
    }
}

fn format_inv(out: &mut String, inv: &InvDef) {
    let _ = write!(out, "inv {} ", inv.name);
    match &inv.kind {
        InvKind::NoDangling { rel, col, table } => {
            let _ = writeln!(out, "no_dangling {rel} {col} {table}");
        }
        InvKind::ColImpliesNoRel {
            table,
            col,
            col_name,
            eq_val,
            rel,
            rel_col,
        } => {
            if let Some(cname) = col_name {
                let _ = writeln!(
                    out,
                    "col_implies_no_rel {table} {cname} {eq_val} {rel} {rel_col}"
                );
            } else {
                let _ = writeln!(
                    out,
                    "col_implies_no_rel {table} {col} {eq_val} {rel} {rel_col}"
                );
            }
        }
        InvKind::CountEq { target, reg } => {
            let _ = writeln!(out, "count_eq {} {reg}", fmt_target(target));
        }
        InvKind::RegBound { reg, cmp, rhs } => {
            let rhs_s = match rhs {
                RegRhs::Lit(v) => v.to_string(),
                RegRhs::Reg(r) => r.clone(),
            };
            let _ = writeln!(out, "reg_bound {reg} {} {rhs_s}", fmt_cmp(*cmp));
        }
        InvKind::CountBound { target, cmp, bound } => {
            let _ = writeln!(
                out,
                "count_bound {} {} {bound}",
                fmt_target(target),
                fmt_cmp(*cmp)
            );
        }
        InvKind::Expr { ops } => {
            let expr = fmt_inv_expr_ops(ops);
            let _ = writeln!(out, "expr {expr}");
        }
    }
}

fn fmt_inv_expr_ops(ops: &[TxOp]) -> String {
    let mut rendered: Vec<String> = Vec::with_capacity(ops.len());
    let arg_str = |a: Arg, prev: &[String]| -> String {
        match a {
            Arg::Lit(v) => v.to_string(),
            Arg::Ref(r) => {
                let s = &prev[r.0 as usize];
                if s.contains(' ') {
                    format!("({s})")
                } else {
                    s.clone()
                }
            }
        }
    };
    for op in ops {
        let s = match op {
            TxOp::Id(a) => arg_str(*a, &rendered),
            TxOp::Bin { op, a, b } => format!(
                "{} {} {}",
                fmt_bin(*op),
                arg_str(*a, &rendered),
                arg_str(*b, &rendered)
            ),
            TxOp::Un { op, a } => format!("{} {}", fmt_un(*op), arg_str(*a, &rendered)),
            TxOp::Sel { cond, t, f } => format!(
                "sel {} {} {}",
                arg_str(*cond, &rendered),
                arg_str(*t, &rendered),
                arg_str(*f, &rendered)
            ),
            TxOp::RegGet { reg } => format!("reg_get {reg}"),
            TxOp::TblHas { table, id } => format!("tbl_has {table} {}", arg_str(*id, &rendered)),
            TxOp::TblGet { table, id, col, .. } => {
                format!("tbl_get {table} {} {col}", arg_str(*id, &rendered))
            }
            TxOp::TblCount { table } => format!("tbl_count {table}"),
            TxOp::RelHas { rel, vals } => {
                let vs: Vec<String> = vals.iter().map(|v| arg_str(*v, &rendered)).collect();
                format!("rel_has {rel} {}", vs.join(" "))
            }
            TxOp::RelCount { rel } => format!("rel_count {rel}"),
            TxOp::QLen { queue } => format!("q_len {queue}"),
            TxOp::QFull { queue } => format!("q_full {queue}"),
            TxOp::QPeek { queue } => format!("q_peek {queue}"),
            TxOp::CallFn { func, args } => {
                if args.is_empty() {
                    format!("call {func}")
                } else {
                    let vs: Vec<String> = args.iter().map(|v| arg_str(*v, &rendered)).collect();
                    format!("call {func} {}", vs.join(" "))
                }
            }
            TxOp::ConstGet { name, idx } => {
                format!("const_get {name} {}", arg_str(*idx, &rendered))
            }
            TxOp::ConstLen { name } => format!("const_len {name}"),
            _ => "0".to_string(),
        };
        rendered.push(s);
    }
    rendered.pop().unwrap_or_else(|| "0".to_string())
}

fn fmt_target(t: &CountTarget) -> String {
    match t {
        CountTarget::Table(s) => format!("tbl {s}"),
        CountTarget::Rel(s) => format!("rel {s}"),
        CountTarget::Queue(s) => format!("queue {s}"),
    }
}

fn fmt_cmp(c: CmpOp) -> &'static str {
    match c {
        CmpOp::Eq => "==",
        CmpOp::Ne => "!=",
        CmpOp::Lt => "<",
        CmpOp::Le => "<=",
        CmpOp::Gt => ">",
        CmpOp::Ge => ">=",
    }
}

fn fmt_bin(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Divz => "divz",
        BinOp::Rem => "rem",
        BinOp::Mod => "mod",
        BinOp::Min => "min",
        BinOp::Max => "max",
        BinOp::Eq => "eq",
        BinOp::Ne => "ne",
        BinOp::Lt => "lt",
        BinOp::Le => "le",
        BinOp::Gt => "gt",
        BinOp::Ge => "ge",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Xor => "xor",
        BinOp::Shl => "shl",
        BinOp::Shr => "shr",
        BinOp::Ushr => "ushr",
        BinOp::Ult => "ult",
        BinOp::Ule => "ule",
        BinOp::Ugt => "ugt",
        BinOp::Uge => "uge",
    }
}

fn fmt_un(op: UnOp) -> &'static str {
    match op {
        UnOp::Neg => "neg",
        UnOp::Abs => "abs",
        UnOp::Not => "not",
    }
}

fn format_fn(out: &mut String, f: &FnDef) {
    let params: Vec<String> = f.params.iter().map(|t| t.to_string()).collect();
    let _ = writeln!(out, "fn {} ({}) -> {}", f.name, params.join(", "), f.ret);
    for op in &f.ops {
        format_fn_op(out, op);
    }
}

fn format_fn_op(out: &mut String, op: &Op) {
    match op {
        Op::Id(a) => {
            let _ = writeln!(out, "id {a}");
        }
        Op::Bin { op, a, b } => {
            let _ = writeln!(out, "{} {a} {b}", fmt_bin(*op));
        }
        Op::Un { op, a } => {
            let _ = writeln!(out, "{} {a}", fmt_un(*op));
        }
        Op::Sel { cond, t, f } => {
            let _ = writeln!(out, "sel {cond} {t} {f}");
        }
        Op::Iota(a) => {
            let _ = writeln!(out, "iota {a}");
        }
        Op::Fill { len, val } => {
            let _ = writeln!(out, "fill {len} {val}");
        }
        Op::Len(a) => {
            let _ = writeln!(out, "len {a}");
        }
        Op::Rows(a) => {
            let _ = writeln!(out, "rows {a}");
        }
        Op::Cols(a) => {
            let _ = writeln!(out, "cols {a}");
        }
        Op::At { arr, idx, default } => {
            let _ = writeln!(out, "at {arr} {idx} {default}");
        }
        Op::At2 {
            arr,
            r,
            c,
            default,
        } => {
            let _ = writeln!(out, "at2 {arr} {r} {c} {default}");
        }
        Op::Slice { arr, start, len } => {
            let _ = writeln!(out, "slice {arr} {start} {len}");
        }
        Op::Shift1 { arr, delta, fill } => {
            let _ = writeln!(out, "shift1 {arr} {delta} {fill}");
        }
        Op::Shift2 { arr, dr, dc, fill } => {
            let _ = writeln!(out, "shift2 {arr} {dr} {dc} {fill}");
        }
        Op::WinSum1 { width, arr } => {
            let _ = writeln!(out, "win_sum1 {width} {arr}");
        }
        Op::WinSum2 { kh, kw, arr } => {
            let _ = writeln!(out, "win_sum2 {kh} {kw} {arr}");
        }
        Op::Rev(a) => {
            let _ = writeln!(out, "rev {a}");
        }
        Op::Sort(a) => {
            let _ = writeln!(out, "sort {a}");
        }
        Op::Keep { mask, arr } => {
            let _ = writeln!(out, "keep {mask} {arr}");
        }
        Op::Where(a) => {
            let _ = writeln!(out, "where {a}");
        }
        Op::Hist { arr, bins } => {
            let _ = writeln!(out, "hist {arr} {bins}");
        }
        Op::Sum(a) => {
            let _ = writeln!(out, "sum {a}");
        }
        Op::SumRows(a) => {
            let _ = writeln!(out, "sum_rows {a}");
        }
        Op::SumCols(a) => {
            let _ = writeln!(out, "sum_cols {a}");
        }
        Op::Prod(a) => {
            let _ = writeln!(out, "prod {a}");
        }
        Op::Amin(a) => {
            let _ = writeln!(out, "amin {a}");
        }
        Op::Amax(a) => {
            let _ = writeln!(out, "amax {a}");
        }
        Op::ScanAdd(a) => {
            let _ = writeln!(out, "scan_add {a}");
        }
        Op::ScanMax(a) => {
            let _ = writeln!(out, "scan_max {a}");
        }
        Op::ScanMin(a) => {
            let _ = writeln!(out, "scan_min {a}");
        }
        Op::Dot { a, b } => {
            let _ = writeln!(out, "dot {a} {b}");
        }
        Op::Matmul { a, b } => {
            let _ = writeln!(out, "matmul {a} {b}");
        }
        Op::Map { func, arr } => {
            let _ = writeln!(out, "map {func} {arr}");
        }
        Op::Zip { func, a, b } => {
            let _ = writeln!(out, "zip {func} {a} {b}");
        }
        Op::Fold { func, init, arr } => {
            let _ = writeln!(out, "fold {func} {init} {arr}");
        }
        Op::Scan { func, init, arr } => {
            let _ = writeln!(out, "scan {func} {init} {arr}");
        }
        Op::Gen { func, len } => {
            let _ = writeln!(out, "gen {func} {len}");
        }
        Op::Gen2 { func, rows, cols } => {
            let _ = writeln!(out, "gen2 {func} {rows} {cols}");
        }
        Op::Fix {
            max_steps,
            func,
            init,
        } => {
            let _ = writeln!(out, "fix {max_steps} {func} {init}");
        }
        Op::Call { func, args } => {
            let a = join_args(args);
            if a.is_empty() {
                let _ = writeln!(out, "call {func}");
            } else {
                let _ = writeln!(out, "call {func} {a}");
            }
        }
        Op::ConstGet { name, idx } => {
            let _ = writeln!(out, "const_get {name} {idx}");
        }
        Op::ConstLen { name } => {
            let _ = writeln!(out, "const_len {name}");
        }
    }
}

fn join_args(args: &[Arg]) -> String {
    args.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_tx(out: &mut String, tx: &TxDef) {
    let params: Vec<String> = tx
        .params
        .iter()
        .map(|p| format!("{}:{}", p.name, p.range))
        .collect();
    let _ = writeln!(out, "tx {} ({})", tx.name, params.join(", "));
    for op in &tx.ops {
        format_tx_op(out, op);
    }
}

fn format_tx_op(out: &mut String, op: &TxOp) {
    match op {
        TxOp::Id(a) => {
            let _ = writeln!(out, "id {a}");
        }
        TxOp::Bin { op, a, b } => {
            let _ = writeln!(out, "{} {a} {b}", fmt_bin(*op));
        }
        TxOp::Un { op, a } => {
            let _ = writeln!(out, "{} {a}", fmt_un(*op));
        }
        TxOp::Sel { cond, t, f } => {
            let _ = writeln!(out, "sel {cond} {t} {f}");
        }
        TxOp::RegGet { reg } => {
            let _ = writeln!(out, "reg_get {reg}");
        }
        TxOp::RegSet { reg, val } => {
            let _ = writeln!(out, "reg_set {reg} {val}");
        }
        TxOp::TblHas { table, id } => {
            let _ = writeln!(out, "tbl_has {table} {id}");
        }
        TxOp::TblGet {
            table,
            id,
            col,
            col_name,
        } => {
            if let Some(cn) = col_name {
                let _ = writeln!(out, "tbl_get {table} {id} {cn}");
            } else {
                let _ = writeln!(out, "tbl_get {table} {id} {col}");
            }
        }
        TxOp::TblPut { table, id, cols } => {
            let _ = writeln!(out, "tbl_put {table} {id} {}", join_args(cols));
        }
        TxOp::TblDel { table, id } => {
            let _ = writeln!(out, "tbl_del {table} {id}");
        }
        TxOp::TblCount { table } => {
            let _ = writeln!(out, "tbl_count {table}");
        }
        TxOp::RelHas { rel, vals } => {
            let _ = writeln!(out, "rel_has {rel} {}", join_args(vals));
        }
        TxOp::RelAdd { rel, vals } => {
            let _ = writeln!(out, "rel_add {rel} {}", join_args(vals));
        }
        TxOp::RelDel { rel, vals } => {
            let _ = writeln!(out, "rel_del {rel} {}", join_args(vals));
        }
        TxOp::RelDelWhere { rel, col, val } => {
            let _ = writeln!(out, "rel_del_where {rel} {col} {val}");
        }
        TxOp::RelCount { rel } => {
            let _ = writeln!(out, "rel_count {rel}");
        }
        TxOp::QLen { queue } => {
            let _ = writeln!(out, "q_len {queue}");
        }
        TxOp::QFull { queue } => {
            let _ = writeln!(out, "q_full {queue}");
        }
        TxOp::QPush { queue, val } => {
            let _ = writeln!(out, "q_push {queue} {val}");
        }
        TxOp::QPeek { queue } => {
            let _ = writeln!(out, "q_peek {queue}");
        }
        TxOp::QPop { queue } => {
            let _ = writeln!(out, "q_pop {queue}");
        }
        TxOp::Guard(cond) => {
            let _ = writeln!(out, "guard {cond}");
        }
        TxOp::Emit { tag, val } => {
            let _ = writeln!(out, "emit {tag} {val}");
        }
        TxOp::CallFn { func, args } => {
            let a = join_args(args);
            if a.is_empty() {
                let _ = writeln!(out, "call {func}");
            } else {
                let _ = writeln!(out, "call {func} {a}");
            }
        }
        TxOp::ConstGet { name, idx } => {
            let _ = writeln!(out, "const_get {name} {idx}");
        }
        TxOp::ConstLen { name } => {
            let _ = writeln!(out, "const_len {name}");
        }
    }
}

fn format_io(out: &mut String, io: &IoDef) {
    let params: Vec<String> = io
        .params
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if let Some(Some(st)) = io.param_structs.get(i) {
                format!("{p}:{st}")
            } else if let Some(Some(arr)) = io.param_arrays.get(i) {
                match *arr {
                    1 => format!("{p}:u8[]"),
                    4 => format!("{p}:i32[]"),
                    8 => format!("{p}:i64[]"),
                    9 => format!("{p}:vec"),
                    10 => format!("{p}:bytes"),
                    _ => p.clone(),
                }
            } else {
                p.clone()
            }
        })
        .collect();
    let _ = writeln!(out, "io {} ({})", io.name, params.join(", "));
    format_io_stmts(out, &io.body, 0);
}

fn format_test(out: &mut String, t: &IoDef) {
    let _ = writeln!(out, "test {}", t.name);
    format_io_stmts(out, &t.body, 1);
    let _ = writeln!(out, "end");
}

fn format_io_stmts(out: &mut String, stmts: &[IoStmt], indent: usize) {
    let pad = "  ".repeat(indent);
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } => {
                let _ = writeln!(out, "{pad}{name} = {}", fmt_io_expr(expr));
            }
            IoStmt::Set { name, expr } => {
                let _ = writeln!(out, "{pad}set {name} {}", fmt_io_expr(expr));
            }
            IoStmt::Expr(expr) => {
                let _ = writeln!(out, "{pad}{}", fmt_io_expr(expr));
            }
            IoStmt::BufSetI32 { buf, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}buf_set_i32 {} {} {}",
                    fmt_io_arg(buf),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::BufSetI64 { buf, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}buf_set_i64 {} {} {}",
                    fmt_io_arg(buf),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::BufSetU8 { buf, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}buf_set_u8 {} {} {}",
                    fmt_io_arg(buf),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::PtrWriteU8 { ptr, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}ptr_write_u8 {} {} {}",
                    fmt_io_arg(ptr),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::PtrWriteU16 { ptr, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}ptr_write_u16 {} {} {}",
                    fmt_io_arg(ptr),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::PtrWriteI32 { ptr, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}ptr_write_i32 {} {} {}",
                    fmt_io_arg(ptr),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::PtrWriteU32 { ptr, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}ptr_write_u32 {} {} {}",
                    fmt_io_arg(ptr),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::PtrWriteI64 { ptr, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}ptr_write_i64 {} {} {}",
                    fmt_io_arg(ptr),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::AtomicStoreI64 { ptr, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}atomic_store_i64 {} {} {}",
                    fmt_io_arg(ptr),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::AtomicStoreU32 { ptr, offset, val } => {
                let _ = writeln!(
                    out,
                    "{pad}atomic_store_u32 {} {} {}",
                    fmt_io_arg(ptr),
                    fmt_io_arg(offset),
                    fmt_io_arg(val)
                );
            }
            IoStmt::AtomicFence => {
                let _ = writeln!(out, "{pad}atomic_fence");
            }
            IoStmt::While { cond, body } => {
                let _ = writeln!(out, "{pad}while {}", fmt_io_arg(cond));
                format_io_stmts(out, body, indent + 1);
                let _ = writeln!(out, "{pad}end");
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                let _ = writeln!(out, "{pad}if {}", fmt_io_arg(cond));
                format_io_stmts(out, body, indent + 1);
                if !else_body.is_empty() {
                    let _ = writeln!(out, "{pad}else");
                    format_io_stmts(out, else_body, indent + 1);
                }
                let _ = writeln!(out, "{pad}end");
            }
            IoStmt::ForRange {
                var,
                start,
                end,
                body,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}for_range {var} {} {}",
                    fmt_io_arg(start),
                    fmt_io_arg(end)
                );
                format_io_stmts(out, body, indent + 1);
                let _ = writeln!(out, "{pad}end");
            }
            IoStmt::ForTbl {
                table,
                id_var,
                body,
            } => {
                let _ = writeln!(out, "{pad}for_tbl {table} {id_var}");
                format_io_stmts(out, body, indent + 1);
                let _ = writeln!(out, "{pad}end");
            }
            IoStmt::Break => {
                let _ = writeln!(out, "{pad}break");
            }
            IoStmt::Continue => {
                let _ = writeln!(out, "{pad}continue");
            }
            IoStmt::Return { expr } => {
                if let Some(e) = expr {
                    let _ = writeln!(out, "{pad}return {}", fmt_io_expr(e));
                } else {
                    let _ = writeln!(out, "{pad}return");
                }
            }
            IoStmt::Exit { code } => {
                let _ = writeln!(out, "{pad}exit {}", fmt_io_arg(code));
            }
            IoStmt::Probe { name, a0, a1 } => {
                let _ = writeln!(
                    out,
                    "{pad}probe \"{}\" {} {}",
                    escape_str(name),
                    fmt_io_arg(a0),
                    fmt_io_arg(a1)
                );
            }
            IoStmt::ArrSet {
                arr,
                idx,
                val,
                elem_size,
            } => {
                let op = match *elem_size {
                    1 => "arr_set_u8",
                    4 => "arr_set_i32",
                    _ => "arr_set_i64",
                };
                let _ = writeln!(
                    out,
                    "{pad}{op} {} {} {}",
                    fmt_io_arg(arr),
                    fmt_io_arg(idx),
                    fmt_io_arg(val)
                );
            }
            IoStmt::MemCopy { dst, src, len } => {
                let _ = writeln!(
                    out,
                    "{pad}mem_copy {} {} {}",
                    fmt_io_arg(dst),
                    fmt_io_arg(src),
                    fmt_io_arg(len)
                );
            }
            IoStmt::MemSet { dst, byte, len } => {
                let _ = writeln!(
                    out,
                    "{pad}mem_set {} {} {}",
                    fmt_io_arg(dst),
                    fmt_io_arg(byte),
                    fmt_io_arg(len)
                );
            }
            IoStmt::BytesPush { buf, ptr, len } => {
                let _ = writeln!(
                    out,
                    "{pad}bytes_push {} {} {}",
                    fmt_io_arg(buf),
                    fmt_io_arg(ptr),
                    fmt_io_arg(len)
                );
            }
            IoStmt::BytesPushU8 { buf, byte } => {
                let _ = writeln!(
                    out,
                    "{pad}bytes_push_u8 {} {}",
                    fmt_io_arg(buf),
                    fmt_io_arg(byte)
                );
            }
            IoStmt::BytesPushI64 { buf, val } => {
                let _ = writeln!(
                    out,
                    "{pad}bytes_push_i64 {} {}",
                    fmt_io_arg(buf),
                    fmt_io_arg(val)
                );
            }
            IoStmt::BytesClear { buf } => {
                let _ = writeln!(out, "{pad}bytes_clear {}", fmt_io_arg(buf));
            }
            IoStmt::BytesSet { buf, idx, byte } => {
                let _ = writeln!(
                    out,
                    "{pad}bytes_set {} {} {}",
                    fmt_io_arg(buf),
                    fmt_io_arg(idx),
                    fmt_io_arg(byte)
                );
            }
            IoStmt::MapSet {
                map,
                kptr,
                klen,
                vptr,
                vlen,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}map_set {} {} {} {} {}",
                    fmt_io_arg(map),
                    fmt_io_arg(kptr),
                    fmt_io_arg(klen),
                    fmt_io_arg(vptr),
                    fmt_io_arg(vlen)
                );
            }
            IoStmt::MapSetI64 {
                map,
                kptr,
                klen,
                val,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}map_set_i64 {} {} {} {}",
                    fmt_io_arg(map),
                    fmt_io_arg(kptr),
                    fmt_io_arg(klen),
                    fmt_io_arg(val)
                );
            }
            IoStmt::MapClear { map } => {
                let _ = writeln!(out, "{pad}map_clear {}", fmt_io_arg(map));
            }
            IoStmt::MapSort { map, mode } => {
                let _ = writeln!(out, "{pad}map_sort {} {}", fmt_io_arg(map), fmt_io_arg(mode));
            }
            IoStmt::VecPush { vec, val } => {
                let _ = writeln!(out, "{pad}vec_push {} {}", fmt_io_arg(vec), fmt_io_arg(val));
            }
            IoStmt::VecSet { vec, idx, val } => {
                let _ = writeln!(
                    out,
                    "{pad}vec_set {} {} {}",
                    fmt_io_arg(vec),
                    fmt_io_arg(idx),
                    fmt_io_arg(val)
                );
            }
            IoStmt::VecClear { vec } => {
                let _ = writeln!(out, "{pad}vec_clear {}", fmt_io_arg(vec));
            }
            IoStmt::VecTrunc { vec, new_len } => {
                let _ = writeln!(out, "{pad}vec_trunc {} {}", fmt_io_arg(vec), fmt_io_arg(new_len));
            }
            IoStmt::VecSort { vec } => {
                let _ = writeln!(out, "{pad}vec_sort {}", fmt_io_arg(vec));
            }
        }
    }
}

fn fmt_io_arg(a: &IoArg) -> String {
    match a {
        IoArg::Var(v) => v.clone(),
        IoArg::Lit(n) => n.to_string(),
        IoArg::Str(s) => format!("\"{}\"", escape_str(s)),
    }
}

fn join_io_args(args: &[IoArg]) -> String {
    args.iter().map(fmt_io_arg).collect::<Vec<_>>().join(" ")
}

fn fmt_io_expr(expr: &IoExpr) -> String {
    match expr {
        IoExpr::Val(a) => fmt_io_arg(a),
        IoExpr::Bin { op, a, b } => format!("{} {} {}", fmt_bin(*op), fmt_io_arg(a), fmt_io_arg(b)),
        IoExpr::Un { op, a } => format!("{} {}", fmt_un(*op), fmt_io_arg(a)),
        IoExpr::Sel { cond, t, f } => {
            format!(
                "sel {} {} {}",
                fmt_io_arg(cond),
                fmt_io_arg(t),
                fmt_io_arg(f)
            )
        }
        IoExpr::ExtCall { name, args } => {
            let a = join_io_args(args);
            if a.is_empty() {
                name.clone()
            } else {
                format!("{name} {a}")
            }
        }
        IoExpr::FnCall { func, args } => {
            let a = join_io_args(args);
            if a.is_empty() {
                format!("call {func}")
            } else {
                format!("call {func} {a}")
            }
        }
        IoExpr::StepTx { tx, args } => {
            let a = join_io_args(args);
            if a.is_empty() {
                format!("step {tx}")
            } else {
                format!("step {tx} {a}")
            }
        }
        IoExpr::IoCall { func, args } => {
            let a = join_io_args(args);
            if a.is_empty() {
                format!("io_call {func}")
            } else {
                format!("io_call {func} {a}")
            }
        }
        IoExpr::BufAlloc { size } => format!("buf_alloc {size}"),
        IoExpr::BufGetU32 { buf, offset } => {
            format!("buf_get_u32 {} {}", fmt_io_arg(buf), fmt_io_arg(offset))
        }
        IoExpr::BufGetI64 { buf, offset } => {
            format!("buf_get_i64 {} {}", fmt_io_arg(buf), fmt_io_arg(offset))
        }
        IoExpr::BufGetU8 { buf, offset } => {
            format!("buf_get_u8 {} {}", fmt_io_arg(buf), fmt_io_arg(offset))
        }
        IoExpr::PtrReadU8 { ptr, offset } => {
            format!("ptr_read_u8 {} {}", fmt_io_arg(ptr), fmt_io_arg(offset))
        }
        IoExpr::PtrReadU16 { ptr, offset } => {
            format!("ptr_read_u16 {} {}", fmt_io_arg(ptr), fmt_io_arg(offset))
        }
        IoExpr::PtrReadI32 { ptr, offset } => {
            format!("ptr_read_i32 {} {}", fmt_io_arg(ptr), fmt_io_arg(offset))
        }
        IoExpr::PtrReadU32 { ptr, offset } => {
            format!("ptr_read_u32 {} {}", fmt_io_arg(ptr), fmt_io_arg(offset))
        }
        IoExpr::PtrReadI64 { ptr, offset } => {
            format!("ptr_read_i64 {} {}", fmt_io_arg(ptr), fmt_io_arg(offset))
        }
        IoExpr::AtomicLoadI64 { ptr, offset } => {
            format!("atomic_load_i64 {} {}", fmt_io_arg(ptr), fmt_io_arg(offset))
        }
        IoExpr::AtomicLoadU32 { ptr, offset } => {
            format!("atomic_load_u32 {} {}", fmt_io_arg(ptr), fmt_io_arg(offset))
        }
        IoExpr::AtomicCasI64 {
            ptr,
            offset,
            expected,
            desired,
        } => {
            format!(
                "atomic_cas_i64 {} {} {} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(offset),
                fmt_io_arg(expected),
                fmt_io_arg(desired)
            )
        }
        IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
            format!(
                "atomic_fetch_add_i64 {} {} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(offset),
                fmt_io_arg(delta)
            )
        }
        IoExpr::ThreadSpawn { func, arg } => {
            format!("thread_spawn {func} {}", fmt_io_arg(arg))
        }
        IoExpr::ThreadJoin { tid } => format!("thread_join {}", fmt_io_arg(tid)),
        IoExpr::CpuCount => "cpu_count".into(),
        IoExpr::RegGet { reg } => format!("reg_get {reg}"),
        IoExpr::TblHas { table, id } => format!("tbl_has {table} {}", fmt_io_arg(id)),
        IoExpr::TblGet {
            table,
            id,
            col,
            col_name,
        } => {
            if let Some(cn) = col_name {
                format!("tbl_get {table} {} {cn}", fmt_io_arg(id))
            } else {
                format!("tbl_get {table} {} {col}", fmt_io_arg(id))
            }
        }
        IoExpr::TblCount { table } => format!("tbl_count {table}"),
        IoExpr::RelCount { rel } => format!("rel_count {rel}"),
        IoExpr::ArgCount => "arg_count".into(),
        IoExpr::ArgLen { index } => format!("arg_len {}", fmt_io_arg(index)),
        IoExpr::ArgPtr { index } => format!("arg_ptr {}", fmt_io_arg(index)),
        IoExpr::ConstGet { name, idx } => format!("const_get {name} {}", fmt_io_arg(idx)),
        IoExpr::ConstLen { name } => format!("const_len {name}"),
        IoExpr::MemEq { a, b, len } => {
            format!("mem_eq {} {} {}", fmt_io_arg(a), fmt_io_arg(b), fmt_io_arg(len))
        }
        IoExpr::MemFind {
            hay,
            hlen,
            needle,
            nlen,
        } => format!(
            "mem_find {} {} {} {}",
            fmt_io_arg(hay),
            fmt_io_arg(hlen),
            fmt_io_arg(needle),
            fmt_io_arg(nlen)
        ),
        IoExpr::FmtI64 { val, dst, cap } => {
            format!("fmt_i64 {} {} {}", fmt_io_arg(val), fmt_io_arg(dst), fmt_io_arg(cap))
        }
        IoExpr::ParseI64 { ptr, len } => {
            format!("parse_i64 {} {}", fmt_io_arg(ptr), fmt_io_arg(len))
        }
        IoExpr::MemFindU8 { ptr, len, byte } => {
            format!(
                "mem_find_u8 {} {} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(len),
                fmt_io_arg(byte)
            )
        }
        IoExpr::MemCountU8 { ptr, len, byte } => {
            format!(
                "mem_count_u8 {} {} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(len),
                fmt_io_arg(byte)
            )
        }
        IoExpr::MemCountClass { ptr, len, lut } => {
            format!("mem_count_class {} {} {lut}", fmt_io_arg(ptr), fmt_io_arg(len))
        }
        IoExpr::MemCountRuns {
            ptr,
            len,
            lut,
            init_in,
        } => {
            format!(
                "mem_count_runs {} {} {lut} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(len),
                fmt_io_arg(init_in)
            )
        }
        IoExpr::MemFindClass { ptr, len, lut } => {
            format!(
                "mem_find_class {} {} {lut}",
                fmt_io_arg(ptr),
                fmt_io_arg(len)
            )
        }
        IoExpr::MemHash { ptr, len } => {
            format!("mem_hash {} {}", fmt_io_arg(ptr), fmt_io_arg(len))
        }
        IoExpr::MemCrc32 { ptr, len, seed } => {
            format!(
                "mem_crc32 {} {} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(len),
                fmt_io_arg(seed)
            )
        }
        IoExpr::MemSha256 { ptr, len } => {
            format!("mem_sha256 {} {}", fmt_io_arg(ptr), fmt_io_arg(len))
        }
        IoExpr::MemCompress { ptr, len, mode } => {
            format!(
                "mem_compress {} {} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(len),
                fmt_io_arg(mode)
            )
        }
        IoExpr::MemDecompress { ptr, len, mode } => {
            format!(
                "mem_decompress {} {} {}",
                fmt_io_arg(ptr),
                fmt_io_arg(len),
                fmt_io_arg(mode)
            )
        }
        IoExpr::BytesNew { cap } => format!("bytes_new {}", fmt_io_arg(cap)),
        IoExpr::BytesPtr { buf } => format!("bytes_ptr {}", fmt_io_arg(buf)),
        IoExpr::BytesLen { buf } => format!("bytes_len {}", fmt_io_arg(buf)),
        IoExpr::BytesGet { buf, idx } => {
            format!("bytes_get {} {}", fmt_io_arg(buf), fmt_io_arg(idx))
        }
        IoExpr::MapNew => "map_new".into(),
        IoExpr::MapGetPtr { map, kptr, klen } => format!(
            "map_get_ptr {} {} {}",
            fmt_io_arg(map),
            fmt_io_arg(kptr),
            fmt_io_arg(klen)
        ),
        IoExpr::MapGetLen { map, kptr, klen } => format!(
            "map_get_len {} {} {}",
            fmt_io_arg(map),
            fmt_io_arg(kptr),
            fmt_io_arg(klen)
        ),
        IoExpr::MapGetI64 {
            map,
            kptr,
            klen,
            default,
        } => format!(
            "map_get_i64 {} {} {} {}",
            fmt_io_arg(map),
            fmt_io_arg(kptr),
            fmt_io_arg(klen),
            fmt_io_arg(default)
        ),
        IoExpr::MapHas { map, kptr, klen } => format!(
            "map_has {} {} {}",
            fmt_io_arg(map),
            fmt_io_arg(kptr),
            fmt_io_arg(klen)
        ),
        IoExpr::MapDel { map, kptr, klen } => format!(
            "map_del {} {} {}",
            fmt_io_arg(map),
            fmt_io_arg(kptr),
            fmt_io_arg(klen)
        ),
        IoExpr::MapLen { map } => format!("map_len {}", fmt_io_arg(map)),
        IoExpr::MapKeyPtr { map, idx } => {
            format!("map_key_ptr {} {}", fmt_io_arg(map), fmt_io_arg(idx))
        }
        IoExpr::MapKeyLen { map, idx } => {
            format!("map_key_len {} {}", fmt_io_arg(map), fmt_io_arg(idx))
        }
        IoExpr::MapValPtr { map, idx } => {
            format!("map_val_ptr {} {}", fmt_io_arg(map), fmt_io_arg(idx))
        }
        IoExpr::MapValLen { map, idx } => {
            format!("map_val_len {} {}", fmt_io_arg(map), fmt_io_arg(idx))
        }
        IoExpr::MapValI64 { map, idx } => {
            format!("map_val_i64 {} {}", fmt_io_arg(map), fmt_io_arg(idx))
        }
        IoExpr::IoWrite { fd, ptr, len } => format!(
            "io_write {} {} {}",
            fmt_io_arg(fd),
            fmt_io_arg(ptr),
            fmt_io_arg(len)
        ),
        IoExpr::IoRead { fd, ptr, cap } => format!(
            "io_read {} {} {}",
            fmt_io_arg(fd),
            fmt_io_arg(ptr),
            fmt_io_arg(cap)
        ),
        IoExpr::IoReadAll { fd } => format!("io_read_all {}", fmt_io_arg(fd)),
        IoExpr::IoClose { fd } => format!("io_close {}", fmt_io_arg(fd)),
        IoExpr::IoSetNonblock { fd, flag } => {
            format!("io_set_nonblock {} {}", fmt_io_arg(fd), fmt_io_arg(flag))
        }
        IoExpr::IoPoll {
            fds,
            ready,
            timeout_ms,
        } => format!(
            "io_poll {} {} {}",
            fmt_io_arg(fds),
            fmt_io_arg(ready),
            fmt_io_arg(timeout_ms)
        ),
        IoExpr::TcpListen { port } => format!("tcp_listen {}", fmt_io_arg(port)),
        IoExpr::TcpPort { fd } => format!("tcp_port {}", fmt_io_arg(fd)),
        IoExpr::TcpAccept { fd } => format!("tcp_accept {}", fmt_io_arg(fd)),
        IoExpr::TcpConnect {
            host_ptr,
            host_len,
            port,
        } => format!(
            "tcp_connect {} {} {}",
            fmt_io_arg(host_ptr),
            fmt_io_arg(host_len),
            fmt_io_arg(port)
        ),
        IoExpr::FileRead { path_ptr, path_len } => format!(
            "file_read {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len)
        ),
        IoExpr::DirList { path_ptr, path_len } => format!(
            "dir_list {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len)
        ),
        IoExpr::DirListTyped { path_ptr, path_len } => format!(
            "dir_list_typed {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len)
        ),
        IoExpr::PathStat { path_ptr, path_len } => format!(
            "path_stat {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len)
        ),
        IoExpr::DirCreate { path_ptr, path_len } => format!(
            "dir_create {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len)
        ),
        IoExpr::PathRemove { path_ptr, path_len } => format!(
            "path_remove {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len)
        ),
        IoExpr::PathRename {
            old_ptr,
            old_len,
            new_ptr,
            new_len,
        } => format!(
            "path_rename {} {} {} {}",
            fmt_io_arg(old_ptr),
            fmt_io_arg(old_len),
            fmt_io_arg(new_ptr),
            fmt_io_arg(new_len)
        ),
        IoExpr::EnvGet { name_ptr, name_len } => format!(
            "env_get {} {}",
            fmt_io_arg(name_ptr),
            fmt_io_arg(name_len)
        ),
        IoExpr::ProcExec {
            cmd_ptr,
            cmd_len,
            out_buf,
        } => format!(
            "proc_exec {} {} {}",
            fmt_io_arg(cmd_ptr),
            fmt_io_arg(cmd_len),
            fmt_io_arg(out_buf)
        ),
        IoExpr::ReCompile { pat_ptr, pat_len, flags } => format!(
            "re_compile {} {} {}",
            fmt_io_arg(pat_ptr),
            fmt_io_arg(pat_len),
            fmt_io_arg(flags)
        ),
        IoExpr::ReMatch { re, ptr, len } => format!(
            "re_match {} {} {}",
            fmt_io_arg(re),
            fmt_io_arg(ptr),
            fmt_io_arg(len)
        ),
        IoExpr::ReFind { re, ptr, len } => format!(
            "re_find {} {} {}",
            fmt_io_arg(re),
            fmt_io_arg(ptr),
            fmt_io_arg(len)
        ),
        IoExpr::FileWrite {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        } => format!(
            "file_write {} {} {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len),
            fmt_io_arg(data_ptr),
            fmt_io_arg(data_len)
        ),
        IoExpr::FileAppend {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        } => format!(
            "file_append {} {} {} {}",
            fmt_io_arg(path_ptr),
            fmt_io_arg(path_len),
            fmt_io_arg(data_ptr),
            fmt_io_arg(data_len)
        ),
        IoExpr::MapAddI64 {
            map,
            kptr,
            klen,
            delta,
        } => format!(
            "map_add_i64 {} {} {} {}",
            fmt_io_arg(map),
            fmt_io_arg(kptr),
            fmt_io_arg(klen),
            fmt_io_arg(delta)
        ),
        IoExpr::ClockNs => "clock_ns".into(),
        IoExpr::SleepUs { us } => format!("sleep_us {}", fmt_io_arg(us)),
        IoExpr::MemCmp { a, alen, b, blen } => format!(
            "mem_cmp {} {} {} {}",
            fmt_io_arg(a),
            fmt_io_arg(alen),
            fmt_io_arg(b),
            fmt_io_arg(blen)
        ),
        IoExpr::MemCmpCi { a, alen, b, blen } => format!(
            "mem_cmp_ci {} {} {} {}",
            fmt_io_arg(a),
            fmt_io_arg(alen),
            fmt_io_arg(b),
            fmt_io_arg(blen)
        ),
        IoExpr::VecNew { cap } => format!("vec_new {}", fmt_io_arg(cap)),
        IoExpr::VecGet { vec, idx } => format!("vec_get {} {}", fmt_io_arg(vec), fmt_io_arg(idx)),
        IoExpr::VecPop { vec } => format!("vec_pop {}", fmt_io_arg(vec)),
        IoExpr::VecLen { vec } => format!("vec_len {}", fmt_io_arg(vec)),
        IoExpr::VecPtr { vec } => format!("vec_ptr {}", fmt_io_arg(vec)),
        IoExpr::ArrAlloc { elem_size, len } => {
            let ty = match *elem_size {
                1 => "u8",
                4 => "i32",
                _ => "i64",
            };
            format!("array {ty} {}", fmt_io_arg(len))
        }
        IoExpr::ArrGet {
            arr,
            idx,
            elem_size,
        } => {
            let op = match *elem_size {
                1 => "arr_get_u8",
                4 => "arr_get_i32",
                _ => "arr_get_i64",
            };
            format!("{op} {} {}", fmt_io_arg(arr), fmt_io_arg(idx))
        }
        IoExpr::ArrLen { arr } => format!("arr_len {}", fmt_io_arg(arr)),
        IoExpr::HotswapPoll => "hotswap_poll".into(),
    }
}

fn escape_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_module_bytes;

    #[test]
    fn format_module_roundtrips_with_identical_content_hash() {
        let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

state Counter
reg n 0..100 0
tbl items cap 8 cols 2

inv n_ok reg_bound n >= 0

fn add1 (x:i64) -> i64
y = add x 1
id y

tx INC (d:1..5)
cur = reg_get n
nxt = add cur d
clamped = min nxt 100
reg_set n clamped

io main ()
puts "hi"
step INC 2
hotswap_poll
reg_get n
"#;
        let (m1, _) = load_module_bytes(src.as_bytes()).unwrap();
        let pretty = format_module(&m1);
        let (m2, _) = load_module_bytes(pretty.as_bytes()).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());
    }

    #[test]
    fn unsigned_and_subword_ops_parse_format_and_hash_roundtrip() {
        let src = r#"
fn uops (a:i64, b:i64) -> i64
s = ushr a b
c1 = ult a b
c2 = ule a b
c3 = ugt a b
c4 = uge a b
r1 = add s c1
r2 = add c2 c3
r3 = add r1 r2
add r3 c4

io main ()
p = buf_alloc 16
ptr_write_u16 p 0 65535
ptr_write_u32 p 4 -1
a = ptr_read_u16 p 0
b = ptr_read_u32 p 4
s = ushr b 1
ok = ult a b
ok2 = ule a b
ok3 = ugt b a
ok4 = uge b a
add (add s ok) (add (add ok2 ok3) ok4)
"#;
        let (m1, _) = load_module_bytes(src.as_bytes()).unwrap();
        let pretty = format_module(&m1);
        assert!(pretty.contains("ushr "));
        assert!(pretty.contains("ult "));
        assert!(pretty.contains("ule "));
        assert!(pretty.contains("ugt "));
        assert!(pretty.contains("uge "));
        assert!(pretty.contains("ptr_read_u16 "));
        assert!(pretty.contains("ptr_read_u32 "));
        assert!(pretty.contains("ptr_write_u16 "));
        assert!(pretty.contains("ptr_write_u32 "));
        let (m2, _) = load_module_bytes(pretty.as_bytes()).unwrap();
        assert_eq!(m1.content_hash(), m2.content_hash());
    }
}
