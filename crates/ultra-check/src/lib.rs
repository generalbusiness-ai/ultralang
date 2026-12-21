//! Type, shape, interval, and bounded explicit-state model checking for ultralang.

pub mod modelcheck;
pub mod typecheck;

pub use modelcheck::{
    CompiledTx, ModelCheckConfig, ModelCheckFailure, ModelCheckProof, StateSnapshot, StepOutcome,
    TraceStep, check_all_invs, compile_txs, exec_compiled_tx, exec_tx_on_snapshot, model_check,
};
pub use typecheck::{CheckError, CheckedFn, CheckedModule, CheckedTx, check_module};
pub use ultra_ir::{check_protocol_compatible, check_protocols_compatible};

#[cfg(test)]
mod tests {
    use super::*;
    use ultra_ir::parse_module;

    #[test]
    fn typechecks_game_of_life_intervals() {
        let src = r#"
fn life ([H,W]0..1) -> [H,W]0..1
win_sum2 3 3 @0
sub @1 @0
eq @2 3
eq @2 2
and @0 @4
or @3 @5
"#;
        let m = parse_module(src).unwrap();
        let checked = check_module(m).unwrap();
        let f = checked.get_fn("life").unwrap();
        assert_eq!(f.slot_types[1].to_string(), "[H,W]0..9");
        assert_eq!(f.slot_types[6].to_string(), "[H,W]0..1");
    }

    #[test]
    fn rejects_div_by_zero_statically() {
        let src = r#"
fn bad (0..10, 0..5) -> i64
div @0 @1
"#;
        let m = parse_module(src).unwrap();
        let err = check_module(m).unwrap_err();
        assert!(err.to_string().contains("may contain 0"));
    }

    #[test]
    fn model_checker_catches_irc_ghost_member_bug_and_proves_fix() {
        let buggy = r#"
state IRC
tbl clients cap 4 cols 1
rel members cap 8 arity 2

tx CONNECT (cid:0..3)
tbl_put clients @0 1

tx JOIN (cid:0..3, ch:0..1)
tbl_has clients @0
guard @2
rel_add members @0 @1

tx DROP (cid:0..3)
tbl_del clients @0

inv no_ghosts no_dangling members 0 clients
"#;
        let checked = check_module(parse_module(buggy).unwrap()).unwrap();
        let fail = model_check(&checked, ModelCheckConfig::default()).unwrap_err();
        assert_eq!(fail.invariant, "no_ghosts");
        assert_eq!(fail.trace.len(), 3); // CONNECT -> JOIN -> DROP

        let fixed = buggy.replace(
            "tx DROP (cid:0..3)\ntbl_del clients @0",
            "tx DROP (cid:0..3)\nrel_del_where members 0 @0\ntbl_del clients @0",
        );
        let checked_fixed = check_module(parse_module(&fixed).unwrap()).unwrap();
        let proof = model_check(&checked_fixed, ModelCheckConfig::default()).unwrap();
        assert!(proof.exhaustive);
        assert!(proof.states_explored > 5);
    }

    #[test]
    fn model_checker_evaluates_scalar_fn_calls_in_tx() {
        // Previously `call <fn>` inside `tx` was stubbed as 0, hiding real invariant violations!
        let buggy = r#"
state S
reg x 0..10 0

fn add_five (v:0..10) -> i64
add v 5

tx INC ()
cur = reg_get x
nxt = call add_five cur
reg_set x nxt

inv stays_under_8 reg_bound x < 8
"#;
        let checked = check_module(parse_module(buggy).unwrap()).unwrap();
        let fail = model_check(&checked, ModelCheckConfig::default()).unwrap_err();
        assert_eq!(fail.invariant, "stays_under_8");
        assert_eq!(fail.trace.len(), 2); // 0 -> 5 -> 10 violates lt 8

        let fixed = buggy.replace(
            "nxt = call add_five cur\nreg_set x nxt",
            "nxt = call add_five cur\nclamped = min nxt 7\nreg_set x clamped",
        );
        let checked_fixed = check_module(parse_module(&fixed).unwrap()).unwrap();
        let proof = model_check(&checked_fixed, ModelCheckConfig::default()).unwrap();
        assert!(proof.exhaustive);
    }

    #[test]
    fn coi_slicing_proves_protocol_exhaustively_despite_cosmetic_counters_and_pointers() {
        let proto = r#"
state Service
reg tick 0..1000000000 0
reg client_cnt 0..2 0
tbl clients cap 2 (authed, nick_ptr, fd)
rel rooms cap 4 arity 2

tx TICK ()
reg_set tick (min (add (reg_get tick) 1) 1000000000)

tx CONNECT (cid:0..1, nptr:i64, fd:0..1000)
guard (not (tbl_has clients cid))
tbl_put clients cid 0 nptr fd
reg_set client_cnt (tbl_count clients)

tx AUTH (cid:0..1)
guard (tbl_has clients cid)
np = tbl_get clients cid nick_ptr
fd = tbl_get clients cid fd
tbl_put clients cid 1 np fd

tx JOIN (cid:0..1, room:0..1)
guard (tbl_has clients cid)
guard (eq (tbl_get clients cid authed) 1)
rel_add rooms cid room

tx DROP (cid:0..1)
guard (tbl_has clients cid)
rel_del_where rooms 0 cid
tbl_del clients cid
reg_set client_cnt (tbl_count clients)

inv no_ghosts no_dangling rooms 0 clients
inv authed_only col_implies_no_rel clients authed 0 rooms 0
inv cnt_sync count_eq tbl clients client_cnt
inv tick_nonneg reg_bound tick >= 0
"#;
        let checked = check_module(parse_module(proto).unwrap()).unwrap();
        let proof = model_check(&checked, ModelCheckConfig::default()).unwrap();
        assert!(
            proof.exhaustive,
            "COI slicing should prove finite protocol exhaustively despite tick + pointer cols"
        );
        assert!(proof.states_explored < 500, "got {}", proof.states_explored);

        // Removing `rel_del_where` must still be caught immediately under COI slicing!
        let buggy = proto.replace("rel_del_where rooms 0 cid\n", "");
        let checked_bug = check_module(parse_module(&buggy).unwrap()).unwrap();
        let fail = model_check(&checked_bug, ModelCheckConfig::default()).unwrap_err();
        assert_eq!(fail.invariant, "no_ghosts");

        // Wide cap / wide observable param domain MUST NOT claim `exhaustive: true` when bounded,
        // while still catching the missing `rel_del_where` bug in the bounded search!
        let wide = proto
            .replace("reg client_cnt 0..2 0", "reg client_cnt 0..32 0")
            .replace("tbl clients cap 2", "tbl clients cap 32")
            .replace("rel rooms cap 4", "rel rooms cap 64")
            .replace("cid:0..1", "cid:0..31")
            .replace("room:0..1", "room:0..7");
        let checked_wide = check_module(parse_module(&wide).unwrap()).unwrap();
        let proof_wide = model_check(&checked_wide, ModelCheckConfig::default()).unwrap();
        assert!(
            !proof_wide.exhaustive,
            "bounded exploration of cap 32 / cid:0..31 must report exhaustive:false"
        );
        let wide_bug = wide.replace("rel_del_where rooms 0 cid\n", "");
        let fail_wide =
            model_check(&check_module(parse_module(&wide_bug).unwrap()).unwrap(), ModelCheckConfig::default())
                .unwrap_err();
        assert_eq!(fail_wide.invariant, "no_ghosts");
    }

    #[test]
    fn general_expr_invariants_prove_conservation_and_catch_violation_with_coi() {
        let good = r#"
state Ledger
reg alice 0..10 6
reg bob 0..10 4
reg cosmetic_tick 0..1000000 0
tbl active cap 4 (status)
queue pending cap 4

inv conservation expr (reg_get alice + reg_get bob == 10)
inv total_cap expr (tbl_count active + q_len pending <= 4)

tx TICK ()
reg_set cosmetic_tick (min (reg_get cosmetic_tick + 1) 1000000)

tx TRANSFER (amt:1..3)
a = reg_get alice
b = reg_get bob
guard a >= amt && b + amt <= 10
reg_set alice (a - amt)
reg_set bob (b + amt)

tx ENQUEUE (id:0..3)
guard (tbl_count active + q_len pending < 4)
q_push pending id

tx PROMOTE ()
guard (q_len pending > 0)
id = q_pop pending
tbl_put active id 1
"#;
        let m = parse_module(good).unwrap();
        let checked = check_module(m).unwrap();
        let proof = model_check(&checked, ModelCheckConfig::default()).unwrap();
        assert!(
            proof.exhaustive,
            "COI should prove general expr invariants exhaustively"
        );

        // Break conservation by leaking 1 unit on transfer — checker must catch it!
        let bad = good.replace("reg_set bob (b + amt)", "reg_set bob (b + amt - 1)");
        let m_bad = parse_module(&bad).unwrap();
        let checked_bad = check_module(m_bad).unwrap();
        let fail = model_check(&checked_bad, ModelCheckConfig::default()).unwrap_err();
        assert_eq!(fail.invariant, "conservation");
    }

    #[test]
    fn typecheck_and_modelcheck_unsigned_and_subword_ops() {
        // 1. Model-checker evaluates `ushr`, `ult`, `ule`, `ugt`, `uge` faithfully in `tx`/`inv`.
        let good = r#"
state UnsignedCheck
reg x -4..3 -1
reg ok 0..1 1

inv ok_holds expr (reg_get ok == 1)

tx CHECK ()
v = reg_get x
# In unsigned 64-bit arithmetic, negative i64 values are strictly greater than positive values!
# Specifically, (-1 as u64) == u64::MAX > 1, and (-1 >>u 63) == 1.
is_neg = lt v 0
guard is_neg
u_gt = ugt v 1
u_ge = uge v 0
u_lt = ult 0 v
u_le = ule 1 v
s = ushr v 63
s_ok = eq s 1
a1 = and u_gt u_ge
a2 = and u_lt u_le
a3 = and a1 a2
all_ok = and a3 s_ok
reg_set ok all_ok

io subword_ok ()
p = buf_alloc 16
ptr_write_u16 p 0 0xFFFF
ptr_write_u32 p 4 0xFFFFFFFF
a = ptr_read_u16 p 0
b = ptr_read_u32 p 4
add a b
"#;
        let m = parse_module(good).unwrap();
        let checked = check_module(m).unwrap();
        let proof = model_check(&checked, ModelCheckConfig::default()).unwrap();
        assert!(proof.exhaustive);

        // 2. Forged raw pointers must still be rejected for `ptr_read_u16`/`ptr_read_u32`/`ptr_write_u16`/`ptr_write_u32`!
        for bad_stmt in [
            "ptr_read_u16 42 0",
            "ptr_read_u32 42 0",
            "ptr_write_u16 42 0 1",
            "ptr_write_u32 42 0 1",
        ] {
            let forged = format!("io bad ()\n{bad_stmt}\n0\n");
            let mf = parse_module(&forged).unwrap();
            assert!(
                check_module(mf).is_err(),
                "expected forged pointer rejection for `{bad_stmt}`"
            );
        }
    }
}
