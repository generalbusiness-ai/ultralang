//! Regression suite for all 5 critical soundness & semantic-parity findings from the
//! Firecracker feasibility audit:
//!   1. `param-domain.ultra`: downscaled tx parameters reported as `exhaustive:true`
//!   2. `cap-domain.ultra`: downscaled container capacity reported as `exhaustive:true`
//!   3. `array-fn-model.ultra`: `eval_scalar_fn` silently mapping pure array/unsupported ops to `0`
//!   4. `table-parity.ultra`: Live/JIT vs AOT `table cap N` cardinality vs dense-index divergence
//!   5. `forged-handle.ultra`: forged raw integer literal / scalar assigned to typed handle

use std::process::Command;
use ultra_check::{
    ModelCheckConfig, StateSnapshot, check_module, compile_txs, exec_compiled_tx, model_check,
};
use ultra_ir::{load_module_bytes, parse_module};
use ultra_jit::aot::build_aot_executable;

// ============================================================================
// Finding #1 — Downscaled tx parameters reported as `exhaustive:true`
// ============================================================================

#[test]
fn audit_finding_1_param_domain_catches_violation_and_never_lies_when_truncated() {
    // Exact audit reproducer (`param-domain.ultra`):
    // Previously explored only x in {0, 1} and falsely claimed `states:2, exhaustive:true`,
    // missing runtime `SET 2` which violates `r != 2`.
    let repro = r#"
state ParamDomain
reg r 0..2 0

inv not_two expr r != 2

tx SET (x:0..2)
  r = x
end
"#;
    let checked = check_module(parse_module(repro).expect("parse")).expect("check");
    let fail = model_check(&checked, ModelCheckConfig::default())
        .expect_err("model checker MUST catch `not_two` violation at x=2");
    assert_eq!(fail.invariant, "not_two");
    assert_eq!(fail.trace.len(), 1);
    assert_eq!(fail.trace[0].tx, "SET");
    assert_eq!(fail.trace[0].args, vec![2]);

    // Wide parameter domain that exceeds `max_param_domain`:
    // Even if no violation is found inside the downscaled prefix, `exhaustive` MUST be `false`!
    let wide = r#"
state WideParam
reg r 0..100 0

inv not_99 expr r != 99

tx SET (x:0..100)
  r = x
end
"#;
    let checked_wide = check_module(parse_module(wide).expect("parse wide")).expect("check wide");
    let proof_wide = model_check(&checked_wide, ModelCheckConfig::default())
        .expect("bounded search over 0..5 does not hit 99");
    assert!(
        !proof_wide.exhaustive,
        "truncated tx parameter domain (0..100 > max_param_domain) MUST report exhaustive:false"
    );

    // High-arity tx whose Cartesian product exceeds `MAX_ARG_COMBOS_PER_TX` (256):
    // 4 params each 0..4 => 5^4 = 625 > 256 combinations => MUST report `exhaustive:false`!
    let high_arity = r#"
state HighArity
reg r 0..100 0

inv sum_ok expr r != 16

tx SET4 (a:0..4, b:0..4, c:0..4, d:0..4)
  r = a + b + c + d
end
"#;
    let checked_ha =
        check_module(parse_module(high_arity).expect("parse high_arity")).expect("check");
    let proof_ha = model_check(&checked_ha, ModelCheckConfig::default())
        .expect("first 256 combos have a in {0,1,2} so max sum < 16");
    assert!(
        !proof_ha.exhaustive,
        "truncated Cartesian arg-combo product (625 > 256) MUST report exhaustive:false"
    );

    // Legitimate small finite domain with safe invariant MUST still prove `exhaustive:true`!
    let safe_small = r#"
state SafeSmall
reg r 0..2 0

inv under_three expr r <= 2

tx SET (x:0..2)
  r = x
end
"#;
    let checked_safe =
        check_module(parse_module(safe_small).expect("parse safe")).expect("check safe");
    let proof_safe = model_check(&checked_safe, ModelCheckConfig::default()).expect("mc safe");
    assert!(proof_safe.exhaustive);
    assert_eq!(proof_safe.states_explored, 3);
}

// ============================================================================
// Finding #2 — Downscaled container capacity reported as `exhaustive:true`
// ============================================================================

#[test]
fn audit_finding_2_cap_domain_catches_violation_and_tracks_bounded_abstraction() {
    // Exact audit reproducer (`cap-domain.ultra`):
    // Previously substituted `cap 2` and falsely claimed `states:3, exhaustive:true`,
    // missing 3 runtime pushes reaching `len == 3`.
    let repro = r#"
state CapDomain
queue q cap 3

inv at_most_two count_bound queue q <= 2

tx PUSH ()
  q_push q 1
end
"#;
    let checked = check_module(parse_module(repro).expect("parse")).expect("check");
    let fail = model_check(&checked, ModelCheckConfig::default())
        .expect_err("model checker MUST catch `at_most_two` at len=3");
    assert_eq!(fail.invariant, "at_most_two");
    assert_eq!(fail.trace.len(), 3);
    assert!(fail.trace.iter().all(|s| s.tx == "PUSH"));

    // Relevant (post-COI) container whose declared cap exceeds `max_cap` (8):
    // Shrinking exploration cap below declared cap MUST strictly set `exhaustive: false`!
    let shrunk = r#"
state ShrunkQueue
queue q cap 20

inv under_15 count_bound queue q <= 15

tx PUSH ()
  q_push q 1
end
"#;
    let checked_shrunk = check_module(parse_module(shrunk).expect("parse")).expect("check");
    let proof_shrunk = model_check(&checked_shrunk, ModelCheckConfig::default())
        .expect("shrunk cap 8 never reaches 16");
    assert!(
        !proof_shrunk.exhaustive,
        "shrunk relevant container cap (20 -> 8) MUST report exhaustive:false"
    );

    // Irrelevant large container eliminated by COI MUST NOT taint `exhaustive: true`!
    let coi_irrel = r#"
state CoiIrrel
reg r 0..2 0
queue cosmetic cap 1000

inv r_valid expr r <= 2

tx INC ()
  r = min (r + 1) 2
end

tx LOG ()
  q_push cosmetic 1
end
"#;
    let checked_coi = check_module(parse_module(coi_irrel).expect("parse")).expect("check");
    let proof_coi = model_check(&checked_coi, ModelCheckConfig::default()).expect("mc coi");
    assert!(
        proof_coi.exhaustive,
        "COI-eliminated container must not affect exhaustive proof of unrelated invariant"
    );
    assert_eq!(proof_coi.states_explored, 3);
}

// ============================================================================
// Finding #3 — `eval_scalar_fn` silently maps pure array/unsupported ops to `0`
// ============================================================================

#[test]
fn audit_finding_3_array_fn_evaluated_faithfully_and_incomplete_fn_never_claims_exhaustive() {
    // Exact audit reproducer (`array-fn-model.ultra`):
    // Previously `three()` evaluated `fill 3 1; sum a` to `0`, falsely reporting `exhaustive:true`.
    let repro = r#"
state ArrayFnModel
reg r 0..10 0

fn three () -> i64
  a = fill 3 1
  sum a
end

inv not_three expr r != 3

tx SET ()
  x = call three
  r = x
end
"#;
    let checked = check_module(parse_module(repro).expect("parse")).expect("check");
    let fail = model_check(&checked, ModelCheckConfig::default())
        .expect_err("model checker MUST evaluate `sum (fill 3 1) == 3` and catch `not_three`");
    assert_eq!(fail.invariant, "not_three");
    assert_eq!(fail.trace.len(), 1);
    assert_eq!(fail.trace[0].tx, "SET");

    // Richer pure array pipeline (`iota`, `map`, `fold`, `keep`, `len`, `at`, `dot`) evaluated
    // faithfully inside a `tx` helper `fn`:
    // iota 4 = [0,1,2,3]; map dbl = [0,2,4,6]; sum = 12; len = 4; at idx 2 = 4 => 12 - 4 - 4 = 4.
    let rich_arr = r#"
state RichArr
reg r 0..20 0

fn dbl (x:i64) -> i64
  mul x 2
end

fn add2 (a:i64, b:i64) -> i64
  add a b
end

fn compute () -> i64
  v = iota 4
  d = map dbl v
  s = fold add2 0 d
  n = len d
  e = at d 2 0
  t = sub s n
  sub t e
end

inv not_four expr r != 4

tx RUN ()
  x = call compute
  r = x
end
"#;
    let checked_rich = check_module(parse_module(rich_arr).expect("parse")).expect("check");
    let fail_rich = model_check(&checked_rich, ModelCheckConfig::default())
        .expect_err("must evaluate iota+map+fold+len+at == 4 and catch `not_four`");
    assert_eq!(fail_rich.invariant, "not_four");

    // Oversized array allocation (> MAX_MC_ARR_ELEMS = 65_536) cannot be faithfully evaluated:
    // MUST return `exhaustive: false` (never silently substitute `0` and claim `exhaustive: true`!).
    let oversized = r#"
state OversizedFn
reg r 0..10 0

fn huge () -> i64
  a = fill 100000 1
  s = sum a
  min s 10
end

inv not_ten expr r != 10

tx RUN ()
  x = call huge
  r = x
end
"#;
    let checked_big = check_module(parse_module(oversized).expect("parse")).expect("check");
    let proof_big = model_check(&checked_big, ModelCheckConfig::default())
        .expect("oversized array returns None instead of crashing");
    assert!(
        !proof_big.exhaustive,
        "incomplete pure fn evaluation MUST report exhaustive:false, never silently stub 0"
    );

    // Recursion-depth overflow (> 64) in pure `fn` MUST also report `exhaustive: false`!
    let deep_rec = r#"
state DeepRec
reg r 0..10 0

fn spin (n:i64) -> i64
  call spin n
end

inv ok expr r != 5

tx RUN ()
  x = call spin 1
  r = min (max x 0) 10
end
"#;
    let checked_rec = check_module(parse_module(deep_rec).expect("parse")).expect("check");
    let proof_rec = model_check(&checked_rec, ModelCheckConfig::default())
        .expect("recursion-limited fn returns None cleanly");
    assert!(
        !proof_rec.exhaustive,
        "recursion-limit hit in pure fn MUST report exhaustive:false"
    );
}

// ============================================================================
// Finding #4 — Live/JIT vs AOT `table cap N` semantics parity
// ============================================================================

#[test]
fn audit_finding_4_table_cap_parity_between_mc_live_and_aot() {
    // Exact audit reproducer (`table-parity.ultra`) + comprehensive cap/key/update/del/iter parity:
    //   - `tbl t cap 2 (value)`
    //   - key `3` (>= cap!) MUST succeed (`put=1`, `has=1`, `get=7`, `count=1`)
    //   - negative key `-5` MUST succeed (`put=1`, `has=1`, `get=11`, `count=2`)
    //   - updating existing key `3` when full (`count==cap==2`) MUST succeed (`put=1`, `get=99`, `count=2`)
    //   - inserting a 3rd distinct key `42` when full (`count==cap==2`) MUST fail (`put=0`, `has=0`, `count=2`)
    //   - deleting key `3` (`del=1`, `count=1`) then inserting `42` MUST succeed (`put=1`, `count=2`)
    //   - `for_tbl t id` MUST iterate remaining keys in sorted ascending order: `[-5, 42]`!
    let src = r#"
state TableParity
tbl t cap 2 (value)

tx PUT (k:i64, v:i64)
  tbl_put t k v
end

tx HAS (k:i64)
  tbl_has t k
end

tx GET (k:i64)
  tbl_get t k value
end

tx DEL (k:i64)
  tbl_del t k
end

tx CNT ()
  tbl_count t
end

io main ()
  p1 = step PUT 3 7
  h1 = step HAS 3
  g1 = step GET 3
  io_h1 = tbl_has t 3
  io_g1 = tbl_get t 3 value

  p2 = step PUT -5 11
  c2 = step CNT

  # Update existing key 3 when table is already at cap 2: must succeed!
  p3 = step PUT 3 99
  g3 = step GET 3
  c3 = step CNT

  # 3rd distinct key 42 when table is at cap 2: must fail (0)!
  p4 = step PUT 42 55
  h4 = step HAS 42
  c4 = step CNT

  # Delete key 3, then insert 42: must succeed (1) and leave sorted keys [-5, 42]!
  d5 = step DEL 3
  p5 = step PUT 42 55
  c5 = tbl_count t

  # Verify `for_tbl` iterates in sorted ascending order (-5 then 42): weighted checksum = (-5)*1 + 42*2 = 79
  iter_chk = 0
  step_i = 1
  for_tbl t id
    iter_chk = iter_chk + id * step_i
    step_i = step_i + 1
  end

  out = bytes_new 128
  bytes_push_i64 out p1; bytes_push_u8 out ','
  bytes_push_i64 out h1; bytes_push_u8 out ','
  bytes_push_i64 out g1; bytes_push_u8 out ','
  bytes_push_i64 out io_h1; bytes_push_u8 out ','
  bytes_push_i64 out io_g1; bytes_push_u8 out ','
  bytes_push_i64 out p2; bytes_push_u8 out ','
  bytes_push_i64 out c2; bytes_push_u8 out ','
  bytes_push_i64 out p3; bytes_push_u8 out ','
  bytes_push_i64 out g3; bytes_push_u8 out ','
  bytes_push_i64 out c3; bytes_push_u8 out ','
  bytes_push_i64 out p4; bytes_push_u8 out ','
  bytes_push_i64 out h4; bytes_push_u8 out ','
  bytes_push_i64 out c4; bytes_push_u8 out ','
  bytes_push_i64 out d5; bytes_push_u8 out ','
  bytes_push_i64 out p5; bytes_push_u8 out ','
  bytes_push_i64 out c5; bytes_push_u8 out ','
  bytes_push_i64 out iter_chk; bytes_push_u8 out '\n'
  io_write 1 out
  return 0
end
"#;

    let checked = check_module(parse_module(src).expect("parse")).expect("check");
    let schema = checked.module.state.as_ref().expect("state");

    // 1. Normative MC / Live `StateSnapshot` reference execution
    let compiled_txs = compile_txs(schema, &checked.module.txs);
    let mut st = StateSnapshot::initial(schema);
    let mut slots = Vec::new();
    let mut run_tx = |st: &mut StateSnapshot, name: &str, args: &[i64]| -> i64 {
        let tx = compiled_txs.iter().find(|t| t.name == name).unwrap();
        exec_compiled_tx(tx, args, st, None, &mut slots, |_, _| 0)
            .expect("tx exec")
            .return_val
    };
    let p1 = run_tx(&mut st, "PUT", &[3, 7]);
    let h1 = run_tx(&mut st, "HAS", &[3]);
    let g1 = run_tx(&mut st, "GET", &[3]);
    let io_h1 = i64::from(st.tables[0].contains_key(&3));
    let io_g1 = st.tables[0].get(&3).map_or(0, |r| r[0]);
    let p2 = run_tx(&mut st, "PUT", &[-5, 11]);
    let c2 = run_tx(&mut st, "CNT", &[]);
    let p3 = run_tx(&mut st, "PUT", &[3, 99]);
    let g3 = run_tx(&mut st, "GET", &[3]);
    let c3 = run_tx(&mut st, "CNT", &[]);
    let p4 = run_tx(&mut st, "PUT", &[42, 55]);
    let h4 = run_tx(&mut st, "HAS", &[42]);
    let c4 = run_tx(&mut st, "CNT", &[]);
    let d5 = run_tx(&mut st, "DEL", &[3]);
    let p5 = run_tx(&mut st, "PUT", &[42, 55]);
    let c5 = st.tables[0].len() as i64;
    let iter_chk: i64 = st.tables[0]
        .keys()
        .enumerate()
        .map(|(i, &k)| k * ((i + 1) as i64))
        .sum();
    let expected = format!(
        "{p1},{h1},{g1},{io_h1},{io_g1},{p2},{c2},{p3},{g3},{c3},{p4},{h4},{c4},{d5},{p5},{c5},{iter_chk}\n"
    );
    assert_eq!(expected, "1,1,7,1,7,1,2,1,99,2,0,0,2,1,1,2,79\n");

    // 2. AOT compiled executable MUST produce bit-identical output!
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let exe_path = std::env::temp_dir().join(format!(
        "ultra_soundness_table_parity_{}_{}",
        std::process::id(),
        stamp
    ));
    build_aot_executable(&checked, &[], &exe_path).expect("build AOT table-parity executable");
    let out = Command::new(&exe_path).output().expect("run AOT binary");
    let _ = std::fs::remove_file(&exe_path);
    assert!(
        out.status.success(),
        "AOT binary failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let aot_stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        aot_stdout, expected,
        "AOT table semantics diverged from normative Live/MC BTreeMap semantics!"
    );
}

// ============================================================================
// Finding #5 — Forged handle `b:bytes = 1; x = b[0]` passes `ultra check`
// ============================================================================

#[test]
fn audit_finding_5_rejects_forged_handles_and_accepts_valid_handle_patterns() {
    // 1. Exact audit reproducer (`forged-handle.ultra`) MUST be rejected BOTH via
    //    `parse_module -> check_module` AND via `load_module_bytes -> check_module`
    //    (the exact path used by `ultra check`, where `finalize()` runs before `check_module`).
    let forged_cases: &[(&str, &str)] = &[
        (
            "forged bytes literal with index",
            "io main ()\n  b:bytes = 1\n  x = b[0]\n  return x\nend\n",
        ),
        (
            "forged bytes arithmetic with index",
            "io main ()\n  b:bytes = 1 + 2\n  x = b[0]\n  return x\nend\n",
        ),
        (
            "forged vec literal with index",
            "io main ()\n  v:vec = 7\n  x = v[0]\n  return x\nend\n",
        ),
        (
            "forged map literal via map_len",
            "io main ()\n  m = 9\n  x = map_len m\n  return x\nend\n",
        ),
        (
            "forged map type annotation",
            "io main ()\n  m:map = 9\n  return 0\nend\n",
        ),
        (
            "forged struct literal with field read",
            "struct Pair\n  a: i64\n  b: i64\nend\nio main ()\n  p:Pair = 7\n  x = p.a\n  return x\nend\n",
        ),
        (
            "pointer arithmetic passed as bytes handle",
            "io main ()\n  b = bytes_new 8\n  b2 = b + 1\n  x = bytes_len b2\n  return x\nend\n",
        ),
    ];

    for &(label, src) in forged_cases {
        // Path A: parse_module -> check_module (pre-finalize + post-finalize)
        let res_a = parse_module(src).map_err(|e| e.to_string()).and_then(|m| {
            check_module(m).map_err(|e| e.to_string())
        });
        assert!(
            res_a.is_err(),
            "parse_module -> check_module MUST reject forged handle case `{label}`"
        );

        // Path B: load_module_bytes -> check_module (exact CLI `ultra check` pipeline)
        let res_b = load_module_bytes(src.as_bytes())
            .map_err(|e| e.to_string())
            .and_then(|(m, _)| check_module(m).map_err(|e| e.to_string()));
        assert!(
            res_b.is_err(),
            "load_module_bytes -> check_module MUST reject forged handle case `{label}`"
        );
    }

    // Pre-finalize `__struct_cast` also rejects unused forged bindings directly:
    for unused_src in [
        "io main ()\n  b:bytes = 1\n  return 0\nend\n",
        "io main ()\n  b:bytes = 1 + 2\n  return 0\nend\n",
        "io main ()\n  v:vec = 99\n  return 0\nend\n",
    ] {
        let err = check_module(parse_module(unused_src).expect("parse"))
            .expect_err("must reject unused forged typed handle binding");
        assert!(
            err.to_string().contains("forged handle"),
            "expected clear forged handle diagnostic, got: {err}"
        );
    }

    // 2. Valid handle patterns MUST continue to pass cleanly!
    let valid = r#"
struct Holder
  buf: i64
  vec_h: i64
end

io use_holder (h:Holder) -> i64
  b:bytes = h.buf
  v:vec = h.vec_h
  return (bytes_len b) + (vec_len v)
end

io main ()
  b = bytes_new 16
  bytes_push_u8 b 65
  bytes_push_u8 b 66
  c0 = b[0]

  # Pointer arithmetic on raw bytes_ptr is valid for ptr_read_u8!
  p = bytes_ptr b
  q = p + 1
  c1 = ptr_read_u8 q 0

  # Null handle sentinel `0` conditionally initialized
  opt = 0
  if c0 == 65
    opt = bytes_new 8
  end
  n = if opt != 0 then bytes_len opt else 0 end

  h:Holder = alloc Holder
  h.buf = b
  h.vec_h = vec_new 4
  tot = use_holder h
  return c0 + c1 + n + tot
end
"#;
    check_module(parse_module(valid).expect("parse valid")).expect("valid handles must pass");
    let (m_loaded, _) = load_module_bytes(valid.as_bytes()).expect("load valid");
    check_module(m_loaded).expect("loaded valid handles must pass");
}
