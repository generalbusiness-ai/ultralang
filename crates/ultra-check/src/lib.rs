//! Type, shape, interval, and bounded explicit-state model checking for ultralang.

pub mod modelcheck;
pub mod typecheck;

pub use modelcheck::{
    CompiledTx, ModelCheckConfig, ModelCheckFailure, ModelCheckProof, StateSnapshot, StepOutcome,
    TraceStep, check_all_invs, compile_txs, exec_compiled_tx, exec_tx_on_snapshot, model_check,
};
pub use typecheck::{CheckError, CheckedFn, CheckedModule, CheckedTx, check_module};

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
}
