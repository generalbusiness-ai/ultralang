use crate::{
    BinOp, ConstDef, ExtFnDef, FfiTy, IoArg, IoDef, IoExpr, IoStmt, ParseError, StateSchema, UnOp,
};

/// Tokenizes a line respecting double-quoted strings `"..."` and stripping `#`/`//` comments
/// outside quotes.
pub fn tokenize_io_line(raw: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut chars = raw.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '#' {
            break;
        }
        if ch == '/' {
            let mut look = chars.clone();
            look.next();
            if look.peek() == Some(&'/') {
                break;
            }
        }
        if ch == '"' {
            chars.next();
            let mut s = String::from("\"");
            let mut closed = false;
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(esc) = chars.next() {
                        match esc {
                            'n' => s.push('\n'),
                            'r' => s.push('\r'),
                            't' => s.push('\t'),
                            '"' => s.push('"'),
                            '\\' => s.push('\\'),
                            other => {
                                s.push('\\');
                                s.push(other);
                            }
                        }
                    }
                } else if c == '"' {
                    s.push('"');
                    closed = true;
                    break;
                } else {
                    s.push(c);
                }
            }
            if !closed {
                return Err("unterminated string literal".into());
            }
            tokens.push(s);
        } else if ch == '\'' {
            chars.next();
            let mut s = String::from("'");
            let mut closed = false;
            while let Some(c) = chars.next() {
                if c == '\\' {
                    s.push('\\');
                    if let Some(esc) = chars.next() {
                        s.push(esc);
                    }
                } else if c == '\'' {
                    s.push('\'');
                    closed = true;
                    break;
                } else {
                    s.push(c);
                }
            }
            if !closed {
                return Err("unterminated char literal".into());
            }
            tokens.push(s);
        } else if ch == '(' || ch == ')' || ch == '[' || ch == ']' {
            chars.next();
            tokens.push(ch.to_string());
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '(' || c == ')' || c == '[' || c == ']' {
                    break;
                }
                word.push(c);
                chars.next();
            }
            tokens.push(word);
        }
    }
    Ok(tokens)
}

pub fn parse_extern_lib(line: &str, line_no: usize) -> Result<String, ParseError> {
    let toks = tokenize_io_line(line).map_err(|m| ParseError { line: line_no, message: m })?;
    if toks.len() != 2 || !toks[1].starts_with('"') || !toks[1].ends_with('"') {
        return Err(ParseError {
            line: line_no,
            message: "expected: extern \"/path/to/lib.dylib\"".into(),
        });
    }
    Ok(toks[1][1..toks[1].len() - 1].to_string())
}

pub fn parse_ext_decl(line: &str, current_lib: &str, line_no: usize) -> Result<ExtFnDef, ParseError> {
    if current_lib.is_empty() {
        return Err(ParseError {
            line: line_no,
            message: "`ext` requires a preceding `extern \"<lib>\"` declaration".into(),
        });
    }
    let rest = line
        .strip_prefix("ext")
        .ok_or_else(|| ParseError {
            line: line_no,
            message: "expected `ext`".into(),
        })?
        .trim();
    let (before_arrow, ret_str) = rest.split_once("->").ok_or_else(|| ParseError {
        line: line_no,
        message: "ext declaration missing `-> <ret_ty>`".into(),
    })?;
    let (name_part, params_part) = before_arrow.split_once('(').ok_or_else(|| ParseError {
        line: line_no,
        message: "ext declaration missing `(<params>)`".into(),
    })?;
    let name_part = name_part.trim();
    let (alias, symbol) = if let Some((a, s)) = name_part.split_once('=') {
        (a.trim().to_string(), s.trim().to_string())
    } else {
        (name_part.to_string(), name_part.to_string())
    };
    if alias.is_empty() || symbol.is_empty() {
        return Err(ParseError {
            line: line_no,
            message: "ext declaration missing symbol name".into(),
        });
    }
    let inner = params_part
        .trim()
        .strip_suffix(')')
        .ok_or_else(|| ParseError {
            line: line_no,
            message: "ext params missing `)`".into(),
        })?
        .trim();
    let mut params = Vec::new();
    if !inner.is_empty() {
        for raw in inner.split(',') {
            let trimmed = raw.trim();
            let ty_str = trimmed
                .split_once(':')
                .map_or(trimmed, |(_, r)| r.trim());
            params.push(parse_ffi_ty(ty_str, line_no)?);
        }
    }
    if params.len() > 6 {
        return Err(ParseError {
            line: line_no,
            message: "ext supports up to 6 register arguments".into(),
        });
    }
    let ret = parse_ffi_ty(ret_str.trim(), line_no)?;
    Ok(ExtFnDef {
        lib: current_lib.to_string(),
        alias,
        symbol,
        params,
        ret,
    })
}

fn parse_ffi_ty(s: &str, line_no: usize) -> Result<FfiTy, ParseError> {
    match s {
        "i32" => Ok(FfiTy::I32),
        "u32" => Ok(FfiTy::U32),
        "u8" => Ok(FfiTy::U8),
        "i64" | "int" => Ok(FfiTy::I64),
        "ptr" => Ok(FfiTy::Ptr),
        "str" | "cstr" => Ok(FfiTy::CStr),
        "void" | "()" => Ok(FfiTy::Void),
        _ => Err(ParseError {
            line: line_no,
            message: format!("unknown FFI type `{s}` (expected i32/u32/u8/i64/ptr/str/void)"),
        }),
    }
}

pub fn parse_io_header(line: &str, line_no: usize) -> Result<IoDef, ParseError> {
    let rest = line
        .strip_prefix("io")
        .ok_or_else(|| ParseError {
            line: line_no,
            message: "expected `io`".into(),
        })?
        .trim();
    // Allow optional trailing `-> <ret_ty>` return annotation (io always returns i64).
    let rest_no_ret = rest.split_once("->").map_or(rest, |(lhs, _)| lhs.trim());
    let is_prim_ty = |t: &str| {
        matches!(
            t,
            "i64" | "int" | "i32" | "u32" | "u8" | "ptr" | "str" | "cstr" | "void" | "b1"
        )
    };
    let (name, params, param_structs, param_arrays) = if let Some((np, pp)) =
        rest_no_ret.split_once('(')
    {
        let inner = pp
            .trim()
            .strip_suffix(')')
            .ok_or_else(|| ParseError {
                line: line_no,
                message: "io params missing `)`".into(),
            })?
            .trim();
        let mut params = Vec::new();
        let mut pstructs = Vec::new();
        let mut parrays = Vec::new();
        if !inner.is_empty() {
            for p in inner.split(',') {
                let p = p.trim();
                if let Some((l, r)) = p.split_once(':') {
                    let pname = l.trim().to_string();
                    let pty = r.trim();
                    params.push(pname);
                    if let Some(elem) = pty.strip_suffix("[]") {
                        let esz = match elem.trim() {
                            "u8" => 1u8,
                            "i32" | "u32" => 4u8,
                            "i64" | "int" | "ptr" => 8u8,
                            other => {
                                return Err(ParseError {
                                    line: line_no,
                                    message: format!(
                                        "unknown array element type `{other}[]` (expected u8[], i32[], or i64[])"
                                    ),
                                });
                            }
                        };
                        pstructs.push(None);
                        parrays.push(Some(esz));
                    } else if pty == "vec" {
                        pstructs.push(None);
                        parrays.push(Some(9));
                    } else if pty == "bytes" {
                        pstructs.push(None);
                        parrays.push(Some(10));
                    } else if let Some(proto_name) = crate::parse_actor_ref_type(pty) {
                        pstructs.push(Some(format!("ActorRef<{proto_name}>")));
                        parrays.push(None);
                    } else if pty.starts_with("ActorRef<") || pty.starts_with("Ref<") {
                        return Err(ParseError {
                            line: line_no,
                            message: format!(
                                "invalid actor reference type `{pty}` (expected `ActorRef<Proto>` or `Ref<Proto>`)"
                            ),
                        });
                    } else if !pty.is_empty() && !is_prim_ty(pty) {
                        pstructs.push(Some(pty.to_string()));
                        parrays.push(None);
                    } else {
                        pstructs.push(None);
                        parrays.push(None);
                    }
                } else {
                    params.push(p.to_string());
                    pstructs.push(None);
                    parrays.push(None);
                }
            }
        }
        (np.trim().to_string(), params, pstructs, parrays)
    } else {
        (rest_no_ret.to_string(), Vec::new(), Vec::new(), Vec::new())
    };
    if name.is_empty()
        || name
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(ParseError {
            line: line_no,
            message: format!(
                "invalid io header `{line}` — expected `io <name> (p1, p2)`"
            ),
        });
    }
    Ok(IoDef {
        name,
        params,
        param_structs,
        param_arrays,
        body: Vec::new(),
    })
}

pub fn parse_test_header(line: &str, line_no: usize) -> Result<IoDef, ParseError> {
    let rest = line
        .strip_prefix("test")
        .ok_or_else(|| ParseError {
            line: line_no,
            message: "expected `test`".into(),
        })?
        .trim();
    let name = if let Some((np, pp)) = rest.split_once('(') {
        let inner = pp
            .trim()
            .strip_suffix(')')
            .ok_or_else(|| ParseError {
                line: line_no,
                message: "test header missing `)`".into(),
            })?
            .trim();
        if !inner.is_empty() {
            return Err(ParseError {
                line: line_no,
                message: "`test` blocks cannot take parameters — expected `test <name>`".into(),
            });
        }
        np.trim().to_string()
    } else {
        rest.to_string()
    };
    if name.is_empty()
        || name
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(ParseError {
            line: line_no,
            message: format!("invalid test header `{line}` — expected `test <name>`"),
        });
    }
    Ok(IoDef {
        name,
        params: Vec::new(),
        param_structs: Vec::new(),
        param_arrays: Vec::new(),
        body: Vec::new(),
    })
}

#[derive(Debug)]
enum BlockTerm {
    End,
    Else,
    Elif(usize, Vec<String>),
}

/// Splits a line on `;` outside quotes/chars/comments (but leaves `match` arms `pat => a; b`
/// intact so `parse_match_block` can parse their RHS cleanly).
fn split_semicolons(raw: &str) -> Vec<String> {
    if raw.contains("=>") {
        return vec![raw.to_string()];
    }
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars().peekable();
    let mut in_str = false;
    let mut in_chr = false;
    while let Some(c) = chars.next() {
        if in_str {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if in_chr {
            cur.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            } else if c == '\'' {
                in_chr = false;
            }
            continue;
        }
        if c == '#' || (c == '/' && chars.peek() == Some(&'/')) {
            break;
        }
        if c == '"' {
            in_str = true;
            cur.push(c);
        } else if c == '\'' {
            in_chr = true;
            cur.push(c);
        } else if c == ';' {
            let t = cur.trim();
            if !t.is_empty() {
                parts.push(t.to_string());
            }
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        parts.push(t.to_string());
    }
    parts
}

pub(crate) struct IoParseCtx<'a> {
    pub state: Option<&'a StateSchema>,
    pub consts: &'a mut Vec<ConstDef>,
    pub tmp_counter: usize,
}

/// Parses an indented/structured block of `io` statements from collected `(line_no, raw_line)` pairs.
pub fn parse_io_block(lines: &[(usize, String)]) -> Result<Vec<IoStmt>, ParseError> {
    let mut consts = Vec::new();
    parse_io_block_with_ctx(lines, None, &mut consts)
}

pub(crate) fn parse_io_block_with_ctx(
    lines: &[(usize, String)],
    state: Option<&StateSchema>,
    consts: &mut Vec<ConstDef>,
) -> Result<Vec<IoStmt>, ParseError> {
    let mut ctx = IoParseCtx {
        state,
        consts,
        tmp_counter: 0,
    };
    let mut stmts = parse_io_subblock(lines, &mut ctx)?;
    // Eagerly resolve `__fmt_push` for locally-known `bytes` bindings (e.g. `s:bytes = ...`,
    // `s = bytes_new`, `s = fmt "..."`) before `Module::finalize()` strips `__struct_cast`.
    let mut bytes_vars = std::collections::HashSet::new();
    lower_local_fmt_push(&mut stmts, &mut bytes_vars, &mut ctx.tmp_counter);
    Ok(stmts)
}

fn is_bytes_producing_expr(expr: &IoExpr, bytes_vars: &std::collections::HashSet<String>) -> bool {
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
            matches!(args.first(), Some(IoArg::Str(ty)) if ty == "bytes")
        }
        IoExpr::Val(IoArg::Var(v)) => bytes_vars.contains(v),
        IoExpr::Sel { t, f, .. } => {
            matches!(t, IoArg::Var(v) if bytes_vars.contains(v))
                && matches!(f, IoArg::Var(v) if bytes_vars.contains(v))
        }
        _ => false,
    }
}

fn lower_local_fmt_push(
    stmts: &mut Vec<IoStmt>,
    bytes_vars: &mut std::collections::HashSet<String>,
    tmp_counter: &mut usize,
) {
    let mut out = Vec::with_capacity(stmts.len());
    for mut stmt in std::mem::take(stmts) {
        match &mut stmt {
            IoStmt::Expr(IoExpr::ExtCall { name, args })
                if name == "__fmt_push" && args.len() == 2 =>
            {
                let buf = args[0].clone();
                let val = args[1].clone();
                if let IoArg::Var(ref v) = val
                    && bytes_vars.contains(v)
                {
                    let (p_var, l_var) = emit_bytes_slice(val, tmp_counter, &mut out);
                    out.push(IoStmt::BytesPush {
                        buf,
                        ptr: IoArg::Var(p_var),
                        len: IoArg::Var(l_var),
                    });
                    continue;
                }
            }
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                if is_bytes_producing_expr(expr, bytes_vars) {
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
                lower_local_fmt_push(body, &mut then_bv, tmp_counter);
                lower_local_fmt_push(else_body, &mut else_bv, tmp_counter);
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
                lower_local_fmt_push(body, &mut loop_bv, tmp_counter);
                bytes_vars.retain(|k| loop_bv.contains(k));
            }
            _ => {}
        }
        out.push(stmt);
    }
    *stmts = out;
}

fn parse_io_subblock(
    lines: &[(usize, String)],
    ctx: &mut IoParseCtx<'_>,
) -> Result<Vec<IoStmt>, ParseError> {
    let mut expanded: Vec<(usize, String)> = Vec::with_capacity(lines.len());
    for (ln, raw) in lines {
        for piece in split_semicolons(raw) {
            expanded.push((*ln, piece));
        }
    }
    let mut pos = 0;
    let (stmts, term) = parse_io_stmts_until(&expanded, &mut pos, false, false, ctx)?;
    if !matches!(term, BlockTerm::End) {
        return Err(ParseError {
            line: expanded.last().map_or(1, |(l, _)| *l),
            message: "unexpected `else`/`elif` without matching `if`".into(),
        });
    }
    Ok(stmts)
}

fn ensure_inverted_lut(
    consts: &mut Vec<ConstDef>,
    lut_name: &str,
    line_no: usize,
) -> Result<String, ParseError> {
    let Some(orig) = consts.iter().find(|c| c.name == lut_name) else {
        let mut avail: Vec<&str> = consts
            .iter()
            .filter(|c| c.values.len() >= 256 && !c.name.starts_with("__not_"))
            .map(|c| c.name.as_str())
            .collect();
        avail.sort_unstable();
        let hint = if avail.is_empty() {
            format!("declare it above with: lut {lut_name} = [...]")
        } else {
            format!("available LUTs: {}", avail.join(", "))
        };
        return Err(ParseError {
            line: line_no,
            message: format!("unknown LUT '{lut_name}' in for_runs ({hint})"),
        });
    };
    if orig.values.len() < 256 {
        return Err(ParseError {
            line: line_no,
            message: format!(
                "const '{lut_name}' has {} entries, but for_runs requires a 256-entry byte-class LUT",
                orig.values.len()
            ),
        });
    }
    let inv_name = format!("__not_{lut_name}");
    let inv_values = if consts.iter().any(|c| c.name == inv_name) {
        None
    } else {
        Some(
            orig.values[..256]
                .iter()
                .map(|&v| if v == 0 { 1i64 } else { 0i64 })
                .collect::<Vec<i64>>(),
        )
    };
    if let Some(values) = inv_values {
        consts.push(ConstDef {
            name: inv_name.clone(),
            values,
        });
    }
    Ok(inv_name)
}

fn infix_op(tok: &str) -> Option<(u8, &'static str)> {
    Some(match tok {
        "|" => (3, "or"),
        "^" => (4, "xor"),
        "&" => (5, "and"),
        "==" => (6, "eq"),
        "!=" => (6, "ne"),
        "<" => (6, "lt"),
        "<=" => (6, "le"),
        ">" => (6, "gt"),
        ">=" => (6, "ge"),
        "<<" => (7, "shl"),
        ">>" => (7, "shr"),
        "+" => (8, "add"),
        "-" => (8, "sub"),
        "*" => (9, "mul"),
        "/" => (9, "divz"),
        "%" => (9, "mod"),
        _ => return None,
    })
}

/// Returns `true` if `toks` is wrapped in a single outermost pair of balanced parentheses
/// `( ... )` spanning `0..toks.len()` with at least 2 inner tokens.
/// Single-token `(ident)` is intentionally NOT stripped so `desugar_parens` still emits a
/// `Let(__sub, Val(Var(ident)))` binding that `rewrite_io_expr_call` resolves as a 0-arg call
/// (e.g., `arr[i] = (X64_RAX)` or `0 != 0 && (tick)`).
fn has_outer_parens(toks: &[String]) -> bool {
    if toks.len() < 4 || toks[0] != "(" || toks.last().map(String::as_str) != Some(")") {
        return false;
    }
    let mut depth = 0usize;
    for (i, tok) in toks.iter().enumerate() {
        if tok == "(" {
            depth += 1;
        } else if tok == ")" {
            depth = depth.saturating_sub(1);
            if depth == 0 && i + 1 < toks.len() {
                return false;
            }
        }
    }
    depth == 0
}

/// If `toks` is a single outermost inline conditional expression
/// `if <cond> then <a> [elif <c2> then <a2>]* else <b> end`, returns
/// `Some((then_idx, else_or_elif_idx, is_elif))`.
fn find_inline_if_split(toks: &[String]) -> Option<(usize, usize, bool)> {
    if toks.len() < 6 || toks[0] != "if" || toks.last().map(String::as_str) != Some("end") {
        return None;
    }
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut if_depth = 0usize;
    let mut then_pos = None;
    let mut else_pos = None;
    let mut is_elif = false;
    for (i, tok) in toks.iter().enumerate().take(toks.len() - 1).skip(1) {
        match tok.as_str() {
            "(" => paren_depth += 1,
            ")" => paren_depth = paren_depth.saturating_sub(1),
            "[" => bracket_depth += 1,
            "]" => bracket_depth = bracket_depth.saturating_sub(1),
            "if" if paren_depth == 0 && bracket_depth == 0 => if_depth += 1,
            "end" if paren_depth == 0 && bracket_depth == 0 => {
                if if_depth == 0 {
                    // Outermost `if` closed before the last token (e.g. `if ... end + if ... end`).
                    return None;
                }
                if_depth -= 1;
            }
            "then"
                if paren_depth == 0
                    && bracket_depth == 0
                    && if_depth == 0
                    && then_pos.is_none() =>
            {
                then_pos = Some(i);
            }
            "elif"
                if paren_depth == 0
                    && bracket_depth == 0
                    && if_depth == 0
                    && then_pos.is_some()
                    && else_pos.is_none() =>
            {
                else_pos = Some(i);
                is_elif = true;
            }
            "else"
                if paren_depth == 0
                    && bracket_depth == 0
                    && if_depth == 0
                    && then_pos.is_some()
                    && else_pos.is_none() =>
            {
                else_pos = Some(i);
            }
            _ => {}
        }
    }
    if paren_depth != 0 || bracket_depth != 0 || if_depth != 0 {
        return None;
    }
    Some((then_pos?, else_pos?, is_elif))
}

/// If `toks[start]` starts an embedded inline `if <cond> then <a> [elif ...]* else <b> end`,
/// returns the index of its matching `end`.
fn find_embedded_inline_if_end(toks: &[String], start: usize) -> Option<usize> {
    if toks.get(start).map(String::as_str) != Some("if") {
        return None;
    }
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut if_depth = 0usize;
    let mut has_then = false;
    let mut has_else = false;
    for (j, tok) in toks.iter().enumerate().skip(start + 1) {
        match tok.as_str() {
            "(" => paren_depth += 1,
            ")" => paren_depth = paren_depth.saturating_sub(1),
            "[" => bracket_depth += 1,
            "]" => bracket_depth = bracket_depth.saturating_sub(1),
            "if" if paren_depth == 0 && bracket_depth == 0 => if_depth += 1,
            "then" if paren_depth == 0 && bracket_depth == 0 && if_depth == 0 => {
                has_then = true;
            }
            "elif" | "else"
                if paren_depth == 0 && bracket_depth == 0 && if_depth == 0 && has_then =>
            {
                has_else = true;
            }
            "end" if paren_depth == 0 && bracket_depth == 0 => {
                if if_depth == 0 {
                    return if has_then && has_else { Some(j) } else { None };
                }
                if_depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Finds the rightmost lowest-precedence top-level short-circuiting logical operator
/// (`||` prec 1, `&&` prec 2) outside `(...)`, `[...]`, and `if ... end`.
/// Returns `Some((index, is_and))`.
fn find_top_level_short_circuit(toks: &[String]) -> Option<(usize, bool)> {
    if toks.len() < 3 {
        return None;
    }
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut if_depth = 0usize;
    let mut split: Option<(usize, u8, bool)> = None;
    for (i, tok) in toks.iter().enumerate() {
        match tok.as_str() {
            "(" => paren_depth += 1,
            ")" => paren_depth = paren_depth.saturating_sub(1),
            "[" => bracket_depth += 1,
            "]" => bracket_depth = bracket_depth.saturating_sub(1),
            "if" if paren_depth == 0 && bracket_depth == 0 => if_depth += 1,
            "end" if paren_depth == 0 && bracket_depth == 0 => {
                if_depth = if_depth.saturating_sub(1);
            }
            "||" if i > 0
                && i + 1 < toks.len()
                && paren_depth == 0
                && bracket_depth == 0
                && if_depth == 0
                && split.is_none_or(|(_, best_prec, _)| 1 <= best_prec) =>
            {
                split = Some((i, 1, false));
            }
            "&&" if i > 0
                && i + 1 < toks.len()
                && paren_depth == 0
                && bracket_depth == 0
                && if_depth == 0
                && split.is_none_or(|(_, best_prec, _)| 2 <= best_prec) =>
            {
                split = Some((i, 2, true));
            }
            _ => {}
        }
    }
    split.map(|(idx, _, is_and)| (idx, is_and))
}

/// Evaluates a token slice representing a sub-expression into a single `IoArg`, emitting any
/// needed statements into `stmts`.
fn eval_subexpr_to_arg(
    toks: &[String],
    line_no: usize,
    state: Option<&StateSchema>,
    tmp_counter: &mut usize,
    tmp_prefix: &str,
    stmts: &mut Vec<IoStmt>,
) -> Result<IoArg, ParseError> {
    let flat = desugar_expr(toks, line_no, state, tmp_counter, stmts)?;
    if flat.len() == 1 {
        parse_io_arg(&flat[0], line_no)
    } else {
        let expr = parse_io_expr(&flat, line_no, state)?;
        let tmp = format!("{tmp_prefix}_{}", *tmp_counter);
        *tmp_counter += 1;
        stmts.push(IoStmt::Let {
            name: tmp.clone(),
            expr,
        });
        Ok(IoArg::Var(tmp))
    }
}

/// Unified expression desugarer that preserves exact short-circuiting evaluation order for
/// inline `if <cond> then <a> [elif ...]* else <b> end`, `&&`, and `||` BEFORE flattening
/// parenthesized sub-expressions `(...)`, array indexing `arr[...]`, and struct field reads
/// `st.field` — ensuring untaken branches and short-circuited RHS expressions never execute.
fn desugar_expr(
    toks: &[String],
    line_no: usize,
    state: Option<&StateSchema>,
    tmp_counter: &mut usize,
    pre: &mut Vec<IoStmt>,
) -> Result<Vec<String>, ParseError> {
    let mut cur = toks;
    while has_outer_parens(cur) {
        cur = &cur[1..cur.len() - 1];
    }

    // 1. Outermost inline conditional: `if <cond> then <a> [elif <c2> then <a2>]* else <b> end`
    if let Some((ti, ei, is_elif)) = find_inline_if_split(cur) {
        let cond_arg = eval_subexpr_to_arg(
            &cur[1..ti],
            line_no,
            state,
            tmp_counter,
            "__ifc",
            pre,
        )?;
        let res_var = format!("__ifr_{}", *tmp_counter);
        *tmp_counter += 1;
        pre.push(IoStmt::Let {
            name: res_var.clone(),
            expr: IoExpr::Val(IoArg::Lit(0)),
        });
        let mut then_body = Vec::new();
        let then_toks =
            desugar_expr(&cur[ti + 1..ei], line_no, state, tmp_counter, &mut then_body)?;
        let then_expr = parse_io_expr(&then_toks, line_no, state)?;
        then_body.push(IoStmt::Set {
            name: res_var.clone(),
            expr: then_expr,
        });
        let mut else_body = Vec::new();
        let else_slice: Vec<String> = if is_elif {
            let mut v = Vec::with_capacity(cur.len() - ei);
            v.push("if".to_string());
            v.extend_from_slice(&cur[ei + 1..]);
            v
        } else {
            cur[ei + 1..cur.len() - 1].to_vec()
        };
        let else_toks =
            desugar_expr(&else_slice, line_no, state, tmp_counter, &mut else_body)?;
        let else_expr = parse_io_expr(&else_toks, line_no, state)?;
        else_body.push(IoStmt::Set {
            name: res_var.clone(),
            expr: else_expr,
        });
        pre.push(IoStmt::If {
            cond: cond_arg,
            body: then_body,
            else_body,
        });
        return Ok(vec![res_var]);
    }

    // 2. Short-circuiting logical `||` (prec 1) and `&&` (prec 2) returning canonical 0/1.
    if let Some((idx, is_and)) = find_top_level_short_circuit(cur) {
        let lhs_arg = eval_subexpr_to_arg(
            &cur[..idx],
            line_no,
            state,
            tmp_counter,
            "__sc_l",
            pre,
        )?;
        let res_var = format!("__sc_{}", *tmp_counter);
        *tmp_counter += 1;
        pre.push(IoStmt::Let {
            name: res_var.clone(),
            expr: IoExpr::Val(IoArg::Lit(if is_and { 0 } else { 1 })),
        });
        let mut rhs_body = Vec::new();
        let rhs_arg = eval_subexpr_to_arg(
            &cur[idx + 1..],
            line_no,
            state,
            tmp_counter,
            "__sc_r",
            &mut rhs_body,
        )?;
        rhs_body.push(IoStmt::Set {
            name: res_var.clone(),
            expr: IoExpr::Bin {
                op: BinOp::Ne,
                a: rhs_arg,
                b: IoArg::Lit(0),
            },
        });
        if is_and {
            pre.push(IoStmt::If {
                cond: lhs_arg,
                body: rhs_body,
                else_body: Vec::new(),
            });
        } else {
            pre.push(IoStmt::If {
                cond: lhs_arg,
                body: Vec::new(),
                else_body: rhs_body,
            });
        }
        return Ok(vec![res_var]);
    }

    // 2b. Zero-overhead compile-time string interpolation: `fmt "literal {expr} ..."`
    if cur.len() == 2 && cur[0] == "fmt" && cur[1].starts_with('"') && cur[1].ends_with('"') {
        let buf_var = desugar_fmt_template(&cur[1], false, line_no, state, tmp_counter, pre)?;
        return Ok(vec![buf_var]);
    }

    // 3. Flatten parenthesized sub-expressions, indexing, embedded inline `if`, and field reads.
    let flat = desugar_parens(cur, line_no, state, tmp_counter, pre)?;
    // 4. Lower remaining non-short-circuiting infix ops, unary `!`/`-`, and handle shorthands.
    desugar_infix(&flat, line_no, state, tmp_counter, pre)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FmtHint {
    Auto,
    Bytes,
    Int,
}

enum FmtPart {
    Lit(String),
    Expr(String, FmtHint),
}

fn parse_fmt_template(inner: &str, line_no: usize) -> Result<Vec<FmtPart>, ParseError> {
    let mut parts: Vec<FmtPart> = Vec::new();
    let mut lit = String::new();
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                lit.push('{');
                i += 2;
                continue;
            }
            if !lit.is_empty() {
                parts.push(FmtPart::Lit(std::mem::take(&mut lit)));
            }
            i += 1;
            let start = i;
            let mut depth_paren = 0usize;
            let mut depth_brack = 0usize;
            let mut in_dq = false;
            let mut in_sq = false;
            let mut found_close = false;
            while i < chars.len() {
                let c = chars[i];
                if in_dq {
                    if c == '\\' && i + 1 < chars.len() {
                        i += 2;
                        continue;
                    }
                    if c == '"' {
                        in_dq = false;
                    }
                    i += 1;
                    continue;
                }
                if in_sq {
                    if c == '\\' && i + 1 < chars.len() {
                        i += 2;
                        continue;
                    }
                    if c == '\'' {
                        in_sq = false;
                    }
                    i += 1;
                    continue;
                }
                match c {
                    '"' => in_dq = true,
                    '\'' => in_sq = true,
                    '(' => depth_paren += 1,
                    ')' => depth_paren = depth_paren.saturating_sub(1),
                    '[' => depth_brack += 1,
                    ']' => depth_brack = depth_brack.saturating_sub(1),
                    '}' if depth_paren == 0 && depth_brack == 0 => {
                        found_close = true;
                        break;
                    }
                    _ => {}
                }
                i += 1;
            }
            if !found_close {
                return Err(ParseError {
                    line: line_no,
                    message: "unclosed `{` in `fmt` string template".into(),
                });
            }
            let hole: String = chars[start..i].iter().collect();
            i += 1; // consume '}'
            let hole_trim = hole.trim();
            if hole_trim.is_empty() {
                return Err(ParseError {
                    line: line_no,
                    message: "empty `{}` interpolation in `fmt` string template".into(),
                });
            }
            // Check for top-level `:s` or `:i` format hint suffix outside quotes/parens.
            let mut colon_idx: Option<usize> = None;
            let hchars: Vec<char> = hole_trim.chars().collect();
            let mut dp = 0usize;
            let mut db = 0usize;
            let mut hdq = false;
            let mut hsq = false;
            let mut j = 0usize;
            while j < hchars.len() {
                let c = hchars[j];
                if hdq {
                    if c == '\\' && j + 1 < hchars.len() {
                        j += 2;
                        continue;
                    }
                    if c == '"' {
                        hdq = false;
                    }
                    j += 1;
                    continue;
                }
                if hsq {
                    if c == '\\' && j + 1 < hchars.len() {
                        j += 2;
                        continue;
                    }
                    if c == '\'' {
                        hsq = false;
                    }
                    j += 1;
                    continue;
                }
                match c {
                    '"' => hdq = true,
                    '\'' => hsq = true,
                    '(' => dp += 1,
                    ')' => dp = dp.saturating_sub(1),
                    '[' => db += 1,
                    ']' => db = db.saturating_sub(1),
                    ':' if dp == 0 && db == 0 => colon_idx = Some(j),
                    _ => {}
                }
                j += 1;
            }
            let (expr_str, hint) = if let Some(ci) = colon_idx {
                let lhs: String = hchars[..ci].iter().collect();
                let rhs: String = hchars[ci + 1..].iter().collect();
                let rhs_t = rhs.trim();
                let h = match rhs_t {
                    "s" => FmtHint::Bytes,
                    "i" => FmtHint::Int,
                    other => {
                        return Err(ParseError {
                            line: line_no,
                            message: format!(
                                "unknown `fmt` format hint `:{other}` (expected `:s` for bytes/string or `:i` for i64)"
                            ),
                        });
                    }
                };
                (lhs.trim().to_string(), h)
            } else {
                (hole_trim.to_string(), FmtHint::Auto)
            };
            if expr_str.is_empty() {
                return Err(ParseError {
                    line: line_no,
                    message: "empty expression before format hint in `fmt` string template".into(),
                });
            }
            parts.push(FmtPart::Expr(expr_str, hint));
        } else if ch == '}' {
            if i + 1 < chars.len() && chars[i + 1] == '}' {
                lit.push('}');
                i += 2;
                continue;
            }
            return Err(ParseError {
                line: line_no,
                message: "unmatched `}` in `fmt` string template (use `}}` for literal `}`)".into(),
            });
        } else {
            lit.push(ch);
            i += 1;
        }
    }
    if !lit.is_empty() {
        parts.push(FmtPart::Lit(lit));
    }
    Ok(parts)
}

fn desugar_fmt_template(
    tmpl_tok: &str,
    append_newline: bool,
    line_no: usize,
    state: Option<&StateSchema>,
    tmp_counter: &mut usize,
    pre: &mut Vec<IoStmt>,
) -> Result<String, ParseError> {
    let inner = &tmpl_tok[1..tmpl_tok.len() - 1];
    let mut parts = parse_fmt_template(inner, line_no)?;
    if append_newline {
        match parts.last_mut() {
            Some(FmtPart::Lit(s)) => s.push('\n'),
            _ => parts.push(FmtPart::Lit("\n".to_string())),
        }
    }
    let mut est_cap = 0usize;
    for p in &parts {
        match p {
            FmtPart::Lit(s) => est_cap += s.len(),
            FmtPart::Expr(_, _) => est_cap += 16,
        }
    }
    let cap = est_cap.max(64) as i64;
    let buf_var = format!("__fmt_{}", *tmp_counter);
    *tmp_counter += 1;
    pre.push(IoStmt::Let {
        name: buf_var.clone(),
        expr: IoExpr::BytesNew {
            cap: IoArg::Lit(cap),
        },
    });
    for part in parts {
        match part {
            FmtPart::Lit(s) => {
                if !s.is_empty() {
                    let slen = s.len() as i64;
                    pre.push(IoStmt::BytesPush {
                        buf: IoArg::Var(buf_var.clone()),
                        ptr: IoArg::Str(s),
                        len: IoArg::Lit(slen),
                    });
                }
            }
            FmtPart::Expr(expr_src, hint) => {
                let etoks = tokenize_io_line(&expr_src).map_err(|m| ParseError {
                    line: line_no,
                    message: format!("invalid `fmt` expression `{expr_src}`: {m}"),
                })?;
                if etoks.is_empty() {
                    return Err(ParseError {
                        line: line_no,
                        message: "empty expression in `fmt` interpolation".into(),
                    });
                }
                let eflat = desugar_expr(&etoks, line_no, state, tmp_counter, pre)?;
                let eexpr = parse_io_expr(&eflat, line_no, state)?;
                let val_arg = match eexpr {
                    IoExpr::Val(a) => a,
                    other => {
                        let tmp = format!("__fmte_{}", *tmp_counter);
                        *tmp_counter += 1;
                        pre.push(IoStmt::Let {
                            name: tmp.clone(),
                            expr: other,
                        });
                        IoArg::Var(tmp)
                    }
                };
                match hint {
                    FmtHint::Int => {
                        pre.push(IoStmt::BytesPushI64 {
                            buf: IoArg::Var(buf_var.clone()),
                            val: val_arg,
                        });
                    }
                    FmtHint::Bytes => {
                        if let IoArg::Str(s) = val_arg {
                            let slen = s.len() as i64;
                            pre.push(IoStmt::BytesPush {
                                buf: IoArg::Var(buf_var.clone()),
                                ptr: IoArg::Str(s),
                                len: IoArg::Lit(slen),
                            });
                        } else {
                            let (p_var, l_var) = emit_bytes_slice(val_arg, tmp_counter, pre);
                            pre.push(IoStmt::BytesPush {
                                buf: IoArg::Var(buf_var.clone()),
                                ptr: IoArg::Var(p_var),
                                len: IoArg::Var(l_var),
                            });
                        }
                    }
                    FmtHint::Auto => match val_arg {
                        IoArg::Str(s) => {
                            let slen = s.len() as i64;
                            pre.push(IoStmt::BytesPush {
                                buf: IoArg::Var(buf_var.clone()),
                                ptr: IoArg::Str(s),
                                len: IoArg::Lit(slen),
                            });
                        }
                        IoArg::Lit(_) => {
                            pre.push(IoStmt::BytesPushI64 {
                                buf: IoArg::Var(buf_var.clone()),
                                val: val_arg,
                            });
                        }
                        IoArg::Var(_) => {
                            pre.push(IoStmt::Expr(IoExpr::ExtCall {
                                name: "__fmt_push".to_string(),
                                args: vec![IoArg::Var(buf_var.clone()), val_arg],
                            }));
                        }
                    },
                }
            }
        }
    }
    Ok(buf_var)
}

/// Desugars whitespace-separated non-short-circuiting infix expressions (`a + b * c`, `!x`)
/// and slice/bytes-handle shorthands into flat prefix SSA statements pushed onto `pre`.
/// Prefix expressions containing no infix operator tokens pass through untouched!
fn desugar_infix(
    toks: &[String],
    line_no: usize,
    state: Option<&StateSchema>,
    tmp_counter: &mut usize,
    pre: &mut Vec<IoStmt>,
) -> Result<Vec<String>, ParseError> {
    // Safe short-circuiting slice equality against string literal: `str_eq <ptr> <len> "<lit>"`
    if toks.len() == 4
        && toks[0] == "str_eq"
        && let Ok(IoArg::Str(lit)) = parse_io_arg(&toks[3], line_no)
    {
        let ptr_arg = parse_io_arg(&toks[1], line_no)?;
        let len_arg = parse_io_arg(&toks[2], line_no)?;
        let lit_len = lit.len() as i64;
        let len_ok = format!("__se_l_{}", *tmp_counter);
        let res_var = format!("__se_r_{}", *tmp_counter);
        *tmp_counter += 1;
        pre.push(IoStmt::Let {
            name: len_ok.clone(),
            expr: IoExpr::Bin {
                op: BinOp::Eq,
                a: len_arg,
                b: IoArg::Lit(lit_len),
            },
        });
        pre.push(IoStmt::Let {
            name: res_var.clone(),
            expr: IoExpr::Val(IoArg::Lit(0)),
        });
        let eq_expr = if lit_len == 0 {
            IoExpr::Val(IoArg::Lit(1))
        } else {
            IoExpr::MemEq {
                a: ptr_arg,
                b: IoArg::Str(lit),
                len: IoArg::Lit(lit_len),
            }
        };
        pre.push(IoStmt::If {
            cond: IoArg::Var(len_ok),
            body: vec![IoStmt::Set {
                name: res_var.clone(),
                expr: eq_expr,
            }],
            else_body: Vec::new(),
        });
        return Ok(vec![res_var]);
    }
    // Safe short-circuiting slice-vs-slice equality: `str_eq <p1> <l1> <p2> <l2>`
    if toks.len() == 5
        && toks[0] == "str_eq"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
    {
        let p1 = parse_io_arg(&toks[1], line_no)?;
        let l1 = parse_io_arg(&toks[2], line_no)?;
        let p2 = parse_io_arg(&toks[3], line_no)?;
        let l2 = parse_io_arg(&toks[4], line_no)?;
        let len_ok = format!("__se_l_{}", *tmp_counter);
        let is_zero = format!("__se_z_{}", *tmp_counter);
        let res_var = format!("__se_r_{}", *tmp_counter);
        *tmp_counter += 1;
        pre.push(IoStmt::Let {
            name: len_ok.clone(),
            expr: IoExpr::Bin {
                op: BinOp::Eq,
                a: l1.clone(),
                b: l2,
            },
        });
        pre.push(IoStmt::Let {
            name: res_var.clone(),
            expr: IoExpr::Val(IoArg::Lit(0)),
        });
        pre.push(IoStmt::If {
            cond: IoArg::Var(len_ok),
            body: vec![
                IoStmt::Let {
                    name: is_zero.clone(),
                    expr: IoExpr::Bin {
                        op: BinOp::Eq,
                        a: l1.clone(),
                        b: IoArg::Lit(0),
                    },
                },
                IoStmt::If {
                    cond: IoArg::Var(is_zero),
                    body: vec![IoStmt::Set {
                        name: res_var.clone(),
                        expr: IoExpr::Val(IoArg::Lit(1)),
                    }],
                    else_body: vec![IoStmt::Set {
                        name: res_var.clone(),
                        expr: IoExpr::MemEq {
                            a: p1,
                            b: p2,
                            len: l1,
                        },
                    }],
                },
            ],
            else_body: Vec::new(),
        });
        return Ok(vec![res_var]);
    }
    // Bytes-handle shorthand: `io_write <fd> <src_bytes>` (works as both statement and expression)
    if toks.len() == 3
        && toks[0] == "io_write"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[2], line_no), Ok(IoArg::Str(_)))
    {
        let src = parse_io_arg(&toks[2], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(src, tmp_counter, pre);
        return Ok(vec![
            "io_write".to_string(),
            toks[1].clone(),
            p_var,
            l_var,
        ]);
    }
    // Bytes-handle shorthand for 1-arg slice builtins: `<op> <bytes>` -> `<op> __bh_p __bh_l`
    if toks.len() == 2
        && matches!(
            toks[0].as_str(),
            "file_read"
                | "dir_list"
                | "dir_list_typed"
                | "path_stat"
                | "dir_create"
                | "path_remove"
                | "env_get"
                | "mem_crc32"
                | "mem_sha256"
                | "mem_compress"
                | "mem_decompress"
        )
        && infix_op(&toks[1]).is_none()
        && !matches!(parse_io_arg(&toks[1], line_no), Ok(IoArg::Str(_)))
    {
        let h = parse_io_arg(&toks[1], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(h, tmp_counter, pre);
        return Ok(vec![toks[0].clone(), p_var, l_var]);
    }
    // Bytes-handle shorthand for `file_write` / `file_append` / `path_rename`:
    // 3-token `(a_lit|a_buf, b_lit|b_buf)` -> canonical 4-arg `<op> <aptr> <alen> <bptr> <blen>`
    if toks.len() == 3
        && matches!(
            toks[0].as_str(),
            "file_write" | "file_append" | "path_rename"
        )
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
    {
        let a1 = parse_io_arg(&toks[1], line_no)?;
        let a2 = parse_io_arg(&toks[2], line_no)?;
        if !matches!((&a1, &a2), (IoArg::Str(_), IoArg::Str(_))) {
            let (pp, pl) = match a1 {
                IoArg::Str(ref s) => (toks[1].clone(), s.len().to_string()),
                h => emit_bytes_slice(h, tmp_counter, pre),
            };
            let (dp, dl) = match a2 {
                IoArg::Str(ref s) => (toks[2].clone(), s.len().to_string()),
                h => emit_bytes_slice(h, tmp_counter, pre),
            };
            return Ok(vec![toks[0].clone(), pp, pl, dp, dl]);
        }
    }
    // Bytes-handle shorthand for `re_compile <pat_buf> [flags]`
    if (toks.len() == 2 || toks.len() == 3)
        && toks[0] == "re_compile"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[1], line_no), Ok(IoArg::Str(_)))
    {
        let pat = parse_io_arg(&toks[1], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(pat, tmp_counter, pre);
        let flags_tok = if toks.len() == 3 {
            toks[2].clone()
        } else {
            "1".to_string()
        };
        return Ok(vec!["re_compile".to_string(), p_var, l_var, flags_tok]);
    }
    // Bytes-handle shorthand for `fd_open <path_buf> [flags]`
    if (toks.len() == 2 || toks.len() == 3)
        && toks[0] == "fd_open"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[1], line_no), Ok(IoArg::Str(_)))
    {
        let path = parse_io_arg(&toks[1], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(path, tmp_counter, pre);
        let flags_tok = if toks.len() == 3 {
            toks[2].clone()
        } else {
            "0".to_string()
        };
        return Ok(vec!["fd_open".to_string(), p_var, l_var, flags_tok]);
    }
    // Bytes-handle shorthand for `proc_exec <cmd_buf> [out_buf]`
    if (toks.len() == 2 || toks.len() == 3)
        && toks[0] == "proc_exec"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[1], line_no), Ok(IoArg::Str(_)))
    {
        let cmd = parse_io_arg(&toks[1], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(cmd, tmp_counter, pre);
        let out_tok = if toks.len() == 3 {
            toks[2].clone()
        } else {
            "0".to_string()
        };
        return Ok(vec!["proc_exec".to_string(), p_var, l_var, out_tok]);
    }
    // Bytes-handle shorthand for `re_match|re_find <re> <text_buf>`
    if toks.len() == 3
        && matches!(toks[0].as_str(), "re_match" | "re_find")
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[2], line_no), Ok(IoArg::Str(_)))
    {
        let src = parse_io_arg(&toks[2], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(src, tmp_counter, pre);
        return Ok(vec![toks[0].clone(), toks[1].clone(), p_var, l_var]);
    }
    // Bytes-handle shorthand for `tcp_connect <host_buf> <port>`
    if toks.len() == 3
        && toks[0] == "tcp_connect"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[1], line_no), Ok(IoArg::Str(_)))
    {
        let host = parse_io_arg(&toks[1], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(host, tmp_counter, pre);
        return Ok(vec![
            "tcp_connect".to_string(),
            p_var,
            l_var,
            toks[2].clone(),
        ]);
    }
    // Bytes-handle shorthand for 2-arg map key ops: `<op> <map> <key_buf>` -> `<op> <map> __bh_p __bh_l`
    if toks.len() == 3
        && matches!(
            toks[0].as_str(),
            "map_get_ptr" | "map_get_len" | "map_has" | "map_del"
        )
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[2], line_no), Ok(IoArg::Str(_)))
    {
        let kbuf = parse_io_arg(&toks[2], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(kbuf, tmp_counter, pre);
        return Ok(vec![toks[0].clone(), toks[1].clone(), p_var, l_var]);
    }
    // Bytes-handle shorthand for `map_get_i64 <map> <key_buf> [def]`
    if (toks.len() == 3 || toks.len() == 4)
        && toks[0] == "map_get_i64"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[2], line_no), Ok(IoArg::Str(_)))
    {
        let kbuf = parse_io_arg(&toks[2], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(kbuf, tmp_counter, pre);
        let def_tok = if toks.len() == 4 {
            toks[3].clone()
        } else {
            "0".to_string()
        };
        return Ok(vec![
            "map_get_i64".to_string(),
            toks[1].clone(),
            p_var,
            l_var,
            def_tok,
        ]);
    }
    // Bytes-handle shorthand for `map_add_i64 <map> <key_buf> <delta>`
    if toks.len() == 4
        && toks[0] == "map_add_i64"
        && !toks[1..].iter().any(|t| infix_op(t).is_some())
        && !matches!(parse_io_arg(&toks[2], line_no), Ok(IoArg::Str(_)))
    {
        let kbuf = parse_io_arg(&toks[2], line_no)?;
        let (p_var, l_var) = emit_bytes_slice(kbuf, tmp_counter, pre);
        return Ok(vec![
            "map_add_i64".to_string(),
            toks[1].clone(),
            p_var,
            l_var,
            toks[3].clone(),
        ]);
    }
    if toks.len() == 2 && toks[0] == "!" {
        return Ok(vec!["not".to_string(), toks[1].clone()]);
    }
    if toks.len() == 2 && toks[0] == "-" {
        return Ok(vec!["neg".to_string(), toks[1].clone()]);
    }
    if toks.len() < 3 {
        return Ok(toks.to_vec());
    }
    // Find the RIGHTMOST operator of LOWEST precedence at an interior position (1..len-1)
    // for exact standard left-associativity (`a - b - c` => `sub (sub a b) c`).
    let mut split: Option<(usize, u8, &'static str)> = None;
    for (idx, tok) in toks.iter().enumerate().take(toks.len() - 1).skip(1) {
        if let Some((prec, op_name)) = infix_op(tok)
            && split.is_none_or(|(_, best_prec, _)| prec <= best_prec)
        {
            split = Some((idx, prec, op_name));
        }
    }
    let Some((idx, _, op_name)) = split else {
        return Ok(toks.to_vec());
    };
    let lhs_toks = desugar_infix(&toks[..idx], line_no, state, tmp_counter, pre)?;
    let lhs_arg = if lhs_toks.len() == 1 {
        lhs_toks[0].clone()
    } else {
        let lhs_expr = parse_io_expr(&lhs_toks, line_no, state)?;
        let tmp = format!("__in_{}", *tmp_counter);
        *tmp_counter += 1;
        pre.push(IoStmt::Let {
            name: tmp.clone(),
            expr: lhs_expr,
        });
        tmp
    };
    let rhs_toks = desugar_infix(&toks[idx + 1..], line_no, state, tmp_counter, pre)?;
    let rhs_arg = if rhs_toks.len() == 1 {
        rhs_toks[0].clone()
    } else {
        let rhs_expr = parse_io_expr(&rhs_toks, line_no, state)?;
        let tmp = format!("__in_{}", *tmp_counter);
        *tmp_counter += 1;
        pre.push(IoStmt::Let {
            name: tmp.clone(),
            expr: rhs_expr,
        });
        tmp
    };
    Ok(vec![op_name.to_string(), lhs_arg, rhs_arg])
}

fn emit_bytes_slice(
    h: IoArg,
    tmp_counter: &mut usize,
    pre: &mut Vec<IoStmt>,
) -> (String, String) {
    let p_var = format!("__bh_p_{}", *tmp_counter);
    let l_var = format!("__bh_l_{}", *tmp_counter);
    *tmp_counter += 1;
    pre.push(IoStmt::Let {
        name: p_var.clone(),
        expr: IoExpr::BytesPtr { buf: h.clone() },
    });
    pre.push(IoStmt::Let {
        name: l_var.clone(),
        expr: IoExpr::BytesLen { buf: h },
    });
    (p_var, l_var)
}

fn is_assign_op(tok: &str) -> bool {
    matches!(
        tok,
        "=" | "+=" | "-=" | "*=" | "|=" | "&=" | "^=" | "<<=" | ">>="
    )
}

fn compound_bin_op(tok: &str) -> Option<BinOp> {
    match tok {
        "+=" => Some(BinOp::Add),
        "-=" => Some(BinOp::Sub),
        "*=" => Some(BinOp::Mul),
        "|=" => Some(BinOp::Or),
        "&=" => Some(BinOp::And),
        "^=" => Some(BinOp::Xor),
        "<<=" => Some(BinOp::Shl),
        ">>=" => Some(BinOp::Shr),
        _ => None,
    }
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn split_field_access(tok: &str) -> Option<(&str, &str)> {
    if tok.starts_with('"') || tok.starts_with('\'') {
        return None;
    }
    let (var, field) = tok.split_once('.')?;
    if field.contains('.') || !is_ident(var) || !is_ident(field) {
        return None;
    }
    Some((var, field))
}

/// Recursively desugars inline parenthesized sub-expressions `(op a b ...)` and `(a + b)` AND
/// struct field reads (`st.field`) into flat SSA temp bindings appended to `pre`.
fn desugar_parens(
    toks: &[String],
    line_no: usize,
    state: Option<&StateSchema>,
    tmp_counter: &mut usize,
    pre: &mut Vec<IoStmt>,
) -> Result<Vec<String>, ParseError> {
    let mut flat = Vec::with_capacity(toks.len());
    // For `psend <sys> <ref> <Proto>.<Variant> ...` and `pcall <sys> <from> <ref> <Proto>.<Variant> ...`,
    // keep `<Proto>.<Variant>` verbatim instead of lowering it to `__struct_get`.
    let proto_variant_flat_idx: Option<usize> = match toks.first().map(String::as_str) {
        Some("psend") => Some(3),
        Some("pcall") => Some(4),
        Some("thread_spawn") => Some(1),
        _ => None,
    };
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == ")" {
            return Err(ParseError {
                line: line_no,
                message: "unexpected `)` without matching `(`".into(),
            });
        }
        if toks[i] == "(" {
            let mut depth = 1usize;
            let mut j = i + 1;
            while j < toks.len() && depth > 0 {
                if toks[j] == "(" {
                    depth += 1;
                } else if toks[j] == ")" {
                    depth -= 1;
                }
                if depth > 0 {
                    j += 1;
                }
            }
            if depth != 0 {
                return Err(ParseError {
                    line: line_no,
                    message: "unclosed `(` in expression".into(),
                });
            }
            if j == i + 1 {
                return Err(ParseError {
                    line: line_no,
                    message: "empty `()` sub-expression".into(),
                });
            }
            let inner_in = desugar_expr(&toks[i + 1..j], line_no, state, tmp_counter, pre)?;
            let expr = parse_io_expr(&inner_in, line_no, state)?;
            let tmp = format!("__sub_{}", *tmp_counter);
            *tmp_counter += 1;
            pre.push(IoStmt::Let {
                name: tmp.clone(),
                expr,
            });
            flat.push(tmp);
            i = j + 1;
        } else if toks[i] == "if"
            && let Some(end_idx) = find_embedded_inline_if_end(toks, i)
        {
            let res_toks =
                desugar_expr(&toks[i..=end_idx], line_no, state, tmp_counter, pre)?;
            flat.extend(res_toks);
            i = end_idx + 1;
        } else if is_ident(&toks[i]) && i + 1 < toks.len() && toks[i + 1] == "[" {
            let var = toks[i].clone();
            let mut depth = 1usize;
            let mut j = i + 2;
            while j < toks.len() && depth > 0 {
                if toks[j] == "[" {
                    depth += 1;
                } else if toks[j] == "]" {
                    depth -= 1;
                }
                if depth > 0 {
                    j += 1;
                }
            }
            if depth != 0 || j == i + 2 {
                return Err(ParseError {
                    line: line_no,
                    message: format!("invalid array index `{var}[...]`"),
                });
            }
            let inner_in = desugar_expr(&toks[i + 2..j], line_no, state, tmp_counter, pre)?;
            let idx_arg = if inner_in.len() == 1 {
                parse_io_arg(&inner_in[0], line_no)?
            } else {
                let idx_expr = parse_io_expr(&inner_in, line_no, state)?;
                let idx_tmp = format!("__ai_{}", *tmp_counter);
                *tmp_counter += 1;
                pre.push(IoStmt::Let {
                    name: idx_tmp.clone(),
                    expr: idx_expr,
                });
                IoArg::Var(idx_tmp)
            };
            let tmp = format!("__ag_{}", *tmp_counter);
            *tmp_counter += 1;
            pre.push(IoStmt::Let {
                name: tmp.clone(),
                expr: IoExpr::ExtCall {
                    name: "__arr_get".to_string(),
                    args: vec![IoArg::Var(var), idx_arg],
                },
            });
            flat.push(tmp);
            i = j + 1;
        } else if proto_variant_flat_idx != Some(flat.len())
            && let Some((var, field)) = split_field_access(&toks[i])
        {
            let tmp = format!("__sf_{}", *tmp_counter);
            *tmp_counter += 1;
            pre.push(IoStmt::Let {
                name: tmp.clone(),
                expr: IoExpr::ExtCall {
                    name: "__struct_get".to_string(),
                    args: vec![IoArg::Var(var.to_string()), IoArg::Str(field.to_string())],
                },
            });
            flat.push(tmp);
            i += 1;
        } else if i > 0 && toks[i] == "clock_ns" {
            let tmp = format!("__sub_{}", *tmp_counter);
            *tmp_counter += 1;
            pre.push(IoStmt::Let {
                name: tmp.clone(),
                expr: IoExpr::ClockNs,
            });
            flat.push(tmp);
            i += 1;
        } else if i > 0 && toks[i] == "cpu_count" {
            let tmp = format!("__sub_{}", *tmp_counter);
            *tmp_counter += 1;
            pre.push(IoStmt::Let {
                name: tmp.clone(),
                expr: IoExpr::CpuCount,
            });
            flat.push(tmp);
            i += 1;
        } else {
            flat.push(toks[i].clone());
            i += 1;
        }
    }
    Ok(flat)
}

fn parse_if_chain(
    cond_toks: &[String],
    line_no: usize,
    lines: &[(usize, String)],
    pos: &mut usize,
    ctx: &mut IoParseCtx<'_>,
) -> Result<Vec<IoStmt>, ParseError> {
    let mut stmts = Vec::new();
    let flat_cond = desugar_expr(
        cond_toks,
        line_no,
        ctx.state,
        &mut ctx.tmp_counter,
        &mut stmts,
    )?;
    let cond = if flat_cond.len() == 1 {
        parse_io_arg(&flat_cond[0], line_no)?
    } else if !flat_cond.is_empty() {
        let cond_expr = parse_io_expr(&flat_cond, line_no, ctx.state)?;
        let tmp_name = format!("__cond_{}", ctx.tmp_counter);
        ctx.tmp_counter += 1;
        stmts.push(IoStmt::Let {
            name: tmp_name.clone(),
            expr: cond_expr,
        });
        IoArg::Var(tmp_name)
    } else {
        return Err(ParseError {
            line: line_no,
            message: "if/elif expects a condition expression".into(),
        });
    };
    let (body, term) = parse_io_stmts_until(lines, pos, true, true, ctx)?;
    let else_body = match term {
        BlockTerm::End => Vec::new(),
        BlockTerm::Else => {
            let (eb, _) = parse_io_stmts_until(lines, pos, true, false, ctx)?;
            eb
        }
        BlockTerm::Elif(elif_line, elif_toks) => {
            parse_if_chain(&elif_toks, elif_line, lines, pos, ctx)?
        }
    };
    stmts.push(IoStmt::If {
        cond,
        body,
        else_body,
    });
    Ok(stmts)
}

/// Parses `match <expr>\n  pat1 | pat2 => stmt1; stmt2\n  _ => ...\nend` into an `if/elif/else`
/// chain evaluating `<expr>` exactly once!
fn parse_match_block(
    expr_toks: &[String],
    line_no: usize,
    lines: &[(usize, String)],
    pos: &mut usize,
    ctx: &mut IoParseCtx<'_>,
) -> Result<Vec<IoStmt>, ParseError> {
    if expr_toks.is_empty() {
        return Err(ParseError {
            line: line_no,
            message: "match expects a scrutinee expression".into(),
        });
    }
    let mut out = Vec::new();
    let flat_in = desugar_expr(
        expr_toks,
        line_no,
        ctx.state,
        &mut ctx.tmp_counter,
        &mut out,
    )?;
    let scrut_expr = parse_io_expr(&flat_in, line_no, ctx.state)?;
    let scrut_var = format!("__match_{}", ctx.tmp_counter);
    ctx.tmp_counter += 1;
    out.push(IoStmt::Let {
        name: scrut_var.clone(),
        expr: scrut_expr,
    });

    // Collect arms until matching `end`.
    let mut arms: Vec<(usize, Vec<IoArg>, bool, Vec<IoStmt>)> = Vec::new();
    let mut found_end = false;
    while *pos < lines.len() {
        let (ln, raw) = &lines[*pos];
        let trimmed = raw.trim();
        *pos += 1;
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        if trimmed == "end" {
            found_end = true;
            break;
        }
        let Some((lhs_raw, rhs_raw)) = trimmed.split_once("=>") else {
            return Err(ParseError {
                line: *ln,
                message: format!("match arm expected `<pat> => <stmts>`, got `{trimmed}`"),
            });
        };
        let lhs = lhs_raw.trim();
        let mut is_wild = false;
        let mut pats = Vec::new();
        if lhs == "_" {
            is_wild = true;
        } else {
            for p_raw in lhs.split('|') {
                let pt = p_raw.trim();
                if pt == "_" {
                    is_wild = true;
                } else if !pt.is_empty() {
                    pats.push(parse_io_arg(pt, *ln)?);
                }
            }
        }
        let mut arm_lines: Vec<(usize, String)> = Vec::new();
        let rhs_trim = rhs_raw.trim();
        if !rhs_trim.is_empty() {
            for piece in split_semicolons(rhs_trim) {
                arm_lines.push((*ln, piece));
            }
        } else {
            // Multi-line arm body until next `=>` at depth 0 or `end` at depth 0.
            let mut inner_depth = 0usize;
            while *pos < lines.len() {
                let (bln, braw) = &lines[*pos];
                let bt = braw.trim();
                if inner_depth == 0 && (bt == "end" || bt.contains("=>")) {
                    break;
                }
                let mut ws = bt.split_whitespace();
                let f = ws.next().unwrap_or("");
                let is_a = ws.next().is_some_and(is_assign_op);
                if !is_a
                    && matches!(
                        f,
                        "if"
                            | "while"
                            | "for"
                            | "for_range"
                            | "for_tbl"
                            | "for_lines"
                            | "for_split"
                            | "for_runs"
                            | "match"
                            | "pmatch"
                            | "pmatch_env"
                    )
                {
                    inner_depth += 1;
                } else if !is_a && f == "end" {
                    inner_depth = inner_depth.saturating_sub(1);
                }
                arm_lines.push((*bln, braw.clone()));
                *pos += 1;
            }
        }
        let body = parse_io_subblock(&arm_lines, ctx)?;
        arms.push((*ln, pats, is_wild, body));
    }
    if !found_end {
        return Err(ParseError {
            line: line_no,
            message: "unclosed `match` block (missing `end`)".into(),
        });
    }

    // Fold arms right-to-left into nested `IoStmt::If`.
    let mut else_chain: Vec<IoStmt> = Vec::new();
    for (_ln, pats, is_wild, body) in arms.into_iter().rev() {
        if is_wild || pats.is_empty() {
            else_chain = body;
            continue;
        }
        let mut branch_pre = Vec::new();
        let mut cond_var: Option<String> = None;
        for pat in pats {
            let eq_tmp = format!("__meq_{}", ctx.tmp_counter);
            ctx.tmp_counter += 1;
            branch_pre.push(IoStmt::Let {
                name: eq_tmp.clone(),
                expr: IoExpr::Bin {
                    op: BinOp::Eq,
                    a: IoArg::Var(scrut_var.clone()),
                    b: pat,
                },
            });
            cond_var = Some(if let Some(prev) = cond_var {
                let or_tmp = format!("__mor_{}", ctx.tmp_counter);
                ctx.tmp_counter += 1;
                branch_pre.push(IoStmt::Let {
                    name: or_tmp.clone(),
                    expr: IoExpr::Bin {
                        op: BinOp::Or,
                        a: IoArg::Var(prev),
                        b: IoArg::Var(eq_tmp),
                    },
                });
                or_tmp
            } else {
                eq_tmp
            });
        }
        branch_pre.push(IoStmt::If {
            cond: IoArg::Var(cond_var.unwrap()),
            body,
            else_body: else_chain,
        });
        else_chain = branch_pre;
    }
    out.extend(else_chain);
    Ok(out)
}

fn strip_io_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut in_dq = false;
    let mut in_sq = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_dq || in_sq) && b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_dq
            && !in_sq
            && (b == b'#' || (b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/'))
        {
            return &raw[..i];
        }
        i += 1;
    }
    raw
}

fn has_top_level_arrow(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut in_dq = false;
    let mut in_sq = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_dq || in_sq) && b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_dq && !in_sq && b == b'=' && i + 1 < bytes.len() && bytes[i + 1] == b'>' {
            return true;
        }
        i += 1;
    }
    false
}

/// Parses `pmatch [@env] <tag_or_env_expr> <Proto>` (and `pmatch_env <env_expr> <Proto>`)
/// into a compile-time exhaustiveness check marker (`__pmatch_check`), optional payload/reply
/// destructuring with compile-time arity checking (`__pmatch_arity_check`), plus a zero-cost
/// `if/elif` chain over `__proto_tag(Proto, Variant)`.
fn parse_pmatch_block(
    expr_toks: &[String],
    line_no: usize,
    lines: &[(usize, String)],
    pos: &mut usize,
    ctx: &mut IoParseCtx<'_>,
    mut explicit_env: bool,
) -> Result<Vec<IoStmt>, ParseError> {
    let kw = if explicit_env { "pmatch_env" } else { "pmatch" };
    let head_slice = if !explicit_env && expr_toks.len() >= 3 && expr_toks[0] == "@env" {
        explicit_env = true;
        &expr_toks[1..]
    } else {
        expr_toks
    };
    if head_slice.len() < 2 {
        return Err(ParseError {
            line: line_no,
            message: if explicit_env {
                "pmatch @env expects: pmatch @env <env_expr> <Protocol>".into()
            } else {
                "pmatch expects: pmatch <tag_or_env_expr> <Protocol>".into()
            },
        });
    }
    let proto_name = head_slice.last().unwrap().clone();
    if !is_ident(&proto_name) {
        return Err(ParseError {
            line: line_no,
            message: format!("invalid protocol name `{proto_name}` in `{kw}`"),
        });
    }
    let head_toks = &head_slice[..head_slice.len() - 1];
    let mut out = Vec::new();
    let flat_in = desugar_expr(
        head_toks,
        line_no,
        ctx.state,
        &mut ctx.tmp_counter,
        &mut out,
    )?;
    let head_expr = parse_io_expr(&flat_in, line_no, ctx.state)?;
    let env_var = format!("__pmenv_{}", ctx.tmp_counter);
    let scrut_var = format!("__pmatch_{}", ctx.tmp_counter);
    ctx.tmp_counter += 1;

    struct ParsedPmatchArm {
        pats: Vec<String>,
        is_wild: bool,
        payload_binders: Vec<String>,
        reply_binders: Vec<String>,
        body: Vec<IoStmt>,
    }

    let mut arms: Vec<ParsedPmatchArm> = Vec::new();
    let mut check_args: Vec<IoArg> = vec![IoArg::Str(proto_name.clone()), IoArg::Lit(0)];
    let mut has_wildcard = false;
    let mut has_any_binders = false;
    let mut found_end = false;

    while *pos < lines.len() {
        let (ln, raw) = &lines[*pos];
        let code = strip_io_comment(raw).trim();
        *pos += 1;
        if code.is_empty() {
            continue;
        }
        if code == "end" {
            found_end = true;
            break;
        }
        let Some((lhs_raw, rhs_raw)) = code.split_once("=>") else {
            return Err(ParseError {
                line: *ln,
                message: format!("{kw} arm expected `<Variant> => <stmts>`, got `{code}`"),
            });
        };
        let lhs = lhs_raw.trim();
        let mut is_wild = false;
        let mut pats: Vec<String> = Vec::new();
        let mut payload_binders: Vec<String> = Vec::new();
        let mut reply_binders: Vec<String> = Vec::new();
        if lhs == "_" {
            if has_wildcard {
                return Err(ParseError {
                    line: *ln,
                    message: format!("duplicate wildcard `_` arm in `{kw}` on `{proto_name}`"),
                });
            }
            is_wild = true;
            has_wildcard = true;
        } else if !lhs.contains('|') {
            let pat_words: Vec<&str> = lhs.split_whitespace().collect();
            if pat_words.is_empty() {
                return Err(ParseError {
                    line: *ln,
                    message: format!("empty arm pattern in `{kw}` on `{proto_name}`"),
                });
            }
            let vtok = pat_words[0];
            let vname = if is_ident(vtok) {
                check_args.push(IoArg::Str(vtok.to_string()));
                vtok.to_string()
            } else if let Some((_p, v)) = split_field_access(vtok) {
                check_args.push(IoArg::Str(vtok.to_string()));
                v.to_string()
            } else {
                return Err(ParseError {
                    line: *ln,
                    message: format!(
                        "invalid variant pattern `{vtok}` in `{kw}` on `{proto_name}` (expected variant name or `_`)"
                    ),
                });
            };
            for &btok in &pat_words[1..] {
                has_any_binders = true;
                if let Some(rname) = btok.strip_prefix('@') {
                    if rname != "_" && !is_ident(rname) {
                        return Err(ParseError {
                            line: *ln,
                            message: format!(
                                "invalid reply binder `{btok}` in `{kw}` on `{proto_name}.{vname}` (expected `@ident` or `@_`)"
                            ),
                        });
                    }
                    if reply_binders.len() >= 2 {
                        return Err(ParseError {
                            line: *ln,
                            message: format!(
                                "too many reply binders in `{kw}` on `{proto_name}.{vname}` (at most 2: `@reply_aid @reply_id`)"
                            ),
                        });
                    }
                    reply_binders.push(rname.to_string());
                } else {
                    if !reply_binders.is_empty() {
                        return Err(ParseError {
                            line: *ln,
                            message: format!(
                                "payload binder `{btok}` cannot appear after `@reply` binder in `{kw}` on `{proto_name}.{vname}`"
                            ),
                        });
                    }
                    if btok != "_" && !is_ident(btok) {
                        return Err(ParseError {
                            line: *ln,
                            message: format!(
                                "invalid payload binder `{btok}` in `{kw}` on `{proto_name}.{vname}` (expected identifier or `_`)"
                            ),
                        });
                    }
                    if payload_binders.len() >= 2 {
                        return Err(ParseError {
                            line: *ln,
                            message: format!(
                                "too many payload binders in `{kw}` on `{proto_name}.{vname}` (protocol variants support at most 2 payload fields)"
                            ),
                        });
                    }
                    payload_binders.push(btok.to_string());
                }
            }
            pats.push(vname);
        } else {
            for p_raw in lhs.split('|') {
                let pt = p_raw.trim();
                if pt.is_empty() {
                    continue;
                }
                if pt == "_" {
                    if has_wildcard {
                        return Err(ParseError {
                            line: *ln,
                            message: format!(
                                "duplicate wildcard `_` arm in `{kw}` on `{proto_name}`"
                            ),
                        });
                    }
                    is_wild = true;
                    has_wildcard = true;
                } else if is_ident(pt) {
                    check_args.push(IoArg::Str(pt.to_string()));
                    pats.push(pt.to_string());
                } else if let Some((_p, v)) = split_field_access(pt) {
                    check_args.push(IoArg::Str(pt.to_string()));
                    pats.push(v.to_string());
                } else {
                    return Err(ParseError {
                        line: *ln,
                        message: format!(
                            "invalid variant pattern `{pt}` in `{kw}` on `{proto_name}` (expected variant name or `_`)"
                        ),
                    });
                }
            }
            if !is_wild && pats.is_empty() {
                return Err(ParseError {
                    line: *ln,
                    message: format!("empty arm pattern in `{kw}` on `{proto_name}`"),
                });
            }
        }

        let mut arm_lines: Vec<(usize, String)> = Vec::new();
        let rhs_trim = rhs_raw.trim();
        if !rhs_trim.is_empty() {
            for piece in split_semicolons(rhs_trim) {
                arm_lines.push((*ln, piece));
            }
        }
        // Collect any subsequent multi-line body lines until the next `=>` or `end` at depth 0.
        let mut inner_depth = 0usize;
        while *pos < lines.len() {
            let (bln, braw) = &lines[*pos];
            let bcode = strip_io_comment(braw).trim();
            if bcode.is_empty() {
                *pos += 1;
                continue;
            }
            if inner_depth == 0 && (bcode == "end" || has_top_level_arrow(bcode)) {
                break;
            }
            for piece in split_semicolons(bcode) {
                let pt = piece.trim();
                let mut ws = pt.split_whitespace();
                let f = ws.next().unwrap_or("");
                let is_a = ws.next().is_some_and(is_assign_op);
                let is_inline_if = f == "if"
                    && pt.split_whitespace().last() == Some("end")
                    && pt.split_whitespace().any(|t| t == "then");
                if !is_a
                    && !is_inline_if
                    && matches!(
                        f,
                        "if"
                            | "while"
                            | "for"
                            | "for_range"
                            | "for_tbl"
                            | "for_lines"
                            | "for_split"
                            | "for_runs"
                            | "match"
                            | "pmatch"
                            | "pmatch_env"
                    )
                {
                    inner_depth += 1;
                } else if !is_a && f == "end" {
                    inner_depth = inner_depth.saturating_sub(1);
                }
            }
            arm_lines.push((*bln, braw.clone()));
            *pos += 1;
        }

        let body = parse_io_subblock(&arm_lines, ctx)?;
        arms.push(ParsedPmatchArm {
            pats,
            is_wild,
            payload_binders,
            reply_binders,
            body,
        });
    }

    if !found_end {
        return Err(ParseError {
            line: line_no,
            message: format!("unclosed `{kw}` block (missing `end`)"),
        });
    }

    let use_env = explicit_env || has_any_binders;
    if use_env {
        out.push(IoStmt::Let {
            name: env_var.clone(),
            expr: head_expr,
        });
        out.push(IoStmt::Let {
            name: scrut_var.clone(),
            expr: IoExpr::VecGet {
                vec: IoArg::Var(env_var.clone()),
                idx: IoArg::Lit(0),
            },
        });
    } else {
        out.push(IoStmt::Let {
            name: scrut_var.clone(),
            expr: head_expr,
        });
    }

    check_args[1] = IoArg::Lit(if has_wildcard { 1 } else { 0 });
    out.push(IoStmt::Expr(IoExpr::ExtCall {
        name: "__pmatch_check".to_string(),
        args: check_args,
    }));

    // Separate optional wildcard fallback so arm ordering never drops non-wildcard arms.
    let mut else_chain: Vec<IoStmt> = Vec::new();
    let mut variant_arms: Vec<(Vec<String>, Vec<IoStmt>)> = Vec::new();
    for arm in arms {
        if arm.is_wild {
            else_chain = arm.body;
        } else {
            let mut full_body = Vec::new();
            if use_env && (!arm.payload_binders.is_empty() || !arm.reply_binders.is_empty()) {
                for (idx, bname) in arm.payload_binders.iter().enumerate() {
                    if bname != "_" {
                        full_body.push(IoStmt::Let {
                            name: bname.clone(),
                            expr: IoExpr::VecGet {
                                vec: IoArg::Var(env_var.clone()),
                                idx: IoArg::Lit((idx + 1) as i64),
                            },
                        });
                    }
                }
                for (idx, rname) in arm.reply_binders.iter().enumerate() {
                    if rname != "_" {
                        full_body.push(IoStmt::Let {
                            name: rname.clone(),
                            expr: IoExpr::VecGet {
                                vec: IoArg::Var(env_var.clone()),
                                idx: IoArg::Lit((idx + 3) as i64),
                            },
                        });
                    }
                }
                let vname = arm.pats.first().cloned().unwrap_or_default();
                full_body.push(IoStmt::Expr(IoExpr::ExtCall {
                    name: "__pmatch_arity_check".to_string(),
                    args: vec![
                        IoArg::Str(proto_name.clone()),
                        IoArg::Str(vname),
                        IoArg::Lit(arm.payload_binders.len() as i64),
                        IoArg::Lit(arm.reply_binders.len() as i64),
                        IoArg::Str(arm.payload_binders.first().cloned().unwrap_or_default()),
                        IoArg::Str(arm.payload_binders.get(1).cloned().unwrap_or_default()),
                    ],
                }));
            }
            full_body.extend(arm.body);
            variant_arms.push((arm.pats, full_body));
        }
    }

    for (pats, body) in variant_arms.into_iter().rev() {
        let mut branch_pre = Vec::new();
        let mut cond_var: Option<String> = None;
        for vname in pats {
            let tag_tmp = format!("__pmv_{}", ctx.tmp_counter);
            ctx.tmp_counter += 1;
            branch_pre.push(IoStmt::Let {
                name: tag_tmp.clone(),
                expr: IoExpr::ExtCall {
                    name: "__proto_tag".to_string(),
                    args: vec![IoArg::Str(proto_name.clone()), IoArg::Str(vname)],
                },
            });
            let eq_tmp = format!("__pmeq_{}", ctx.tmp_counter);
            ctx.tmp_counter += 1;
            branch_pre.push(IoStmt::Let {
                name: eq_tmp.clone(),
                expr: IoExpr::Bin {
                    op: BinOp::Eq,
                    a: IoArg::Var(scrut_var.clone()),
                    b: IoArg::Var(tag_tmp),
                },
            });
            cond_var = Some(if let Some(prev) = cond_var {
                let or_tmp = format!("__pmor_{}", ctx.tmp_counter);
                ctx.tmp_counter += 1;
                branch_pre.push(IoStmt::Let {
                    name: or_tmp.clone(),
                    expr: IoExpr::Bin {
                        op: BinOp::Or,
                        a: IoArg::Var(prev),
                        b: IoArg::Var(eq_tmp),
                    },
                });
                or_tmp
            } else {
                eq_tmp
            });
        }
        branch_pre.push(IoStmt::If {
            cond: IoArg::Var(cond_var.unwrap()),
            body,
            else_body: else_chain,
        });
        else_chain = branch_pre;
    }
    out.extend(else_chain);
    Ok(out)
}

fn parse_io_stmts_until(
    lines: &[(usize, String)],
    pos: &mut usize,
    expect_end: bool,
    allow_else: bool,
    ctx: &mut IoParseCtx<'_>,
) -> Result<(Vec<IoStmt>, BlockTerm), ParseError> {
    let mut out = Vec::new();
    while *pos < lines.len() {
        let (line_no, raw) = &lines[*pos];
        let toks = tokenize_io_line(raw).map_err(|m| ParseError {
            line: *line_no,
            message: m,
        })?;
        *pos += 1;
        if toks.is_empty() {
            continue;
        }
        let head = toks[0].as_str();
        // Check for indexed array assignment: `arr[idx...] =|+=|-=|*=||=|&=|^=|<<=|>>= rhs...`
        let arr_assign = if is_ident(head) && toks.len() >= 5 && toks[1] == "[" {
            let mut d = 1usize;
            let mut j = 2usize;
            while j < toks.len() && d > 0 {
                if toks[j] == "[" {
                    d += 1;
                } else if toks[j] == "]" {
                    d -= 1;
                }
                if d > 0 {
                    j += 1;
                }
            }
            if d == 0 && j + 2 < toks.len() && is_assign_op(toks[j + 1].as_str()) {
                Some(j)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(close_br) = arr_assign {
            let var = toks[0].clone();
            let op_tok = toks[close_br + 1].as_str();
            let idx_in = desugar_expr(
                &toks[2..close_br],
                *line_no,
                ctx.state,
                &mut ctx.tmp_counter,
                &mut out,
            )?;
            let idx_arg = if idx_in.len() == 1 {
                parse_io_arg(&idx_in[0], *line_no)?
            } else {
                let ie = parse_io_expr(&idx_in, *line_no, ctx.state)?;
                let it = format!("__ai_{}", ctx.tmp_counter);
                ctx.tmp_counter += 1;
                out.push(IoStmt::Let {
                    name: it.clone(),
                    expr: ie,
                });
                IoArg::Var(it)
            };
            let rhs_in = desugar_expr(
                &toks[close_br + 2..],
                *line_no,
                ctx.state,
                &mut ctx.tmp_counter,
                &mut out,
            )?;
            let rhs_expr = parse_io_expr(&rhs_in, *line_no, ctx.state)?;
            let mut val_arg = match rhs_expr {
                IoExpr::Val(a) => a,
                other => {
                    let vt = format!("__av_{}", ctx.tmp_counter);
                    ctx.tmp_counter += 1;
                    out.push(IoStmt::Let {
                        name: vt.clone(),
                        expr: other,
                    });
                    IoArg::Var(vt)
                }
            };
            let compound_op = compound_bin_op(op_tok);
            if let Some(bop) = compound_op {
                let old_tmp = format!("__ao_{}", ctx.tmp_counter);
                ctx.tmp_counter += 1;
                out.push(IoStmt::Let {
                    name: old_tmp.clone(),
                    expr: IoExpr::ExtCall {
                        name: "__arr_get".to_string(),
                        args: vec![IoArg::Var(var.clone()), idx_arg.clone()],
                    },
                });
                let upd_tmp = format!("__au_{}", ctx.tmp_counter);
                ctx.tmp_counter += 1;
                out.push(IoStmt::Let {
                    name: upd_tmp.clone(),
                    expr: IoExpr::Bin {
                        op: bop,
                        a: IoArg::Var(old_tmp),
                        b: val_arg,
                    },
                });
                val_arg = IoArg::Var(upd_tmp);
            }
            out.push(IoStmt::Expr(IoExpr::ExtCall {
                name: "__arr_set".to_string(),
                args: vec![IoArg::Var(var), idx_arg, val_arg],
            }));
            continue;
        }
        let is_assign = toks.len() >= 3 && is_assign_op(toks[1].as_str());
        if !is_assign && head == "end" {
            if expect_end {
                return Ok((out, BlockTerm::End));
            }
            continue;
        }
        if !is_assign && head == "else" {
            if !allow_else {
                return Err(ParseError {
                    line: *line_no,
                    message: "unexpected `else` without matching `if`".into(),
                });
            }
            if toks.len() == 1 {
                return Ok((out, BlockTerm::Else));
            }
            if toks.len() >= 3 && toks[1] == "if" {
                return Ok((out, BlockTerm::Elif(*line_no, toks[2..].to_vec())));
            }
            return Err(ParseError {
                line: *line_no,
                message: "expected `else` or `else if <cond>`".into(),
            });
        }
        if !is_assign && head == "elif" {
            if !allow_else {
                return Err(ParseError {
                    line: *line_no,
                    message: "unexpected `elif` without matching `if`".into(),
                });
            }
            if toks.len() < 2 {
                return Err(ParseError {
                    line: *line_no,
                    message: "elif expects: elif <cond> or elif <op> <a> [<b>]".into(),
                });
            }
            return Ok((out, BlockTerm::Elif(*line_no, toks[1..].to_vec())));
        }
        match if is_assign { "" } else { head } {
            "break" => out.push(IoStmt::Break),
            "continue" => out.push(IoStmt::Continue),
            "return" => {
                if toks.len() == 1 {
                    out.push(IoStmt::Return { expr: None });
                } else {
                    let mut pre = Vec::new();
                    let flat = desugar_expr(
                        &toks[1..],
                        *line_no,
                        ctx.state,
                        &mut ctx.tmp_counter,
                        &mut pre,
                    )?;
                    let expr = parse_io_expr(&flat, *line_no, ctx.state)?;
                    out.extend(pre);
                    out.push(IoStmt::Return { expr: Some(expr) });
                }
            }
            "exit" => {
                if toks.len() < 2 {
                    return Err(ParseError {
                        line: *line_no,
                        message: "exit expects: exit <code>".into(),
                    });
                }
                let mut pre = Vec::new();
                let flat = desugar_expr(
                    &toks[1..],
                    *line_no,
                    ctx.state,
                    &mut ctx.tmp_counter,
                    &mut pre,
                )?;
                out.extend(pre);
                let code = if flat.len() == 1 {
                    parse_io_arg(&flat[0], *line_no)?
                } else {
                    let expr = parse_io_expr(&flat, *line_no, ctx.state)?;
                    let tmp_name = format!("__exit_{}", ctx.tmp_counter);
                    ctx.tmp_counter += 1;
                    out.push(IoStmt::Let {
                        name: tmp_name.clone(),
                        expr,
                    });
                    IoArg::Var(tmp_name)
                };
                out.push(IoStmt::Exit { code });
            }
            "probe" => {
                if toks.len() < 2 {
                    return Err(ParseError {
                        line: *line_no,
                        message: "probe expects: probe \"<name>\" [a0] [a1]".into(),
                    });
                }
                let name = match parse_io_arg(&toks[1], *line_no)? {
                    IoArg::Str(s) if !s.is_empty() => s,
                    _ => {
                        return Err(ParseError {
                            line: *line_no,
                            message: "probe first argument must be a non-empty string literal (e.g. `probe \"kv_put\" key acks`)".into(),
                        });
                    }
                };
                let mut pre = Vec::new();
                let flat_p = if toks.len() > 2 {
                    desugar_parens(
                        &toks[2..],
                        *line_no,
                        ctx.state,
                        &mut ctx.tmp_counter,
                        &mut pre,
                    )?
                } else {
                    Vec::new()
                };
                if flat_p.len() > 2 {
                    return Err(ParseError {
                        line: *line_no,
                        message: format!(
                            "probe expects 0, 1, or 2 i64 arguments after probe name (wrap compound expressions in parentheses), got {}",
                            flat_p.len()
                        ),
                    });
                }
                out.extend(pre);
                let a0 = if !flat_p.is_empty() {
                    parse_io_arg(&flat_p[0], *line_no)?
                } else {
                    IoArg::Lit(0)
                };
                let a1 = if flat_p.len() >= 2 {
                    parse_io_arg(&flat_p[1], *line_no)?
                } else {
                    IoArg::Lit(0)
                };
                out.push(IoStmt::Probe { name, a0, a1 });
            }
            "assert" => {
                if toks.len() < 2 {
                    return Err(ParseError {
                        line: *line_no,
                        message: "assert expects: assert <cond>".into(),
                    });
                }
                let mut pre = Vec::new();
                let flat = desugar_expr(
                    &toks[1..],
                    *line_no,
                    ctx.state,
                    &mut ctx.tmp_counter,
                    &mut pre,
                )?;
                out.extend(pre);
                let n = ctx.tmp_counter;
                ctx.tmp_counter += 1;
                let cond_var = format!("__a_c_{n}");
                let cond_expr = if flat.len() == 1 {
                    IoExpr::Val(parse_io_arg(&flat[0], *line_no)?)
                } else {
                    parse_io_expr(&flat, *line_no, ctx.state)?
                };
                let fail_var = format!("__a_f_{n}");
                let msg = format!("ASSERT_FAIL:{}:assert failed\n", *line_no);
                let msg_len = msg.len() as i64;
                out.push(IoStmt::Let {
                    name: cond_var.clone(),
                    expr: cond_expr,
                });
                out.push(IoStmt::Let {
                    name: fail_var.clone(),
                    expr: IoExpr::Bin {
                        op: BinOp::Eq,
                        a: IoArg::Var(cond_var),
                        b: IoArg::Lit(0),
                    },
                });
                out.push(IoStmt::If {
                    cond: IoArg::Var(fail_var),
                    body: vec![
                        IoStmt::Expr(IoExpr::IoWrite {
                            fd: IoArg::Lit(2),
                            ptr: IoArg::Str(msg),
                            len: IoArg::Lit(msg_len),
                        }),
                        IoStmt::Return {
                            expr: Some(IoExpr::Val(IoArg::Lit(1))),
                        },
                    ],
                    else_body: Vec::new(),
                });
            }
            "assert_eq" | "assert_ne" => {
                let is_eq = head == "assert_eq";
                if toks.len() < 3 {
                    return Err(ParseError {
                        line: *line_no,
                        message: format!(
                            "{head} expects 2 arguments: {head} <got> <expected>"
                        ),
                    });
                }
                let mut pre = Vec::new();
                let flat_p = desugar_parens(
                    &toks[1..],
                    *line_no,
                    ctx.state,
                    &mut ctx.tmp_counter,
                    &mut pre,
                )?;
                if flat_p.len() != 2 {
                    return Err(ParseError {
                        line: *line_no,
                        message: format!(
                            "{head} expects 2 arguments (wrap multi-token expressions in parentheses, e.g. `{head} (add 2 3) 5`), got {} tokens",
                            flat_p.len()
                        ),
                    });
                }
                out.extend(pre);
                let lhs_arg = parse_io_arg(&flat_p[0], *line_no)?;
                let rhs_arg = parse_io_arg(&flat_p[1], *line_no)?;
                let n = ctx.tmp_counter;
                ctx.tmp_counter += 1;
                let lhs_var = format!("__a_lhs_{n}");
                let rhs_var = format!("__a_rhs_{n}");
                let cmp_var = format!("__a_cmp_{n}");
                let buf_var = format!("__a_buf_{n}");
                let ptr_var = format!("__a_ptr_{n}");
                let len_var = format!("__a_len_{n}");
                let (fail_op, prefix, sep) = if is_eq {
                    (
                        BinOp::Ne,
                        format!("ASSERT_FAIL:{}:assert_eq failed: got ", *line_no),
                        " != expected ".to_string(),
                    )
                } else {
                    (
                        BinOp::Eq,
                        format!("ASSERT_FAIL:{}:assert_ne failed: got ", *line_no),
                        " == ".to_string(),
                    )
                };
                let prefix_len = prefix.len() as i64;
                let sep_len = sep.len() as i64;
                out.push(IoStmt::Let {
                    name: lhs_var.clone(),
                    expr: IoExpr::Val(lhs_arg),
                });
                out.push(IoStmt::Let {
                    name: rhs_var.clone(),
                    expr: IoExpr::Val(rhs_arg),
                });
                out.push(IoStmt::Let {
                    name: cmp_var.clone(),
                    expr: IoExpr::Bin {
                        op: fail_op,
                        a: IoArg::Var(lhs_var.clone()),
                        b: IoArg::Var(rhs_var.clone()),
                    },
                });
                out.push(IoStmt::If {
                    cond: IoArg::Var(cmp_var),
                    body: vec![
                        IoStmt::Let {
                            name: buf_var.clone(),
                            expr: IoExpr::BytesNew {
                                cap: IoArg::Lit(128),
                            },
                        },
                        IoStmt::BytesPush {
                            buf: IoArg::Var(buf_var.clone()),
                            ptr: IoArg::Str(prefix),
                            len: IoArg::Lit(prefix_len),
                        },
                        IoStmt::BytesPushI64 {
                            buf: IoArg::Var(buf_var.clone()),
                            val: IoArg::Var(lhs_var),
                        },
                        IoStmt::BytesPush {
                            buf: IoArg::Var(buf_var.clone()),
                            ptr: IoArg::Str(sep),
                            len: IoArg::Lit(sep_len),
                        },
                        IoStmt::BytesPushI64 {
                            buf: IoArg::Var(buf_var.clone()),
                            val: IoArg::Var(rhs_var),
                        },
                        IoStmt::BytesPushU8 {
                            buf: IoArg::Var(buf_var.clone()),
                            byte: IoArg::Lit(10),
                        },
                        IoStmt::Let {
                            name: ptr_var.clone(),
                            expr: IoExpr::BytesPtr {
                                buf: IoArg::Var(buf_var.clone()),
                            },
                        },
                        IoStmt::Let {
                            name: len_var.clone(),
                            expr: IoExpr::BytesLen {
                                buf: IoArg::Var(buf_var),
                            },
                        },
                        IoStmt::Expr(IoExpr::IoWrite {
                            fd: IoArg::Lit(2),
                            ptr: IoArg::Var(ptr_var),
                            len: IoArg::Var(len_var),
                        }),
                        IoStmt::Return {
                            expr: Some(IoExpr::Val(IoArg::Lit(1))),
                        },
                    ],
                    else_body: Vec::new(),
                });
            }
            "while" => {
                if toks.len() < 2 {
                    return Err(ParseError {
                        line: *line_no,
                        message: "while expects a condition expression".into(),
                    });
                }
                let mut pre = Vec::new();
                let flat_cond = desugar_expr(
                    &toks[1..],
                    *line_no,
                    ctx.state,
                    &mut ctx.tmp_counter,
                    &mut pre,
                )?;
                if flat_cond.len() == 1 && pre.is_empty() {
                    let cond = parse_io_arg(&flat_cond[0], *line_no)?;
                    let (body, _) = parse_io_stmts_until(lines, pos, true, false, ctx)?;
                    out.push(IoStmt::While { cond, body });
                } else {
                    let cond_expr = parse_io_expr(&flat_cond, *line_no, ctx.state)?;
                    let tmp_name = format!("__while_{}", ctx.tmp_counter);
                    ctx.tmp_counter += 1;
                    let (user_body, _) = parse_io_stmts_until(lines, pos, true, false, ctx)?;
                    // Evaluate the condition at the TOP of a `while 1` loop so `continue`
                    // always re-checks the loop condition instead of reading a stale flag!
                    let mut body = pre;
                    body.push(IoStmt::Let {
                        name: tmp_name.clone(),
                        expr: cond_expr,
                    });
                    let not_name = format!("__while_not_{}", ctx.tmp_counter);
                    ctx.tmp_counter += 1;
                    body.push(IoStmt::Let {
                        name: not_name.clone(),
                        expr: IoExpr::Un {
                            op: crate::UnOp::Not,
                            a: IoArg::Var(tmp_name),
                        },
                    });
                    body.push(IoStmt::If {
                        cond: IoArg::Var(not_name),
                        body: vec![IoStmt::Break],
                        else_body: Vec::new(),
                    });
                    body.extend(user_body);
                    out.push(IoStmt::While {
                        cond: IoArg::Lit(1),
                        body,
                    });
                }
            }
            "if" => {
                if toks.len() >= 6
                    && toks.last().map(String::as_str) == Some("end")
                    && toks.iter().any(|t| t == "then")
                {
                    let flat = desugar_expr(
                        &toks,
                        *line_no,
                        ctx.state,
                        &mut ctx.tmp_counter,
                        &mut out,
                    )?;
                    let expr = parse_io_expr(&flat, *line_no, ctx.state)?;
                    out.push(IoStmt::Expr(expr));
                } else {
                    let chain = parse_if_chain(&toks[1..], *line_no, lines, pos, ctx)?;
                    out.extend(chain);
                }
            }
            "set" => {
                if toks.len() < 3 {
                    return Err(ParseError {
                        line: *line_no,
                        message: "set expects: set <var> <expr...>".into(),
                    });
                }
                let name = toks[1].clone();
                let rhs = desugar_expr(
                    &toks[2..],
                    *line_no,
                    ctx.state,
                    &mut ctx.tmp_counter,
                    &mut out,
                )?;
                let expr = parse_io_expr(&rhs, *line_no, ctx.state)?;
                out.push(IoStmt::Set { name, expr });
            }
            "match" => {
                let stmts = parse_match_block(&toks[1..], *line_no, lines, pos, ctx)?;
                out.extend(stmts);
            }
            "pmatch" => {
                let stmts = parse_pmatch_block(&toks[1..], *line_no, lines, pos, ctx, false)?;
                out.extend(stmts);
            }
            "pmatch_env" => {
                let stmts = parse_pmatch_block(&toks[1..], *line_no, lines, pos, ctx, true)?;
                out.extend(stmts);
            }
            "print" | "println" => {
                let append_nl = head == "println";
                if toks.len() == 1 {
                    if append_nl {
                        out.push(IoStmt::Expr(IoExpr::IoWrite {
                            fd: IoArg::Lit(1),
                            ptr: IoArg::Str("\n".to_string()),
                            len: IoArg::Lit(1),
                        }));
                    } else {
                        return Err(ParseError {
                            line: *line_no,
                            message: "print expects an argument".into(),
                        });
                    }
                } else if toks.len() == 2 && toks[1].starts_with('"') && toks[1].ends_with('"') {
                    let inner = &toks[1][1..toks[1].len() - 1];
                    if !inner.contains('{') && !inner.contains('}') {
                        let mut s = inner.to_string();
                        if append_nl {
                            s.push('\n');
                        }
                        let slen = s.len() as i64;
                        out.push(IoStmt::Expr(IoExpr::IoWrite {
                            fd: IoArg::Lit(1),
                            ptr: IoArg::Str(s),
                            len: IoArg::Lit(slen),
                        }));
                    } else {
                        let buf_var = desugar_fmt_template(
                            &toks[1],
                            append_nl,
                            *line_no,
                            ctx.state,
                            &mut ctx.tmp_counter,
                            &mut out,
                        )?;
                        let (p_var, l_var) = emit_bytes_slice(
                            IoArg::Var(buf_var),
                            &mut ctx.tmp_counter,
                            &mut out,
                        );
                        out.push(IoStmt::Expr(IoExpr::IoWrite {
                            fd: IoArg::Lit(1),
                            ptr: IoArg::Var(p_var),
                            len: IoArg::Var(l_var),
                        }));
                    }
                } else {
                    let rhs_in = desugar_expr(
                        &toks[1..],
                        *line_no,
                        ctx.state,
                        &mut ctx.tmp_counter,
                        &mut out,
                    )?;
                    let rhs_expr = parse_io_expr(&rhs_in, *line_no, ctx.state)?;
                    let val_arg = match rhs_expr {
                        IoExpr::Val(a) => a,
                        other => {
                            let tmp = format!("__pr_{}", ctx.tmp_counter);
                            ctx.tmp_counter += 1;
                            out.push(IoStmt::Let {
                                name: tmp.clone(),
                                expr: other,
                            });
                            IoArg::Var(tmp)
                        }
                    };
                    if let IoArg::Var(ref v) = val_arg
                        && v.starts_with("__fmt_")
                    {
                        if append_nl {
                            out.push(IoStmt::BytesPushU8 {
                                buf: val_arg.clone(),
                                byte: IoArg::Lit(10),
                            });
                        }
                        let (p_var, l_var) =
                            emit_bytes_slice(val_arg, &mut ctx.tmp_counter, &mut out);
                        out.push(IoStmt::Expr(IoExpr::IoWrite {
                            fd: IoArg::Lit(1),
                            ptr: IoArg::Var(p_var),
                            len: IoArg::Var(l_var),
                        }));
                    } else {
                        let buf_var = format!("__prb_{}", ctx.tmp_counter);
                        ctx.tmp_counter += 1;
                        out.push(IoStmt::Let {
                            name: buf_var.clone(),
                            expr: IoExpr::BytesNew {
                                cap: IoArg::Lit(64),
                            },
                        });
                        match val_arg {
                            IoArg::Str(s) => {
                                let slen = s.len() as i64;
                                out.push(IoStmt::BytesPush {
                                    buf: IoArg::Var(buf_var.clone()),
                                    ptr: IoArg::Str(s),
                                    len: IoArg::Lit(slen),
                                });
                            }
                            IoArg::Lit(_) => {
                                out.push(IoStmt::BytesPushI64 {
                                    buf: IoArg::Var(buf_var.clone()),
                                    val: val_arg,
                                });
                            }
                            IoArg::Var(_) => {
                                out.push(IoStmt::Expr(IoExpr::ExtCall {
                                    name: "__fmt_push".to_string(),
                                    args: vec![IoArg::Var(buf_var.clone()), val_arg],
                                }));
                            }
                        }
                        if append_nl {
                            out.push(IoStmt::BytesPushU8 {
                                buf: IoArg::Var(buf_var.clone()),
                                byte: IoArg::Lit(10),
                            });
                        }
                        let (p_var, l_var) = emit_bytes_slice(
                            IoArg::Var(buf_var),
                            &mut ctx.tmp_counter,
                            &mut out,
                        );
                        out.push(IoStmt::Expr(IoExpr::IoWrite {
                            fd: IoArg::Lit(1),
                            ptr: IoArg::Var(p_var),
                            len: IoArg::Var(l_var),
                        }));
                    }
                }
            }
            "" => {
                // Assignment / compound assignment / typed local / struct field write.
                let lhs = toks[0].as_str();
                let op_tok = toks[1].as_str();
                let rhs_in = desugar_expr(
                    &toks[2..],
                    *line_no,
                    ctx.state,
                    &mut ctx.tmp_counter,
                    &mut out,
                )?;
                let rhs_expr = parse_io_expr(&rhs_in, *line_no, ctx.state)?;
                let compound_op = compound_bin_op(op_tok);
                if let Some((var, field)) = split_field_access(lhs) {
                    let mut val_arg = match rhs_expr {
                        IoExpr::Val(a) => a,
                        other => {
                            let tmp = format!("__sv_{}", ctx.tmp_counter);
                            ctx.tmp_counter += 1;
                            out.push(IoStmt::Let {
                                name: tmp.clone(),
                                expr: other,
                            });
                            IoArg::Var(tmp)
                        }
                    };
                    if let Some(bop) = compound_op {
                        let old_tmp = format!("__so_{}", ctx.tmp_counter);
                        ctx.tmp_counter += 1;
                        out.push(IoStmt::Let {
                            name: old_tmp.clone(),
                            expr: IoExpr::ExtCall {
                                name: "__struct_get".to_string(),
                                args: vec![
                                    IoArg::Var(var.to_string()),
                                    IoArg::Str(field.to_string()),
                                ],
                            },
                        });
                        let upd_tmp = format!("__su_{}", ctx.tmp_counter);
                        ctx.tmp_counter += 1;
                        out.push(IoStmt::Let {
                            name: upd_tmp.clone(),
                            expr: IoExpr::Bin {
                                op: bop,
                                a: IoArg::Var(old_tmp),
                                b: val_arg,
                            },
                        });
                        val_arg = IoArg::Var(upd_tmp);
                    }
                    out.push(IoStmt::Expr(IoExpr::ExtCall {
                        name: "__struct_set".to_string(),
                        args: vec![
                            IoArg::Var(var.to_string()),
                            IoArg::Str(field.to_string()),
                            val_arg,
                        ],
                    }));
                } else if let Some((vname, sname)) = lhs.split_once(':') {
                    if compound_op.is_some() || !is_ident(vname) {
                        return Err(ParseError {
                            line: *line_no,
                            message: format!("invalid typed binding `{lhs} {op_tok} ...`"),
                        });
                    }
                    let val_arg = match rhs_expr {
                        IoExpr::Val(a) => a,
                        other => {
                            let tmp = format!("__sc_{}", ctx.tmp_counter);
                            ctx.tmp_counter += 1;
                            out.push(IoStmt::Let {
                                name: tmp.clone(),
                                expr: other,
                            });
                            IoArg::Var(tmp)
                        }
                    };
                    if let Some(proto_name) = crate::parse_actor_ref_type(sname) {
                        out.push(IoStmt::Let {
                            name: vname.to_string(),
                            expr: IoExpr::ExtCall {
                                name: "__proto_cast".to_string(),
                                args: vec![IoArg::Str(proto_name.to_string()), val_arg],
                            },
                        });
                    } else if sname.starts_with("ActorRef<") || sname.starts_with("Ref<") {
                        return Err(ParseError {
                            line: *line_no,
                            message: format!(
                                "invalid actor reference type `{sname}` (expected `ActorRef<Proto>` or `Ref<Proto>`)"
                            ),
                        });
                    } else if is_ident(sname) {
                        out.push(IoStmt::Let {
                            name: vname.to_string(),
                            expr: IoExpr::ExtCall {
                                name: "__struct_cast".to_string(),
                                args: vec![IoArg::Str(sname.to_string()), val_arg],
                            },
                        });
                    } else {
                        return Err(ParseError {
                            line: *line_no,
                            message: format!("invalid typed binding `{lhs} {op_tok} ...`"),
                        });
                    }
                } else if let Some(bop) = compound_op {
                    let rhs_arg = match rhs_expr {
                        IoExpr::Val(a) => a,
                        other => {
                            let tmp = format!("__ca_{}", ctx.tmp_counter);
                            ctx.tmp_counter += 1;
                            out.push(IoStmt::Let {
                                name: tmp.clone(),
                                expr: other,
                            });
                            IoArg::Var(tmp)
                        }
                    };
                    out.push(IoStmt::Set {
                        name: lhs.to_string(),
                        expr: IoExpr::Bin {
                            op: bop,
                            a: IoArg::Var(lhs.to_string()),
                            b: rhs_arg,
                        },
                    });
                } else {
                    out.push(IoStmt::Let {
                        name: lhs.to_string(),
                        expr: rhs_expr,
                    });
                }
            }
            _ => {
                if find_top_level_short_circuit(&toks).is_some() {
                    let rhs = desugar_expr(
                        &toks,
                        *line_no,
                        ctx.state,
                        &mut ctx.tmp_counter,
                        &mut out,
                    )?;
                    let expr = parse_io_expr(&rhs, *line_no, ctx.state)?;
                    out.push(IoStmt::Expr(expr));
                    continue;
                }
                let flat = desugar_parens(
                    &toks,
                    *line_no,
                    ctx.state,
                    &mut ctx.tmp_counter,
                    &mut out,
                )?;
                let fhead = flat[0].as_str();
                let fis_assign = flat.len() >= 3 && flat[1] == "=";
                match if fis_assign { "" } else { fhead } {
                    "for" | "for_range" => {
                        let (var, start, end) = if flat.len() == 4 && flat[2] == "in" {
                            let Some((s_str, e_str)) = flat[3].split_once("..") else {
                                return Err(ParseError {
                                    line: *line_no,
                                    message: "for expects: for <var> <start> <end> OR for <var> in <start>..<end>".into(),
                                });
                            };
                            (
                                flat[1].clone(),
                                parse_io_arg(s_str, *line_no)?,
                                parse_io_arg(e_str, *line_no)?,
                            )
                        } else if flat.len() == 5
                            && flat[2] == "in"
                            && let Some(s_str) = flat[3].strip_suffix("..")
                        {
                            (
                                flat[1].clone(),
                                parse_io_arg(s_str, *line_no)?,
                                parse_io_arg(&flat[4], *line_no)?,
                            )
                        } else if flat.len() == 4 {
                            (
                                flat[1].clone(),
                                parse_io_arg(&flat[2], *line_no)?,
                                parse_io_arg(&flat[3], *line_no)?,
                            )
                        } else {
                            return Err(ParseError {
                                line: *line_no,
                                message: "for_range expects: for_range <var> <start> <end> OR for <var> in <start>..<end>".into(),
                            });
                        };
                        let (body, _) = parse_io_stmts_until(lines, pos, true, false, ctx)?;
                        out.push(IoStmt::ForRange {
                            var,
                            start,
                            end,
                            body,
                        });
                    }
                    "for_lines" | "for_split" => {
                        let is_lines = fhead == "for_lines";
                        if flat.len() < 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: if is_lines {
                                    "for_lines expects: for_lines <p> <l> [in] <bytes> OR <ptr> <len>"
                                        .into()
                                } else {
                                    "for_split expects: for_split <p> <l> [in] <bytes> <delim> OR <ptr> <len> <delim>"
                                        .into()
                                },
                            });
                        }
                        let pvar = flat[1].clone();
                        let lvar = flat[2].clone();
                        let rest = if flat.get(3).map(String::as_str) == Some("in") {
                            &flat[4..]
                        } else {
                            &flat[3..]
                        };
                        let (base_expr, end_expr, delim_arg) = if is_lines {
                            match rest {
                                [buf_s] => {
                                    let b = parse_io_arg(buf_s, *line_no)?;
                                    (
                                        IoExpr::BytesPtr { buf: b.clone() },
                                        IoExpr::BytesLen { buf: b },
                                        IoArg::Lit(10),
                                    )
                                }
                                [ptr_s, len_s] => (
                                    IoExpr::Val(parse_io_arg(ptr_s, *line_no)?),
                                    IoExpr::Val(parse_io_arg(len_s, *line_no)?),
                                    IoArg::Lit(10),
                                ),
                                _ => {
                                    return Err(ParseError {
                                        line: *line_no,
                                        message: "for_lines expects: for_lines <p> <l> [in] <bytes> OR <ptr> <len>"
                                            .into(),
                                    });
                                }
                            }
                        } else {
                            match rest {
                                [buf_s, del_s] => {
                                    let b = parse_io_arg(buf_s, *line_no)?;
                                    let d = parse_io_arg(del_s, *line_no)?;
                                    (
                                        IoExpr::BytesPtr { buf: b.clone() },
                                        IoExpr::BytesLen { buf: b },
                                        d,
                                    )
                                }
                                [ptr_s, len_s, del_s] => (
                                    IoExpr::Val(parse_io_arg(ptr_s, *line_no)?),
                                    IoExpr::Val(parse_io_arg(len_s, *line_no)?),
                                    parse_io_arg(del_s, *line_no)?,
                                ),
                                _ => {
                                    return Err(ParseError {
                                        line: *line_no,
                                        message: "for_split expects: for_split <p> <l> [in] <bytes> <delim> OR <ptr> <len> <delim>"
                                            .into(),
                                    });
                                }
                            }
                        };
                        let (user_body, _) = parse_io_stmts_until(lines, pos, true, false, ctx)?;
                        ctx.tmp_counter += 1;
                        let id = ctx.tmp_counter;
                        let v_base = format!("__fs_base_{id}");
                        let v_end = format!("__fs_end_{id}");
                        let v_pos = format!("__fs_pos_{id}");
                        let v_done = format!("__fs_done_{id}");
                        let v_rem = format!("__fs_rem_{id}");
                        let v_hit = format!("__fs_hit_{id}");
                        let v_found = format!("__fs_found_{id}");
                        let v_n1 = format!("__fs_n1_{id}");
                        out.push(IoStmt::Let {
                            name: v_base.clone(),
                            expr: base_expr,
                        });
                        out.push(IoStmt::Let {
                            name: v_end.clone(),
                            expr: end_expr,
                        });
                        let delim_use = match delim_arg {
                            IoArg::Lit(_) => delim_arg,
                            other => {
                                let v_del = format!("__fs_del_{id}");
                                out.push(IoStmt::Let {
                                    name: v_del.clone(),
                                    expr: IoExpr::Val(other),
                                });
                                IoArg::Var(v_del)
                            }
                        };
                        out.push(IoStmt::Let {
                            name: v_pos.clone(),
                            expr: IoExpr::Val(IoArg::Lit(0)),
                        });
                        let mut loop_body = vec![
                            IoStmt::Let {
                                name: v_done.clone(),
                                expr: IoExpr::Bin {
                                    op: crate::BinOp::Ge,
                                    a: IoArg::Var(v_pos.clone()),
                                    b: IoArg::Var(v_end.clone()),
                                },
                            },
                            IoStmt::If {
                                cond: IoArg::Var(v_done),
                                body: vec![IoStmt::Break],
                                else_body: Vec::new(),
                            },
                            IoStmt::Let {
                                name: pvar.clone(),
                                expr: IoExpr::Bin {
                                    op: crate::BinOp::Add,
                                    a: IoArg::Var(v_base),
                                    b: IoArg::Var(v_pos.clone()),
                                },
                            },
                            IoStmt::Let {
                                name: v_rem.clone(),
                                expr: IoExpr::Bin {
                                    op: crate::BinOp::Sub,
                                    a: IoArg::Var(v_end.clone()),
                                    b: IoArg::Var(v_pos.clone()),
                                },
                            },
                            IoStmt::Let {
                                name: v_hit.clone(),
                                expr: IoExpr::MemFindU8 {
                                    ptr: IoArg::Var(pvar),
                                    len: IoArg::Var(v_rem.clone()),
                                    byte: delim_use,
                                },
                            },
                            IoStmt::Let {
                                name: lvar.clone(),
                                expr: IoExpr::Val(IoArg::Var(v_rem)),
                            },
                            IoStmt::Let {
                                name: v_found.clone(),
                                expr: IoExpr::Bin {
                                    op: crate::BinOp::Ge,
                                    a: IoArg::Var(v_hit.clone()),
                                    b: IoArg::Lit(0),
                                },
                            },
                            IoStmt::If {
                                cond: IoArg::Var(v_found),
                                body: vec![
                                    IoStmt::Set {
                                        name: lvar,
                                        expr: IoExpr::Val(IoArg::Var(v_hit.clone())),
                                    },
                                    IoStmt::Let {
                                        name: v_n1.clone(),
                                        expr: IoExpr::Bin {
                                            op: crate::BinOp::Add,
                                            a: IoArg::Var(v_pos.clone()),
                                            b: IoArg::Var(v_hit),
                                        },
                                    },
                                    IoStmt::Set {
                                        name: v_pos.clone(),
                                        expr: IoExpr::Bin {
                                            op: crate::BinOp::Add,
                                            a: IoArg::Var(v_n1),
                                            b: IoArg::Lit(1),
                                        },
                                    },
                                ],
                                else_body: vec![IoStmt::Set {
                                    name: v_pos,
                                    expr: IoExpr::Val(IoArg::Var(v_end)),
                                }],
                            },
                        ];
                        loop_body.extend(user_body);
                        out.push(IoStmt::While {
                            cond: IoArg::Lit(1),
                            body: loop_body,
                        });
                    }
                    "for_runs" => {
                        if flat.len() < 5 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "for_runs expects: for_runs <p> <l> in <bytes> <LUT> OR for_runs <p> <l> in <ptr> <len> <LUT>"
                                    .into(),
                            });
                        }
                        let pvar = flat[1].clone();
                        let lvar = flat[2].clone();
                        let rest = if flat.get(3).map(String::as_str) == Some("in") {
                            &flat[4..]
                        } else {
                            &flat[3..]
                        };
                        let (base_expr, end_expr, lut_name) = match rest {
                            [src_s, lut_s] => {
                                let src_arg = parse_io_arg(src_s, *line_no)?;
                                match src_arg {
                                    IoArg::Str(ref s) => {
                                        let slen = s.len() as i64;
                                        (
                                            IoExpr::Val(src_arg),
                                            IoExpr::Val(IoArg::Lit(slen)),
                                            lut_s.clone(),
                                        )
                                    }
                                    b => (
                                        IoExpr::BytesPtr { buf: b.clone() },
                                        IoExpr::BytesLen { buf: b },
                                        lut_s.clone(),
                                    ),
                                }
                            }
                            [ptr_s, len_s, lut_s] => (
                                IoExpr::Val(parse_io_arg(ptr_s, *line_no)?),
                                IoExpr::Val(parse_io_arg(len_s, *line_no)?),
                                lut_s.clone(),
                            ),
                            _ => {
                                return Err(ParseError {
                                    line: *line_no,
                                    message: "for_runs expects: for_runs <p> <l> in <bytes> <LUT> OR for_runs <p> <l> in <ptr> <len> <LUT>"
                                        .into(),
                                });
                            }
                        };
                        let not_lut_name = ensure_inverted_lut(ctx.consts, &lut_name, *line_no)?;
                        let (user_body, _) = parse_io_stmts_until(lines, pos, true, false, ctx)?;
                        ctx.tmp_counter += 1;
                        let id = ctx.tmp_counter;
                        let v_base = format!("__fr_base_{id}");
                        let v_end = format!("__fr_end_{id}");
                        let v_pos = format!("__fr_pos_{id}");
                        let v_rem = format!("__fr_rem_{id}");
                        let v_done = format!("__fr_done_{id}");
                        let v_cur = format!("__fr_cur_{id}");
                        let v_d = format!("__fr_d_{id}");
                        let v_none = format!("__fr_none_{id}");
                        let v_start = format!("__fr_start_{id}");
                        let v_rrem = format!("__fr_rrem_{id}");
                        let v_e = format!("__fr_e_{id}");
                        let v_has_end = format!("__fr_has_end_{id}");
                        out.push(IoStmt::Let {
                            name: v_base.clone(),
                            expr: base_expr,
                        });
                        out.push(IoStmt::Let {
                            name: v_end.clone(),
                            expr: end_expr,
                        });
                        out.push(IoStmt::Let {
                            name: v_pos.clone(),
                            expr: IoExpr::Val(IoArg::Lit(0)),
                        });
                        let mut loop_body = vec![
                            IoStmt::Let {
                                name: v_rem.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Sub,
                                    a: IoArg::Var(v_end.clone()),
                                    b: IoArg::Var(v_pos.clone()),
                                },
                            },
                            IoStmt::Let {
                                name: v_done.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Le,
                                    a: IoArg::Var(v_rem.clone()),
                                    b: IoArg::Lit(0),
                                },
                            },
                            IoStmt::If {
                                cond: IoArg::Var(v_done),
                                body: vec![IoStmt::Break],
                                else_body: Vec::new(),
                            },
                            IoStmt::Let {
                                name: v_cur.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Add,
                                    a: IoArg::Var(v_base.clone()),
                                    b: IoArg::Var(v_pos.clone()),
                                },
                            },
                            IoStmt::Let {
                                name: v_d.clone(),
                                expr: IoExpr::MemFindClass {
                                    ptr: IoArg::Var(v_cur),
                                    len: IoArg::Var(v_rem),
                                    lut: lut_name,
                                },
                            },
                            IoStmt::Let {
                                name: v_none.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Lt,
                                    a: IoArg::Var(v_d.clone()),
                                    b: IoArg::Lit(0),
                                },
                            },
                            IoStmt::If {
                                cond: IoArg::Var(v_none),
                                body: vec![IoStmt::Break],
                                else_body: Vec::new(),
                            },
                            IoStmt::Let {
                                name: v_start.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Add,
                                    a: IoArg::Var(v_pos.clone()),
                                    b: IoArg::Var(v_d),
                                },
                            },
                            IoStmt::Let {
                                name: pvar.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Add,
                                    a: IoArg::Var(v_base),
                                    b: IoArg::Var(v_start.clone()),
                                },
                            },
                            IoStmt::Let {
                                name: v_rrem.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Sub,
                                    a: IoArg::Var(v_end),
                                    b: IoArg::Var(v_start.clone()),
                                },
                            },
                            IoStmt::Let {
                                name: v_e.clone(),
                                expr: IoExpr::MemFindClass {
                                    ptr: IoArg::Var(pvar),
                                    len: IoArg::Var(v_rrem.clone()),
                                    lut: not_lut_name,
                                },
                            },
                            IoStmt::Let {
                                name: v_has_end.clone(),
                                expr: IoExpr::Bin {
                                    op: BinOp::Ge,
                                    a: IoArg::Var(v_e.clone()),
                                    b: IoArg::Lit(0),
                                },
                            },
                            IoStmt::Let {
                                name: lvar.clone(),
                                expr: IoExpr::Sel {
                                    cond: IoArg::Var(v_has_end),
                                    t: IoArg::Var(v_e),
                                    f: IoArg::Var(v_rrem),
                                },
                            },
                            IoStmt::Set {
                                name: v_pos,
                                expr: IoExpr::Bin {
                                    op: BinOp::Add,
                                    a: IoArg::Var(v_start),
                                    b: IoArg::Var(lvar),
                                },
                            },
                        ];
                        loop_body.extend(user_body);
                        out.push(IoStmt::While {
                            cond: IoArg::Lit(1),
                            body: loop_body,
                        });
                    }
                    "for_tbl" => {
                        if flat.len() != 3 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "for_tbl expects: for_tbl <table_name> <id_var>".into(),
                            });
                        }
                        let table = flat[1].clone();
                        let id_var = flat[2].clone();
                        let (body, _) = parse_io_stmts_until(lines, pos, true, false, ctx)?;
                        out.push(IoStmt::ForTbl {
                            table,
                            id_var,
                            body,
                        });
                    }
                    "buf_set_i32" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "buf_set_i32 expects: buf_set_i32 <buf> <offset> <val>"
                                    .into(),
                            });
                        }
                        let buf = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::BufSetI32 { buf, offset, val });
                    }
                    "buf_set_i64" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "buf_set_i64 expects: buf_set_i64 <buf> <offset> <val>"
                                    .into(),
                            });
                        }
                        let buf = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::BufSetI64 { buf, offset, val });
                    }
                    "buf_set_u8" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "buf_set_u8 expects: buf_set_u8 <buf> <offset> <val>"
                                    .into(),
                            });
                        }
                        let buf = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::BufSetU8 { buf, offset, val });
                    }
                    "ptr_write_u8" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "ptr_write_u8 expects: ptr_write_u8 <ptr> <offset> <val>"
                                    .into(),
                            });
                        }
                        let ptr = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::PtrWriteU8 { ptr, offset, val });
                    }
                    "ptr_write_u16" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message:
                                    "ptr_write_u16 expects: ptr_write_u16 <ptr> <offset> <val>"
                                        .into(),
                            });
                        }
                        let ptr = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::PtrWriteU16 { ptr, offset, val });
                    }
                    "ptr_write_i32" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message:
                                    "ptr_write_i32 expects: ptr_write_i32 <ptr> <offset> <val>"
                                        .into(),
                            });
                        }
                        let ptr = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::PtrWriteI32 { ptr, offset, val });
                    }
                    "ptr_write_u32" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message:
                                    "ptr_write_u32 expects: ptr_write_u32 <ptr> <offset> <val>"
                                        .into(),
                            });
                        }
                        let ptr = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::PtrWriteU32 { ptr, offset, val });
                    }
                    "ptr_write_i64" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message:
                                    "ptr_write_i64 expects: ptr_write_i64 <ptr> <offset> <val>"
                                        .into(),
                            });
                        }
                        let ptr = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::PtrWriteI64 { ptr, offset, val });
                    }
                    "atomic_store_i64" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message:
                                    "atomic_store_i64 expects: atomic_store_i64 <ptr> <offset> <val>"
                                        .into(),
                            });
                        }
                        let ptr = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::AtomicStoreI64 { ptr, offset, val });
                    }
                    "atomic_store_u32" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message:
                                    "atomic_store_u32 expects: atomic_store_u32 <ptr> <offset> <val>"
                                        .into(),
                            });
                        }
                        let ptr = parse_io_arg(&flat[1], *line_no)?;
                        let offset = parse_io_arg(&flat[2], *line_no)?;
                        let val = parse_io_arg(&flat[3], *line_no)?;
                        out.push(IoStmt::AtomicStoreU32 { ptr, offset, val });
                    }
                    "atomic_fence" => {
                        if flat.len() != 1 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "atomic_fence takes no arguments".into(),
                            });
                        }
                        out.push(IoStmt::AtomicFence);
                    }
                    "arr_set_u8" | "arr_set_i32" | "arr_set_i64" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: format!("{fhead} expects: {fhead} <arr> <idx> <val>"),
                            });
                        }
                        let elem_size = match fhead {
                            "arr_set_u8" => 1u8,
                            "arr_set_i32" => 4u8,
                            _ => 8u8,
                        };
                        out.push(IoStmt::ArrSet {
                            arr: parse_io_arg(&flat[1], *line_no)?,
                            idx: parse_io_arg(&flat[2], *line_no)?,
                            val: parse_io_arg(&flat[3], *line_no)?,
                            elem_size,
                        });
                    }
                    "mem_copy" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "mem_copy expects: mem_copy <dst> <src> <len>".into(),
                            });
                        }
                        out.push(IoStmt::MemCopy {
                            dst: parse_io_arg(&flat[1], *line_no)?,
                            src: parse_io_arg(&flat[2], *line_no)?,
                            len: parse_io_arg(&flat[3], *line_no)?,
                        });
                    }
                    "mem_set" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "mem_set expects: mem_set <dst> <byte> <len>".into(),
                            });
                        }
                        out.push(IoStmt::MemSet {
                            dst: parse_io_arg(&flat[1], *line_no)?,
                            byte: parse_io_arg(&flat[2], *line_no)?,
                            len: parse_io_arg(&flat[3], *line_no)?,
                        });
                    }
                    "bytes_push" => {
                        let (buf, ptr, len) = if flat.len() == 3 {
                            let b = parse_io_arg(&flat[1], *line_no)?;
                            let p = parse_io_arg(&flat[2], *line_no)?;
                            if let IoArg::Str(ref s) = p {
                                let l = IoArg::Lit(s.len() as i64);
                                (b, p, l)
                            } else {
                                let p_var = format!("__bp_p_{}", ctx.tmp_counter);
                                let l_var = format!("__bp_l_{}", ctx.tmp_counter);
                                ctx.tmp_counter += 1;
                                out.push(IoStmt::Let {
                                    name: p_var.clone(),
                                    expr: IoExpr::BytesPtr { buf: p.clone() },
                                });
                                out.push(IoStmt::Let {
                                    name: l_var.clone(),
                                    expr: IoExpr::BytesLen { buf: p },
                                });
                                (b, IoArg::Var(p_var), IoArg::Var(l_var))
                            }
                        } else if flat.len() == 4 {
                            (
                                parse_io_arg(&flat[1], *line_no)?,
                                parse_io_arg(&flat[2], *line_no)?,
                                parse_io_arg(&flat[3], *line_no)?,
                            )
                        } else {
                            return Err(ParseError {
                                line: *line_no,
                                message: "bytes_push expects: bytes_push <buf> <\"lit\"|src_bytes> OR bytes_push <buf> <ptr> <len>".into(),
                            });
                        };
                        out.push(IoStmt::BytesPush { buf, ptr, len });
                    }
                    "bytes_push_u8" => {
                        if flat.len() != 3 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "bytes_push_u8 expects: bytes_push_u8 <buf> <byte>".into(),
                            });
                        }
                        out.push(IoStmt::BytesPushU8 {
                            buf: parse_io_arg(&flat[1], *line_no)?,
                            byte: parse_io_arg(&flat[2], *line_no)?,
                        });
                    }
                    "bytes_push_i64" => {
                        if flat.len() != 3 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "bytes_push_i64 expects: bytes_push_i64 <buf> <val>".into(),
                            });
                        }
                        out.push(IoStmt::BytesPushI64 {
                            buf: parse_io_arg(&flat[1], *line_no)?,
                            val: parse_io_arg(&flat[2], *line_no)?,
                        });
                    }
                    "bytes_clear" => {
                        if flat.len() != 2 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "bytes_clear expects: bytes_clear <buf>".into(),
                            });
                        }
                        out.push(IoStmt::BytesClear {
                            buf: parse_io_arg(&flat[1], *line_no)?,
                        });
                    }
                    "bytes_set" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "bytes_set expects: bytes_set <buf> <idx> <byte>".into(),
                            });
                        }
                        out.push(IoStmt::BytesSet {
                            buf: parse_io_arg(&flat[1], *line_no)?,
                            idx: parse_io_arg(&flat[2], *line_no)?,
                            byte: parse_io_arg(&flat[3], *line_no)?,
                        });
                    }
                    "map_set" => {
                        // Supports: map_set m <"k"|kbuf> <"v"|vbuf> | map_set m "k" vp vl | map_set m kp kl "v" | map_set m kp kl vp vl
                        let map = if flat.len() >= 4 {
                            parse_io_arg(&flat[1], *line_no)?
                        } else {
                            return Err(ParseError {
                                line: *line_no,
                                message: "map_set expects: map_set <map> <key> <val> (str literals and bytes handles auto-expand to ptr+len)".into(),
                            });
                        };
                        let (kptr, klen, vptr, vlen) = match flat.len() {
                            4 => {
                                let kp_arg = parse_io_arg(&flat[2], *line_no)?;
                                let vp_arg = parse_io_arg(&flat[3], *line_no)?;
                                let (kp, kl) = if let IoArg::Str(ref ks) = kp_arg {
                                    let kl = IoArg::Lit(ks.len() as i64);
                                    (kp_arg, kl)
                                } else {
                                    let (p_var, l_var) = emit_bytes_slice(
                                        kp_arg,
                                        &mut ctx.tmp_counter,
                                        &mut out,
                                    );
                                    (IoArg::Var(p_var), IoArg::Var(l_var))
                                };
                                let (vp, vl) = if let IoArg::Str(ref vs) = vp_arg {
                                    let vl = IoArg::Lit(vs.len() as i64);
                                    (vp_arg, vl)
                                } else {
                                    let (p_var, l_var) = emit_bytes_slice(
                                        vp_arg,
                                        &mut ctx.tmp_counter,
                                        &mut out,
                                    );
                                    (IoArg::Var(p_var), IoArg::Var(l_var))
                                };
                                (kp, kl, vp, vl)
                            }
                            5 => {
                                let a2 = parse_io_arg(&flat[2], *line_no)?;
                                let a4 = parse_io_arg(&flat[4], *line_no)?;
                                if let IoArg::Str(ks) = &a2 {
                                    let kl = IoArg::Lit(ks.len() as i64);
                                    (a2, kl, parse_io_arg(&flat[3], *line_no)?, a4)
                                } else if let IoArg::Str(vs) = &a4 {
                                    let vl = IoArg::Lit(vs.len() as i64);
                                    (a2, parse_io_arg(&flat[3], *line_no)?, a4, vl)
                                } else {
                                    return Err(ParseError {
                                        line: *line_no,
                                        message: "5-token map_set requires either key or value to be a string literal".into(),
                                    });
                                }
                            }
                            6 => (
                                parse_io_arg(&flat[2], *line_no)?,
                                parse_io_arg(&flat[3], *line_no)?,
                                parse_io_arg(&flat[4], *line_no)?,
                                parse_io_arg(&flat[5], *line_no)?,
                            ),
                            _ => {
                                return Err(ParseError {
                                    line: *line_no,
                                    message: "map_set expects: map_set <map> <kptr> <klen> <vptr> <vlen>".into(),
                                });
                            }
                        };
                        out.push(IoStmt::MapSet {
                            map,
                            kptr,
                            klen,
                            vptr,
                            vlen,
                        });
                    }
                    "map_set_i64" => {
                        let (map, kptr, klen, val) = if flat.len() == 4 {
                            let m = parse_io_arg(&flat[1], *line_no)?;
                            let kp_arg = parse_io_arg(&flat[2], *line_no)?;
                            let val = parse_io_arg(&flat[3], *line_no)?;
                            let (kp, kl) = if let IoArg::Str(ref ks) = kp_arg {
                                let kl = IoArg::Lit(ks.len() as i64);
                                (kp_arg, kl)
                            } else {
                                let (p_var, l_var) =
                                    emit_bytes_slice(kp_arg, &mut ctx.tmp_counter, &mut out);
                                (IoArg::Var(p_var), IoArg::Var(l_var))
                            };
                            (m, kp, kl, val)
                        } else if flat.len() == 5 {
                            (
                                parse_io_arg(&flat[1], *line_no)?,
                                parse_io_arg(&flat[2], *line_no)?,
                                parse_io_arg(&flat[3], *line_no)?,
                                parse_io_arg(&flat[4], *line_no)?,
                            )
                        } else {
                            return Err(ParseError {
                                line: *line_no,
                                message: "map_set_i64 expects: map_set_i64 <map> <\"k\"|kbuf> <val> OR <map> <kptr> <klen> <val>".into(),
                            });
                        };
                        out.push(IoStmt::MapSetI64 {
                            map,
                            kptr,
                            klen,
                            val,
                        });
                    }
                    "map_clear" => {
                        if flat.len() != 2 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "map_clear expects: map_clear <map>".into(),
                            });
                        }
                        out.push(IoStmt::MapClear {
                            map: parse_io_arg(&flat[1], *line_no)?,
                        });
                    }
                    "map_sort" => {
                        if flat.len() != 2 && flat.len() != 3 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "map_sort expects: map_sort <map> [mode]  (0=key asc, 1=key desc, 2=val_i64 asc, 3=val_i64 desc)".into(),
                            });
                        }
                        let mode = if flat.len() == 3 {
                            parse_io_arg(&flat[2], *line_no)?
                        } else {
                            IoArg::Lit(0)
                        };
                        out.push(IoStmt::MapSort {
                            map: parse_io_arg(&flat[1], *line_no)?,
                            mode,
                        });
                    }
                    "vec_push" => {
                        if flat.len() != 3 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "vec_push expects: vec_push <vec> <val>".into(),
                            });
                        }
                        out.push(IoStmt::VecPush {
                            vec: parse_io_arg(&flat[1], *line_no)?,
                            val: parse_io_arg(&flat[2], *line_no)?,
                        });
                    }
                    "vec_set" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "vec_set expects: vec_set <vec> <idx> <val>".into(),
                            });
                        }
                        out.push(IoStmt::VecSet {
                            vec: parse_io_arg(&flat[1], *line_no)?,
                            idx: parse_io_arg(&flat[2], *line_no)?,
                            val: parse_io_arg(&flat[3], *line_no)?,
                        });
                    }
                    "vec_clear" => {
                        if flat.len() != 2 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "vec_clear expects: vec_clear <vec>".into(),
                            });
                        }
                        out.push(IoStmt::VecClear {
                            vec: parse_io_arg(&flat[1], *line_no)?,
                        });
                    }
                    "vec_trunc" => {
                        if flat.len() != 3 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "vec_trunc expects: vec_trunc <vec> <new_len>".into(),
                            });
                        }
                        out.push(IoStmt::VecTrunc {
                            vec: parse_io_arg(&flat[1], *line_no)?,
                            new_len: parse_io_arg(&flat[2], *line_no)?,
                        });
                    }
                    "vec_sort" => {
                        if flat.len() != 2 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "vec_sort expects: vec_sort <vec>".into(),
                            });
                        }
                        out.push(IoStmt::VecSort {
                            vec: parse_io_arg(&flat[1], *line_no)?,
                        });
                    }
                    _ => {
                        if fis_assign {
                            let name = flat[0].clone();
                            let rhs = desugar_expr(
                                &flat[2..],
                                *line_no,
                                ctx.state,
                                &mut ctx.tmp_counter,
                                &mut out,
                            )?;
                            let expr = parse_io_expr(&rhs, *line_no, ctx.state)?;
                            out.push(IoStmt::Let { name, expr });
                        } else {
                            let rhs = desugar_expr(
                                &flat,
                                *line_no,
                                ctx.state,
                                &mut ctx.tmp_counter,
                                &mut out,
                            )?;
                            let expr = parse_io_expr(&rhs, *line_no, ctx.state)?;
                            out.push(IoStmt::Expr(expr));
                        }
                    }
                }
            }
        }
    }
    if expect_end {
        return Err(ParseError {
            line: lines.last().map_or(1, |(l, _)| *l),
            message: "unclosed block inside `io` (missing `end`)".into(),
        });
    }
    Ok((out, BlockTerm::End))
}

fn parse_io_expr(
    toks: &[String],
    line_no: usize,
    state: Option<&StateSchema>,
) -> Result<IoExpr, ParseError> {
    if toks.len() == 1 {
        if toks[0] == "hotswap_poll" {
            return Ok(IoExpr::HotswapPoll);
        }
        if toks[0] == "arg_count" {
            return Ok(IoExpr::ArgCount);
        }
        if toks[0] == "map_new" {
            return Ok(IoExpr::MapNew);
        }
        if toks[0] == "clock_ns" {
            return Ok(IoExpr::ClockNs);
        }
        if toks[0] == "cpu_count" {
            return Ok(IoExpr::CpuCount);
        }
        if toks[0] == "net_poll_new" {
            return Ok(IoExpr::ExtCall {
                name: "net_poll_new".into(),
                args: Vec::new(),
            });
        }
        if toks[0] == "bytes_new" {
            return Ok(IoExpr::BytesNew {
                cap: IoArg::Lit(64),
            });
        }
        if toks[0] == "vec_new" {
            return Ok(IoExpr::VecNew {
                cap: IoArg::Lit(16),
            });
        }
        return Ok(IoExpr::Val(parse_io_arg(&toks[0], line_no)?));
    }
    let op = toks[0].as_str();
    if let Some(bin) = parse_binop(op) {
        if toks.len() != 3 {
            return Err(ParseError {
                line: line_no,
                message: format!("`{op}` expects 2 operands"),
            });
        }
        return Ok(IoExpr::Bin {
            op: bin,
            a: parse_io_arg(&toks[1], line_no)?,
            b: parse_io_arg(&toks[2], line_no)?,
        });
    }
    if let Some(un) = parse_unop(op) {
        if toks.len() != 2 {
            return Err(ParseError {
                line: line_no,
                message: format!("`{op}` expects 1 operand"),
            });
        }
        return Ok(IoExpr::Un {
            op: un,
            a: parse_io_arg(&toks[1], line_no)?,
        });
    }
    match op {
        "id" | "const" => Ok(IoExpr::Val(parse_io_arg(&toks[1], line_no)?)),
        "sel" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "sel expects 3 operands".into(),
                });
            }
            Ok(IoExpr::Sel {
                cond: parse_io_arg(&toks[1], line_no)?,
                t: parse_io_arg(&toks[2], line_no)?,
                f: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "ext" => {
            let args = toks[2..]
                .iter()
                .map(|t| parse_io_arg(t, line_no))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(IoExpr::ExtCall {
                name: toks[1].clone(),
                args,
            })
        }
        "call" => {
            let args = toks[2..]
                .iter()
                .map(|t| parse_io_arg(t, line_no))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(IoExpr::FnCall {
                func: toks[1].clone(),
                args,
            })
        }
        "step" => {
            let args = toks[2..]
                .iter()
                .map(|t| parse_io_arg(t, line_no))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(IoExpr::StepTx {
                tx: toks[1].clone(),
                args,
            })
        }
        "io_call" => {
            let args = toks[2..]
                .iter()
                .map(|t| parse_io_arg(t, line_no))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(IoExpr::IoCall {
                func: toks[1].clone(),
                args,
            })
        }
        "buf_alloc" => {
            let size = toks[1].parse::<usize>().map_err(|_| ParseError {
                line: line_no,
                message: format!("invalid buf_alloc size `{}`", toks[1]),
            })?;
            Ok(IoExpr::BufAlloc { size })
        }
        "buf_get_u32" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "buf_get_u32 expects: buf_get_u32 <buf> <offset>".into(),
                });
            }
            Ok(IoExpr::BufGetU32 {
                buf: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "buf_get_i64" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "buf_get_i64 expects: buf_get_i64 <buf> <offset>".into(),
                });
            }
            Ok(IoExpr::BufGetI64 {
                buf: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "buf_get_u8" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "buf_get_u8 expects: buf_get_u8 <buf> <offset>".into(),
                });
            }
            Ok(IoExpr::BufGetU8 {
                buf: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "ptr_read_u8" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "ptr_read_u8 expects: ptr_read_u8 <ptr> <offset>".into(),
                });
            }
            Ok(IoExpr::PtrReadU8 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "ptr_read_u16" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "ptr_read_u16 expects: ptr_read_u16 <ptr> <offset>".into(),
                });
            }
            Ok(IoExpr::PtrReadU16 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "ptr_read_i32" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "ptr_read_i32 expects: ptr_read_i32 <ptr> <offset>".into(),
                });
            }
            Ok(IoExpr::PtrReadI32 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "ptr_read_u32" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "ptr_read_u32 expects: ptr_read_u32 <ptr> <offset>".into(),
                });
            }
            Ok(IoExpr::PtrReadU32 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "ptr_read_i64" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "ptr_read_i64 expects: ptr_read_i64 <ptr> <offset>".into(),
                });
            }
            Ok(IoExpr::PtrReadI64 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "atomic_load_i64" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "atomic_load_i64 expects: atomic_load_i64 <ptr> <offset>".into(),
                });
            }
            Ok(IoExpr::AtomicLoadI64 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "atomic_load_u32" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "atomic_load_u32 expects: atomic_load_u32 <ptr> <offset>".into(),
                });
            }
            Ok(IoExpr::AtomicLoadU32 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "atomic_cas_i64" => {
            if toks.len() != 5 {
                return Err(ParseError {
                    line: line_no,
                    message: "atomic_cas_i64 expects: atomic_cas_i64 <ptr> <offset> <expected> <desired>".into(),
                });
            }
            Ok(IoExpr::AtomicCasI64 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
                expected: parse_io_arg(&toks[3], line_no)?,
                desired: parse_io_arg(&toks[4], line_no)?,
            })
        }
        "atomic_fetch_add_i64" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "atomic_fetch_add_i64 expects: atomic_fetch_add_i64 <ptr> <offset> <delta>".into(),
                });
            }
            Ok(IoExpr::AtomicFetchAddI64 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                offset: parse_io_arg(&toks[2], line_no)?,
                delta: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "thread_spawn" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "thread_spawn expects: thread_spawn <io_fn> <arg_i64>".into(),
                });
            }
            let func = toks[1].clone();
            if func.starts_with('"') || func.parse::<i64>().is_ok() {
                return Err(ParseError {
                    line: line_no,
                    message: format!("thread_spawn expects an io function name, got `{func}`"),
                });
            }
            Ok(IoExpr::ThreadSpawn {
                func,
                arg: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "thread_join" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "thread_join expects: thread_join <tid>".into(),
                });
            }
            Ok(IoExpr::ThreadJoin {
                tid: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "cpu_count" => {
            if toks.len() != 1 {
                return Err(ParseError {
                    line: line_no,
                    message: "cpu_count takes no arguments".into(),
                });
            }
            Ok(IoExpr::CpuCount)
        }
        "reg_get" => Ok(IoExpr::RegGet {
            reg: toks[1].clone(),
        }),
        "tbl_has" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "tbl_has expects: tbl_has <tbl> <id>".into(),
                });
            }
            Ok(IoExpr::TblHas {
                table: toks[1].clone(),
                id: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "tbl_get" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "tbl_get expects: tbl_get <tbl> <id> <col>".into(),
                });
            }
            let (col, col_name) =
                crate::parser::resolve_table_col(state, &toks[1], &toks[3], line_no)?;
            Ok(IoExpr::TblGet {
                table: toks[1].clone(),
                id: parse_io_arg(&toks[2], line_no)?,
                col,
                col_name,
            })
        }
        "tbl_count" => Ok(IoExpr::TblCount {
            table: toks[1].clone(),
        }),
        "rel_count" => Ok(IoExpr::RelCount {
            rel: toks[1].clone(),
        }),
        "arg_count" => Ok(IoExpr::ArgCount),
        "arg_len" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "arg_len expects: arg_len <index>".into(),
                });
            }
            Ok(IoExpr::ArgLen {
                index: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "arg_ptr" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "arg_ptr expects: arg_ptr <index>".into(),
                });
            }
            Ok(IoExpr::ArgPtr {
                index: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "const_get" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "const_get expects: const_get <name> <idx>".into(),
                });
            }
            Ok(IoExpr::ConstGet {
                name: toks[1].clone(),
                idx: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "const_len" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "const_len expects: const_len <name>".into(),
                });
            }
            Ok(IoExpr::ConstLen {
                name: toks[1].clone(),
            })
        }
        "mem_eq" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "mem_eq expects: mem_eq <ptr_a> <ptr_b> <len>".into(),
                });
            }
            Ok(IoExpr::MemEq {
                a: parse_io_arg(&toks[1], line_no)?,
                b: parse_io_arg(&toks[2], line_no)?,
                len: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "mem_find" => {
            if toks.len() == 4
                && let Ok(IoArg::Str(s)) = parse_io_arg(&toks[3], line_no)
            {
                let slen = s.len() as i64;
                return Ok(IoExpr::MemFind {
                    hay: parse_io_arg(&toks[1], line_no)?,
                    hlen: parse_io_arg(&toks[2], line_no)?,
                    needle: IoArg::Str(s),
                    nlen: IoArg::Lit(slen),
                });
            }
            if toks.len() != 5 {
                return Err(ParseError {
                    line: line_no,
                    message: "mem_find expects: mem_find <hay> <hlen> <needle> <nlen> (or \"lit\")"
                        .into(),
                });
            }
            Ok(IoExpr::MemFind {
                hay: parse_io_arg(&toks[1], line_no)?,
                hlen: parse_io_arg(&toks[2], line_no)?,
                needle: parse_io_arg(&toks[3], line_no)?,
                nlen: parse_io_arg(&toks[4], line_no)?,
            })
        }
        "fmt_i64" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "fmt_i64 expects: fmt_i64 <val> <dst> <cap>".into(),
                });
            }
            Ok(IoExpr::FmtI64 {
                val: parse_io_arg(&toks[1], line_no)?,
                dst: parse_io_arg(&toks[2], line_no)?,
                cap: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "parse_i64" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "parse_i64 expects: parse_i64 <ptr> <len>".into(),
                });
            }
            Ok(IoExpr::ParseI64 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                len: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "alloc" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "alloc expects: alloc <StructName>".into(),
                });
            }
            Ok(IoExpr::ExtCall {
                name: "__struct_alloc".to_string(),
                args: vec![IoArg::Str(toks[1].clone())],
            })
        }
        "sizeof" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "sizeof expects: sizeof <StructName>".into(),
                });
            }
            Ok(IoExpr::ExtCall {
                name: "__struct_sizeof".to_string(),
                args: vec![IoArg::Str(toks[1].clone())],
            })
        }
        "offsetof" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "offsetof expects: offsetof <StructName> <field>".into(),
                });
            }
            Ok(IoExpr::ExtCall {
                name: "__struct_offsetof".to_string(),
                args: vec![IoArg::Str(toks[1].clone()), IoArg::Str(toks[2].clone())],
            })
        }
        "actor_ref" => {
            if toks.len() != 3 || !is_ident(&toks[1]) {
                return Err(ParseError {
                    line: line_no,
                    message: "actor_ref expects: actor_ref <Protocol> <pid_expr>".into(),
                });
            }
            Ok(IoExpr::ExtCall {
                name: "__actor_ref".to_string(),
                args: vec![IoArg::Str(toks[1].clone()), parse_io_arg(&toks[2], line_no)?],
            })
        }
        "actor_id" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "actor_id expects: actor_id <ref_expr>".into(),
                });
            }
            Ok(IoExpr::ExtCall {
                name: "__actor_id".to_string(),
                args: vec![parse_io_arg(&toks[1], line_no)?],
            })
        }
        "psend" => {
            if toks.len() < 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "psend expects: psend <sys> <ref> <Proto>.<Variant> [arg0] [arg1]"
                        .into(),
                });
            }
            let Some((proto, variant)) = split_field_access(&toks[3]) else {
                return Err(ParseError {
                    line: line_no,
                    message: format!(
                        "psend expects `<Proto>.<Variant>` as 3rd argument, got `{}`",
                        toks[3]
                    ),
                });
            };
            let mut args = Vec::with_capacity(toks.len());
            args.push(parse_io_arg(&toks[1], line_no)?);
            args.push(parse_io_arg(&toks[2], line_no)?);
            args.push(IoArg::Str(proto.to_string()));
            args.push(IoArg::Str(variant.to_string()));
            for tok in &toks[4..] {
                args.push(parse_io_arg(tok, line_no)?);
            }
            Ok(IoExpr::ExtCall {
                name: "__proto_send".to_string(),
                args,
            })
        }
        "pcall" => {
            if toks.len() < 5 {
                return Err(ParseError {
                    line: line_no,
                    message:
                        "pcall expects: pcall <sys> <from> <ref> <Proto>.<Variant> [arg0] [arg1]"
                            .into(),
                });
            }
            let Some((proto, variant)) = split_field_access(&toks[4]) else {
                return Err(ParseError {
                    line: line_no,
                    message: format!(
                        "pcall expects `<Proto>.<Variant>` as 4th argument, got `{}`",
                        toks[4]
                    ),
                });
            };
            let mut args = Vec::with_capacity(toks.len());
            args.push(parse_io_arg(&toks[1], line_no)?);
            args.push(parse_io_arg(&toks[2], line_no)?);
            args.push(parse_io_arg(&toks[3], line_no)?);
            args.push(IoArg::Str(proto.to_string()));
            args.push(IoArg::Str(variant.to_string()));
            for tok in &toks[5..] {
                args.push(parse_io_arg(tok, line_no)?);
            }
            Ok(IoExpr::ExtCall {
                name: "__proto_call".to_string(),
                args,
            })
        }
        "array" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "array expects: array u8|i32|i64 <len>".into(),
                });
            }
            let esz: i64 = match toks[1].as_str() {
                "u8" => 1,
                "i32" | "u32" => 4,
                "i64" | "int" | "ptr" => 8,
                other => {
                    return Err(ParseError {
                        line: line_no,
                        message: format!(
                            "unknown array element type `{other}` (expected u8, i32, or i64)"
                        ),
                    });
                }
            };
            Ok(IoExpr::ExtCall {
                name: "__arr_alloc".to_string(),
                args: vec![IoArg::Lit(esz), parse_io_arg(&toks[2], line_no)?],
            })
        }
        "arr_len" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "arr_len expects: arr_len <arr>".into(),
                });
            }
            Ok(IoExpr::ArrLen {
                arr: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "arr_get_u8" | "arr_get_i32" | "arr_get_i64" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: format!("{} expects: {} <arr> <idx>", toks[0], toks[0]),
                });
            }
            let elem_size = match toks[0].as_str() {
                "arr_get_u8" => 1u8,
                "arr_get_i32" => 4u8,
                _ => 8u8,
            };
            Ok(IoExpr::ArrGet {
                arr: parse_io_arg(&toks[1], line_no)?,
                idx: parse_io_arg(&toks[2], line_no)?,
                elem_size,
            })
        }
        "mem_find_u8" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "mem_find_u8 expects: mem_find_u8 <ptr> <len> <byte>".into(),
                });
            }
            Ok(IoExpr::MemFindU8 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                len: parse_io_arg(&toks[2], line_no)?,
                byte: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "mem_count_u8" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "mem_count_u8 expects: mem_count_u8 <ptr> <len> <byte>".into(),
                });
            }
            Ok(IoExpr::MemCountU8 {
                ptr: parse_io_arg(&toks[1], line_no)?,
                len: parse_io_arg(&toks[2], line_no)?,
                byte: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "mem_count_class" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "mem_count_class expects: mem_count_class <ptr> <len> <CONST_LUT256>"
                        .into(),
                });
            }
            Ok(IoExpr::MemCountClass {
                ptr: parse_io_arg(&toks[1], line_no)?,
                len: parse_io_arg(&toks[2], line_no)?,
                lut: toks[3].clone(),
            })
        }
        "mem_count_runs" => {
            if toks.len() != 5 {
                return Err(ParseError {
                    line: line_no,
                    message:
                        "mem_count_runs expects: mem_count_runs <ptr> <len> <CONST_LUT256> <init_in>"
                            .into(),
                });
            }
            Ok(IoExpr::MemCountRuns {
                ptr: parse_io_arg(&toks[1], line_no)?,
                len: parse_io_arg(&toks[2], line_no)?,
                lut: toks[3].clone(),
                init_in: parse_io_arg(&toks[4], line_no)?,
            })
        }
        "mem_find_class" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "mem_find_class expects: mem_find_class <ptr> <len> <CONST_LUT256>"
                        .into(),
                });
            }
            Ok(IoExpr::MemFindClass {
                ptr: parse_io_arg(&toks[1], line_no)?,
                len: parse_io_arg(&toks[2], line_no)?,
                lut: toks[3].clone(),
            })
        }
        "mem_hash" => {
            if toks.len() == 2 {
                let p = parse_io_arg(&toks[1], line_no)?;
                let IoArg::Str(ref s) = p else {
                    return Err(ParseError {
                        line: line_no,
                        message: "mem_hash expects: mem_hash <\"lit\"> OR mem_hash <ptr> <len>"
                            .into(),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                Ok(IoExpr::MemHash { ptr: p, len: l })
            } else if toks.len() == 3 {
                Ok(IoExpr::MemHash {
                    ptr: parse_io_arg(&toks[1], line_no)?,
                    len: parse_io_arg(&toks[2], line_no)?,
                })
            } else {
                Err(ParseError {
                    line: line_no,
                    message: "mem_hash expects: mem_hash <ptr> <len>".into(),
                })
            }
        }
        "mem_crc32" => {
            if toks.len() == 2 {
                let p = parse_io_arg(&toks[1], line_no)?;
                let IoArg::Str(ref s) = p else {
                    return Err(ParseError {
                        line: line_no,
                        message: "mem_crc32 expects: mem_crc32 <\"lit\"|buf> [seed] OR mem_crc32 <ptr> <len> [seed]"
                            .into(),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                Ok(IoExpr::MemCrc32 {
                    ptr: p,
                    len: l,
                    seed: IoArg::Lit(0),
                })
            } else if toks.len() == 3 {
                let a1 = parse_io_arg(&toks[1], line_no)?;
                let a2 = parse_io_arg(&toks[2], line_no)?;
                if let IoArg::Str(ref s) = a1 {
                    let l = IoArg::Lit(s.len() as i64);
                    Ok(IoExpr::MemCrc32 {
                        ptr: a1,
                        len: l,
                        seed: a2,
                    })
                } else {
                    Ok(IoExpr::MemCrc32 {
                        ptr: a1,
                        len: a2,
                        seed: IoArg::Lit(0),
                    })
                }
            } else if toks.len() == 4 {
                Ok(IoExpr::MemCrc32 {
                    ptr: parse_io_arg(&toks[1], line_no)?,
                    len: parse_io_arg(&toks[2], line_no)?,
                    seed: parse_io_arg(&toks[3], line_no)?,
                })
            } else {
                Err(ParseError {
                    line: line_no,
                    message: "mem_crc32 expects: mem_crc32 <\"lit\"|buf> [seed] OR mem_crc32 <ptr> <len> [seed]"
                        .into(),
                })
            }
        }
        "mem_sha256" => {
            if toks.len() == 2 {
                let p = parse_io_arg(&toks[1], line_no)?;
                let IoArg::Str(ref s) = p else {
                    return Err(ParseError {
                        line: line_no,
                        message: "mem_sha256 expects: mem_sha256 <\"lit\"|buf> OR mem_sha256 <ptr> <len>"
                            .into(),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                Ok(IoExpr::MemSha256 { ptr: p, len: l })
            } else if toks.len() == 3 {
                Ok(IoExpr::MemSha256 {
                    ptr: parse_io_arg(&toks[1], line_no)?,
                    len: parse_io_arg(&toks[2], line_no)?,
                })
            } else {
                Err(ParseError {
                    line: line_no,
                    message: "mem_sha256 expects: mem_sha256 <\"lit\"|buf> OR mem_sha256 <ptr> <len>"
                        .into(),
                })
            }
        }
        "mem_compress" => {
            if toks.len() == 2 {
                let p = parse_io_arg(&toks[1], line_no)?;
                let IoArg::Str(ref s) = p else {
                    return Err(ParseError {
                        line: line_no,
                        message: "mem_compress expects: mem_compress <\"lit\"|buf> [mode] OR mem_compress <ptr> <len> [mode]"
                            .into(),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                Ok(IoExpr::MemCompress {
                    ptr: p,
                    len: l,
                    mode: IoArg::Lit(2),
                })
            } else if toks.len() == 3 {
                let a1 = parse_io_arg(&toks[1], line_no)?;
                let a2 = parse_io_arg(&toks[2], line_no)?;
                if let IoArg::Str(ref s) = a1 {
                    let l = IoArg::Lit(s.len() as i64);
                    Ok(IoExpr::MemCompress {
                        ptr: a1,
                        len: l,
                        mode: a2,
                    })
                } else {
                    Ok(IoExpr::MemCompress {
                        ptr: a1,
                        len: a2,
                        mode: IoArg::Lit(2),
                    })
                }
            } else if toks.len() == 4 {
                Ok(IoExpr::MemCompress {
                    ptr: parse_io_arg(&toks[1], line_no)?,
                    len: parse_io_arg(&toks[2], line_no)?,
                    mode: parse_io_arg(&toks[3], line_no)?,
                })
            } else {
                Err(ParseError {
                    line: line_no,
                    message: "mem_compress expects: mem_compress <\"lit\"|buf> [mode] OR mem_compress <ptr> <len> [mode]"
                        .into(),
                })
            }
        }
        "mem_decompress" => {
            if toks.len() == 2 {
                let p = parse_io_arg(&toks[1], line_no)?;
                let IoArg::Str(ref s) = p else {
                    return Err(ParseError {
                        line: line_no,
                        message: "mem_decompress expects: mem_decompress <\"lit\"|buf> [mode] OR mem_decompress <ptr> <len> [mode]"
                            .into(),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                Ok(IoExpr::MemDecompress {
                    ptr: p,
                    len: l,
                    mode: IoArg::Lit(2),
                })
            } else if toks.len() == 3 {
                let a1 = parse_io_arg(&toks[1], line_no)?;
                let a2 = parse_io_arg(&toks[2], line_no)?;
                if let IoArg::Str(ref s) = a1 {
                    let l = IoArg::Lit(s.len() as i64);
                    Ok(IoExpr::MemDecompress {
                        ptr: a1,
                        len: l,
                        mode: a2,
                    })
                } else {
                    Ok(IoExpr::MemDecompress {
                        ptr: a1,
                        len: a2,
                        mode: IoArg::Lit(2),
                    })
                }
            } else if toks.len() == 4 {
                Ok(IoExpr::MemDecompress {
                    ptr: parse_io_arg(&toks[1], line_no)?,
                    len: parse_io_arg(&toks[2], line_no)?,
                    mode: parse_io_arg(&toks[3], line_no)?,
                })
            } else {
                Err(ParseError {
                    line: line_no,
                    message: "mem_decompress expects: mem_decompress <\"lit\"|buf> [mode] OR mem_decompress <ptr> <len> [mode]"
                        .into(),
                })
            }
        }
        "bytes_new" => {
            let cap = if toks.len() == 1 {
                IoArg::Lit(64)
            } else if toks.len() == 2 {
                parse_io_arg(&toks[1], line_no)?
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: "bytes_new expects: bytes_new [cap]".into(),
                });
            };
            Ok(IoExpr::BytesNew { cap })
        }
        "bytes_ptr" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "bytes_ptr expects: bytes_ptr <buf>".into(),
                });
            }
            Ok(IoExpr::BytesPtr {
                buf: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "bytes_len" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "bytes_len expects: bytes_len <buf>".into(),
                });
            }
            Ok(IoExpr::BytesLen {
                buf: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "bytes_get" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "bytes_get expects: bytes_get <buf> <idx>".into(),
                });
            }
            Ok(IoExpr::BytesGet {
                buf: parse_io_arg(&toks[1], line_no)?,
                idx: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "map_new" => Ok(IoExpr::MapNew),
        "map_len" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "map_len expects: map_len <map>".into(),
                });
            }
            Ok(IoExpr::MapLen {
                map: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "map_get_ptr" | "map_get_len" | "map_has" | "map_del" => {
            let (map, kptr, klen) = if toks.len() == 3 {
                let m = parse_io_arg(&toks[1], line_no)?;
                let kp = parse_io_arg(&toks[2], line_no)?;
                let IoArg::Str(ref ks) = kp else {
                    return Err(ParseError {
                        line: line_no,
                        message: format!("{} expects: {} <map> <\"k\"> OR <map> <kptr> <klen>", toks[0], toks[0]),
                    });
                };
                let kl = IoArg::Lit(ks.len() as i64);
                (m, kp, kl)
            } else if toks.len() == 4 {
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                )
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: format!("{} expects: {} <map> <kptr> <klen>", toks[0], toks[0]),
                });
            };
            Ok(match toks[0].as_str() {
                "map_get_ptr" => IoExpr::MapGetPtr { map, kptr, klen },
                "map_get_len" => IoExpr::MapGetLen { map, kptr, klen },
                "map_has" => IoExpr::MapHas { map, kptr, klen },
                _ => IoExpr::MapDel { map, kptr, klen },
            })
        }
        "map_get_i64" => {
            let (map, kptr, klen, default) = if toks.len() == 3 {
                let m = parse_io_arg(&toks[1], line_no)?;
                let kp = parse_io_arg(&toks[2], line_no)?;
                let IoArg::Str(ref ks) = kp else {
                    return Err(ParseError {
                        line: line_no,
                        message: "map_get_i64 expects: map_get_i64 <map> <\"k\"|kbuf> [def] OR <map> <kptr> <klen> <def>".into(),
                    });
                };
                let kl = IoArg::Lit(ks.len() as i64);
                (m, kp, kl, IoArg::Lit(0))
            } else if toks.len() == 4 {
                let m = parse_io_arg(&toks[1], line_no)?;
                let kp = parse_io_arg(&toks[2], line_no)?;
                let IoArg::Str(ref ks) = kp else {
                    return Err(ParseError {
                        line: line_no,
                        message: "map_get_i64 expects: map_get_i64 <map> <\"k\"|kbuf> [def] OR <map> <kptr> <klen> <def>".into(),
                    });
                };
                let kl = IoArg::Lit(ks.len() as i64);
                (m, kp, kl, parse_io_arg(&toks[3], line_no)?)
            } else if toks.len() == 5 {
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                    parse_io_arg(&toks[4], line_no)?,
                )
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: "map_get_i64 expects: map_get_i64 <map> <kptr> <klen> <def>".into(),
                });
            };
            Ok(IoExpr::MapGetI64 {
                map,
                kptr,
                klen,
                default,
            })
        }
        "map_add_i64" => {
            let (map, kptr, klen, delta) = if toks.len() == 4 {
                let m = parse_io_arg(&toks[1], line_no)?;
                let kp = parse_io_arg(&toks[2], line_no)?;
                let IoArg::Str(ref ks) = kp else {
                    return Err(ParseError {
                        line: line_no,
                        message: "map_add_i64 expects: map_add_i64 <map> <\"k\"> <delta> OR <map> <kptr> <klen> <delta>".into(),
                    });
                };
                let kl = IoArg::Lit(ks.len() as i64);
                (m, kp, kl, parse_io_arg(&toks[3], line_no)?)
            } else if toks.len() == 5 {
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                    parse_io_arg(&toks[4], line_no)?,
                )
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: "map_add_i64 expects: map_add_i64 <map> <kptr> <klen> <delta>".into(),
                });
            };
            Ok(IoExpr::MapAddI64 {
                map,
                kptr,
                klen,
                delta,
            })
        }
        "map_key_ptr" | "map_key_len" | "map_val_ptr" | "map_val_len" | "map_val_i64" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: format!("{} expects: {} <map> <idx>", toks[0], toks[0]),
                });
            }
            let map = parse_io_arg(&toks[1], line_no)?;
            let idx = parse_io_arg(&toks[2], line_no)?;
            Ok(match toks[0].as_str() {
                "map_key_ptr" => IoExpr::MapKeyPtr { map, idx },
                "map_key_len" => IoExpr::MapKeyLen { map, idx },
                "map_val_ptr" => IoExpr::MapValPtr { map, idx },
                "map_val_len" => IoExpr::MapValLen { map, idx },
                _ => IoExpr::MapValI64 { map, idx },
            })
        }
        "io_write" => {
            let (fd, ptr, len) = if toks.len() == 3 {
                let fd = parse_io_arg(&toks[1], line_no)?;
                let p = parse_io_arg(&toks[2], line_no)?;
                let IoArg::Str(ref s) = p else {
                    return Err(ParseError {
                        line: line_no,
                        message: "io_write expects: io_write <fd> <\"lit\"|src_bytes> OR io_write <fd> <ptr> <len>".into(),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                (fd, p, l)
            } else if toks.len() == 4 {
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                )
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: "io_write expects: io_write <fd> <\"lit\"|src_bytes> OR io_write <fd> <ptr> <len>".into(),
                });
            };
            Ok(IoExpr::IoWrite { fd, ptr, len })
        }
        "io_read" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "io_read expects: io_read <fd> <ptr> <cap>".into(),
                });
            }
            Ok(IoExpr::IoRead {
                fd: parse_io_arg(&toks[1], line_no)?,
                ptr: parse_io_arg(&toks[2], line_no)?,
                cap: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "io_read_all" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "io_read_all expects: io_read_all <fd>".into(),
                });
            }
            Ok(IoExpr::IoReadAll {
                fd: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "io_close" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "io_close expects: io_close <fd>".into(),
                });
            }
            Ok(IoExpr::IoClose {
                fd: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "io_set_nonblock" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "io_set_nonblock expects: io_set_nonblock <fd> <flag>".into(),
                });
            }
            Ok(IoExpr::IoSetNonblock {
                fd: parse_io_arg(&toks[1], line_no)?,
                flag: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "io_poll" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "io_poll expects: io_poll <fds_vec> <ready_vec> <timeout_ms>".into(),
                });
            }
            Ok(IoExpr::IoPoll {
                fds: parse_io_arg(&toks[1], line_no)?,
                ready: parse_io_arg(&toks[2], line_no)?,
                timeout_ms: parse_io_arg(&toks[3], line_no)?,
            })
        }
        "tcp_listen" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "tcp_listen expects: tcp_listen <port>".into(),
                });
            }
            Ok(IoExpr::TcpListen {
                port: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "tcp_port" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "tcp_port expects: tcp_port <listen_fd>".into(),
                });
            }
            Ok(IoExpr::TcpPort {
                fd: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "tcp_accept" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "tcp_accept expects: tcp_accept <listen_fd>".into(),
                });
            }
            Ok(IoExpr::TcpAccept {
                fd: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "tcp_connect" => {
            let (host_ptr, host_len, port) = if toks.len() == 3 {
                let h = parse_io_arg(&toks[1], line_no)?;
                let IoArg::Str(ref s) = h else {
                    return Err(ParseError {
                        line: line_no,
                        message: "tcp_connect expects: tcp_connect <\"host\"|host_buf> <port> OR tcp_connect <hptr> <hlen> <port>".into(),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                (h, l, parse_io_arg(&toks[2], line_no)?)
            } else if toks.len() == 4 {
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                )
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: "tcp_connect expects: tcp_connect <\"host\"|host_buf> <port> OR tcp_connect <hptr> <hlen> <port>".into(),
                });
            };
            Ok(IoExpr::TcpConnect {
                host_ptr,
                host_len,
                port,
            })
        }
        "file_read" | "dir_list" | "dir_list_typed" | "path_stat" | "dir_create"
        | "path_remove" | "env_get" => {
            let head = toks[0].as_str();
            let (p_arg, l_arg) = if toks.len() == 2 {
                let p = parse_io_arg(&toks[1], line_no)?;
                let IoArg::Str(ref s) = p else {
                    return Err(ParseError {
                        line: line_no,
                        message: format!("{head} expects: {head} <\"lit\"|bytes> OR {head} <ptr> <len>"),
                    });
                };
                let l = IoArg::Lit(s.len() as i64);
                (p, l)
            } else if toks.len() == 3 {
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                )
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: format!("{head} expects: {head} <\"lit\"|bytes> OR {head} <ptr> <len>"),
                });
            };
            Ok(match head {
                "file_read" => IoExpr::FileRead { path_ptr: p_arg, path_len: l_arg },
                "dir_list" => IoExpr::DirList { path_ptr: p_arg, path_len: l_arg },
                "dir_list_typed" => IoExpr::DirListTyped { path_ptr: p_arg, path_len: l_arg },
                "path_stat" => IoExpr::PathStat { path_ptr: p_arg, path_len: l_arg },
                "dir_create" => IoExpr::DirCreate { path_ptr: p_arg, path_len: l_arg },
                "path_remove" => IoExpr::PathRemove { path_ptr: p_arg, path_len: l_arg },
                _ => IoExpr::EnvGet { name_ptr: p_arg, name_len: l_arg },
            })
        }
        "file_write_new" => {
            if toks.len() != 6 {
                return Err(ParseError {
                    line: line_no,
                    message: "file_write_new expects <path_ptr> <path_len> <data_ptr> <data_len> <mode>".into(),
                });
            }
            let args = toks[1..]
                .iter()
                .map(|arg| parse_io_arg(arg, line_no))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(IoExpr::ExtCall {
                name: "file_write_new".into(),
                args,
            })
        }
        head @ ("temp_artifact_new" | "temp_artifact_seal" | "temp_artifact_dispose") => {
            let arity = match head {
                "temp_artifact_new" => 4,
                "temp_artifact_seal" => 3,
                _ => 2,
            };
            if toks.len() != arity + 1 {
                return Err(ParseError {
                    line: line_no,
                    message: format!("{head} expects exactly {arity} explicit scalar arguments"),
                });
            }
            Ok(IoExpr::ExtCall {
                name: head.into(),
                args: toks[1..].iter().map(|token| parse_io_arg(token, line_no)).collect::<Result<_, _>>()?,
            })
        }
        "proc_execv" => {
            if toks.len() != 4 {
                return Err(ParseError {
                    line: line_no,
                    message: "proc_execv expects: proc_execv <path_ptr> <path_len> <argv_vec>".into(),
                });
            }
            Ok(IoExpr::ExtCall {
                name: "proc_execv".into(),
                args: toks[1..]
                    .iter()
                    .map(|token| parse_io_arg(token, line_no))
                    .collect::<Result<_, _>>()?,
            })
        }
        "fd_open" => {
            // `fd_open "path"|path_bytes [flags]` (2 or 3 toks) OR `fd_open ptr len flags` (4 toks)
            let (path_ptr, path_len, flags) = match toks.len() {
                2 => {
                    let p = parse_io_arg(&toks[1], line_no)?;
                    let IoArg::Str(ref s) = p else {
                        return Err(ParseError {
                            line: line_no,
                            message: "fd_open expects: fd_open <\"path\"|path_bytes> [flags] OR fd_open <ptr> <len> <flags>".into(),
                        });
                    };
                    let l = IoArg::Lit(s.len() as i64);
                    (p, l, IoArg::Lit(0))
                }
                3 => {
                    let p = parse_io_arg(&toks[1], line_no)?;
                    let IoArg::Str(ref s) = p else {
                        return Err(ParseError {
                            line: line_no,
                            message: "fd_open expects: fd_open <\"path\"|path_bytes> [flags] OR fd_open <ptr> <len> <flags>".into(),
                        });
                    };
                    let l = IoArg::Lit(s.len() as i64);
                    let flags = parse_io_arg(&toks[2], line_no)?;
                    (p, l, flags)
                }
                4 => (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                ),
                _ => {
                    return Err(ParseError {
                        line: line_no,
                        message: "fd_open expects: fd_open <\"path\"|path_bytes> [flags] OR fd_open <ptr> <len> <flags>".into(),
                    });
                }
            };
            Ok(IoExpr::ExtCall {
                name: "fd_open".into(),
                args: vec![path_ptr, path_len, flags],
            })
        }
        "re_compile" => {
            // `re_compile "pat"|pat_bytes [flags]` (2 or 3 toks) OR `re_compile ptr len flags` (4 toks)
            match toks.len() {
                2 => {
                    let p = parse_io_arg(&toks[1], line_no)?;
                    let IoArg::Str(ref s) = p else {
                        return Err(ParseError {
                            line: line_no,
                            message: "re_compile expects: re_compile <\"pat\"|pat_bytes> [flags] OR re_compile <ptr> <len> <flags>".into(),
                        });
                    };
                    let l = IoArg::Lit(s.len() as i64);
                    Ok(IoExpr::ReCompile { pat_ptr: p, pat_len: l, flags: IoArg::Lit(1) })
                }
                3 => {
                    let p = parse_io_arg(&toks[1], line_no)?;
                    let IoArg::Str(ref s) = p else {
                        return Err(ParseError {
                            line: line_no,
                            message: "re_compile expects: re_compile <\"pat\"|pat_bytes> [flags] OR re_compile <ptr> <len> <flags>".into(),
                        });
                    };
                    let l = IoArg::Lit(s.len() as i64);
                    let flags = parse_io_arg(&toks[2], line_no)?;
                    Ok(IoExpr::ReCompile { pat_ptr: p, pat_len: l, flags })
                }
                4 => Ok(IoExpr::ReCompile {
                    pat_ptr: parse_io_arg(&toks[1], line_no)?,
                    pat_len: parse_io_arg(&toks[2], line_no)?,
                    flags: parse_io_arg(&toks[3], line_no)?,
                }),
                _ => Err(ParseError {
                    line: line_no,
                    message: "re_compile expects: re_compile <\"pat\"|pat_bytes> [flags] OR re_compile <ptr> <len> <flags>".into(),
                }),
            }
        }
        "proc_exec" => {
            // `proc_exec "cmd"|cmd_buf [out_buf]` (2 or 3 toks) OR `proc_exec cptr clen out_buf` (4 toks)
            match toks.len() {
                2 => {
                    let p = parse_io_arg(&toks[1], line_no)?;
                    let IoArg::Str(ref s) = p else {
                        return Err(ParseError {
                            line: line_no,
                            message: "proc_exec expects: proc_exec <\"cmd\"|cmd_buf> [out_buf] OR proc_exec <cptr> <clen> <out_buf>".into(),
                        });
                    };
                    let l = IoArg::Lit(s.len() as i64);
                    Ok(IoExpr::ProcExec {
                        cmd_ptr: p,
                        cmd_len: l,
                        out_buf: IoArg::Lit(0),
                    })
                }
                3 => {
                    let p = parse_io_arg(&toks[1], line_no)?;
                    let IoArg::Str(ref s) = p else {
                        return Err(ParseError {
                            line: line_no,
                            message: "proc_exec expects: proc_exec <\"cmd\"|cmd_buf> [out_buf] OR proc_exec <cptr> <clen> <out_buf>".into(),
                        });
                    };
                    let l = IoArg::Lit(s.len() as i64);
                    let out_buf = parse_io_arg(&toks[2], line_no)?;
                    Ok(IoExpr::ProcExec {
                        cmd_ptr: p,
                        cmd_len: l,
                        out_buf,
                    })
                }
                4 => Ok(IoExpr::ProcExec {
                    cmd_ptr: parse_io_arg(&toks[1], line_no)?,
                    cmd_len: parse_io_arg(&toks[2], line_no)?,
                    out_buf: parse_io_arg(&toks[3], line_no)?,
                }),
                _ => Err(ParseError {
                    line: line_no,
                    message: "proc_exec expects: proc_exec <\"cmd\"|cmd_buf> [out_buf] OR proc_exec <cptr> <clen> <out_buf>".into(),
                }),
            }
        }
        "re_match" | "re_find" => {
            let is_find = toks[0] == "re_find";
            let (re, ptr, len) = match toks.len() {
                3 => {
                    let re = parse_io_arg(&toks[1], line_no)?;
                    let p = parse_io_arg(&toks[2], line_no)?;
                    let IoArg::Str(ref s) = p else {
                        return Err(ParseError {
                            line: line_no,
                            message: format!("{} expects: {} <re> <\"text\"|bytes> OR <re> <ptr> <len>", toks[0], toks[0]),
                        });
                    };
                    let l = IoArg::Lit(s.len() as i64);
                    (re, p, l)
                }
                4 => (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                ),
                _ => {
                    return Err(ParseError {
                        line: line_no,
                        message: format!("{} expects: {} <re> <\"text\"|bytes> OR <re> <ptr> <len>", toks[0], toks[0]),
                    });
                }
            };
            if is_find {
                Ok(IoExpr::ReFind { re, ptr, len })
            } else {
                Ok(IoExpr::ReMatch { re, ptr, len })
            }
        }
        "file_write" | "file_append" | "path_rename" => {
            let head = toks[0].as_str();
            let (a_ptr, a_len, b_ptr, b_len) = match toks.len() {
                3 => {
                    let ap = parse_io_arg(&toks[1], line_no)?;
                    let bp = parse_io_arg(&toks[2], line_no)?;
                    let (IoArg::Str(as_), IoArg::Str(bs)) = (&ap, &bp) else {
                        return Err(ParseError {
                            line: line_no,
                            message: format!("3-token {head} requires string literals for both arguments"),
                        });
                    };
                    let (al, bl) = (IoArg::Lit(as_.len() as i64), IoArg::Lit(bs.len() as i64));
                    (ap, al, bp, bl)
                }
                4 => {
                    let a1 = parse_io_arg(&toks[1], line_no)?;
                    let a3 = parse_io_arg(&toks[3], line_no)?;
                    if let IoArg::Str(as_) = &a1 {
                        let al = IoArg::Lit(as_.len() as i64);
                        (a1, al, parse_io_arg(&toks[2], line_no)?, a3)
                    } else if let IoArg::Str(bs) = &a3 {
                        let bl = IoArg::Lit(bs.len() as i64);
                        (a1, parse_io_arg(&toks[2], line_no)?, a3, bl)
                    } else {
                        return Err(ParseError {
                            line: line_no,
                            message: format!("4-token {head} requires one of the two slice arguments to be a string literal"),
                        });
                    }
                }
                5 => (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                    parse_io_arg(&toks[4], line_no)?,
                ),
                _ => {
                    return Err(ParseError {
                        line: line_no,
                        message: format!("{head} expects: {head} <p1> <l1> <p2> <l2>"),
                    });
                }
            };
            match head {
                "file_append" => Ok(IoExpr::FileAppend {
                    path_ptr: a_ptr,
                    path_len: a_len,
                    data_ptr: b_ptr,
                    data_len: b_len,
                }),
                "path_rename" => Ok(IoExpr::PathRename {
                    old_ptr: a_ptr,
                    old_len: a_len,
                    new_ptr: b_ptr,
                    new_len: b_len,
                }),
                _ => Ok(IoExpr::FileWrite {
                    path_ptr: a_ptr,
                    path_len: a_len,
                    data_ptr: b_ptr,
                    data_len: b_len,
                }),
            }
        }
        "clock_ns" => Ok(IoExpr::ClockNs),
        "sleep_us" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "sleep_us expects: sleep_us <microseconds>".into(),
                });
            }
            Ok(IoExpr::SleepUs {
                us: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "mem_cmp" | "mem_cmp_ci" => {
            let is_ci = toks[0] == "mem_cmp_ci";
            let (a, alen, b, blen) = if toks.len() == 4
                && let Ok(IoArg::Str(s)) = parse_io_arg(&toks[3], line_no)
            {
                let slen = s.len() as i64;
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    IoArg::Str(s),
                    IoArg::Lit(slen),
                )
            } else if toks.len() == 5 {
                (
                    parse_io_arg(&toks[1], line_no)?,
                    parse_io_arg(&toks[2], line_no)?,
                    parse_io_arg(&toks[3], line_no)?,
                    parse_io_arg(&toks[4], line_no)?,
                )
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: format!(
                        "{} expects: {} <a> <alen> <b> <blen> (or \"lit\")",
                        toks[0], toks[0]
                    ),
                });
            };
            if is_ci {
                Ok(IoExpr::MemCmpCi { a, alen, b, blen })
            } else {
                Ok(IoExpr::MemCmp { a, alen, b, blen })
            }
        }
        "vec_new" => {
            let cap = if toks.len() == 1 {
                IoArg::Lit(16)
            } else if toks.len() == 2 {
                parse_io_arg(&toks[1], line_no)?
            } else {
                return Err(ParseError {
                    line: line_no,
                    message: "vec_new expects: vec_new [cap]".into(),
                });
            };
            Ok(IoExpr::VecNew { cap })
        }
        "vec_get" => {
            if toks.len() != 3 {
                return Err(ParseError {
                    line: line_no,
                    message: "vec_get expects: vec_get <vec> <idx>".into(),
                });
            }
            Ok(IoExpr::VecGet {
                vec: parse_io_arg(&toks[1], line_no)?,
                idx: parse_io_arg(&toks[2], line_no)?,
            })
        }
        "vec_pop" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "vec_pop expects: vec_pop <vec>".into(),
                });
            }
            Ok(IoExpr::VecPop {
                vec: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "vec_len" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "vec_len expects: vec_len <vec>".into(),
                });
            }
            Ok(IoExpr::VecLen {
                vec: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "vec_ptr" => {
            if toks.len() != 2 {
                return Err(ParseError {
                    line: line_no,
                    message: "vec_ptr expects: vec_ptr <vec>".into(),
                });
            }
            Ok(IoExpr::VecPtr {
                vec: parse_io_arg(&toks[1], line_no)?,
            })
        }
        "hotswap_poll" => Ok(IoExpr::HotswapPoll),
        _ => {
            // Bare call shorthand: if not a built-in op, treat as `ext <op> args...`!
            let args = toks[1..]
                .iter()
                .map(|t| parse_io_arg(t, line_no))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(IoExpr::ExtCall {
                name: toks[0].clone(),
                args,
            })
        }
    }
}

/// Parses a single-quoted character literal like `'a'`, `'/'`, `' '`, `'\n'`, `'\0'`, `'\\'`, `'\''`
/// into its Unicode scalar / ASCII code point (`i64`). Returns `None` if `tok` doesn't start with `'`.
pub fn parse_char_literal(tok: &str, line_no: usize) -> Option<Result<i64, ParseError>> {
    if !tok.starts_with('\'') {
        return None;
    }
    let inner = match tok.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(s) if !s.is_empty() => s,
        _ => {
            return Some(Err(ParseError {
                line: line_no,
                message: format!("invalid char literal `{tok}`"),
            }));
        }
    };
    let mut chars = inner.chars();
    let ch = match chars.next() {
        Some('\\') => match (chars.next(), chars.next()) {
            (Some('n'), None) => '\n',
            (Some('r'), None) => '\r',
            (Some('t'), None) => '\t',
            (Some('0'), None) => '\0',
            (Some('\\'), None) => '\\',
            (Some('\''), None) => '\'',
            (Some('"'), None) => '"',
            _ => {
                return Some(Err(ParseError {
                    line: line_no,
                    message: format!("invalid escaped char literal `{tok}`"),
                }));
            }
        },
        Some(c) if chars.next().is_none() => c,
        _ => {
            return Some(Err(ParseError {
                line: line_no,
                message: format!("char literal must contain a single character: `{tok}`"),
            }));
        }
    };
    Some(Ok(i64::from(ch as u32)))
}

fn parse_io_arg(tok: &str, line_no: usize) -> Result<IoArg, ParseError> {
    if tok.starts_with('"') && tok.ends_with('"') && tok.len() >= 2 {
        return Ok(IoArg::Str(tok[1..tok.len() - 1].to_string()));
    }
    if let Some(ch_res) = parse_char_literal(tok, line_no) {
        return Ok(IoArg::Lit(ch_res?));
    }
    if let Some(hex) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")) {
        let v = u64::from_str_radix(hex, 16).map_err(|_| ParseError {
            line: line_no,
            message: format!("invalid hex literal `{tok}`"),
        })?;
        return Ok(IoArg::Lit(v as i64));
    }
    if let Ok(v) = tok.parse::<i64>() {
        return Ok(IoArg::Lit(v));
    }
    Ok(IoArg::Var(tok.to_string()))
}

fn parse_binop(s: &str) -> Option<BinOp> {
    Some(match s {
        "add" => BinOp::Add,
        "sub" => BinOp::Sub,
        "mul" => BinOp::Mul,
        "div" => BinOp::Div,
        "divz" => BinOp::Divz,
        "rem" => BinOp::Rem,
        "mod" => BinOp::Mod,
        "min" => BinOp::Min,
        "max" => BinOp::Max,
        "eq" => BinOp::Eq,
        "ne" => BinOp::Ne,
        "lt" => BinOp::Lt,
        "le" => BinOp::Le,
        "gt" => BinOp::Gt,
        "ge" => BinOp::Ge,
        "and" => BinOp::And,
        "or" => BinOp::Or,
        "xor" => BinOp::Xor,
        "shl" => BinOp::Shl,
        "shr" => BinOp::Shr,
        "ushr" => BinOp::Ushr,
        "ult" => BinOp::Ult,
        "ule" => BinOp::Ule,
        "ugt" => BinOp::Ugt,
        "uge" => BinOp::Uge,
        _ => return None,
    })
}

fn parse_unop(s: &str) -> Option<UnOp> {
    Some(match s {
        "neg" => UnOp::Neg,
        "abs" => UnOp::Abs,
        "not" => UnOp::Not,
        _ => return None,
    })
}
