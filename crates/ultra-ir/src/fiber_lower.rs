//! Stackless Fiber Source & IR State-Machine Lowering Pass (RFD0006).
//!
//! Lowers cooperative stackless `fiber` declarations containing `yield`,
//! `yield_wait_read`, `yield_wait_write`, and `yield_sleep` into standard
//! `UltraIR` `io` routines (`__finit_<name>`, `__fstep_<name>`, and static
//! `__fiber_dispatch`) requiring **0 new backend opcodes**, **0 indirect calls**,
//! and **0 stack-switching assembly**.
//!
//! ## Flat Frame Layout (`align16(40 + 8 * K)` bytes)
//! - `@0`  `pc: i64` (`0` = entry, `1..=Y` = resume after yield `k`, `-1` = done)
//! - `@8`  `status: i64` (`0=DONE`, `1=YIELD`, `2=WAIT_READ`, `3=WAIT_WRITE`, `4=WAIT_TIMER`)
//! - `@16` `out_val: i64` (yielded value / fd / sleep-ms, or return value when done)
//! - `@24` `resume_val: i64` (last resume value passed to `fiber_step`)
//! - `@32` `kind: i64` (dense compile-time fiber type ID `0..F-1`)
//! - `@40 + 8*j` `live_slot_j: i64` (`j in 0..K-1`, packed via interference coloring)

use crate::format::format_module;
use crate::io_parser;
use crate::{BinOp, IoArg, IoDef, IoExpr, IoStmt, Module};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Fiber completed normally (`out_val` holds return value).
pub const FIBER_DONE: i64 = 0;
/// Fiber cooperatively yielded (`out_val` holds yielded value).
pub const FIBER_YIELD: i64 = 1;
/// Fiber suspended waiting for read readiness (`out_val` holds fd).
pub const FIBER_WAIT_READ: i64 = 2;
/// Fiber suspended waiting for write readiness (`out_val` holds fd).
pub const FIBER_WAIT_WRITE: i64 = 3;
/// Fiber suspended waiting for timer (`out_val` holds sleep milliseconds).
pub const FIBER_WAIT_TIMER: i64 = 4;

/// Byte offsets of the fixed 40-byte fiber frame header.
pub const FRAME_OFF_PC: i64 = 0;
pub const FRAME_OFF_STATUS: i64 = 8;
pub const FRAME_OFF_OUT_VAL: i64 = 16;
pub const FRAME_OFF_RESUME_VAL: i64 = 24;
pub const FRAME_OFF_KIND: i64 = 32;
pub const FRAME_HEADER_BYTES: usize = 40;
pub const FRAME_SLOT_STRIDE: usize = 8;

/// Internal parameter/local names reserved by lowered `__finit_*` / `__fstep_*` / `__fiber_dispatch`.
const FRAME_VAR: &str = "__ff_frame";
const RESUME_VAR: &str = "__ff_resume";
const STATE_VAR: &str = "__ff_st";

/// Computes 16-byte aligned frame allocation size for `live_slots` i64 slots:
/// `align16(40 + 8 * K)`.
#[inline]
pub const fn frame_size_bytes(live_slots: usize) -> usize {
    let raw = FRAME_HEADER_BYTES + FRAME_SLOT_STRIDE * live_slots;
    (raw + 15) & !15
}

/// Computes the byte offset of live slot `slot_idx` inside a fiber frame (`40 + 8 * j`).
#[inline]
pub const fn frame_slot_offset(slot_idx: usize) -> i64 {
    (FRAME_HEADER_BYTES + FRAME_SLOT_STRIDE * slot_idx) as i64
}

/// Parsed stackless `fiber` declaration prior to state-machine lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiberDef {
    pub name: String,
    pub params: Vec<String>,
    pub param_structs: Vec<Option<String>>,
    pub param_arrays: Vec<Option<u8>>,
    pub body: Vec<IoStmt>,
}

/// Exact frame layout and liveness metadata computed for a lowered `fiber`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiberFrameLayout {
    pub name: String,
    pub kind_id: i64,
    pub yield_count: usize,
    pub live_slot_count: usize,
    pub frame_bytes: usize,
    /// Map from variable name to assigned frame slot `0..live_slot_count-1`.
    pub var_slots: BTreeMap<String, usize>,
    /// Assigned frame slot (if live at entry) for each parameter `0..params.len()-1`.
    pub param_slots: Vec<Option<usize>>,
    /// Exact set of variables live across each suspension point `k` (`index k-1` for yield `k`).
    pub yield_live_vars: Vec<BTreeSet<String>>,
}

/// Lowered pair of standard `UltraIR` `io` routines for one `fiber`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweredFiber {
    pub layout: FiberFrameLayout,
    pub init_io: IoDef,
    pub step_io: IoDef,
}

/// Lowered output for a complete collection of `fiber` declarations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweredFibers {
    pub fibers: Vec<LoweredFiber>,
    pub dispatch_io: IoDef,
}

// ============================================================================
// 1. CFG Representation & Construction
// ============================================================================

type BlockId = usize;

#[derive(Debug, Clone)]
struct CfgBlock {
    /// If `Some((yield_id, dst))`, this block is the resume entry point for
    /// suspension point `yield_id` (`1..=Y`), optionally assigning `resume_val` to `dst`.
    yield_resume: Option<(usize, Option<String>)>,
    /// Straight-line (or yield-free nested) statements executed in this block.
    stmts: Vec<IoStmt>,
    term: Terminator,
}

#[derive(Debug, Clone)]
enum Terminator {
    Unset,
    Jump(BlockId),
    Branch {
        cond: IoArg,
        then_bb: BlockId,
        else_bb: BlockId,
    },
    Yield {
        yield_id: usize,
        status: i64,
        val: IoArg,
        resume_bb: BlockId,
    },
    Return {
        val: IoArg,
    },
    Exit {
        code: IoArg,
    },
}

impl Terminator {
    fn successors(&self) -> Vec<BlockId> {
        match self {
            Terminator::Unset | Terminator::Return { .. } | Terminator::Exit { .. } => Vec::new(),
            Terminator::Jump(b) => vec![*b],
            Terminator::Branch {
                then_bb, else_bb, ..
            } => {
                if then_bb == else_bb {
                    vec![*then_bb]
                } else {
                    vec![*then_bb, *else_bb]
                }
            }
            Terminator::Yield { resume_bb, .. } => vec![*resume_bb],
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct LoopTargets {
    break_bb: BlockId,
    continue_bb: BlockId,
}

struct CfgBuilder {
    blocks: Vec<CfgBlock>,
    cur: BlockId,
    terminated: bool,
    yield_count: usize,
    tmp_counter: usize,
}

impl CfgBuilder {
    fn new() -> Self {
        let entry = CfgBlock {
            yield_resume: None,
            stmts: Vec::new(),
            term: Terminator::Unset,
        };
        Self {
            blocks: vec![entry],
            cur: 0,
            terminated: false,
            yield_count: 0,
            tmp_counter: 0,
        }
    }

    fn new_block(&mut self, yield_resume: Option<(usize, Option<String>)>) -> BlockId {
        let id = self.blocks.len();
        self.blocks.push(CfgBlock {
            yield_resume,
            stmts: Vec::new(),
            term: Terminator::Unset,
        });
        id
    }

    fn switch_to(&mut self, bb: BlockId) {
        self.cur = bb;
        self.terminated = !matches!(self.blocks[bb].term, Terminator::Unset);
    }

    fn fresh_tmp(&mut self, prefix: &str) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("__ff_{prefix}_{id}")
    }

    fn push_stmt(&mut self, stmt: IoStmt) {
        if !self.terminated {
            self.blocks[self.cur].stmts.push(stmt);
        }
    }

    fn terminate(&mut self, term: Terminator) {
        if !self.terminated {
            self.blocks[self.cur].term = term;
            self.terminated = true;
        }
    }

    fn lower_stmts(
        &mut self,
        stmts: &[IoStmt],
        loop_ctx: Option<LoopTargets>,
        is_top_level: bool,
    ) -> Result<(), String> {
        let last_idx = stmts.len().saturating_sub(1);
        for (idx, stmt) in stmts.iter().enumerate() {
            if self.terminated {
                break;
            }
            if let Some(y) = extract_yield_stmt(stmt)? {
                self.yield_count += 1;
                let yid = self.yield_count;
                let res_bb = self.new_block(Some((yid, y.dst)));
                self.terminate(Terminator::Yield {
                    yield_id: yid,
                    status: y.status,
                    val: y.val,
                    resume_bb: res_bb,
                });
                self.switch_to(res_bb);
                continue;
            }

            match stmt {
                IoStmt::Return { expr } => {
                    let val = self.eval_opt_expr(expr.as_ref());
                    self.terminate(Terminator::Return { val });
                }
                IoStmt::Exit { code } => {
                    self.terminate(Terminator::Exit { code: code.clone() });
                }
                IoStmt::Probe { .. } => {
                    self.push_stmt(stmt.clone());
                }
                IoStmt::Break => {
                    if let Some(lt) = loop_ctx {
                        self.terminate(Terminator::Jump(lt.break_bb));
                    } else {
                        return Err("`break` used outside of a loop in fiber".into());
                    }
                }
                IoStmt::Continue => {
                    if let Some(lt) = loop_ctx {
                        self.terminate(Terminator::Jump(lt.continue_bb));
                    } else {
                        return Err("`continue` used outside of a loop in fiber".into());
                    }
                }
                IoStmt::If {
                    cond,
                    body,
                    else_body,
                } => {
                    let must_split = stmts_contain_yield(body)
                        || stmts_contain_yield(else_body)
                        || (loop_ctx.is_some()
                            && (stmts_have_uncaptured_loop_ctrl(body)
                                || stmts_have_uncaptured_loop_ctrl(else_body)));
                    if !must_split {
                        let rewritten_body = rewrite_inline_returns(body, &mut self.tmp_counter)?;
                        let rewritten_else =
                            rewrite_inline_returns(else_body, &mut self.tmp_counter)?;
                        self.push_stmt(IoStmt::If {
                            cond: cond.clone(),
                            body: rewritten_body,
                            else_body: rewritten_else,
                        });
                    } else {
                        let then_bb = self.new_block(None);
                        let join_bb = self.new_block(None);
                        let else_bb = if else_body.is_empty() {
                            join_bb
                        } else {
                            self.new_block(None)
                        };
                        self.terminate(Terminator::Branch {
                            cond: cond.clone(),
                            then_bb,
                            else_bb,
                        });

                        self.switch_to(then_bb);
                        self.lower_stmts(body, loop_ctx, false)?;
                        if !self.terminated {
                            self.terminate(Terminator::Jump(join_bb));
                        }

                        if !else_body.is_empty() {
                            self.switch_to(else_bb);
                            self.lower_stmts(else_body, loop_ctx, false)?;
                            if !self.terminated {
                                self.terminate(Terminator::Jump(join_bb));
                            }
                        }

                        self.switch_to(join_bb);
                    }
                }
                IoStmt::While { cond, body } => {
                    if !stmts_contain_yield(body) {
                        let rewritten_body = rewrite_inline_returns(body, &mut self.tmp_counter)?;
                        self.push_stmt(IoStmt::While {
                            cond: cond.clone(),
                            body: rewritten_body,
                        });
                    } else {
                        let hdr_bb = self.new_block(None);
                        let body_bb = self.new_block(None);
                        let exit_bb = self.new_block(None);
                        self.terminate(Terminator::Jump(hdr_bb));

                        self.switch_to(hdr_bb);
                        if matches!(cond, IoArg::Lit(n) if *n != 0) {
                            self.terminate(Terminator::Jump(body_bb));
                        } else if matches!(cond, IoArg::Lit(0)) {
                            self.terminate(Terminator::Jump(exit_bb));
                        } else {
                            self.terminate(Terminator::Branch {
                                cond: cond.clone(),
                                then_bb: body_bb,
                                else_bb: exit_bb,
                            });
                        }

                        self.switch_to(body_bb);
                        self.lower_stmts(
                            body,
                            Some(LoopTargets {
                                break_bb: exit_bb,
                                continue_bb: hdr_bb,
                            }),
                            false,
                        )?;
                        if !self.terminated {
                            self.terminate(Terminator::Jump(hdr_bb));
                        }

                        self.switch_to(exit_bb);
                    }
                }
                IoStmt::ForRange {
                    var,
                    start,
                    end,
                    body,
                } => {
                    if !stmts_contain_yield(body) {
                        let rewritten_body = rewrite_inline_returns(body, &mut self.tmp_counter)?;
                        self.push_stmt(IoStmt::ForRange {
                            var: var.clone(),
                            start: start.clone(),
                            end: end.clone(),
                            body: rewritten_body,
                        });
                    } else {
                        // Lower `for var in start..end` into explicit CFG loop so `var` and
                        // non-constant `end` participate in exact backward liveness analysis.
                        self.push_stmt(IoStmt::Set {
                            name: var.clone(),
                            expr: IoExpr::Val(start.clone()),
                        });
                        let end_arg = match end {
                            IoArg::Lit(_) => end.clone(),
                            _ => {
                                let end_var = self.fresh_tmp("fend");
                                self.push_stmt(IoStmt::Let {
                                    name: end_var.clone(),
                                    expr: IoExpr::Val(end.clone()),
                                });
                                IoArg::Var(end_var)
                            }
                        };

                        let hdr_bb = self.new_block(None);
                        let body_bb = self.new_block(None);
                        let step_bb = self.new_block(None);
                        let exit_bb = self.new_block(None);
                        self.terminate(Terminator::Jump(hdr_bb));

                        self.switch_to(hdr_bb);
                        let cond_var = self.fresh_tmp("fcnd");
                        self.push_stmt(IoStmt::Let {
                            name: cond_var.clone(),
                            expr: IoExpr::Bin {
                                op: BinOp::Lt,
                                a: IoArg::Var(var.clone()),
                                b: end_arg,
                            },
                        });
                        self.terminate(Terminator::Branch {
                            cond: IoArg::Var(cond_var),
                            then_bb: body_bb,
                            else_bb: exit_bb,
                        });

                        self.switch_to(body_bb);
                        self.lower_stmts(
                            body,
                            Some(LoopTargets {
                                break_bb: exit_bb,
                                continue_bb: step_bb,
                            }),
                            false,
                        )?;
                        if !self.terminated {
                            self.terminate(Terminator::Jump(step_bb));
                        }

                        self.switch_to(step_bb);
                        self.push_stmt(IoStmt::Set {
                            name: var.clone(),
                            expr: IoExpr::Bin {
                                op: BinOp::Add,
                                a: IoArg::Var(var.clone()),
                                b: IoArg::Lit(1),
                            },
                        });
                        self.terminate(Terminator::Jump(hdr_bb));

                        self.switch_to(exit_bb);
                    }
                }
                IoStmt::ForTbl {
                    table,
                    id_var,
                    body,
                } => {
                    if stmts_contain_yield(body) {
                        return Err(format!(
                            "`yield` inside `for_tbl {table}` is not supported (collect row IDs into a `vec` first)"
                        ));
                    }
                    let rewritten_body = rewrite_inline_returns(body, &mut self.tmp_counter)?;
                    self.push_stmt(IoStmt::ForTbl {
                        table: table.clone(),
                        id_var: id_var.clone(),
                        body: rewritten_body,
                    });
                }
                IoStmt::Expr(expr) if is_top_level && idx == last_idx => {
                    // Trailing expression at the end of a fiber acts as implicit return value.
                    let val = self.eval_expr(expr);
                    self.terminate(Terminator::Return { val });
                }
                other => {
                    self.push_stmt(other.clone());
                }
            }
        }
        Ok(())
    }

    fn eval_opt_expr(&mut self, expr: Option<&IoExpr>) -> IoArg {
        match expr {
            Some(e) => self.eval_expr(e),
            None => IoArg::Lit(0),
        }
    }

    fn eval_expr(&mut self, expr: &IoExpr) -> IoArg {
        match expr {
            IoExpr::Val(a) => a.clone(),
            other => {
                let tmp = self.fresh_tmp("ret");
                self.push_stmt(IoStmt::Let {
                    name: tmp.clone(),
                    expr: other.clone(),
                });
                IoArg::Var(tmp)
            }
        }
    }

    /// Canonicalizes block IDs so:
    /// - `0` is always the fiber entry block (`frame.pc == 0`)
    /// - `1..=Y` are the yield resume blocks (`frame.pc == 1..=Y`) in yield order
    /// - `Y+1..M-1` are the remaining reachable internal CFG blocks
    ///
    /// Unreachable dead blocks (e.g. after unconditional `return`/`break`) are dropped.
    fn canonicalize(self) -> (Vec<CfgBlock>, usize) {
        // BFS reachability from block 0.
        let mut reachable = vec![false; self.blocks.len()];
        let mut queue = std::collections::VecDeque::new();
        reachable[0] = true;
        queue.push_back(0usize);
        while let Some(bb) = queue.pop_front() {
            for succ in self.blocks[bb].term.successors() {
                if !reachable[succ] {
                    reachable[succ] = true;
                    queue.push_back(succ);
                }
            }
        }

        // Collect reachable yield resume blocks in original yield_id order.
        let mut resume_blocks: Vec<(usize, BlockId)> = Vec::new();
        let mut internal_blocks: Vec<BlockId> = Vec::new();
        for (id, blk) in self.blocks.iter().enumerate() {
            if !reachable[id] || id == 0 {
                continue;
            }
            if let Some((yid, _)) = blk.yield_resume {
                resume_blocks.push((yid, id));
            } else {
                internal_blocks.push(id);
            }
        }
        resume_blocks.sort_by_key(|(yid, _)| *yid);

        let mut old_to_new: HashMap<BlockId, BlockId> = HashMap::new();
        let mut new_blocks: Vec<CfgBlock> = Vec::new();

        // 0: Entry
        old_to_new.insert(0, 0);
        new_blocks.push(self.blocks[0].clone());

        // 1..=Y: Yield resume blocks (renumber yield_id densely to match BlockId)
        let mut yield_remap: HashMap<usize, usize> = HashMap::new();
        for (idx, (old_yid, old_bb)) in resume_blocks.iter().enumerate() {
            let new_id = idx + 1;
            old_to_new.insert(*old_bb, new_id);
            yield_remap.insert(*old_yid, new_id);
            let mut blk = self.blocks[*old_bb].clone();
            if let Some((_, dst)) = blk.yield_resume {
                blk.yield_resume = Some((new_id, dst));
            }
            new_blocks.push(blk);
        }
        let yield_count = resume_blocks.len();

        // Y+1..M-1: Internal blocks
        for old_bb in internal_blocks {
            let new_id = new_blocks.len();
            old_to_new.insert(old_bb, new_id);
            new_blocks.push(self.blocks[old_bb].clone());
        }

        // Remap all terminator targets and yield IDs.
        for blk in &mut new_blocks {
            match &mut blk.term {
                Terminator::Unset => {
                    blk.term = Terminator::Return { val: IoArg::Lit(0) };
                }
                Terminator::Jump(t) => {
                    *t = old_to_new[t];
                }
                Terminator::Branch {
                    then_bb, else_bb, ..
                } => {
                    *then_bb = old_to_new[then_bb];
                    *else_bb = old_to_new[else_bb];
                }
                Terminator::Yield {
                    yield_id,
                    resume_bb,
                    ..
                } => {
                    *yield_id = yield_remap[yield_id];
                    *resume_bb = old_to_new[resume_bb];
                }
                Terminator::Return { .. } | Terminator::Exit { .. } => {}
            }
        }

        (new_blocks, yield_count)
    }
}

struct ParsedYield {
    dst: Option<String>,
    status: i64,
    val: IoArg,
}

fn extract_yield_expr(expr: &IoExpr) -> Result<Option<(i64, IoArg)>, String> {
    match expr {
        IoExpr::Val(IoArg::Var(name)) if name == "yield" => Ok(Some((FIBER_YIELD, IoArg::Lit(0)))),
        IoExpr::ExtCall { name, args } => match name.as_str() {
            "yield" | "__fiber_yield_1" => {
                if args.is_empty() {
                    Ok(Some((FIBER_YIELD, IoArg::Lit(0))))
                } else if args.len() == 1 {
                    Ok(Some((FIBER_YIELD, args[0].clone())))
                } else {
                    Err(format!(
                        "`yield` expects 0 or 1 argument, got {}",
                        args.len()
                    ))
                }
            }
            "yield_wait_read" | "__fiber_yield_2" => {
                if args.len() == 1 {
                    Ok(Some((FIBER_WAIT_READ, args[0].clone())))
                } else {
                    Err(format!(
                        "`yield_wait_read` expects 1 argument `<fd>`, got {}",
                        args.len()
                    ))
                }
            }
            "yield_wait_write" | "__fiber_yield_3" => {
                if args.len() == 1 {
                    Ok(Some((FIBER_WAIT_WRITE, args[0].clone())))
                } else {
                    Err(format!(
                        "`yield_wait_write` expects 1 argument `<fd>`, got {}",
                        args.len()
                    ))
                }
            }
            "yield_sleep" | "__fiber_yield_4" => {
                if args.len() == 1 {
                    Ok(Some((FIBER_WAIT_TIMER, args[0].clone())))
                } else {
                    Err(format!(
                        "`yield_sleep` expects 1 argument `<ms>`, got {}",
                        args.len()
                    ))
                }
            }
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

fn extract_yield_stmt(stmt: &IoStmt) -> Result<Option<ParsedYield>, String> {
    match stmt {
        IoStmt::Expr(e) => Ok(extract_yield_expr(e)?.map(|(status, val)| ParsedYield {
            dst: None,
            status,
            val,
        })),
        IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
            Ok(extract_yield_expr(expr)?.map(|(status, val)| ParsedYield {
                dst: Some(name.clone()),
                status,
                val,
            }))
        }
        _ => Ok(None),
    }
}

fn stmt_is_yield(stmt: &IoStmt) -> bool {
    matches!(extract_yield_stmt(stmt), Ok(Some(_)) | Err(_))
}

fn stmts_contain_yield(stmts: &[IoStmt]) -> bool {
    for stmt in stmts {
        if stmt_is_yield(stmt) {
            return true;
        }
        match stmt {
            IoStmt::If {
                body, else_body, ..
            } if stmts_contain_yield(body) || stmts_contain_yield(else_body) => {
                return true;
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. }
                if stmts_contain_yield(body) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Returns true if `stmts` contains a `break` or `continue` not captured by an inner loop.
fn stmts_have_uncaptured_loop_ctrl(stmts: &[IoStmt]) -> bool {
    for stmt in stmts {
        match stmt {
            IoStmt::Break | IoStmt::Continue => return true,
            IoStmt::If {
                body, else_body, ..
            } => {
                if stmts_have_uncaptured_loop_ctrl(body)
                    || stmts_have_uncaptured_loop_ctrl(else_body)
                {
                    return true;
                }
            }
            // Inner loops capture their own `break` / `continue`.
            IoStmt::While { .. } | IoStmt::ForRange { .. } | IoStmt::ForTbl { .. } => {}
            _ => {}
        }
    }
    false
}

/// Rewrites `IoStmt::Return` inside yield-free inline sub-blocks so early returns properly
/// finalize the fiber frame (`pc = -1`, `status = 0`, `out_val = val`) and return `FIBER_DONE`.
fn rewrite_inline_returns(
    stmts: &[IoStmt],
    tmp_counter: &mut usize,
) -> Result<Vec<IoStmt>, String> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            IoStmt::Return { expr } => {
                let val_arg = match expr {
                    None => IoArg::Lit(0),
                    Some(IoExpr::Val(a)) => a.clone(),
                    Some(other) => {
                        let tmp = format!("__ff_iret_{}", *tmp_counter);
                        *tmp_counter += 1;
                        out.push(IoStmt::Let {
                            name: tmp.clone(),
                            expr: other.clone(),
                        });
                        IoArg::Var(tmp)
                    }
                };
                emit_done_return(&mut out, val_arg);
            }
            IoStmt::If {
                cond,
                body,
                else_body,
            } => {
                out.push(IoStmt::If {
                    cond: cond.clone(),
                    body: rewrite_inline_returns(body, tmp_counter)?,
                    else_body: rewrite_inline_returns(else_body, tmp_counter)?,
                });
            }
            IoStmt::While { cond, body } => {
                out.push(IoStmt::While {
                    cond: cond.clone(),
                    body: rewrite_inline_returns(body, tmp_counter)?,
                });
            }
            IoStmt::ForRange {
                var,
                start,
                end,
                body,
            } => {
                out.push(IoStmt::ForRange {
                    var: var.clone(),
                    start: start.clone(),
                    end: end.clone(),
                    body: rewrite_inline_returns(body, tmp_counter)?,
                });
            }
            IoStmt::ForTbl {
                table,
                id_var,
                body,
            } => {
                out.push(IoStmt::ForTbl {
                    table: table.clone(),
                    id_var: id_var.clone(),
                    body: rewrite_inline_returns(body, tmp_counter)?,
                });
            }
            other => out.push(other.clone()),
        }
    }
    Ok(out)
}

fn emit_done_return(out: &mut Vec<IoStmt>, val: IoArg) {
    out.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_PC),
        val: IoArg::Lit(-1),
    });
    out.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_STATUS),
        val: IoArg::Lit(FIBER_DONE),
    });
    out.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_OUT_VAL),
        val,
    });
    out.push(IoStmt::Return {
        expr: Some(IoExpr::Val(IoArg::Lit(FIBER_DONE))),
    });
}

// ============================================================================
// 2. Exact Backward Liveness Analysis & Interference Coloring
// ============================================================================

fn add_arg_use(arg: &IoArg, out: &mut BTreeSet<String>) {
    if let IoArg::Var(v) = arg
        && v != FRAME_VAR
        && v != RESUME_VAR
        && v != STATE_VAR
    {
        out.insert(v.clone());
    }
}

fn collect_expr_uses(expr: &IoExpr, out: &mut BTreeSet<String>) {
    match expr {
        IoExpr::Val(a) | IoExpr::Un { a, .. } => add_arg_use(a, out),
        IoExpr::Bin { a, b, .. } => {
            add_arg_use(a, out);
            add_arg_use(b, out);
        }
        IoExpr::Sel { cond, t, f } => {
            add_arg_use(cond, out);
            add_arg_use(t, out);
            add_arg_use(f, out);
        }
        IoExpr::ExtCall { args, .. }
        | IoExpr::FnCall { args, .. }
        | IoExpr::StepTx { args, .. }
        | IoExpr::IoCall { args, .. } => {
            for a in args {
                add_arg_use(a, out);
            }
        }
        IoExpr::BufAlloc { .. }
        | IoExpr::RegGet { .. }
        | IoExpr::TblCount { .. }
        | IoExpr::RelCount { .. }
        | IoExpr::ArgCount
        | IoExpr::ConstLen { .. }
        | IoExpr::MapNew
        | IoExpr::ClockNs
        | IoExpr::CpuCount
        | IoExpr::HotswapPoll => {}
        IoExpr::BufGetU32 { buf, offset }
        | IoExpr::BufGetI64 { buf, offset }
        | IoExpr::BufGetU8 { buf, offset } => {
            add_arg_use(buf, out);
            add_arg_use(offset, out);
        }
        IoExpr::PtrReadU8 { ptr, offset }
        | IoExpr::PtrReadU16 { ptr, offset }
        | IoExpr::PtrReadI32 { ptr, offset }
        | IoExpr::PtrReadU32 { ptr, offset }
        | IoExpr::PtrReadI64 { ptr, offset }
        | IoExpr::AtomicLoadI64 { ptr, offset }
        | IoExpr::AtomicLoadU32 { ptr, offset } => {
            add_arg_use(ptr, out);
            add_arg_use(offset, out);
        }
        IoExpr::AtomicCasI64 {
            ptr,
            offset,
            expected,
            desired,
        } => {
            add_arg_use(ptr, out);
            add_arg_use(offset, out);
            add_arg_use(expected, out);
            add_arg_use(desired, out);
        }
        IoExpr::AtomicFetchAddI64 { ptr, offset, delta } => {
            add_arg_use(ptr, out);
            add_arg_use(offset, out);
            add_arg_use(delta, out);
        }
        IoExpr::ThreadSpawn { arg, .. } => add_arg_use(arg, out),
        IoExpr::ThreadJoin { tid } => add_arg_use(tid, out),
        IoExpr::TblHas { id, .. } | IoExpr::TblGet { id, .. } => add_arg_use(id, out),
        IoExpr::ArgLen { index } | IoExpr::ArgPtr { index } => add_arg_use(index, out),
        IoExpr::ConstGet { idx, .. } => add_arg_use(idx, out),
        IoExpr::MemEq { a, b, len } => {
            add_arg_use(a, out);
            add_arg_use(b, out);
            add_arg_use(len, out);
        }
        IoExpr::MemFind {
            hay,
            hlen,
            needle,
            nlen,
        } => {
            add_arg_use(hay, out);
            add_arg_use(hlen, out);
            add_arg_use(needle, out);
            add_arg_use(nlen, out);
        }
        IoExpr::FmtI64 { val, dst, cap } => {
            add_arg_use(val, out);
            add_arg_use(dst, out);
            add_arg_use(cap, out);
        }
        IoExpr::ParseI64 { ptr, len }
        | IoExpr::MemCountClass { ptr, len, .. }
        | IoExpr::MemFindClass { ptr, len, .. }
        | IoExpr::MemHash { ptr, len }
        | IoExpr::MemSha256 { ptr, len } => {
            add_arg_use(ptr, out);
            add_arg_use(len, out);
        }
        IoExpr::MemFindU8 { ptr, len, byte } | IoExpr::MemCountU8 { ptr, len, byte } => {
            add_arg_use(ptr, out);
            add_arg_use(len, out);
            add_arg_use(byte, out);
        }
        IoExpr::MemCountRuns {
            ptr, len, init_in, ..
        } => {
            add_arg_use(ptr, out);
            add_arg_use(len, out);
            add_arg_use(init_in, out);
        }
        IoExpr::MemCrc32 { ptr, len, seed } => {
            add_arg_use(ptr, out);
            add_arg_use(len, out);
            add_arg_use(seed, out);
        }
        IoExpr::MemCompress { ptr, len, mode } | IoExpr::MemDecompress { ptr, len, mode } => {
            add_arg_use(ptr, out);
            add_arg_use(len, out);
            add_arg_use(mode, out);
        }
        IoExpr::BytesNew { cap } | IoExpr::VecNew { cap } => add_arg_use(cap, out),
        IoExpr::BytesPtr { buf } | IoExpr::BytesLen { buf } => add_arg_use(buf, out),
        IoExpr::BytesGet { buf, idx } => {
            add_arg_use(buf, out);
            add_arg_use(idx, out);
        }
        IoExpr::MapGetPtr { map, kptr, klen }
        | IoExpr::MapGetLen { map, kptr, klen }
        | IoExpr::MapHas { map, kptr, klen }
        | IoExpr::MapDel { map, kptr, klen } => {
            add_arg_use(map, out);
            add_arg_use(kptr, out);
            add_arg_use(klen, out);
        }
        IoExpr::MapGetI64 {
            map,
            kptr,
            klen,
            default,
        } => {
            add_arg_use(map, out);
            add_arg_use(kptr, out);
            add_arg_use(klen, out);
            add_arg_use(default, out);
        }
        IoExpr::MapAddI64 {
            map,
            kptr,
            klen,
            delta,
        } => {
            add_arg_use(map, out);
            add_arg_use(kptr, out);
            add_arg_use(klen, out);
            add_arg_use(delta, out);
        }
        IoExpr::MapLen { map } => add_arg_use(map, out),
        IoExpr::MapKeyPtr { map, idx }
        | IoExpr::MapKeyLen { map, idx }
        | IoExpr::MapValPtr { map, idx }
        | IoExpr::MapValLen { map, idx }
        | IoExpr::MapValI64 { map, idx } => {
            add_arg_use(map, out);
            add_arg_use(idx, out);
        }
        IoExpr::IoWrite { fd, ptr, len } => {
            add_arg_use(fd, out);
            add_arg_use(ptr, out);
            add_arg_use(len, out);
        }
        IoExpr::IoRead { fd, ptr, cap } => {
            add_arg_use(fd, out);
            add_arg_use(ptr, out);
            add_arg_use(cap, out);
        }
        IoExpr::IoReadAll { fd }
        | IoExpr::IoClose { fd }
        | IoExpr::TcpPort { fd }
        | IoExpr::TcpAccept { fd } => add_arg_use(fd, out),
        IoExpr::IoSetNonblock { fd, flag } => {
            add_arg_use(fd, out);
            add_arg_use(flag, out);
        }
        IoExpr::IoPoll {
            fds,
            ready,
            timeout_ms,
        } => {
            add_arg_use(fds, out);
            add_arg_use(ready, out);
            add_arg_use(timeout_ms, out);
        }
        IoExpr::TcpListen { port } => add_arg_use(port, out),
        IoExpr::TcpConnect {
            host_ptr,
            host_len,
            port,
        } => {
            add_arg_use(host_ptr, out);
            add_arg_use(host_len, out);
            add_arg_use(port, out);
        }
        IoExpr::FileRead { path_ptr, path_len }
        | IoExpr::DirList { path_ptr, path_len }
        | IoExpr::DirListTyped { path_ptr, path_len }
        | IoExpr::PathStat { path_ptr, path_len }
        | IoExpr::DirCreate { path_ptr, path_len }
        | IoExpr::PathRemove { path_ptr, path_len } => {
            add_arg_use(path_ptr, out);
            add_arg_use(path_len, out);
        }
        IoExpr::PathRename {
            old_ptr,
            old_len,
            new_ptr,
            new_len,
        } => {
            add_arg_use(old_ptr, out);
            add_arg_use(old_len, out);
            add_arg_use(new_ptr, out);
            add_arg_use(new_len, out);
        }
        IoExpr::EnvGet { name_ptr, name_len } => {
            add_arg_use(name_ptr, out);
            add_arg_use(name_len, out);
        }
        IoExpr::ProcExec {
            cmd_ptr,
            cmd_len,
            out_buf,
        } => {
            add_arg_use(cmd_ptr, out);
            add_arg_use(cmd_len, out);
            add_arg_use(out_buf, out);
        }
        IoExpr::ReCompile {
            pat_ptr,
            pat_len,
            flags,
        } => {
            add_arg_use(pat_ptr, out);
            add_arg_use(pat_len, out);
            add_arg_use(flags, out);
        }
        IoExpr::ReMatch { re, ptr, len } | IoExpr::ReFind { re, ptr, len } => {
            add_arg_use(re, out);
            add_arg_use(ptr, out);
            add_arg_use(len, out);
        }
        IoExpr::FileWrite {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        }
        | IoExpr::FileAppend {
            path_ptr,
            path_len,
            data_ptr,
            data_len,
        } => {
            add_arg_use(path_ptr, out);
            add_arg_use(path_len, out);
            add_arg_use(data_ptr, out);
            add_arg_use(data_len, out);
        }
        IoExpr::MemCmp { a, alen, b, blen } | IoExpr::MemCmpCi { a, alen, b, blen } => {
            add_arg_use(a, out);
            add_arg_use(alen, out);
            add_arg_use(b, out);
            add_arg_use(blen, out);
        }
        IoExpr::VecGet { vec, idx } => {
            add_arg_use(vec, out);
            add_arg_use(idx, out);
        }
        IoExpr::VecPop { vec } | IoExpr::VecLen { vec } | IoExpr::VecPtr { vec } => {
            add_arg_use(vec, out);
        }
        IoExpr::SleepUs { us } => add_arg_use(us, out),
        IoExpr::ArrAlloc { len, .. } => add_arg_use(len, out),
        IoExpr::ArrGet { arr, idx, .. } => {
            add_arg_use(arr, out);
            add_arg_use(idx, out);
        }
        IoExpr::ArrLen { arr } => add_arg_use(arr, out),
    }
}

/// Exact backward liveness transfer across a slice of statements (including yield-free
/// structured `If`, `While`, `ForRange`, `ForTbl`).
fn live_before_stmts(
    stmts: &[IoStmt],
    live_after: &BTreeSet<String>,
    break_live: Option<&BTreeSet<String>>,
    cont_live: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut live = live_after.clone();
    for stmt in stmts.iter().rev() {
        live = live_before_stmt(stmt, &live, break_live, cont_live);
    }
    live
}

fn live_before_stmt(
    stmt: &IoStmt,
    live_after: &BTreeSet<String>,
    break_live: Option<&BTreeSet<String>>,
    cont_live: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    match stmt {
        IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
            let mut live = live_after.clone();
            live.remove(name);
            collect_expr_uses(expr, &mut live);
            live
        }
        IoStmt::Expr(expr) => {
            let mut live = live_after.clone();
            collect_expr_uses(expr, &mut live);
            live
        }
        IoStmt::Return { expr } => {
            let mut live = BTreeSet::new();
            if let Some(e) = expr {
                collect_expr_uses(e, &mut live);
            }
            live
        }
        IoStmt::Exit { code } => {
            let mut live = BTreeSet::new();
            add_arg_use(code, &mut live);
            live
        }
        IoStmt::Probe { a0, a1, .. } => {
            let mut live = live_after.clone();
            add_arg_use(a0, &mut live);
            add_arg_use(a1, &mut live);
            live
        }
        IoStmt::Break => break_live.cloned().unwrap_or_else(|| live_after.clone()),
        IoStmt::Continue => cont_live.cloned().unwrap_or_else(|| live_after.clone()),
        IoStmt::If {
            cond,
            body,
            else_body,
        } => {
            let mut live = live_before_stmts(body, live_after, break_live, cont_live);
            let else_live = live_before_stmts(else_body, live_after, break_live, cont_live);
            live.extend(else_live);
            add_arg_use(cond, &mut live);
            live
        }
        IoStmt::While { cond, body } => {
            let mut head_live = live_after.clone();
            add_arg_use(cond, &mut head_live);
            loop {
                let body_live = live_before_stmts(body, &head_live, Some(live_after), Some(&head_live));
                let mut next = head_live.clone();
                next.extend(body_live);
                add_arg_use(cond, &mut next);
                if next == head_live {
                    break;
                }
                head_live = next;
            }
            head_live
        }
        IoStmt::ForRange {
            var,
            start,
            end,
            body,
        } => {
            let mut head_live = live_after.clone();
            loop {
                let body_live = live_before_stmts(body, &head_live, Some(live_after), Some(&head_live));
                let mut next = head_live.clone();
                next.extend(body_live);
                next.remove(var);
                if next == head_live {
                    break;
                }
                head_live = next;
            }
            head_live.remove(var);
            add_arg_use(start, &mut head_live);
            add_arg_use(end, &mut head_live);
            head_live
        }
        IoStmt::ForTbl { id_var, body, .. } => {
            let mut head_live = live_after.clone();
            loop {
                let body_live = live_before_stmts(body, &head_live, Some(live_after), Some(&head_live));
                let mut next = head_live.clone();
                next.extend(body_live);
                next.remove(id_var);
                if next == head_live {
                    break;
                }
                head_live = next;
            }
            head_live.remove(id_var);
            head_live
        }
        IoStmt::BufSetI32 { buf, offset, val }
        | IoStmt::BufSetI64 { buf, offset, val }
        | IoStmt::BufSetU8 { buf, offset, val } => {
            let mut live = live_after.clone();
            add_arg_use(buf, &mut live);
            add_arg_use(offset, &mut live);
            add_arg_use(val, &mut live);
            live
        }
        IoStmt::PtrWriteU8 { ptr, offset, val }
        | IoStmt::PtrWriteU16 { ptr, offset, val }
        | IoStmt::PtrWriteI32 { ptr, offset, val }
        | IoStmt::PtrWriteU32 { ptr, offset, val }
        | IoStmt::PtrWriteI64 { ptr, offset, val }
        | IoStmt::AtomicStoreI64 { ptr, offset, val }
        | IoStmt::AtomicStoreU32 { ptr, offset, val } => {
            let mut live = live_after.clone();
            add_arg_use(ptr, &mut live);
            add_arg_use(offset, &mut live);
            add_arg_use(val, &mut live);
            live
        }
        IoStmt::AtomicFence => live_after.clone(),
        IoStmt::ArrSet { arr, idx, val, .. } => {
            let mut live = live_after.clone();
            add_arg_use(arr, &mut live);
            add_arg_use(idx, &mut live);
            add_arg_use(val, &mut live);
            live
        }
        IoStmt::MemCopy { dst, src, len } => {
            let mut live = live_after.clone();
            add_arg_use(dst, &mut live);
            add_arg_use(src, &mut live);
            add_arg_use(len, &mut live);
            live
        }
        IoStmt::MemSet { dst, byte, len } => {
            let mut live = live_after.clone();
            add_arg_use(dst, &mut live);
            add_arg_use(byte, &mut live);
            add_arg_use(len, &mut live);
            live
        }
        IoStmt::BytesPush { buf, ptr, len } => {
            let mut live = live_after.clone();
            add_arg_use(buf, &mut live);
            add_arg_use(ptr, &mut live);
            add_arg_use(len, &mut live);
            live
        }
        IoStmt::BytesPushU8 { buf, byte } => {
            let mut live = live_after.clone();
            add_arg_use(buf, &mut live);
            add_arg_use(byte, &mut live);
            live
        }
        IoStmt::BytesPushI64 { buf, val } => {
            let mut live = live_after.clone();
            add_arg_use(buf, &mut live);
            add_arg_use(val, &mut live);
            live
        }
        IoStmt::BytesClear { buf } => {
            let mut live = live_after.clone();
            add_arg_use(buf, &mut live);
            live
        }
        IoStmt::BytesSet { buf, idx, byte } => {
            let mut live = live_after.clone();
            add_arg_use(buf, &mut live);
            add_arg_use(idx, &mut live);
            add_arg_use(byte, &mut live);
            live
        }
        IoStmt::MapSet {
            map,
            kptr,
            klen,
            vptr,
            vlen,
        } => {
            let mut live = live_after.clone();
            add_arg_use(map, &mut live);
            add_arg_use(kptr, &mut live);
            add_arg_use(klen, &mut live);
            add_arg_use(vptr, &mut live);
            add_arg_use(vlen, &mut live);
            live
        }
        IoStmt::MapSetI64 {
            map,
            kptr,
            klen,
            val,
        } => {
            let mut live = live_after.clone();
            add_arg_use(map, &mut live);
            add_arg_use(kptr, &mut live);
            add_arg_use(klen, &mut live);
            add_arg_use(val, &mut live);
            live
        }
        IoStmt::MapClear { map } => {
            let mut live = live_after.clone();
            add_arg_use(map, &mut live);
            live
        }
        IoStmt::MapSort { map, mode } => {
            let mut live = live_after.clone();
            add_arg_use(map, &mut live);
            add_arg_use(mode, &mut live);
            live
        }
        IoStmt::VecPush { vec, val } => {
            let mut live = live_after.clone();
            add_arg_use(vec, &mut live);
            add_arg_use(val, &mut live);
            live
        }
        IoStmt::VecSet { vec, idx, val } => {
            let mut live = live_after.clone();
            add_arg_use(vec, &mut live);
            add_arg_use(idx, &mut live);
            add_arg_use(val, &mut live);
            live
        }
        IoStmt::VecClear { vec } | IoStmt::VecSort { vec } => {
            let mut live = live_after.clone();
            add_arg_use(vec, &mut live);
            live
        }
        IoStmt::VecTrunc { vec, new_len } => {
            let mut live = live_after.clone();
            add_arg_use(vec, &mut live);
            add_arg_use(new_len, &mut live);
            live
        }
    }
}

fn live_before_terminator(term: &Terminator, succ_live_in: &[BTreeSet<String>]) -> BTreeSet<String> {
    let mut live = BTreeSet::new();
    for succ in term.successors() {
        live.extend(succ_live_in[succ].iter().cloned());
    }
    match term {
        Terminator::Unset | Terminator::Jump(_) => {}
        Terminator::Branch { cond, .. } => add_arg_use(cond, &mut live),
        Terminator::Yield { val, .. } => add_arg_use(val, &mut live),
        Terminator::Return { val } => add_arg_use(val, &mut live),
        Terminator::Exit { code } => add_arg_use(code, &mut live),
    }
    live
}

/// Runs backward dataflow fixed-point over `blocks`, returning `(live_in, live_out)` per block.
///
/// For yield resume blocks `res_k` with `dst = Some(v)`, `v` is defined by `resume_val` at block
/// entry, so `v` is removed from `live_in[res_k]` (its pre-yield value is never spilled).
fn compute_cfg_liveness(blocks: &[CfgBlock]) -> (Vec<BTreeSet<String>>, Vec<BTreeSet<String>>) {
    let n = blocks.len();
    let mut live_in: Vec<BTreeSet<String>> = vec![BTreeSet::new(); n];
    let mut live_out: Vec<BTreeSet<String>> = vec![BTreeSet::new(); n];

    loop {
        let mut changed = false;
        for bb in (0..n).rev() {
            let out_set = live_before_terminator(&blocks[bb].term, &live_in);
            let mut in_set = live_before_stmts(&blocks[bb].stmts, &out_set, None, None);
            if let Some((_, Some(dst))) = &blocks[bb].yield_resume {
                in_set.remove(dst);
            }
            if out_set != live_out[bb] || in_set != live_in[bb] {
                live_out[bb] = out_set;
                live_in[bb] = in_set;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    (live_in, live_out)
}

/// Packs all frame-resident variables (live params + variables live across >=1 yield point)
/// into minimal slots `0..K-1` via deterministic greedy interference graph coloring.
fn color_frame_slots(cliques: &[BTreeSet<String>]) -> (BTreeMap<String, usize>, usize) {
    let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for clique in cliques {
        for u in clique {
            let entry = adj.entry(u.clone()).or_default();
            for v in clique {
                if u != v {
                    entry.insert(v.clone());
                }
            }
        }
    }

    if adj.is_empty() {
        return (BTreeMap::new(), 0);
    }

    // Order variables by descending degree, tie-broken alphabetically for canonical determinism.
    let mut nodes: Vec<String> = adj.keys().cloned().collect();
    nodes.sort_by(|a, b| {
        let da = adj[a].len();
        let db = adj[b].len();
        db.cmp(&da).then_with(|| a.cmp(b))
    });

    let mut colors: BTreeMap<String, usize> = BTreeMap::new();
    let mut max_slots = 0usize;

    for node in nodes {
        let mut used: BTreeSet<usize> = BTreeSet::new();
        for nbr in &adj[&node] {
            if let Some(&c) = colors.get(nbr) {
                used.insert(c);
            }
        }
        let mut chosen = 0usize;
        while used.contains(&chosen) {
            chosen += 1;
        }
        colors.insert(node, chosen);
        if chosen + 1 > max_slots {
            max_slots = chosen + 1;
        }
    }

    (colors, max_slots)
}

// ============================================================================
// 3. State-Machine Emission (`__finit_<name>`, `__fstep_<name>`, `__fiber_dispatch`)
// ============================================================================

/// Builds a balanced binary dispatch tree over integer variable `disc_var` in `lo..=hi`.
fn emit_balanced_dispatch<F>(
    disc_var: &str,
    lo: usize,
    hi: usize,
    cmp_counter: &mut usize,
    emit_leaf: &mut F,
) -> Vec<IoStmt>
where
    F: FnMut(usize) -> Vec<IoStmt>,
{
    if lo == hi {
        return emit_leaf(lo);
    }
    let mid = lo + (hi - lo) / 2;
    let cmp_var = format!("__ff_d_{}", *cmp_counter);
    *cmp_counter += 1;
    let then_body = emit_balanced_dispatch(disc_var, lo, mid, cmp_counter, emit_leaf);
    let else_body = emit_balanced_dispatch(disc_var, mid + 1, hi, cmp_counter, emit_leaf);
    vec![
        IoStmt::Let {
            name: cmp_var.clone(),
            expr: IoExpr::Bin {
                op: BinOp::Le,
                a: IoArg::Var(disc_var.to_string()),
                b: IoArg::Lit(mid as i64),
            },
        },
        IoStmt::If {
            cond: IoArg::Var(cmp_var),
            body: then_body,
            else_body,
        },
    ]
}

fn collect_defined_vars_in_stmts(stmts: &[IoStmt], out: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, .. } | IoStmt::Set { name, .. } => {
                out.insert(name.clone());
            }
            IoStmt::ForRange { var, body, .. } => {
                out.insert(var.clone());
                collect_defined_vars_in_stmts(body, out);
            }
            IoStmt::ForTbl { id_var, body, .. } => {
                out.insert(id_var.clone());
                collect_defined_vars_in_stmts(body, out);
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_defined_vars_in_stmts(body, out);
                collect_defined_vars_in_stmts(else_body, out);
            }
            IoStmt::While { body, .. } => {
                collect_defined_vars_in_stmts(body, out);
            }
            _ => {}
        }
    }
}

fn collect_defined_vars(params: &[String], blocks: &[CfgBlock]) -> HashSet<String> {
    let mut defined: HashSet<String> = params.iter().cloned().collect();
    for bb in blocks {
        if let Some((_, Some(dst))) = &bb.yield_resume {
            defined.insert(dst.clone());
        }
        collect_defined_vars_in_stmts(&bb.stmts, &mut defined);
    }
    defined
}

fn array_elem_size_to_type_name(esz: u8) -> Option<&'static str> {
    match esz {
        1 => Some("u8[]"),
        4 => Some("i32[]"),
        8 => Some("i64[]"),
        9 => Some("vec"),
        10 => Some("bytes"),
        _ => None,
    }
}

fn collect_var_type_hints_in_stmts(stmts: &[IoStmt], hints: &mut HashMap<String, String>) {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => match expr {
                IoExpr::ExtCall { name: ename, args }
                    if matches!(ename.as_str(), "__struct_alloc" | "__struct_cast") =>
                {
                    if let Some(IoArg::Str(sname)) = args.first() {
                        hints.entry(name.clone()).or_insert_with(|| sname.clone());
                    }
                }
                IoExpr::VecNew { .. } => {
                    hints.entry(name.clone()).or_insert_with(|| "vec".into());
                }
                IoExpr::BytesNew { .. }
                | IoExpr::FileRead { .. }
                | IoExpr::IoReadAll { .. }
                | IoExpr::DirList { .. }
                | IoExpr::DirListTyped { .. }
                | IoExpr::EnvGet { .. }
                | IoExpr::MemSha256 { .. }
                | IoExpr::MemCompress { .. }
                | IoExpr::MemDecompress { .. } => {
                    hints.entry(name.clone()).or_insert_with(|| "bytes".into());
                }
                IoExpr::ArrAlloc { elem_size, .. } => {
                    if let Some(ty) = array_elem_size_to_type_name(*elem_size) {
                        hints.entry(name.clone()).or_insert_with(|| ty.into());
                    }
                }
                _ => {}
            },
            IoStmt::If {
                body, else_body, ..
            } => {
                collect_var_type_hints_in_stmts(body, hints);
                collect_var_type_hints_in_stmts(else_body, hints);
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                collect_var_type_hints_in_stmts(body, hints);
            }
            _ => {}
        }
    }
}

fn collect_var_type_hints(fiber: &FiberDef) -> HashMap<String, String> {
    let mut hints = HashMap::new();
    for (i, p) in fiber.params.iter().enumerate() {
        if let Some(Some(sname)) = fiber.param_structs.get(i) {
            hints.insert(p.clone(), sname.clone());
        } else if let Some(Some(esz)) = fiber.param_arrays.get(i)
            && let Some(ty) = array_elem_size_to_type_name(*esz)
        {
            hints.insert(p.clone(), ty.to_string());
        }
    }
    collect_var_type_hints_in_stmts(&fiber.body, &mut hints);
    hints
}

/// Lowers a single `FiberDef` into its `(__finit_<name>, __fstep_<name>)` pair and exact frame layout.
pub fn lower_fiber(fiber: &FiberDef, kind_id: i64) -> Result<LoweredFiber, String> {
    // 1. Build CFG from structured fiber AST.
    let mut builder = CfgBuilder::new();
    builder.lower_stmts(&fiber.body, None, true)?;
    if !builder.terminated {
        builder.terminate(Terminator::Return { val: IoArg::Lit(0) });
    }
    let (blocks, yield_count) = builder.canonicalize();

    // 2. Run exact backward liveness analysis over the CFG, keeping only true local variables
    //    (params + locals defined in the fiber body) so 0-arg `io`/`fn`/`tx` calls such as
    //    `(MB_OK)` or `(FIBER_YIELD)` are never shadowed by synthetic zero pre-declarations.
    let defined_vars = collect_defined_vars(&fiber.params, &blocks);
    let (mut live_in, _live_out) = compute_cfg_liveness(&blocks);
    for set in &mut live_in {
        set.retain(|v| defined_vars.contains(v));
    }

    // 3. Collect interference cliques:
    //    - Clique 0: fiber parameters live at entry (stored by __finit, reloaded at L_entry)
    //    - Clique k (1..=Y): locals live across yield k (spilled at pre_k, reloaded at res_k)
    let param_set: HashSet<&str> = fiber.params.iter().map(String::as_str).collect();
    let entry_live_params: BTreeSet<String> = live_in[0]
        .iter()
        .filter(|v| param_set.contains(v.as_str()))
        .cloned()
        .collect();

    let mut cliques: Vec<BTreeSet<String>> = Vec::with_capacity(yield_count + 1);
    cliques.push(entry_live_params.clone());

    let mut yield_live_vars: Vec<BTreeSet<String>> = Vec::with_capacity(yield_count);
    for live_set in live_in.iter().take(yield_count + 1).skip(1) {
        cliques.push(live_set.clone());
        yield_live_vars.push(live_set.clone());
    }

    let (var_slots, live_slot_count) = color_frame_slots(&cliques);
    let frame_bytes = frame_size_bytes(live_slot_count);

    let param_slots: Vec<Option<usize>> = fiber
        .params
        .iter()
        .map(|p| {
            if entry_live_params.contains(p) {
                var_slots.get(p).copied()
            } else {
                None
            }
        })
        .collect();

    let layout = FiberFrameLayout {
        name: fiber.name.clone(),
        kind_id,
        yield_count,
        live_slot_count,
        frame_bytes,
        var_slots: var_slots.clone(),
        param_slots: param_slots.clone(),
        yield_live_vars,
    };

    // 4. Emit `__finit_<name>(p0..pA-1) -> frame`.
    let mut init_body: Vec<IoStmt> = Vec::with_capacity(7 + fiber.params.len());
    init_body.push(IoStmt::Let {
        name: FRAME_VAR.into(),
        expr: IoExpr::BufAlloc { size: frame_bytes },
    });
    init_body.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_PC),
        val: IoArg::Lit(0),
    });
    init_body.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_STATUS),
        val: IoArg::Lit(FIBER_YIELD),
    });
    init_body.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_OUT_VAL),
        val: IoArg::Lit(0),
    });
    init_body.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_RESUME_VAL),
        val: IoArg::Lit(0),
    });
    init_body.push(IoStmt::PtrWriteI64 {
        ptr: IoArg::Var(FRAME_VAR.into()),
        offset: IoArg::Lit(FRAME_OFF_KIND),
        val: IoArg::Lit(kind_id),
    });
    for (p, slot_opt) in fiber.params.iter().zip(param_slots.iter()) {
        if let Some(slot) = *slot_opt {
            init_body.push(IoStmt::PtrWriteI64 {
                ptr: IoArg::Var(FRAME_VAR.into()),
                offset: IoArg::Lit(frame_slot_offset(slot)),
                val: IoArg::Var(p.clone()),
            });
        }
    }
    init_body.push(IoStmt::Return {
        expr: Some(IoExpr::Val(IoArg::Var(FRAME_VAR.into()))),
    });

    let init_io = IoDef {
        name: format!("__finit_{}", fiber.name),
        params: fiber.params.clone(),
        param_structs: fiber.param_structs.clone(),
        param_arrays: fiber.param_arrays.clone(),
        body: init_body,
    };

    // 5. Emit `__fstep_<name>(__ff_frame, __ff_resume) -> status`.
    let mut step_body: Vec<IoStmt> = vec![
        IoStmt::Let {
            name: STATE_VAR.into(),
            expr: IoExpr::PtrReadI64 {
                ptr: IoArg::Var(FRAME_VAR.into()),
                offset: IoArg::Lit(FRAME_OFF_PC),
            },
        },
        // Guard against already-done (`pc < 0`) or out-of-range (`pc > yield_count`) states.
        IoStmt::Let {
            name: "__ff_neg".into(),
            expr: IoExpr::Bin {
                op: BinOp::Lt,
                a: IoArg::Var(STATE_VAR.into()),
                b: IoArg::Lit(0),
            },
        },
        IoStmt::If {
            cond: IoArg::Var("__ff_neg".into()),
            body: vec![IoStmt::Return {
                expr: Some(IoExpr::Val(IoArg::Lit(FIBER_DONE))),
            }],
            else_body: Vec::new(),
        },
        IoStmt::Let {
            name: "__ff_oob".into(),
            expr: IoExpr::Bin {
                op: BinOp::Gt,
                a: IoArg::Var(STATE_VAR.into()),
                b: IoArg::Lit(yield_count as i64),
            },
        },
        IoStmt::If {
            cond: IoArg::Var("__ff_oob".into()),
            body: vec![IoStmt::Return {
                expr: Some(IoExpr::Val(IoArg::Lit(FIBER_DONE))),
            }],
            else_body: Vec::new(),
        },
    ];

    // Pre-declare all variables live across block boundaries with `0` (`NullLit` provenance),
    // preserving struct/vec/bytes/array type hints so field & index ops resolve across yields.
    let var_type_hints = collect_var_type_hints(fiber);
    let mut predecl_vars: BTreeSet<String> = BTreeSet::new();
    for set in &live_in {
        predecl_vars.extend(set.iter().cloned());
    }
    for v in &entry_live_params {
        predecl_vars.insert(v.clone());
    }
    for v in &predecl_vars {
        if let Some(ty_name) = var_type_hints.get(v) {
            step_body.push(IoStmt::Let {
                name: v.clone(),
                expr: IoExpr::ExtCall {
                    name: "__struct_cast".into(),
                    args: vec![IoArg::Str(ty_name.clone()), IoArg::Lit(0)],
                },
            });
        } else {
            step_body.push(IoStmt::Let {
                name: v.clone(),
                expr: IoExpr::Val(IoArg::Lit(0)),
            });
        }
    }

    if blocks.len() == 1 {
        // Fast path: 0-yield single-block fiber needs no `while 1` state dispatcher loop.
        let mut blk_stmts = Vec::new();
        emit_block_body(
            0,
            &blocks[0],
            &entry_live_params,
            &live_in,
            &var_slots,
            &mut blk_stmts,
        );
        step_body.extend(blk_stmts);
    } else {
        let mut cmp_counter = 0usize;
        let dispatch_stmts = emit_balanced_dispatch(
            STATE_VAR,
            0,
            blocks.len() - 1,
            &mut cmp_counter,
            &mut |bb| {
                let mut stmts = Vec::new();
                emit_block_body(
                    bb,
                    &blocks[bb],
                    &entry_live_params,
                    &live_in,
                    &var_slots,
                    &mut stmts,
                );
                stmts
            },
        );
        step_body.push(IoStmt::While {
            cond: IoArg::Lit(1),
            body: dispatch_stmts,
        });
        step_body.push(IoStmt::Return {
            expr: Some(IoExpr::Val(IoArg::Lit(FIBER_DONE))),
        });
    }

    let step_io = IoDef {
        name: format!("__fstep_{}", fiber.name),
        params: vec![FRAME_VAR.into(), RESUME_VAR.into()],
        param_structs: vec![None, None],
        param_arrays: vec![None, None],
        body: step_body,
    };

    Ok(LoweredFiber {
        layout,
        init_io,
        step_io,
    })
}

fn emit_block_body(
    bb: BlockId,
    block: &CfgBlock,
    entry_live_params: &BTreeSet<String>,
    live_in: &[BTreeSet<String>],
    var_slots: &BTreeMap<String, usize>,
    out: &mut Vec<IoStmt>,
) {
    // 1. Entry block reloads live parameters from the frame.
    if bb == 0 {
        for p in entry_live_params {
            let slot = var_slots[p];
            out.push(IoStmt::Set {
                name: p.clone(),
                expr: IoExpr::PtrReadI64 {
                    ptr: IoArg::Var(FRAME_VAR.into()),
                    offset: IoArg::Lit(frame_slot_offset(slot)),
                },
            });
        }
    }

    // 2. Yield resume block reloads ONLY `live_in[bb]`, records `resume_val`, and binds `dst`.
    if let Some((_, dst)) = &block.yield_resume {
        for v in &live_in[bb] {
            let slot = var_slots[v];
            out.push(IoStmt::Set {
                name: v.clone(),
                expr: IoExpr::PtrReadI64 {
                    ptr: IoArg::Var(FRAME_VAR.into()),
                    offset: IoArg::Lit(frame_slot_offset(slot)),
                },
            });
        }
        out.push(IoStmt::PtrWriteI64 {
            ptr: IoArg::Var(FRAME_VAR.into()),
            offset: IoArg::Lit(FRAME_OFF_RESUME_VAL),
            val: IoArg::Var(RESUME_VAR.into()),
        });
        if let Some(dst_var) = dst {
            out.push(IoStmt::Set {
                name: dst_var.clone(),
                expr: IoExpr::Val(IoArg::Var(RESUME_VAR.into())),
            });
        }
    }

    // 3. Emit block body statements.
    out.extend(block.stmts.iter().cloned());

    // 4. Emit block terminator.
    match &block.term {
        Terminator::Unset => {
            emit_done_return(out, IoArg::Lit(0));
        }
        Terminator::Jump(target) => {
            out.push(IoStmt::Set {
                name: STATE_VAR.into(),
                expr: IoExpr::Val(IoArg::Lit(*target as i64)),
            });
        }
        Terminator::Branch {
            cond,
            then_bb,
            else_bb,
        } => {
            out.push(IoStmt::Set {
                name: STATE_VAR.into(),
                expr: IoExpr::Sel {
                    cond: cond.clone(),
                    t: IoArg::Lit(*then_bb as i64),
                    f: IoArg::Lit(*else_bb as i64),
                },
            });
        }
        Terminator::Yield {
            yield_id,
            status,
            val,
            resume_bb,
        } => {
            // Spill ONLY variables live across this suspension point (`live_in[resume_bb]`).
            for v in &live_in[*resume_bb] {
                let slot = var_slots[v];
                out.push(IoStmt::PtrWriteI64 {
                    ptr: IoArg::Var(FRAME_VAR.into()),
                    offset: IoArg::Lit(frame_slot_offset(slot)),
                    val: IoArg::Var(v.clone()),
                });
            }
            out.push(IoStmt::PtrWriteI64 {
                ptr: IoArg::Var(FRAME_VAR.into()),
                offset: IoArg::Lit(FRAME_OFF_PC),
                val: IoArg::Lit(*yield_id as i64),
            });
            out.push(IoStmt::PtrWriteI64 {
                ptr: IoArg::Var(FRAME_VAR.into()),
                offset: IoArg::Lit(FRAME_OFF_STATUS),
                val: IoArg::Lit(*status),
            });
            out.push(IoStmt::PtrWriteI64 {
                ptr: IoArg::Var(FRAME_VAR.into()),
                offset: IoArg::Lit(FRAME_OFF_OUT_VAL),
                val: val.clone(),
            });
            out.push(IoStmt::Return {
                expr: Some(IoExpr::Val(IoArg::Lit(*status))),
            });
        }
        Terminator::Return { val } => {
            emit_done_return(out, val.clone());
        }
        Terminator::Exit { code } => {
            out.push(IoStmt::Exit { code: code.clone() });
        }
    }
}

/// Builds static whole-program `__fiber_dispatch(__ff_frame, __ff_resume) -> status`
/// using balanced binary dispatch over `frame.kind` (`0..F-1`) with direct `IoCall`s
/// to each fiber's step routine (zero function pointers / indirect calls).
pub fn build_fiber_dispatch_from_steps(step_names: &[String]) -> IoDef {
    let mut body = Vec::new();
    if step_names.is_empty() {
        body.push(IoStmt::Return {
            expr: Some(IoExpr::Val(IoArg::Lit(FIBER_DONE))),
        });
    } else {
        body.push(IoStmt::Let {
            name: "__ff_kind".into(),
            expr: IoExpr::PtrReadI64 {
                ptr: IoArg::Var(FRAME_VAR.into()),
                offset: IoArg::Lit(FRAME_OFF_KIND),
            },
        });
        body.push(IoStmt::Let {
            name: "__ff_kneg".into(),
            expr: IoExpr::Bin {
                op: BinOp::Lt,
                a: IoArg::Var("__ff_kind".into()),
                b: IoArg::Lit(0),
            },
        });
        body.push(IoStmt::If {
            cond: IoArg::Var("__ff_kneg".into()),
            body: vec![IoStmt::Return {
                expr: Some(IoExpr::Val(IoArg::Lit(FIBER_DONE))),
            }],
            else_body: Vec::new(),
        });
        body.push(IoStmt::Let {
            name: "__ff_koob".into(),
            expr: IoExpr::Bin {
                op: BinOp::Ge,
                a: IoArg::Var("__ff_kind".into()),
                b: IoArg::Lit(step_names.len() as i64),
            },
        });
        body.push(IoStmt::If {
            cond: IoArg::Var("__ff_koob".into()),
            body: vec![IoStmt::Return {
                expr: Some(IoExpr::Val(IoArg::Lit(FIBER_DONE))),
            }],
            else_body: Vec::new(),
        });

        let mut cmp_counter = 0usize;
        let dispatch = emit_balanced_dispatch(
            "__ff_kind",
            0,
            step_names.len() - 1,
            &mut cmp_counter,
            &mut |idx| {
                vec![IoStmt::Return {
                    expr: Some(IoExpr::IoCall {
                        func: step_names[idx].clone(),
                        args: vec![
                            IoArg::Var(FRAME_VAR.into()),
                            IoArg::Var(RESUME_VAR.into()),
                        ],
                    }),
                }]
            },
        );
        body.extend(dispatch);
    }

    IoDef {
        name: "__fiber_dispatch".into(),
        params: vec![FRAME_VAR.into(), RESUME_VAR.into()],
        param_structs: vec![None, None],
        param_arrays: vec![None, None],
        body,
    }
}

/// Builds static whole-program `__fiber_dispatch(__ff_frame, __ff_resume) -> status`
/// using balanced binary dispatch over `frame.kind` (`0..F-1`) with direct `IoCall`s
/// to `__fstep_<name>` (zero function pointers / indirect calls).
pub fn build_fiber_dispatch(fibers: &[FiberFrameLayout]) -> IoDef {
    let step_names: Vec<String> = fibers
        .iter()
        .map(|f| format!("__fstep_{}", f.name))
        .collect();
    build_fiber_dispatch_from_steps(&step_names)
}

/// Re-assigns dense `0..F-1` `kind` IDs across all lowered fibers in `module` (supporting
/// both public `__finit_<name>` and module-mangled `<prefix>__finit_<name>` routines) and
/// rebuilds a single whole-program balanced `__fiber_dispatch` routine.
pub fn rebuild_fiber_dispatch_in_module(module: &mut Module) {
    let step_set: HashSet<String> = module
        .ios
        .iter()
        .filter(|io| io.name.contains("__fstep_"))
        .map(|io| io.name.clone())
        .collect();
    let mut pairs: Vec<(usize, String)> = Vec::new();
    for (idx, io) in module.ios.iter().enumerate() {
        if io.name.contains("__finit_") {
            let step_name = io.name.replacen("__finit_", "__fstep_", 1);
            if step_set.contains(&step_name) {
                pairs.push((idx, step_name));
            }
        }
    }
    if pairs.is_empty() {
        return;
    }
    for (kind_id, (init_idx, _)) in pairs.iter().enumerate() {
        for stmt in &mut module.ios[*init_idx].body {
            if let IoStmt::PtrWriteI64 {
                ptr: IoArg::Var(p),
                offset: IoArg::Lit(off),
                val,
            } = stmt
                && p == FRAME_VAR
                && *off == FRAME_OFF_KIND
            {
                *val = IoArg::Lit(kind_id as i64);
                break;
            }
        }
    }
    let step_names: Vec<String> = pairs.into_iter().map(|(_, s)| s).collect();
    let dispatch_io = build_fiber_dispatch_from_steps(&step_names);
    if let Some(existing) = module
        .ios
        .iter_mut()
        .find(|io| io.name == "__fiber_dispatch")
    {
        *existing = dispatch_io;
    } else {
        module.ios.push(dispatch_io);
    }
}

/// Lowers a slice of `FiberDef`s into `LoweredFibers` (including `__fiber_dispatch`).
pub fn lower_all_fibers(fibers: &[FiberDef]) -> Result<LoweredFibers, String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut lowered = Vec::with_capacity(fibers.len());
    for (idx, f) in fibers.iter().enumerate() {
        if !seen.insert(f.name.as_str()) {
            return Err(format!("duplicate `fiber` definition `{}`", f.name));
        }
        lowered.push(lower_fiber(f, idx as i64)?);
    }
    let layouts: Vec<FiberFrameLayout> = lowered.iter().map(|lf| lf.layout.clone()).collect();
    let dispatch_io = build_fiber_dispatch(&layouts);
    Ok(LoweredFibers {
        fibers: lowered,
        dispatch_io,
    })
}

// ============================================================================
// 4. IR-Level Module Pass (`lower_fibers_ir` & Intrinsic Rewriting)
// ============================================================================

/// Lowers all `fibers` directly into `module`:
/// 1. Appends `__finit_<name>`, `__fstep_<name>`, and `__fiber_dispatch` to `module.ios`.
/// 2. Rewrites `fiber_new`, `fiber_step`, and `fiber_result` across all `module.ios` and `module.tests`.
pub fn lower_fibers_ir(
    module: &mut Module,
    fibers: &[FiberDef],
) -> Result<Vec<FiberFrameLayout>, String> {
    let fiber_arities: HashMap<String, usize> = fibers
        .iter()
        .map(|f| (f.name.clone(), f.params.len()))
        .collect();

    if !fibers.is_empty() {
        let lowered = lower_all_fibers(fibers)?;
        let mut layouts = Vec::with_capacity(lowered.fibers.len());
        for lf in lowered.fibers {
            if module
                .ios
                .iter()
                .any(|io| io.name == lf.init_io.name || io.name == lf.step_io.name)
            {
                return Err(format!(
                    "lowered fiber routine for `{}` collides with existing `io` name",
                    lf.layout.name
                ));
            }
            layouts.push(lf.layout);
            module.ios.push(lf.init_io);
            module.ios.push(lf.step_io);
        }
        if let Some(existing) = module
            .ios
            .iter_mut()
            .find(|io| io.name == "__fiber_dispatch")
        {
            *existing = lowered.dispatch_io;
        } else {
            module.ios.push(lowered.dispatch_io);
        }
        rewrite_fiber_intrinsics_in_module(module, &fiber_arities)?;
        Ok(layouts)
    } else {
        rewrite_fiber_intrinsics_in_module(module, &fiber_arities)?;
        Ok(Vec::new())
    }
}

/// Rewrites `fiber_new <name> <args...>`, `fiber_step <frame> [resume_val]`, and
/// `fiber_result <frame>` inside all `io` and `test` routines of `module`.
///
/// If `fiber_arities` is non-empty, validates that `fiber_new` targets a known fiber
/// with matching argument count.
pub fn rewrite_fiber_intrinsics_in_module(
    module: &mut Module,
    fiber_arities: &HashMap<String, usize>,
) -> Result<(), String> {
    for io in module.ios.iter_mut().chain(module.tests.iter_mut()) {
        rewrite_fiber_intrinsics_in_stmts(&mut io.body, fiber_arities)?;
    }
    Ok(())
}

fn rewrite_fiber_intrinsics_in_stmts(
    stmts: &mut [IoStmt],
    fiber_arities: &HashMap<String, usize>,
) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            IoStmt::Let { expr, .. }
            | IoStmt::Set { expr, .. }
            | IoStmt::Expr(expr)
            | IoStmt::Return { expr: Some(expr) } => {
                rewrite_fiber_intrinsic_expr(expr, fiber_arities)?;
            }
            IoStmt::If {
                body, else_body, ..
            } => {
                rewrite_fiber_intrinsics_in_stmts(body, fiber_arities)?;
                rewrite_fiber_intrinsics_in_stmts(else_body, fiber_arities)?;
            }
            IoStmt::While { body, .. }
            | IoStmt::ForRange { body, .. }
            | IoStmt::ForTbl { body, .. } => {
                rewrite_fiber_intrinsics_in_stmts(body, fiber_arities)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn rewrite_fiber_intrinsic_expr(
    expr: &mut IoExpr,
    fiber_arities: &HashMap<String, usize>,
) -> Result<(), String> {
    if let IoExpr::ExtCall { name, args } = expr {
        match name.as_str() {
            "fiber_new" => {
                let Some(IoArg::Var(fname)) = args.first() else {
                    return Err("`fiber_new` expects: fiber_new <fiber_name> <args...>".into());
                };
                let fname = fname.clone();
                let call_args = args[1..].to_vec();
                if !fiber_arities.is_empty() {
                    let Some(&expected) = fiber_arities.get(&fname) else {
                        return Err(format!("`fiber_new` references unknown fiber `{fname}`"));
                    };
                    if call_args.len() != expected {
                        return Err(format!(
                            "`fiber_new {fname}` expects {expected} argument(s), got {}",
                            call_args.len()
                        ));
                    }
                }
                *expr = IoExpr::IoCall {
                    func: format!("__finit_{fname}"),
                    args: call_args,
                };
            }
            "fiber_step" => {
                if args.len() == 1 {
                    *expr = IoExpr::IoCall {
                        func: "__fiber_dispatch".into(),
                        args: vec![args[0].clone(), IoArg::Lit(0)],
                    };
                } else if args.len() == 2 {
                    *expr = IoExpr::IoCall {
                        func: "__fiber_dispatch".into(),
                        args: vec![args[0].clone(), args[1].clone()],
                    };
                } else {
                    return Err(format!(
                        "`fiber_step` expects 1 or 2 arguments `<frame> [resume_val]`, got {}",
                        args.len()
                    ));
                }
            }
            "fiber_result" => {
                if args.len() != 1 {
                    return Err(format!(
                        "`fiber_result` expects 1 argument `<frame>`, got {}",
                        args.len()
                    ));
                }
                *expr = IoExpr::PtrReadI64 {
                    ptr: args[0].clone(),
                    offset: IoArg::Lit(FRAME_OFF_OUT_VAL),
                };
            }
            _ => {}
        }
    }
    Ok(())
}

// ============================================================================
// 5. Source-to-Source Preprocessor (`lower_fibers_source`)
// ============================================================================

/// Source-to-source lowering pass transforming `.ultra` source containing `fiber ... end`,
/// `yield*`, `fiber_new`, `fiber_step`, and `fiber_result` into pure standard `.ultra` source
/// using only ordinary `io` routines (`__finit_*`, `__fstep_*`, `__fiber_dispatch`) and
/// `ptr_read_i64` / `ptr_write_i64` / `buf_alloc`.
pub fn lower_fibers_source(src: &str) -> Result<String, String> {
    let (out, _) = lower_fibers_source_with_layouts(src)?;
    Ok(out)
}

struct RawFiberBlock {
    hdr_ln: usize,
    hdr_line: String,
    body_lines: Vec<(usize, String)>,
}

struct ActiveFiberBlock {
    block: RawFiberBlock,
    depth: usize,
}

/// Same as [`lower_fibers_source`], also returning the exact [`FiberFrameLayout`] metadata
/// computed for every lowered `fiber` declaration.
pub fn lower_fibers_source_with_layouts(
    src: &str,
) -> Result<(String, Vec<FiberFrameLayout>), String> {
    lower_fibers_source_with_imported(src, &HashMap::new())
}

/// Same as [`lower_fibers_source_with_layouts`], additionally accepting `imported_fibers`
/// (`fiber_name -> arity`) discovered from already-expanded `use` dependencies so cross-module
/// `fiber_new <imported_fiber> <args...>` calls validate arity cleanly.
pub fn lower_fibers_source_with_imported(
    src: &str,
    imported_fibers: &HashMap<String, usize>,
) -> Result<(String, Vec<FiberFrameLayout>), String> {
    // Fast-path check: if source mentions `fiber` nowhere, return untouched.
    if !src.contains("fiber") {
        return Ok((src.to_string(), Vec::new()));
    }

    let mut raw_fibers: Vec<RawFiberBlock> = Vec::new();
    let mut kept_lines: Vec<String> = Vec::new();

    let mut in_fiber: Option<ActiveFiberBlock> = None;

    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();

        if let Some(mut active) = in_fiber.take() {
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
                in_fiber = Some(active);
                continue;
            }
            let mut ws = trimmed.split_whitespace();
            let first = ws.next().unwrap_or("");
            let is_assign = ws.next().is_some_and(is_assign_op);
            if active.depth == 0 && !is_assign && is_top_level_or_end(first) {
                raw_fibers.push(active.block);
                if first == "end" {
                    continue;
                }
                // Fall through to process this top-level line normally.
            } else {
                update_block_depth(trimmed, &mut active.depth);
                active.block.body_lines.push((line_no, raw_line.to_string()));
                in_fiber = Some(active);
                continue;
            }
        }

        // Check for a new top-level `fiber <name> (<params>)` declaration.
        let mut ws = trimmed.split_whitespace();
        let first = ws.next().unwrap_or("");
        let second = ws.next();
        let is_assign = second.is_some_and(is_assign_op);
        if first == "fiber" && !is_assign && second.is_some() && trimmed.contains('(') {
            in_fiber = Some(ActiveFiberBlock {
                block: RawFiberBlock {
                    hdr_ln: line_no,
                    hdr_line: trimmed.to_string(),
                    body_lines: Vec::new(),
                },
                depth: 0,
            });
            continue;
        }

        kept_lines.push(raw_line.to_string());
    }

    if let Some(active) = in_fiber {
        raw_fibers.push(active.block);
    }

    // Parse & lower each collected `fiber`.
    let mut fiber_defs: Vec<FiberDef> = Vec::with_capacity(raw_fibers.len());
    let mut local_arities: HashMap<String, usize> = HashMap::new();

    for rf in &raw_fibers {
        let hdr_ln = rf.hdr_ln;
        let hdr_line = &rf.hdr_line;
        let body_lines = &rf.body_lines;
        let io_hdr_line = format!(
            "io{}",
            hdr_line
                .strip_prefix("fiber")
                .unwrap_or(hdr_line.as_str())
        );
        let io_hdr = io_parser::parse_io_header(&io_hdr_line, hdr_ln)
            .map_err(|e| format!("line {}: {}", e.line, e.message))?;

        let normalized = normalize_fiber_body_lines(body_lines)?;
        let body = io_parser::parse_io_block(&normalized)
            .map_err(|e| format!("line {}: {}", e.line, e.message))?;

        if local_arities.contains_key(&io_hdr.name) {
            return Err(format!(
                "line {hdr_ln}: duplicate `fiber` definition `{}`",
                io_hdr.name
            ));
        }
        local_arities.insert(io_hdr.name.clone(), io_hdr.params.len());
        fiber_defs.push(FiberDef {
            name: io_hdr.name,
            params: io_hdr.params,
            param_structs: io_hdr.param_structs,
            param_arrays: io_hdr.param_arrays,
            body,
        });
    }

    let mut combined_arities: HashMap<String, usize> = imported_fibers.clone();
    combined_arities.extend(local_arities);

    // Rewrite `fiber_new`, `fiber_step`, `fiber_result` in non-fiber lines.
    let mut out_lines: Vec<String> = Vec::with_capacity(kept_lines.len());
    for line in &kept_lines {
        out_lines.push(rewrite_source_line_intrinsics(line, &combined_arities)?);
    }

    if fiber_defs.is_empty() {
        return Ok((out_lines.join("\n"), Vec::new()));
    }

    // Also rewrite `fiber_new`/`fiber_step`/`fiber_result` inside fiber bodies before lowering.
    for f in &mut fiber_defs {
        rewrite_fiber_intrinsics_in_stmts(&mut f.body, &combined_arities)?;
    }

    let lowered = lower_all_fibers(&fiber_defs)?;
    let mut layouts = Vec::with_capacity(lowered.fibers.len());
    let mut gen_mod = Module::default();
    for lf in lowered.fibers {
        layouts.push(lf.layout);
        gen_mod.ios.push(lf.init_io);
        gen_mod.ios.push(lf.step_io);
    }
    gen_mod.ios.push(lowered.dispatch_io);

    let generated_src = format_module(&gen_mod);
    let mut result = out_lines.join("\n");
    if !result.is_empty() && !result.ends_with('\n') {
        result.push('\n');
    }
    if !result.is_empty() {
        result.push('\n');
    }
    result.push_str(&generated_src);
    Ok((result, layouts))
}

fn is_assign_op(tok: &str) -> bool {
    matches!(
        tok,
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
    )
}

fn is_top_level_or_end(first: &str) -> bool {
    matches!(
        first,
        "end"
            | "state"
            | "const"
            | "lut"
            | "struct"
            | "fn"
            | "tx"
            | "inv"
            | "io"
            | "test"
            | "fiber"
            | "extern"
            | "ext"
            | "use"
            | "export"
    )
}

fn strip_line_comment(raw: &str) -> &str {
    let mut in_str = false;
    let mut in_chr = false;
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else if in_chr {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'\'' {
                in_chr = false;
            }
        } else {
            if b == b'"' {
                in_str = true;
            } else if b == b'\'' {
                in_chr = true;
            } else if b == b'#' || (b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/') {
                return &raw[..i];
            }
        }
        i += 1;
    }
    raw
}

fn split_semicolons_outside_quotes(raw: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_str = false;
    let mut in_chr = false;
    let bytes = raw.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else if in_chr {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'\'' {
                in_chr = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b'\'' {
            in_chr = true;
        } else if b == b';' {
            parts.push(&raw[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    parts.push(&raw[start..]);
    parts
}

fn update_block_depth(trimmed: &str, depth: &mut usize) {
    let code = strip_line_comment(trimmed).trim();
    for sub in split_semicolons_outside_quotes(code) {
        let s = sub.trim();
        if s.is_empty() {
            continue;
        }
        let mut sws = s.split_whitespace();
        let sf = sws.next().unwrap_or("");
        let s_assign = sws.next().is_some_and(is_assign_op);
        let is_inline_if = sf == "if"
            && s.split_whitespace().last() == Some("end")
            && s.split_whitespace().any(|t| t == "then");
        if !s_assign
            && !is_inline_if
            && matches!(
                sf,
                "while"
                    | "if"
                    | "for"
                    | "for_range"
                    | "for_tbl"
                    | "for_lines"
                    | "for_split"
                    | "for_runs"
                    | "match"
            )
        {
            *depth += 1;
        } else if !s_assign && sf == "end" {
            *depth = depth.saturating_sub(1);
        }
    }
}

/// Normalizes `yield`, `yield <expr>`, `yield_wait_read <fd>`, `yield_wait_write <fd>`,
/// and `yield_sleep <ms>` (both standalone and RHS of `=` / `set`) into unambiguous
/// `__fiber_yield_<status> (<expr>)` form so `io_parser::parse_io_block` handles infix
/// expressions, parenthesized subexpressions, and `;`-separated one-liners cleanly.
fn normalize_fiber_body_lines(lines: &[(usize, String)]) -> Result<Vec<(usize, String)>, String> {
    let mut out = Vec::with_capacity(lines.len());
    for (ln, raw) in lines {
        let code = strip_line_comment(raw).trim();
        if code.is_empty() {
            continue;
        }
        if code.contains("=>") {
            out.push((*ln, code.to_string()));
            continue;
        }
        for sub in split_semicolons_outside_quotes(code) {
            let s = sub.trim();
            if s.is_empty() {
                continue;
            }
            out.push((*ln, normalize_single_fiber_stmt(s, *ln)?));
        }
    }
    Ok(out)
}

fn yield_keyword_to_internal(kw: &str) -> Option<(&'static str, bool)> {
    match kw {
        "yield" => Some(("__fiber_yield_1", true)),
        "yield_wait_read" => Some(("__fiber_yield_2", false)),
        "yield_wait_write" => Some(("__fiber_yield_3", false)),
        "yield_sleep" => Some(("__fiber_yield_4", false)),
        _ => None,
    }
}

fn format_yield_call(
    internal_fn: &str,
    allow_empty: bool,
    arg_str: &str,
    line_no: usize,
    orig_kw: &str,
) -> Result<String, String> {
    let trimmed = arg_str.trim();
    if trimmed.is_empty() {
        if allow_empty {
            return Ok(format!("{internal_fn} 0"));
        }
        return Err(format!(
            "line {line_no}: `{orig_kw}` requires an argument"
        ));
    }
    // Single atomic token doesn't need extra parens; multi-token / infix expressions do.
    let toks = io_parser::tokenize_io_line(trimmed)
        .map_err(|m| format!("line {line_no}: {m}"))?;
    if toks.len() == 1
        || (trimmed.starts_with('(') && trimmed.ends_with(')') && is_single_paren_group(trimmed))
    {
        Ok(format!("{internal_fn} {trimmed}"))
    } else {
        Ok(format!("{internal_fn} ({trimmed})"))
    }
}

fn is_single_paren_group(s: &str) -> bool {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut in_chr = false;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else if in_chr {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'\'' {
                in_chr = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b'\'' {
            in_chr = true;
        } else if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 && i + 1 < bytes.len() {
                return false;
            }
        }
        i += 1;
    }
    depth == 0
}

fn normalize_single_fiber_stmt(stmt: &str, line_no: usize) -> Result<String, String> {
    // 1. Standalone `yield* ...`
    let first_end = stmt
        .find(char::is_whitespace)
        .unwrap_or(stmt.len());
    let first = &stmt[..first_end];
    let rest = stmt[first_end..].trim();
    if let Some((internal, allow_empty)) = yield_keyword_to_internal(first) {
        // Make sure it's not an assignment to a variable named `yield` (unlikely).
        if !rest.starts_with('=') {
            return format_yield_call(internal, allow_empty, rest, line_no, first);
        }
    }

    // 2. Assignment `<lhs> = yield* ...`
    if let Some((lhs_raw, rhs_raw)) = split_top_assign(stmt) {
        let rhs = rhs_raw.trim();
        let r_end = rhs.find(char::is_whitespace).unwrap_or(rhs.len());
        let r_first = &rhs[..r_end];
        let r_rest = rhs[r_end..].trim();
        if let Some((internal, allow_empty)) = yield_keyword_to_internal(r_first) {
            let call = format_yield_call(internal, allow_empty, r_rest, line_no, r_first)?;
            return Ok(format!("{} = {call}", lhs_raw.trim()));
        }
    }

    // 3. `set <var> yield* ...`
    if first == "set" {
        let var_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let var = &rest[..var_end];
        let rhs = rest[var_end..].trim();
        let r_end = rhs.find(char::is_whitespace).unwrap_or(rhs.len());
        let r_first = &rhs[..r_end];
        let r_rest = rhs[r_end..].trim();
        if let Some((internal, allow_empty)) = yield_keyword_to_internal(r_first) {
            let call = format_yield_call(internal, allow_empty, r_rest, line_no, r_first)?;
            return Ok(format!("set {var} {call}"));
        }
    }

    Ok(stmt.to_string())
}

/// Splits `<lhs> = <rhs>` when `=` is the second token (not `==`, `!=`, `<=`, `>=`).
fn split_top_assign(stmt: &str) -> Option<(&str, &str)> {
    let trimmed = stmt.trim();
    let first_end = trimmed.find(char::is_whitespace)?;
    let lhs = &trimmed[..first_end];
    let after = trimmed[first_end..].trim_start();
    if let Some(rhs) = after.strip_prefix('=')
        && !rhs.starts_with('=')
        && !rhs.starts_with('>')
    {
        return Some((lhs, rhs));
    }
    None
}

/// Rewrites `fiber_new`, `fiber_step`, and `fiber_result` in a single `.ultra` source line
/// (preserving comments, strings, semicolons, and arbitrarily nested `(...)` expressions).
fn rewrite_source_line_intrinsics(
    raw: &str,
    fiber_arities: &HashMap<String, usize>,
) -> Result<String, String> {
    if !raw.contains("fiber_new") && !raw.contains("fiber_step") && !raw.contains("fiber_result") {
        return Ok(raw.to_string());
    }
    let code = strip_line_comment(raw);
    let comment = &raw[code.len()..];
    let indent_len = code.len() - code.trim_start().len();
    let indent = &code[..indent_len];
    let body = code.trim();
    if body.is_empty() {
        return Ok(raw.to_string());
    }
    let parts = split_semicolons_outside_quotes(body);
    let mut rewritten_parts = Vec::with_capacity(parts.len());
    for part in parts {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        rewritten_parts.push(rewrite_source_stmt_intrinsics(p, fiber_arities)?);
    }
    let mut out = String::from(indent);
    out.push_str(&rewritten_parts.join("; "));
    if !comment.is_empty() {
        out.push(' ');
        out.push_str(comment);
    }
    Ok(out)
}

fn rewrite_source_stmt_intrinsics(
    stmt: &str,
    fiber_arities: &HashMap<String, usize>,
) -> Result<String, String> {
    if !stmt.contains("fiber_new")
        && !stmt.contains("fiber_step")
        && !stmt.contains("fiber_result")
    {
        return Ok(stmt.to_string());
    }
    let tokens = split_grouped_tokens(stmt)?;
    let rewritten = rewrite_grouped_tokens(&tokens, fiber_arities)?;
    Ok(rewritten.join(" "))
}

/// Splits a statement/expression into top-level tokens where balanced `(...)` subexpressions
/// stay intact as single items so argument counting is exact.
fn split_grouped_tokens(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                out.push(s[start..i].to_string());
            }
            b'\'' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                out.push(s[start..i].to_string());
            }
            b'(' => {
                let mut depth = 0i32;
                let mut in_str = false;
                let mut in_chr = false;
                while i < bytes.len() {
                    let b = bytes[i];
                    if in_str {
                        if b == b'\\' {
                            i += 2;
                            continue;
                        }
                        if b == b'"' {
                            in_str = false;
                        }
                    } else if in_chr {
                        if b == b'\\' {
                            i += 2;
                            continue;
                        }
                        if b == b'\'' {
                            in_chr = false;
                        }
                    } else if b == b'"' {
                        in_str = true;
                    } else if b == b'\'' {
                        in_chr = true;
                    } else if b == b'(' {
                        depth += 1;
                    } else if b == b')' {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    i += 1;
                }
                if depth != 0 {
                    return Err("unclosed `(` in fiber intrinsic expression".into());
                }
                out.push(s[start..i].to_string());
            }
            _ => {
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && bytes[i] != b'('
                    && bytes[i] != b')'
                {
                    i += 1;
                }
                out.push(s[start..i].to_string());
            }
        }
    }
    Ok(out)
}

fn rewrite_grouped_tokens(
    tokens: &[String],
    fiber_arities: &HashMap<String, usize>,
) -> Result<Vec<String>, String> {
    // First recursively rewrite any parenthesized sub-expressions.
    let mut rec: Vec<String> = Vec::with_capacity(tokens.len());
    for tok in tokens {
        if tok.starts_with('(') && tok.ends_with(')') && tok.len() >= 2 {
            let inner = &tok[1..tok.len() - 1];
            let inner_toks = split_grouped_tokens(inner)?;
            let rw = rewrite_grouped_tokens(&inner_toks, fiber_arities)?;
            rec.push(format!("({})", rw.join(" ")));
        } else {
            rec.push(tok.clone());
        }
    }

    if rec.is_empty() {
        return Ok(rec);
    }

    // Check statement prefix forms: `<lhs> = <rhs...>`, `set <lhs> <rhs...>`, `return <rhs...>`.
    if rec.len() >= 3 && rec[1] == "=" {
        let rhs = rewrite_call_head(&rec[2..], fiber_arities)?;
        let mut out = vec![rec[0].clone(), "=".to_string()];
        out.extend(rhs);
        return Ok(out);
    }
    if rec.len() >= 3 && rec[0] == "set" {
        let rhs = rewrite_call_head(&rec[2..], fiber_arities)?;
        let mut out = vec!["set".to_string(), rec[1].clone()];
        out.extend(rhs);
        return Ok(out);
    }
    if rec.len() >= 2 && rec[0] == "return" {
        let rhs = rewrite_call_head(&rec[1..], fiber_arities)?;
        let mut out = vec!["return".to_string()];
        out.extend(rhs);
        return Ok(out);
    }

    rewrite_call_head(&rec, fiber_arities)
}

fn rewrite_call_head(
    tokens: &[String],
    fiber_arities: &HashMap<String, usize>,
) -> Result<Vec<String>, String> {
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    match tokens[0].as_str() {
        "fiber_new" => {
            if tokens.len() < 2 {
                return Err("`fiber_new` expects: fiber_new <fiber_name> <args...>".into());
            }
            let fname = &tokens[1];
            let arg_toks = &tokens[2..];
            if !fiber_arities.is_empty() {
                let Some(&expected) = fiber_arities.get(fname) else {
                    return Err(format!("`fiber_new` references unknown fiber `{fname}`"));
                };
                if arg_toks.len() != expected {
                    return Err(format!(
                        "`fiber_new {fname}` expects {expected} argument(s), got {}",
                        arg_toks.len()
                    ));
                }
            }
            let mut out = vec!["io_call".to_string(), format!("__finit_{fname}")];
            out.extend_from_slice(arg_toks);
            Ok(out)
        }
        "fiber_step" => {
            let arg_toks = &tokens[1..];
            if arg_toks.len() == 1 {
                Ok(vec![
                    "io_call".to_string(),
                    "__fiber_dispatch".to_string(),
                    arg_toks[0].clone(),
                    "0".to_string(),
                ])
            } else if arg_toks.len() == 2 {
                Ok(vec![
                    "io_call".to_string(),
                    "__fiber_dispatch".to_string(),
                    arg_toks[0].clone(),
                    arg_toks[1].clone(),
                ])
            } else {
                Err(format!(
                    "`fiber_step` expects 1 or 2 arguments `<frame> [resume_val]`, got {}",
                    arg_toks.len()
                ))
            }
        }
        "fiber_result" => {
            if tokens.len() != 2 {
                return Err(format!(
                    "`fiber_result` expects 1 argument `<frame>`, got {}",
                    tokens.len() - 1
                ));
            }
            Ok(vec![
                "ptr_read_i64".to_string(),
                tokens[1].clone(),
                FRAME_OFF_OUT_VAL.to_string(),
            ])
        }
        _ => Ok(tokens.to_vec()),
    }
}

// ============================================================================
// 6. Comprehensive Unit Tests (including live execution of lowered IR!)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UnOp, format_module, parse_module};

    /// Lightweight in-memory `IoStmt` interpreter used in tests to execute lowered
    /// `__finit_*`, `__fstep_*`, and `__fiber_dispatch` routines directly and verify
    /// exact runtime frame memory, status codes, yields, resume values, and return values.
    struct TestVm {
        ios: HashMap<String, IoDef>,
        /// Flat heap allocations indexed by handle (`1..=N`), each storing raw bytes.
        heap: Vec<Vec<u8>>,
        /// Optional scripted mock responses for `ExtCall`s (e.g. `tcp_read`, `tcp_write`).
        mock_events: HashMap<String, std::collections::VecDeque<i64>>,
        /// Log of mock calls executed `(name, args)`.
        call_log: Vec<(String, Vec<i64>)>,
    }

    enum Flow {
        Next,
        Break,
        Continue,
        Return(i64),
    }

    impl TestVm {
        fn new(module: &Module) -> Self {
            let ios = module
                .ios
                .iter()
                .map(|io| (io.name.clone(), io.clone()))
                .collect();
            Self {
                ios,
                heap: Vec::new(),
                mock_events: HashMap::new(),
                call_log: Vec::new(),
            }
        }

        fn push_mock(&mut self, name: &str, vals: &[i64]) {
            let entry = self.mock_events.entry(name.to_string()).or_default();
            for &v in vals {
                entry.push_back(v);
            }
        }

        fn alloc(&mut self, size: usize) -> i64 {
            self.heap.push(vec![0u8; size]);
            self.heap.len() as i64 // 1-based non-null handle
        }

        fn read_i64(&self, handle: i64, offset: i64) -> i64 {
            let buf = &self.heap[(handle - 1) as usize];
            let off = offset as usize;
            let bytes: [u8; 8] = buf[off..off + 8].try_into().unwrap();
            i64::from_le_bytes(bytes)
        }

        fn write_i64(&mut self, handle: i64, offset: i64, val: i64) {
            let buf = &mut self.heap[(handle - 1) as usize];
            let off = offset as usize;
            buf[off..off + 8].copy_from_slice(&val.to_le_bytes());
        }

        fn call(&mut self, name: &str, args: &[i64]) -> i64 {
            let io = self
                .ios
                .get(name)
                .unwrap_or_else(|| panic!("unknown io `{name}`"))
                .clone();
            assert_eq!(
                io.params.len(),
                args.len(),
                "arity mismatch calling `{name}`"
            );
            let mut vars: HashMap<String, i64> = HashMap::new();
            for (p, &v) in io.params.iter().zip(args.iter()) {
                vars.insert(p.clone(), v);
            }
            match self.exec_stmts(&io.body, &mut vars) {
                Flow::Return(v) => v,
                Flow::Next => 0,
                Flow::Break | Flow::Continue => panic!("uncaught break/continue in `{name}`"),
            }
        }

        fn eval_arg(&self, arg: &IoArg, vars: &HashMap<String, i64>) -> i64 {
            match arg {
                IoArg::Lit(n) => *n,
                IoArg::Var(v) => *vars
                    .get(v)
                    .unwrap_or_else(|| panic!("undefined local `{v}`")),
                IoArg::Str(_) => 0,
            }
        }

        fn eval_expr(&mut self, expr: &IoExpr, vars: &HashMap<String, i64>) -> i64 {
            match expr {
                IoExpr::Val(a) => self.eval_arg(a, vars),
                IoExpr::Bin { op, a, b } => {
                    let av = self.eval_arg(a, vars);
                    let bv = self.eval_arg(b, vars);
                    match op {
                        BinOp::Add => av.wrapping_add(bv),
                        BinOp::Sub => av.wrapping_sub(bv),
                        BinOp::Mul => av.wrapping_mul(bv),
                        BinOp::Div | BinOp::Divz => {
                            if bv == 0 {
                                0
                            } else {
                                av / bv
                            }
                        }
                        BinOp::Rem | BinOp::Mod => {
                            if bv == 0 {
                                0
                            } else {
                                av % bv
                            }
                        }
                        BinOp::Min => av.min(bv),
                        BinOp::Max => av.max(bv),
                        BinOp::Eq => i64::from(av == bv),
                        BinOp::Ne => i64::from(av != bv),
                        BinOp::Lt => i64::from(av < bv),
                        BinOp::Le => i64::from(av <= bv),
                        BinOp::Gt => i64::from(av > bv),
                        BinOp::Ge => i64::from(av >= bv),
                        BinOp::And => av & bv,
                        BinOp::Or => av | bv,
                        BinOp::Xor => av ^ bv,
                        BinOp::Shl => av.wrapping_shl(bv as u32),
                        BinOp::Shr => av.wrapping_shr(bv as u32),
                        BinOp::Ushr => ((av as u64).wrapping_shr((bv & 63) as u32)) as i64,
                        BinOp::Ult => i64::from((av as u64) < (bv as u64)),
                        BinOp::Ule => i64::from((av as u64) <= (bv as u64)),
                        BinOp::Ugt => i64::from((av as u64) > (bv as u64)),
                        BinOp::Uge => i64::from((av as u64) >= (bv as u64)),
                    }
                }
                IoExpr::Un { op, a } => {
                    let av = self.eval_arg(a, vars);
                    match op {
                        UnOp::Neg => av.wrapping_neg(),
                        UnOp::Abs => av.abs(),
                        UnOp::Not => i64::from(av == 0),
                    }
                }
                IoExpr::Sel { cond, t, f } => {
                    if self.eval_arg(cond, vars) != 0 {
                        self.eval_arg(t, vars)
                    } else {
                        self.eval_arg(f, vars)
                    }
                }
                IoExpr::BufAlloc { size } => self.alloc(*size),
                IoExpr::PtrReadI64 { ptr, offset } => {
                    let h = self.eval_arg(ptr, vars);
                    let off = self.eval_arg(offset, vars);
                    self.read_i64(h, off)
                }
                IoExpr::IoCall { func, args } => {
                    let vals: Vec<i64> = args.iter().map(|a| self.eval_arg(a, vars)).collect();
                    self.call(func, &vals)
                }
                IoExpr::BytesNew { cap } => {
                    let sz = self.eval_arg(cap, vars).max(16) as usize;
                    self.alloc(sz)
                }
                IoExpr::BytesPtr { buf } => self.eval_arg(buf, vars),
                IoExpr::BytesLen { .. } => 0,
                IoExpr::ExtCall { name, args } => {
                    let vals: Vec<i64> = args.iter().map(|a| self.eval_arg(a, vars)).collect();
                    self.call_log.push((name.clone(), vals));
                    self.mock_events
                        .get_mut(name)
                        .and_then(|q| q.pop_front())
                        .unwrap_or(0)
                }
                other => panic!("unsupported test expr: {other:?}"),
            }
        }

        fn exec_stmts(&mut self, stmts: &[IoStmt], vars: &mut HashMap<String, i64>) -> Flow {
            for stmt in stmts {
                match stmt {
                    IoStmt::Let { name, expr } | IoStmt::Set { name, expr } => {
                        let v = self.eval_expr(expr, vars);
                        vars.insert(name.clone(), v);
                    }
                    IoStmt::Expr(expr) => {
                        let _ = self.eval_expr(expr, vars);
                    }
                    IoStmt::PtrWriteI64 { ptr, offset, val } => {
                        let h = self.eval_arg(ptr, vars);
                        let off = self.eval_arg(offset, vars);
                        let v = self.eval_arg(val, vars);
                        self.write_i64(h, off, v);
                    }
                    IoStmt::BytesClear { .. } => {}
                    IoStmt::If {
                        cond,
                        body,
                        else_body,
                    } => {
                        let branch = if self.eval_arg(cond, vars) != 0 {
                            body
                        } else {
                            else_body
                        };
                        match self.exec_stmts(branch, vars) {
                            Flow::Next => {}
                            other => return other,
                        }
                    }
                    IoStmt::While { cond, body } => {
                        let mut guard = 0usize;
                        while self.eval_arg(cond, vars) != 0 {
                            guard += 1;
                            assert!(guard < 10_000, "infinite loop in test VM");
                            match self.exec_stmts(body, vars) {
                                Flow::Next | Flow::Continue => {}
                                Flow::Break => break,
                                Flow::Return(v) => return Flow::Return(v),
                            }
                        }
                    }
                    IoStmt::ForRange {
                        var,
                        start,
                        end,
                        body,
                    } => {
                        let s = self.eval_arg(start, vars);
                        let e = self.eval_arg(end, vars);
                        for i in s..e {
                            vars.insert(var.clone(), i);
                            match self.exec_stmts(body, vars) {
                                Flow::Next | Flow::Continue => {}
                                Flow::Break => break,
                                Flow::Return(v) => return Flow::Return(v),
                            }
                        }
                    }
                    IoStmt::Break => return Flow::Break,
                    IoStmt::Continue => return Flow::Continue,
                    IoStmt::Return { expr } => {
                        let v = expr
                            .as_ref()
                            .map_or(0, |e| self.eval_expr(e, vars));
                        return Flow::Return(v);
                    }
                    other => panic!("unsupported test stmt: {other:?}"),
                }
            }
            Flow::Next
        }
    }

    fn compile_and_check_roundtrip(src: &str) -> (Module, Vec<FiberFrameLayout>) {
        let (lowered_src, layouts) =
            lower_fibers_source_with_layouts(src).expect("fiber lowering failed");
        let parsed = parse_module(&lowered_src)
            .unwrap_or_else(|e| panic!("parse failed: {e}\n--- lowered ---\n{lowered_src}"));
        // Verify canonical format round-trip parses cleanly too.
        let formatted = format_module(&parsed);
        let reparsed = parse_module(&formatted)
            .unwrap_or_else(|e| panic!("reparse failed: {e}\n--- formatted ---\n{formatted}"));
        (reparsed, layouts)
    }

    #[test]
    fn frame_size_alignment_matches_rfd0006() {
        assert_eq!(frame_size_bytes(0), 48);
        assert_eq!(frame_size_bytes(1), 48);
        assert_eq!(frame_size_bytes(2), 64);
        assert_eq!(frame_size_bytes(3), 64);
        assert_eq!(frame_size_bytes(11), 128);
        assert_eq!(frame_size_bytes(27), 256);
        assert_eq!(frame_slot_offset(0), 40);
        assert_eq!(frame_slot_offset(1), 48);
    }

    #[test]
    fn sequential_multi_yield_fiber() {
        let src = r#"
fiber seq (start)
  a = start + 1
  yield a
  b = a * 2
  yield b
  c = b + 5
  yield c
  return c * 10
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        assert_eq!(layouts.len(), 1);
        assert_eq!(layouts[0].yield_count, 3);

        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_seq", &[4]);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 5);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 10);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 15);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 150);
        // Stepping a finished fiber stays done (`pc == -1`).
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), -1);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 150);
    }

    #[test]
    fn zero_yield_fiber() {
        let src = r#"
fiber instant (x, y)
  s = x + y
  return s * 3
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        assert_eq!(layouts[0].yield_count, 0);
        assert_eq!(layouts[0].live_slot_count, 2);

        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_instant", &[7, 5]);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 36);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_DONE);
    }

    #[test]
    fn while_loop_yield_with_break_and_continue() {
        let src = r#"
fiber counter (limit)
  i = 0
  sum = 0
  while i < limit
    i = i + 1
    if i == 2
      continue
    end
    yield i
    sum = sum + i
    if i == 4
      break
    end
  end
  return sum
end
"#;
        let (module, _) = compile_and_check_roundtrip(src);
        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_counter", &[10]);

        let mut yielded = Vec::new();
        loop {
            let st = vm.call("__fiber_dispatch", &[f, 0]);
            if st == FIBER_DONE {
                break;
            }
            assert_eq!(st, FIBER_YIELD);
            yielded.push(vm.read_i64(f, FRAME_OFF_OUT_VAL));
        }
        assert_eq!(yielded, vec![1, 3, 4]);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 8); // 1 + 3 + 4
    }

    #[test]
    fn for_range_nested_loop_yields() {
        let src = r#"
fiber grid (rows, cols)
  total = 0
  for r in 0..rows
    for c in 0..cols
      v = r * 10 + c
      yield v
      total = total + v
    end
  end
  return total
end
"#;
        let (module, _) = compile_and_check_roundtrip(src);
        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_grid", &[3, 2]);

        let mut yielded = Vec::new();
        loop {
            let st = vm.call("__fiber_dispatch", &[f, 0]);
            if st == FIBER_DONE {
                break;
            }
            assert_eq!(st, FIBER_YIELD);
            yielded.push(vm.read_i64(f, FRAME_OFF_OUT_VAL));
        }
        assert_eq!(yielded, vec![0, 1, 10, 11, 20, 21]);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 63);
    }

    #[test]
    fn if_elif_else_conditional_yields() {
        let src = r#"
fiber branchy (mode, x)
  out = x
  if mode == 0
    yield 100
    out = out + 1
  elif mode == 1
    yield 200
    yield 201
    out = out + 2
  else
    out = out + 3
  end
  return out
end
"#;
        let (module, _) = compile_and_check_roundtrip(src);
        let mut vm = TestVm::new(&module);

        // Path 0: 1 yield
        let f0 = vm.call("__finit_branchy", &[0, 10]);
        assert_eq!(vm.call("__fiber_dispatch", &[f0, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f0, FRAME_OFF_OUT_VAL), 100);
        assert_eq!(vm.call("__fiber_dispatch", &[f0, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f0, FRAME_OFF_OUT_VAL), 11);

        // Path 1: 2 yields
        let f1 = vm.call("__finit_branchy", &[1, 10]);
        assert_eq!(vm.call("__fiber_dispatch", &[f1, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f1, FRAME_OFF_OUT_VAL), 200);
        assert_eq!(vm.call("__fiber_dispatch", &[f1, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f1, FRAME_OFF_OUT_VAL), 201);
        assert_eq!(vm.call("__fiber_dispatch", &[f1, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f1, FRAME_OFF_OUT_VAL), 12);

        // Path 2: 0 yields
        let f2 = vm.call("__finit_branchy", &[2, 10]);
        assert_eq!(vm.call("__fiber_dispatch", &[f2, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f2, FRAME_OFF_OUT_VAL), 13);
    }

    #[test]
    fn resume_val_receive_from_yield() {
        let src = r#"
fiber adder (init)
  acc = init
  v1 = yield acc
  acc = acc + v1
  v2 = yield acc
  acc = acc + v2
  v3 = yield
  return acc + v3
end
"#;
        let (module, _) = compile_and_check_roundtrip(src);
        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_adder", &[5]);

        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 5);

        assert_eq!(vm.call("__fiber_dispatch", &[f, 10]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_RESUME_VAL), 10);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 15);

        assert_eq!(vm.call("__fiber_dispatch", &[f, 25]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_RESUME_VAL), 25);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 0); // bare `yield` == `yield 0`

        assert_eq!(vm.call("__fiber_dispatch", &[f, 60]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_RESUME_VAL), 60);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 100); // 5 + 10 + 25 + 60
    }

    #[test]
    fn wait_read_wait_write_and_sleep_status_codes() {
        let src = r#"
fiber io_reactor_demo (fd, ms)
  r = yield_wait_read fd
  w = yield_wait_write fd
  t = yield_sleep ms
  c = yield (r + w)
  return r + w + t + c
end
"#;
        let (module, _) = compile_and_check_roundtrip(src);
        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_io_reactor_demo", &[7, 250]);

        // yield_wait_read fd -> status 2, out_val = 7
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_WAIT_READ);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_WAIT_READ);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 7);
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), 1);

        // yield_wait_write fd -> status 3, out_val = 7
        assert_eq!(vm.call("__fiber_dispatch", &[f, 1]), FIBER_WAIT_WRITE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_WAIT_WRITE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 7);
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), 2);

        // yield_sleep ms -> status 4, out_val = 250
        assert_eq!(vm.call("__fiber_dispatch", &[f, 2]), FIBER_WAIT_TIMER);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_WAIT_TIMER);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 250);
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), 3);

        // yield (r + w) -> status 1, out_val = 3
        assert_eq!(vm.call("__fiber_dispatch", &[f, 10]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 3);
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), 4);

        // return 1 + 2 + 10 + 100 = 113
        assert_eq!(vm.call("__fiber_dispatch", &[f, 100]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 113);
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), -1);
    }

    #[test]
    fn multi_fiber_static_dispatch_interleaved() {
        let src = r#"
fiber f0 (a)
  yield a
  return a + 1
end

fiber f1 (a)
  yield a * 2
  return a * 3
end

fiber f2 (a)
  yield_sleep a
  return a + 10
end

fiber f3 (a)
  yield_wait_read a
  return a + 20
end

fiber f4 (a)
  yield_wait_write a
  return a + 30
end

io driver ()
  h0 = fiber_new f0 5
  h1 = fiber_new f1 5
  h2 = fiber_new f2 5
  h3 = fiber_new f3 5
  h4 = fiber_new f4 5
  s0 = fiber_step h0 0
  s1 = fiber_step h1 0
  s2 = fiber_step h2 0
  s3 = fiber_step h3 0
  s4 = fiber_step h4 0
  r0 = fiber_result h0
  r1 = fiber_result h1
  r2 = fiber_result h2
  r3 = fiber_result h3
  r4 = fiber_result h4
  d0 = fiber_step h0 0
  d1 = fiber_step h1 0
  d2 = fiber_step h2 0
  d3 = fiber_step h3 0
  d4 = fiber_step h4 0
  z0 = fiber_result h0
  z1 = fiber_result h1
  z2 = fiber_result h2
  z3 = fiber_result h3
  z4 = fiber_result h4
  return (s0 + s1 + s2 + s3 + s4) * 10000 + (r0 + r1 + r2 + r3 + r4) * 100 + (z0 + z1 + z2 + z3 + z4) + (d0 + d1 + d2 + d3 + d4)
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        assert_eq!(layouts.len(), 5);
        for (i, l) in layouts.iter().enumerate() {
            assert_eq!(l.kind_id, i as i64);
        }

        let mut vm = TestVm::new(&module);
        // statuses: 1 + 1 + 4 + 2 + 3 = 11 -> * 10000 = 110000
        // yield out_vals: 5 + 10 + 5 + 5 + 5 = 30 -> * 100 = 3000
        // final results: 6 + 15 + 15 + 25 + 35 = 96
        // done statuses: 0
        assert_eq!(vm.call("driver", &[]), 113_096);

        // Corrupted/out-of-range kind returns FIBER_DONE safely.
        let bad = vm.alloc(48);
        vm.write_i64(bad, FRAME_OFF_KIND, 99);
        assert_eq!(vm.call("__fiber_dispatch", &[bad, 0]), FIBER_DONE);
    }

    #[test]
    fn exact_liveness_and_interference_slot_packing() {
        // `tmp1`, `tmp2` are pure intra-step temporaries (never live across yields).
        // `a` is live across yield 1 only; `b` is live across yield 2 only -> MUST share slot 0!
        // `ev` is overwritten by yield 2 (`ev = yield b`) -> NOT live across yield 2!
        let src = r#"
fiber packed (seed)
  tmp1 = seed * 3
  a = tmp1 + 1
  yield a
  tmp2 = a + 2
  b = tmp2 * 4
  ev = 999
  ev = yield b
  return b + ev
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        let layout = &layouts[0];

        assert!(!layout.var_slots.contains_key("tmp1"), "intra-step tmp1 must not spill");
        assert!(!layout.var_slots.contains_key("tmp2"), "intra-step tmp2 must not spill");
        assert!(!layout.var_slots.contains_key("ev"), "yield dst ev must not spill");
        assert_eq!(layout.yield_live_vars.len(), 2);
        assert_eq!(layout.yield_live_vars[0], BTreeSet::from(["a".to_string()]));
        assert_eq!(layout.yield_live_vars[1], BTreeSet::from(["b".to_string()]));

        // `seed` (entry only), `a` (yield 1 only), `b` (yield 2 only) are pairwise disjoint ->
        // greedy interference coloring packs all 3 into a SINGLE frame slot (`K = 1`, 48 bytes)!
        assert_eq!(layout.live_slot_count, 1);
        assert_eq!(layout.frame_bytes, 48);

        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_packed", &[2]);
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 7); // 2*3 + 1
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 36); // (7+2)*4
        assert_eq!(vm.call("__fiber_dispatch", &[f, 64]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 100); // 36 + 64
    }

    #[test]
    fn nested_local_liveness_preservation_simultaneous_cliques() {
        let src = r#"
fiber nested (x, y)
  outer = x + y
  if x > 0
    inner = x * 10
    i = 0
    while i < 2
      mid = inner + i
      r = yield mid
      outer = outer + mid + r
      i = i + 1
    end
  end
  return outer + y
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        let layout = &layouts[0];
        // Across `yield mid`, all 5 of {outer, inner, i, mid, y} are simultaneously live!
        assert_eq!(layout.yield_live_vars.len(), 1);
        for v in ["outer", "inner", "i", "mid", "y"] {
            assert!(
                layout.yield_live_vars[0].contains(v),
                "expected `{v}` live across yield, got {:?}",
                layout.yield_live_vars[0]
            );
        }
        assert_eq!(layout.live_slot_count, 5);
        assert_eq!(layout.frame_bytes, frame_size_bytes(5)); // 80 bytes

        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_nested", &[3, 4]);
        // outer = 7, inner = 30
        // iter 0: mid = 30, yield 30, resume 1 -> outer = 7 + 30 + 1 = 38
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 30);
        // iter 1: mid = 31, yield 31, resume 2 -> outer = 38 + 31 + 2 = 71
        assert_eq!(vm.call("__fiber_dispatch", &[f, 1]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 31);
        // return outer + y = 71 + 4 = 75
        assert_eq!(vm.call("__fiber_dispatch", &[f, 2]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 75);
    }

    #[test]
    fn early_return_inside_yield_free_if() {
        let src = r#"
fiber guard_check (x)
  if x < 0
    return -99
  end
  yield x
  return x * 2
end
"#;
        let (module, _) = compile_and_check_roundtrip(src);
        let mut vm = TestVm::new(&module);

        let f_neg = vm.call("__finit_guard_check", &[-5]);
        assert_eq!(vm.call("__fiber_dispatch", &[f_neg, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f_neg, FRAME_OFF_PC), -1);
        assert_eq!(vm.read_i64(f_neg, FRAME_OFF_STATUS), FIBER_DONE);
        assert_eq!(vm.read_i64(f_neg, FRAME_OFF_OUT_VAL), -99);

        let f_pos = vm.call("__finit_guard_check", &[6]);
        assert_eq!(vm.call("__fiber_dispatch", &[f_pos, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f_pos, FRAME_OFF_OUT_VAL), 6);
        assert_eq!(vm.call("__fiber_dispatch", &[f_pos, 0]), FIBER_DONE);
        assert_eq!(vm.read_i64(f_pos, FRAME_OFF_OUT_VAL), 12);
    }

    #[test]
    fn rfd0006_http_conn_pattern_end_to_end() {
        let src = r#"
fiber http_conn (fd, router_pid)
  buf = bytes_new 1024
  served = 0
  while 1
    n = tcp_read fd buf 1024
    if n == -2
      ev = yield_wait_read fd
      if (ev & 4) != 0; break; end
      continue
    end
    if n <= 0; break; end
    resp = actor_call router_pid 1 (bytes_ptr buf) (bytes_len buf)
    written = tcp_write fd resp
    if written == -2; yield_wait_write fd; end
    served = served + 1
    bytes_clear buf
  end
  tcp_close fd
  return served
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        assert_eq!(layouts[0].yield_count, 2);

        let mut vm = TestVm::new(&module);
        // Simulate: EAGAIN -> ready -> 12 bytes -> write EAGAIN -> ready -> 8 bytes -> write ok -> EAGAIN -> EOF flag (4)
        vm.push_mock("tcp_read", &[-2, 12, 8, -2]);
        vm.push_mock("actor_call", &[1001, 1002]);
        vm.push_mock("tcp_write", &[-2, 8]);
        vm.push_mock("tcp_close", &[0]);

        let f = vm.call("__finit_http_conn", &[42, 7]);
        // 1st step: tcp_read=-2 -> yield_wait_read 42
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_WAIT_READ);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 42);

        // 2nd step: resume ev=1 (readable) -> tcp_read=12 -> tcp_write=-2 -> yield_wait_write 42
        assert_eq!(vm.call("__fiber_dispatch", &[f, 1]), FIBER_WAIT_WRITE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 42);

        // 3rd step: resume -> served=1 -> tcp_read=8 -> tcp_write=8 -> served=2 -> tcp_read=-2 -> yield_wait_read 42
        assert_eq!(vm.call("__fiber_dispatch", &[f, 2]), FIBER_WAIT_READ);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 42);

        // 4th step: resume ev=4 (EOF) -> break -> tcp_close 42 -> return 2
        assert_eq!(vm.call("__fiber_dispatch", &[f, 4]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 2);
        assert_eq!(vm.call_log.last().unwrap(), &("tcp_close".to_string(), vec![42]));
    }

    #[test]
    fn direct_ir_api_lowers_and_validates_intrinsics() {
        let fiber = FiberDef {
            name: "ping".into(),
            params: vec!["n".into()],
            param_structs: vec![None],
            param_arrays: vec![None],
            body: vec![
                IoStmt::Let {
                    name: "r".into(),
                    expr: IoExpr::ExtCall {
                        name: "yield".into(),
                        args: vec![IoArg::Var("n".into())],
                    },
                },
                IoStmt::Return {
                    expr: Some(IoExpr::Bin {
                        op: BinOp::Add,
                        a: IoArg::Var("n".into()),
                        b: IoArg::Var("r".into()),
                    }),
                },
            ],
        };

        let mut module = Module {
            ios: vec![IoDef {
                name: "run_ping".into(),
                params: vec![],
                param_structs: vec![],
                param_arrays: vec![],
                body: vec![
                    IoStmt::Let {
                        name: "f".into(),
                        expr: IoExpr::ExtCall {
                            name: "fiber_new".into(),
                            args: vec![IoArg::Var("ping".into()), IoArg::Lit(10)],
                        },
                    },
                    IoStmt::Expr(IoExpr::ExtCall {
                        name: "fiber_step".into(),
                        args: vec![IoArg::Var("f".into())],
                    }),
                    IoStmt::Expr(IoExpr::ExtCall {
                        name: "fiber_step".into(),
                        args: vec![IoArg::Var("f".into()), IoArg::Lit(32)],
                    }),
                    IoStmt::Return {
                        expr: Some(IoExpr::ExtCall {
                            name: "fiber_result".into(),
                            args: vec![IoArg::Var("f".into())],
                        }),
                    },
                ],
            }],
            ..Default::default()
        };

        let layouts = lower_fibers_ir(&mut module, &[fiber]).expect("IR lowering failed");
        assert_eq!(layouts.len(), 1);
        assert_eq!(layouts[0].live_slot_count, 1);

        let mut vm = TestVm::new(&module);
        assert_eq!(vm.call("run_ping", &[]), 42);

        // Error case: unknown fiber name in `fiber_new`.
        let mut bad_mod = Module {
            ios: vec![IoDef {
                name: "bad".into(),
                params: vec![],
                param_structs: vec![],
                param_arrays: vec![],
                body: vec![IoStmt::Expr(IoExpr::ExtCall {
                    name: "fiber_new".into(),
                    args: vec![IoArg::Var("nope".into())],
                })],
            }],
            ..Default::default()
        };
        let mut arities = HashMap::new();
        arities.insert("ping".into(), 1);
        let err = rewrite_fiber_intrinsics_in_module(&mut bad_mod, &arities).unwrap_err();
        assert!(err.contains("unknown fiber `nope`"));
    }

    #[test]
    fn rejects_yield_inside_for_tbl() {
        let fiber = FiberDef {
            name: "bad_tbl".into(),
            params: vec![],
            param_structs: vec![],
            param_arrays: vec![],
            body: vec![IoStmt::ForTbl {
                table: "users".into(),
                id_var: "uid".into(),
                body: vec![IoStmt::Expr(IoExpr::ExtCall {
                    name: "yield".into(),
                    args: vec![IoArg::Var("uid".into())],
                })],
            }],
        };
        let err = lower_fiber(&fiber, 0).unwrap_err();
        assert!(err.contains("for_tbl"));
    }

    #[test]
    fn source_passthrough_without_fibers() {
        let src = "io main ()\n  x = 1 + 2\n  return x\nend\n";
        let out = lower_fibers_source(src).unwrap();
        assert_eq!(out, src);
    }

    #[test]
    fn fiber_spawning_and_stepping_child_fiber() {
        let src = r#"
fiber child (x)
  a = yield x + 1
  return x + a
end

fiber parent (v)
  ch = fiber_new child v
  st = fiber_step ch 0
  first = fiber_result ch
  r = yield first
  st2 = fiber_step ch r
  ans = fiber_result ch
  return ans + st + st2
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        assert_eq!(layouts.len(), 2);

        let mut vm = TestVm::new(&module);
        let pf = vm.call("__finit_parent", &[10]);
        // Parent spawns child(10), steps child -> yields 11 (st=1), parent yields 11.
        assert_eq!(vm.call("__fiber_dispatch", &[pf, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(pf, FRAME_OFF_OUT_VAL), 11);
        // Resume parent with 30 -> child resumes with 30 -> child returns 10+30=40 (st2=0) -> parent returns 40+1+0=41.
        assert_eq!(vm.call("__fiber_dispatch", &[pf, 30]), FIBER_DONE);
        assert_eq!(vm.read_i64(pf, FRAME_OFF_OUT_VAL), 41);
    }

    #[test]
    fn frame_header_offsets_verified_across_lifecycle() {
        let src = r#"
fiber probe (a, b)
  x = a + b
  r = yield x
  return x + r
end
"#;
        let (module, layouts) = compile_and_check_roundtrip(src);
        assert_eq!(layouts[0].kind_id, 0);
        assert_eq!(layouts[0].live_slot_count, 2); // entry params {a, b} require 2 slots
        assert_eq!(layouts[0].frame_bytes, 64);

        let mut vm = TestVm::new(&module);
        let f = vm.call("__finit_probe", &[12, 8]);
        // Immediately after init: pc=0, status=1 (YIELD/ready), out_val=0, resume_val=0, kind=0
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), 0);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 0);
        assert_eq!(vm.read_i64(f, FRAME_OFF_RESUME_VAL), 0);
        assert_eq!(vm.read_i64(f, FRAME_OFF_KIND), 0);

        // After yield 1: pc=1, status=1, out_val=20, x stored in slot
        assert_eq!(vm.call("__fiber_dispatch", &[f, 0]), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), 1);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_YIELD);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 20);
        let x_slot = layouts[0].var_slots["x"];
        assert_eq!(vm.read_i64(f, frame_slot_offset(x_slot)), 20);

        // After completion with resume_val=7: pc=-1, status=0, out_val=27, resume_val=7
        assert_eq!(vm.call("__fiber_dispatch", &[f, 7]), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_PC), -1);
        assert_eq!(vm.read_i64(f, FRAME_OFF_STATUS), FIBER_DONE);
        assert_eq!(vm.read_i64(f, FRAME_OFF_OUT_VAL), 27);
        assert_eq!(vm.read_i64(f, FRAME_OFF_RESUME_VAL), 7);
    }

    #[test]
    fn parse_module_direct_lowers_fibers_with_zero_arg_io_consts() {
        let src = r#"
io MAGIC_BASE () -> i64
  return 100
end

fiber use_const (x)
  r = yield x + (MAGIC_BASE)
  return r + (MAGIC_BASE)
end

io run_it () -> i64
  f = fiber_new use_const 7
  s1 = fiber_step f 0
  v1 = fiber_result f
  s2 = fiber_step f 23
  v2 = fiber_result f
  return v1 * 1000 + v2 + s1 + s2
end
"#;
        let mut module = parse_module(src).expect("parse_module should directly lower fibers");
        module.finalize().expect("finalize module");

        let mut vm = TestVm::new(&module);
        // v1 = 7 + 100 = 107, s1 = 1, v2 = 23 + 100 = 123, s2 = 0 -> 107000 + 123 + 1 = 107124
        assert_eq!(vm.call("run_it", &[]), 107_124);
    }

    #[test]
    fn typed_struct_param_field_access_across_yield() {
        let src = r#"
struct Counter
  val:i64
  step:i64
end

fiber bump_counter (c:Counter, times)
  i = 0
  while i < times
    c.val = c.val + c.step
    r = yield c.val
    c.step = c.step + r
    i += 1
  end
  return c.val
end

io run_struct_fiber () -> i64
  c = alloc Counter
  c.val = 10
  c.step = 2
  f = fiber_new bump_counter c 3
  _s1 = fiber_step f 0
  y1 = fiber_result f
  _s2 = fiber_step f 3
  y2 = fiber_result f
  _s3 = fiber_step f 5
  y3 = fiber_result f
  _s4 = fiber_step f 0
  done_val = fiber_result f
  return y1 * 10000 + y2 * 100 + y3 + done_val
end
"#;
        let mut module = parse_module(src).expect("parse_module with struct fiber");
        module.finalize().expect("finalize struct fiber module");

        let mut vm = TestVm::new(&module);
        // step 1: val = 10+2 = 12 -> y1=12; resume +3 -> step=5
        // step 2: val = 12+5 = 17 -> y2=17; resume +5 -> step=10
        // step 3: val = 17+10 = 27 -> y3=27; resume 0 -> loop ends -> done_val=27
        // 12*10000 + 17*100 + 27 + 27 = 121754
        assert_eq!(vm.call("run_struct_fiber", &[]), 121_754);
    }

    #[test]
    fn multi_module_imported_and_local_fibers_merge_dispatch() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "ultra_fiber_multi_mod_{}_{}",
            std::process::id(),
            stamp
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let dep_path = dir.join("workers.ultra");
        let main_path = dir.join("main.ultra");

        std::fs::write(
            &dep_path,
            r#"
fiber _hidden (z)
  yield z
  return z * 10
end

fiber dep_worker (x)
  r = yield x + 1
  return x + r
end

io run_hidden (v) -> i64
  h = fiber_new _hidden v
  _s1 = fiber_step h 0
  _s2 = fiber_step h 0
  return fiber_result h
end
"#,
        )
        .expect("write workers.ultra");

        let main_src = r#"use ./workers as w

fiber local_worker (a, b)
  r = yield a * b
  return a + b + r
end

io main_run () -> i64
  f1 = fiber_new w.dep_worker 10
  f2 = fiber_new local_worker 3 4
  st1 = fiber_step f1 0
  st2 = fiber_step f2 0
  y1 = fiber_result f1
  y2 = fiber_result f2
  d1 = fiber_step f1 5
  d2 = fiber_step f2 8
  r1 = fiber_result f1
  r2 = fiber_result f2
  hid = w.run_hidden 6
  return y1 * 10000 + y2 * 1000 + r1 * 100 + r2 + hid + st1 + st2 + d1 + d2
end
"#;
        std::fs::write(&main_path, main_src).expect("write main.ultra");

        let mut module =
            crate::parse_module_from_path(main_src, &main_path).expect("parse multi-module fibers");
        module.finalize().expect("finalize multi-module fibers");

        // Exactly one merged `__fiber_dispatch` routine across all 3 lowered fibers.
        assert_eq!(
            module
                .ios
                .iter()
                .filter(|io| io.name == "__fiber_dispatch")
                .count(),
            1
        );

        let mut vm = TestVm::new(&module);
        // y1=11, y2=12, r1=15, r2=15, hid=60, st1=1, st2=1, d1=0, d2=0
        // 11*10000 + 12*1000 + 15*100 + 15 + 60 + 2 = 123577
        assert_eq!(vm.call("main_run", &[]), 123_577);

        // Private `_hidden` fiber must NOT be exported through alias `w`.
        let bad_src = "use ./workers as w\nio bad ()\n  f = fiber_new w._hidden 1\n  return f\nend\n";
        let err = crate::parse_module_from_path(bad_src, &main_path).unwrap_err();
        assert!(
            err.message.contains("does not export `_hidden`"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
