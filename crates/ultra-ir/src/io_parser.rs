use crate::{
    BinOp, ExtFnDef, FfiTy, IoArg, IoDef, IoExpr, IoStmt, ParseError, UnOp,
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
        } else if ch == '(' || ch == ')' {
            chars.next();
            tokens.push(ch.to_string());
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '(' || c == ')' {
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
    let (name, params, param_structs) = if let Some((np, pp)) = rest_no_ret.split_once('(') {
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
        if !inner.is_empty() {
            for p in inner.split(',') {
                let p = p.trim();
                if let Some((l, r)) = p.split_once(':') {
                    let pname = l.trim().to_string();
                    let pty = r.trim();
                    params.push(pname);
                    if !pty.is_empty() && !is_prim_ty(pty) {
                        pstructs.push(Some(pty.to_string()));
                    } else {
                        pstructs.push(None);
                    }
                } else {
                    params.push(p.to_string());
                    pstructs.push(None);
                }
            }
        }
        (np.trim().to_string(), params, pstructs)
    } else {
        (rest_no_ret.to_string(), Vec::new(), Vec::new())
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
        body: Vec::new(),
    })
}

#[derive(Debug)]
enum BlockTerm {
    End,
    Else,
    Elif(usize, Vec<String>),
}

/// Parses an indented/structured block of `io` statements from collected `(line_no, raw_line)` pairs.
pub fn parse_io_block(lines: &[(usize, String)]) -> Result<Vec<IoStmt>, ParseError> {
    let mut pos = 0;
    let mut tmp_counter = 0usize;
    let (stmts, term) = parse_io_stmts_until(lines, &mut pos, false, false, &mut tmp_counter)?;
    if !matches!(term, BlockTerm::End) {
        return Err(ParseError {
            line: lines.last().map_or(1, |(l, _)| *l),
            message: "unexpected `else`/`elif` without matching `if`".into(),
        });
    }
    Ok(stmts)
}

fn infix_op(tok: &str) -> Option<(u8, &'static str)> {
    Some(match tok {
        "||" => (1, "or"),
        "&&" => (2, "and"),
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

/// Desugars whitespace-separated infix expressions (`a + b * c`, `ch >= 'a' && ch <= 'z'`, `!x`)
/// into flat prefix SSA statements pushed onto `pre`, returning a prefix token slice.
/// Prefix expressions containing no infix operator tokens pass through untouched!
fn desugar_infix(
    toks: &[String],
    line_no: usize,
    tmp_counter: &mut usize,
    pre: &mut Vec<IoStmt>,
) -> Result<Vec<String>, ParseError> {
    if toks.len() == 2 && toks[0] == "!" {
        return Ok(vec!["not".to_string(), toks[1].clone()]);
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
    let lhs_toks = desugar_infix(&toks[..idx], line_no, tmp_counter, pre)?;
    let lhs_arg = if lhs_toks.len() == 1 {
        lhs_toks[0].clone()
    } else {
        let lhs_expr = parse_io_expr(&lhs_toks, line_no)?;
        let tmp = format!("__in_{}", *tmp_counter);
        *tmp_counter += 1;
        pre.push(IoStmt::Let {
            name: tmp.clone(),
            expr: lhs_expr,
        });
        tmp
    };
    let rhs_toks = desugar_infix(&toks[idx + 1..], line_no, tmp_counter, pre)?;
    let rhs_arg = if rhs_toks.len() == 1 {
        rhs_toks[0].clone()
    } else {
        let rhs_expr = parse_io_expr(&rhs_toks, line_no)?;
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
    tmp_counter: &mut usize,
    pre: &mut Vec<IoStmt>,
) -> Result<Vec<String>, ParseError> {
    let mut flat = Vec::with_capacity(toks.len());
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
            let inner = desugar_parens(&toks[i + 1..j], line_no, tmp_counter, pre)?;
            let inner_in = desugar_infix(&inner, line_no, tmp_counter, pre)?;
            let expr = parse_io_expr(&inner_in, line_no)?;
            let tmp = format!("__sub_{}", *tmp_counter);
            *tmp_counter += 1;
            pre.push(IoStmt::Let {
                name: tmp.clone(),
                expr,
            });
            flat.push(tmp);
            i = j + 1;
        } else if let Some((var, field)) = split_field_access(&toks[i]) {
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
    tmp_counter: &mut usize,
) -> Result<Vec<IoStmt>, ParseError> {
    let mut stmts = Vec::new();
    let flat_p = desugar_parens(cond_toks, line_no, tmp_counter, &mut stmts)?;
    let flat_cond = desugar_infix(&flat_p, line_no, tmp_counter, &mut stmts)?;
    let cond = if flat_cond.len() == 1 {
        parse_io_arg(&flat_cond[0], line_no)?
    } else if !flat_cond.is_empty() {
        let cond_expr = parse_io_expr(&flat_cond, line_no)?;
        let tmp_name = format!("__cond_{}", *tmp_counter);
        *tmp_counter += 1;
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
    let (body, term) = parse_io_stmts_until(lines, pos, true, true, tmp_counter)?;
    let else_body = match term {
        BlockTerm::End => Vec::new(),
        BlockTerm::Else => {
            let (eb, _) = parse_io_stmts_until(lines, pos, true, false, tmp_counter)?;
            eb
        }
        BlockTerm::Elif(elif_line, elif_toks) => {
            parse_if_chain(&elif_toks, elif_line, lines, pos, tmp_counter)?
        }
    };
    stmts.push(IoStmt::If {
        cond,
        body,
        else_body,
    });
    Ok(stmts)
}

fn parse_io_stmts_until(
    lines: &[(usize, String)],
    pos: &mut usize,
    expect_end: bool,
    allow_else: bool,
    tmp_counter: &mut usize,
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
        let is_assign = toks.len() >= 3 && matches!(toks[1].as_str(), "=" | "+=" | "-=" | "*=");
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
            "while" => {
                if toks.len() < 2 {
                    return Err(ParseError {
                        line: *line_no,
                        message: "while expects a condition expression".into(),
                    });
                }
                let mut pre = Vec::new();
                let flat_p = desugar_parens(&toks[1..], *line_no, tmp_counter, &mut pre)?;
                let flat_cond = desugar_infix(&flat_p, *line_no, tmp_counter, &mut pre)?;
                if flat_cond.len() == 1 && pre.is_empty() {
                    let cond = parse_io_arg(&flat_cond[0], *line_no)?;
                    let (body, _) = parse_io_stmts_until(lines, pos, true, false, tmp_counter)?;
                    out.push(IoStmt::While { cond, body });
                } else {
                    let cond_expr = parse_io_expr(&flat_cond, *line_no)?;
                    let tmp_name = format!("__while_{}", *tmp_counter);
                    *tmp_counter += 1;
                    out.extend(pre.iter().cloned());
                    out.push(IoStmt::Let {
                        name: tmp_name.clone(),
                        expr: cond_expr.clone(),
                    });
                    let (mut body, _) =
                        parse_io_stmts_until(lines, pos, true, false, tmp_counter)?;
                    for p in pre {
                        if let IoStmt::Let { name, expr } = p {
                            body.push(IoStmt::Set { name, expr });
                        } else {
                            body.push(p);
                        }
                    }
                    body.push(IoStmt::Set {
                        name: tmp_name.clone(),
                        expr: cond_expr,
                    });
                    out.push(IoStmt::While {
                        cond: IoArg::Var(tmp_name),
                        body,
                    });
                }
            }
            "if" => {
                let chain = parse_if_chain(&toks[1..], *line_no, lines, pos, tmp_counter)?;
                out.extend(chain);
            }
            "" => {
                // Assignment / compound assignment / typed local / struct field write.
                let lhs = toks[0].as_str();
                let op_tok = toks[1].as_str();
                let rhs_p = desugar_parens(&toks[2..], *line_no, tmp_counter, &mut out)?;
                let rhs_in = desugar_infix(&rhs_p, *line_no, tmp_counter, &mut out)?;
                let rhs_expr = parse_io_expr(&rhs_in, *line_no)?;
                let compound_op = match op_tok {
                    "+=" => Some(BinOp::Add),
                    "-=" => Some(BinOp::Sub),
                    "*=" => Some(BinOp::Mul),
                    _ => None,
                };
                if let Some((var, field)) = split_field_access(lhs) {
                    let mut val_arg = match rhs_expr {
                        IoExpr::Val(a) => a,
                        other => {
                            let tmp = format!("__sv_{}", *tmp_counter);
                            *tmp_counter += 1;
                            out.push(IoStmt::Let {
                                name: tmp.clone(),
                                expr: other,
                            });
                            IoArg::Var(tmp)
                        }
                    };
                    if let Some(bop) = compound_op {
                        let old_tmp = format!("__so_{}", *tmp_counter);
                        *tmp_counter += 1;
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
                        let upd_tmp = format!("__su_{}", *tmp_counter);
                        *tmp_counter += 1;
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
                    if compound_op.is_some() || !is_ident(vname) || !is_ident(sname) {
                        return Err(ParseError {
                            line: *line_no,
                            message: format!("invalid typed binding `{lhs} {op_tok} ...`"),
                        });
                    }
                    let val_arg = match rhs_expr {
                        IoExpr::Val(a) => a,
                        other => {
                            let tmp = format!("__sc_{}", *tmp_counter);
                            *tmp_counter += 1;
                            out.push(IoStmt::Let {
                                name: tmp.clone(),
                                expr: other,
                            });
                            IoArg::Var(tmp)
                        }
                    };
                    out.push(IoStmt::Let {
                        name: vname.to_string(),
                        expr: IoExpr::ExtCall {
                            name: "__struct_cast".to_string(),
                            args: vec![IoArg::Str(sname.to_string()), val_arg],
                        },
                    });
                } else if let Some(bop) = compound_op {
                    let rhs_arg = match rhs_expr {
                        IoExpr::Val(a) => a,
                        other => {
                            let tmp = format!("__ca_{}", *tmp_counter);
                            *tmp_counter += 1;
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
                let flat = desugar_parens(&toks, *line_no, tmp_counter, &mut out)?;
                let fhead = flat[0].as_str();
                let fis_assign = flat.len() >= 3 && flat[1] == "=";
                match if fis_assign { "" } else { fhead } {
                    "for_range" => {
                        if flat.len() != 4 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "for_range expects: for_range <var> <start> <end>".into(),
                            });
                        }
                        let var = flat[1].clone();
                        let start = parse_io_arg(&flat[2], *line_no)?;
                        let end = parse_io_arg(&flat[3], *line_no)?;
                        let (body, _) =
                            parse_io_stmts_until(lines, pos, true, false, tmp_counter)?;
                        out.push(IoStmt::ForRange {
                            var,
                            start,
                            end,
                            body,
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
                        let (body, _) =
                            parse_io_stmts_until(lines, pos, true, false, tmp_counter)?;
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
                    "set" => {
                        if flat.len() < 3 {
                            return Err(ParseError {
                                line: *line_no,
                                message: "set expects: set <var> <expr...>".into(),
                            });
                        }
                        let name = flat[1].clone();
                        let rhs = desugar_infix(&flat[2..], *line_no, tmp_counter, &mut out)?;
                        let expr = parse_io_expr(&rhs, *line_no)?;
                        out.push(IoStmt::Set { name, expr });
                    }
                    _ => {
                        if fis_assign {
                            let name = flat[0].clone();
                            let rhs = desugar_infix(&flat[2..], *line_no, tmp_counter, &mut out)?;
                            let expr = parse_io_expr(&rhs, *line_no)?;
                            out.push(IoStmt::Let { name, expr });
                        } else {
                            let rhs = desugar_infix(&flat, *line_no, tmp_counter, &mut out)?;
                            let expr = parse_io_expr(&rhs, *line_no)?;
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

fn parse_io_expr(toks: &[String], line_no: usize) -> Result<IoExpr, ParseError> {
    if toks.len() == 1 {
        if toks[0] == "hotswap_poll" {
            return Ok(IoExpr::HotswapPoll);
        }
        if toks[0] == "arg_count" {
            return Ok(IoExpr::ArgCount);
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
            let (col, col_name) = match toks[3].parse::<usize>() {
                Ok(idx) => (idx, None),
                Err(_) => (0, Some(toks[3].clone())),
            };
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
            if toks.len() != 5 {
                return Err(ParseError {
                    line: line_no,
                    message: "mem_find expects: mem_find <hay> <hlen> <needle> <nlen>".into(),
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
