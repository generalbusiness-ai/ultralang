//! End-to-end verification for Token-Efficient Typed Actor Protocols (RFD0007):
//!   1. `protocol` declarations + deterministic sequential tags + 64-bit schema hashes.
//!   2. Zero-cost nominal `ActorRef<P>` / `Ref<P>` + `actor_ref` + `actor_id` erasure to `i64`.
//!   3. Compile-time checked `psend`, `pcall`, `Proto.Variant` tag constants, and exhaustive `pmatch`.
//!   4. End-to-end execution over `lib/actor` (`ext:0`, `exhaustive:true` COI proof) in both
//!      Cranelift JIT and Cranelift `--aot` native executable.
//!   5. Cross-module `use` and `use ... as alias` protocol imports + `_private` visibility.
//!   6. Compile-time rejection of every protocol type / arity / call / exhaustiveness violation.
//!   7. Live hot-swap compatibility (`check_protocol_compat` + `Module::apply_patch`).

use std::path::PathBuf;
use std::process::Command;

use ultra_check::{
    ModelCheckConfig, check_module, check_protocol_compatible, check_protocols_compatible,
    model_check,
};
use ultra_ir::{
    load_module_bytes, load_module_path, pack_module, parse_module, unpack_module,
};
use ultra_jit::UltraJit;
use ultra_jit::aot::build_aot_executable;

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_typed_proto_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

/// Verifies that an invalid program is rejected by BOTH `parse_module -> check_module`
/// AND `load_module_bytes -> check_module` (the exact CLI `ultra check` pipeline),
/// returning the error string so callers can assert exact diagnostic substrings.
fn assert_rejected(label: &str, src: &str, expected_substr: &str) {
    let err_a = parse_module(src)
        .map_err(|e| e.to_string())
        .and_then(|m| check_module(m).map_err(|e| e.to_string()))
        .expect_err(&format!(
            "parse_module -> check_module MUST reject case `{label}`"
        ));
    assert!(
        err_a.contains(expected_substr),
        "case `{label}` (parse->check) error `{err_a}` did not contain `{expected_substr}`"
    );

    let err_b = load_module_bytes(src.as_bytes())
        .map_err(|e| e.to_string())
        .and_then(|(m, _)| check_module(m).map_err(|e| e.to_string()))
        .expect_err(&format!(
            "load_module_bytes -> check_module MUST reject case `{label}`"
        ));
    assert!(
        err_b.contains(expected_substr),
        "case `{label}` (load->check) error `{err_b}` did not contain `{expected_substr}`"
    );
}

// =============================================================================
// 1. Full End-to-End Typed Actor Program (`lib/actor` + COI + JIT + AOT)
// =============================================================================

#[test]
fn typed_bank_actor_e2e_check_jit_and_aot() {
    let src = r#"use actor

protocol BankMsg
  Deposit acct:i64 amt:i64
  Withdraw acct:i64 amt:i64 -> i64
  Close
end

io spawn_bank (sys:ActorSystem) -> Ref<BankMsg>
  pid = asys_spawn sys 1 4 16
  return actor_ref BankMsg pid
end

io send_deposit (sys:ActorSystem, bank:Ref<BankMsg>, acct:i64, amt:i64) -> i64
  return psend sys bank BankMsg.Deposit acct amt
end

io call_withdraw (sys:ActorSystem, from_aid:i64, bank:ActorRef<BankMsg>, acct:i64, amt:i64) -> i64
  return pcall sys from_aid bank BankMsg.Withdraw acct amt
end

io bank_drain (sys:ActorSystem, bank:Ref<BankMsg>, balances:vec, env:vec) -> i64
  closed = 0
  while 1
    rc = asys_try_recv sys (actor_id bank) env
    if rc != (MB_OK)
      break
    end
    tag = vec_get env 0
    acct = vec_get env 1
    amt = vec_get env 2
    reply_aid = vec_get env 3
    reply_id = vec_get env 4
    pmatch tag BankMsg
      Deposit =>
        cur = vec_get balances acct
        vec_set balances acct (cur + amt)
      Withdraw =>
        cur = vec_get balances acct
        if cur >= amt
          nxt = cur - amt
          vec_set balances acct nxt
          _r = asys_reply sys reply_aid reply_id BankMsg.Withdraw nxt 0
        else
          _r = asys_reply sys reply_aid reply_id BankMsg.Withdraw -1 0
        end
      Close =>
        closed = 1
        _s = asys_stop sys (actor_id bank)
    end
  end
  return closed
end

io main ()
  # Verify compile-time tag constants evaluate to deterministic sequential tags 0, 1, 2
  t0 = BankMsg.Deposit
  t1 = BankMsg.Withdraw
  t2 = BankMsg.Close
  if t0 != 0 || t1 != 1 || t2 != 2
    return 10
  end

  sched = fsched_new 16
  sys = asys_new sched 16
  bank = spawn_bank sys
  bank_checked:Ref<BankMsg> = bank
  bank_full:ActorRef<BankMsg> = bank_checked
  client_pid = asys_spawn sys 2 2 16

  balances = vec_new 8
  vec_push balances 0
  vec_push balances 0
  env = vec_new 8
  reply_env = vec_new 8

  # Typed fire-and-forget sends via helper + direct psend
  rc1 = send_deposit sys bank_full 1 100
  rc2 = psend sys bank_checked BankMsg.Deposit 1 50
  if rc1 != (MB_OK) || rc2 != (MB_OK)
    return 11
  end

  # Typed request-reply pcall (Withdraw -> i64)
  cid1 = call_withdraw sys client_pid bank 1 40
  cid2 = pcall sys client_pid bank BankMsg.Withdraw 1 200
  if cid1 <= 0 || cid2 <= 0
    return 12
  end

  # Drain deposits + withdrawals
  c0 = bank_drain sys bank balances env
  if c0 != 0
    return 13
  end

  # Verify correlated replies: 150 - 40 = 110, then 110 < 200 -> -1
  rr1 = asys_recv_reply sys client_pid cid1 reply_env
  if rr1 != (MB_OK) || (vec_get reply_env 0) != BankMsg.Withdraw || (vec_get reply_env 1) != 110
    return 14
  end
  rr2 = asys_recv_reply sys client_pid cid2 reply_env
  if rr2 != (MB_OK) || (vec_get reply_env 0) != BankMsg.Withdraw || (vec_get reply_env 1) != -1
    return 15
  end

  # Typed 0-arg fire-and-forget Close
  rc3 = psend sys bank BankMsg.Close
  if rc3 != (MB_OK)
    return 16
  end
  c1 = bank_drain sys bank balances env
  if c1 != 1 || (asys_is_alive sys (actor_id bank)) != 0
    return 17
  end

  # Final balance check + stdout marker
  final_bal = vec_get balances 1
  if final_bal != 110
    return 18
  end
  out = bytes_new 32
  bytes_push out "bal=" 4
  bytes_push_i64 out final_bal
  bytes_push out "\n" 1
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#;

    // 1. Parse + check protocol metadata
    let parsed = parse_module(src).expect("parse typed bank actor");
    assert!(parsed.externs.is_empty(), "typed actor program must be ext:0");
    assert_eq!(parsed.protocols.len(), 1);
    let p = &parsed.protocols[0];
    assert_eq!(p.name, "BankMsg");
    assert_eq!(p.variants.len(), 3);
    assert_eq!(p.variants[0].tag, 0);
    assert_eq!(p.variants[1].tag, 1);
    assert_eq!(p.variants[2].tag, 2);
    assert!(p.variants[0].ret_ty.is_none());
    assert!(p.variants[1].ret_ty.is_some());
    assert!(p.variants[2].ret_ty.is_none());
    assert_ne!(p.schema_hash, 0);

    // 2. Typecheck + COI model check (`exhaustive:true` via lib/actor's ActorLifecycle)
    let checked = check_module(parsed).expect("check typed bank actor");
    let proof = model_check(&checked, ModelCheckConfig::default())
        .expect("model check typed bank actor");
    assert!(
        proof.exhaustive,
        "typed bank actor over lib/actor must prove exhaustive:true"
    );
    assert!(
        proof.states_explored >= 100,
        "expected ActorLifecycle COI states, got {}",
        proof.states_explored
    );

    // 3. Verify `load_module_bytes` (CLI `ultra check` path, double-finalize idempotency)
    let (loaded, _) = load_module_bytes(src.as_bytes()).expect("load_module_bytes");
    let checked_cli = check_module(loaded).expect("check_module after load_module_bytes");
    assert_eq!(
        checked.module.content_hash(),
        checked_cli.module.content_hash()
    );

    // 4. Cranelift JIT native compilation
    let mut jit = UltraJit::new().expect("init UltraJit");
    let stats = jit
        .compile_module(&checked)
        .expect("Cranelift JIT compile typed bank actor");
    assert!(
        stats.newly_compiled_native > 0,
        "expected Cranelift JIT native compilation"
    );

    // 5. Cranelift `--aot` standalone native executable execution
    let work_dir = unique_tmp("bank_aot");
    std::fs::create_dir_all(&work_dir).expect("create temp dir");
    let exe = work_dir.join("bank_actor_aot");
    build_aot_executable(&checked, &[], &exe).expect("build AOT typed bank actor");
    let out = Command::new(&exe).output().expect("run AOT typed bank actor");
    let _ = std::fs::remove_dir_all(&work_dir);
    assert!(
        out.status.success(),
        "AOT bank actor failed (code={:?}):\nstdout: {}\nstderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "bal=110\n");
}

// =============================================================================
// 2. Cross-Module `use` + `use ... as alias` + Wildcard `pmatch` + `_private`
// =============================================================================

#[test]
fn cross_module_protocol_import_and_alias_e2e() {
    let dir = unique_tmp("cross_mod");
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let proto_src = r#"protocol CounterMsg
  Inc delta:i64
  Get -> i64
  Reset
end

protocol _PrivateMsg
  Secret x:i64
end

io _use_priv (x:i64) -> i64
  return _PrivateMsg.Secret + x
end
"#;
    std::fs::write(dir.join("proto.ultra"), proto_src).expect("write proto.ultra");

    // Importer using BOTH aliased `use ./proto as p` AND `use actor`
    let app_src = r#"use actor
use ./proto as p

io send_inc (sys:ActorSystem, ctr:Ref<p.CounterMsg>, d:i64) -> i64
  return psend sys ctr p.CounterMsg.Inc d
end

io main ()
  sched = fsched_new 8
  sys = asys_new sched 8
  pid = asys_spawn sys 1 2 8
  ctr:ActorRef<p.CounterMsg> = actor_ref p.CounterMsg pid
  caller = asys_spawn sys 2 2 8
  env = vec_new 8

  _s1 = send_inc sys ctr 7
  _s2 = psend sys ctr p.CounterMsg.Inc 5
  cid = pcall sys caller ctr p.CounterMsg.Get
  _s3 = psend sys ctr p.CounterMsg.Reset
  if cid <= 0
    return 1
  end

  total = 0
  saw_get = 0
  while (asys_try_recv sys (actor_id ctr) env) == (MB_OK)
    tag = vec_get env 0
    arg0 = vec_get env 1
    # Exhaustive pmatch via alias `p.CounterMsg`
    pmatch tag p.CounterMsg
      Inc => total = total + arg0
      Get => saw_get = total
      Reset => total = 0
    end
  end

  # Also test explicit wildcard `_ =>` on partial pmatch
  flag = 0
  pmatch p.CounterMsg.Reset p.CounterMsg
    Inc => flag = 1
    _ => flag = 99
  end

  if saw_get != 12 || total != 0 || flag != 99
    return 2
  end
  out = bytes_new 16
  bytes_push_i64 out saw_get
  bytes_push out "\n" 1
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
end
"#;
    let app_path = dir.join("app.ultra");
    std::fs::write(&app_path, app_src).expect("write app.ultra");

    let (module, _) = load_module_path(&app_path).expect("load cross-module protocol app");
    let checked = check_module(module).expect("check cross-module protocol app");
    let exe = dir.join("cross_mod_aot");
    build_aot_executable(&checked, &[], &exe).expect("build cross-module AOT");
    let out = Command::new(&exe).output().expect("run cross-module AOT");
    assert!(
        out.status.success(),
        "cross-module AOT failed: {:?}",
        out.status.code()
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "12\n");

    // Verify private protocol `_PrivateMsg` cannot be accessed via alias `p._PrivateMsg`
    let bad_priv_src = r#"use ./proto as p
io main ()
  x = p._PrivateMsg.Secret
  return x
end
"#;
    let bad_path = dir.join("bad_priv.ultra");
    std::fs::write(&bad_path, bad_priv_src).expect("write bad_priv.ultra");
    let err = load_module_path(&bad_path)
        .expect_err("private protocol must not be exported through module alias");
    assert!(
        err.to_string().contains("does not export `_PrivateMsg`"),
        "unexpected error: {err}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// =============================================================================
// 3. Compile-Time Rejection Matrix (a..h)
// =============================================================================

#[test]
fn rejects_all_protocol_type_and_exhaustiveness_violations() {
    let base_header = r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Withdraw acct:i64 amt:i64 -> i64
  Close
end

protocol AuthMsg
  Login uid:i64 -> i64
  Logout uid:i64
end

io asys_send (sys:i64, target:i64, tag:i64, a0:i64, a1:i64) -> i64
  return 0
end

io asys_call (sys:i64, from:i64, target:i64, tag:i64, a0:i64, a1:i64) -> i64
  return 1
end
"#;

    // (a) Wrong protocol sent to `Ref<BankMsg>` / `ActorRef<AuthMsg>`
    assert_rejected(
        "wrong protocol in psend",
        &format!(
            "{base_header}
io main ()
  auth = actor_ref AuthMsg 7
  psend 0 auth BankMsg.Deposit 1 50
  return 0
end
"
        ),
        "expected `ActorRef<BankMsg>`, got `ActorRef<AuthMsg>`",
    );

    assert_rejected(
        "wrong protocol in pcall",
        &format!(
            "{base_header}
io main ()
  auth = actor_ref AuthMsg 7
  _c = pcall 0 1 auth BankMsg.Withdraw 1 50
  return 0
end
"
        ),
        "expected `ActorRef<BankMsg>`, got `ActorRef<AuthMsg>`",
    );

    assert_rejected(
        "wrong protocol passed to Ref<BankMsg> helper parameter",
        &format!(
            "{base_header}
io helper (b:Ref<BankMsg>) -> i64
  return actor_id b
end
io main ()
  auth = actor_ref AuthMsg 7
  return helper auth
end
"
        ),
        "expected `ActorRef<BankMsg>`, got `ActorRef<AuthMsg>`",
    );

    // (b) Raw `i64` passed to `psend`, `pcall`, typed local, helper param, and `actor_id`
    assert_rejected(
        "raw i64 var in psend",
        &format!(
            "{base_header}
io main ()
  pid = 42
  psend 0 pid BankMsg.Deposit 1 50
  return 0
end
"
        ),
        "requires `ActorRef<BankMsg>`, got raw `i64`",
    );

    assert_rejected(
        "raw i64 literal in psend",
        &format!(
            "{base_header}
io main ()
  psend 0 42 BankMsg.Close
  return 0
end
"
        ),
        "requires `ActorRef<BankMsg>`, got raw `i64`",
    );

    assert_rejected(
        "raw i64 assigned to typed local Ref<BankMsg>",
        &format!(
            "{base_header}
io main ()
  b:Ref<BankMsg> = 42
  return 0
end
"
        ),
        "requires `ActorRef<BankMsg>`, got raw `i64`",
    );

    assert_rejected(
        "raw i64 passed to actor_id",
        &format!(
            "{base_header}
io main ()
  pid = 5
  return actor_id pid
end
"
        ),
        "`actor_id` expects an `ActorRef<Proto>`, got raw `i64`",
    );

    assert_rejected(
        "overwriting ActorRef<BankMsg> with raw i64 invalidates ref type",
        &format!(
            "{base_header}
io main ()
  bank = actor_ref BankMsg 1
  bank = 99
  psend 0 bank BankMsg.Close
  return 0
end
"
        ),
        "requires `ActorRef<BankMsg>`, got raw `i64`",
    );

    // (c) Wrong field count on `psend` and `pcall`
    assert_rejected(
        "psend too few args",
        &format!(
            "{base_header}
io main ()
  bank = actor_ref BankMsg 1
  psend 0 bank BankMsg.Deposit 1
  return 0
end
"
        ),
        "expects 2 field argument(s), got 1",
    );

    assert_rejected(
        "psend too many args on 0-field variant",
        &format!(
            "{base_header}
io main ()
  bank = actor_ref BankMsg 1
  psend 0 bank BankMsg.Close 99
  return 0
end
"
        ),
        "expects 0 field argument(s), got 1",
    );

    assert_rejected(
        "pcall wrong field count",
        &format!(
            "{base_header}
io main ()
  bank = actor_ref BankMsg 1
  _c = pcall 0 2 bank BankMsg.Withdraw 1
  return 0
end
"
        ),
        "expects 2 field argument(s), got 1",
    );

    // (d) `pcall` on a fire-and-forget (non-reply) variant
    assert_rejected(
        "pcall on fire-and-forget variant Deposit",
        &format!(
            "{base_header}
io main ()
  bank = actor_ref BankMsg 1
  _c = pcall 0 2 bank BankMsg.Deposit 1 50
  return 0
end
"
        ),
        "`pcall` cannot call fire-and-forget variant `BankMsg.Deposit`",
    );

    assert_rejected(
        "pcall on fire-and-forget variant Close",
        &format!(
            "{base_header}
io main ()
  bank = actor_ref BankMsg 1
  _c = pcall 0 2 bank BankMsg.Close
  return 0
end
"
        ),
        "`pcall` cannot call fire-and-forget variant `BankMsg.Close`",
    );

    // (e) Non-exhaustive `pmatch` naming exact missing variant(s)
    assert_rejected(
        "non-exhaustive pmatch missing Close",
        &format!(
            "{base_header}
io main ()
  tag = 0
  x = 0
  pmatch tag BankMsg
    Deposit => x = 1
    Withdraw => x = 2
  end
  return x
end
"
        ),
        "non-exhaustive `pmatch` on protocol `BankMsg`: missing variant(s): Close",
    );

    assert_rejected(
        "non-exhaustive pmatch missing multiple variants",
        &format!(
            "{base_header}
io main ()
  tag = 0
  x = 0
  pmatch tag BankMsg
    Deposit => x = 1
  end
  return x
end
"
        ),
        "missing variant(s): Withdraw, Close",
    );

    // (f) Duplicate arm, unknown variant arm, cross-protocol arm, unknown tag constant
    assert_rejected(
        "duplicate variant arm in pmatch",
        &format!(
            "{base_header}
io main ()
  tag = 0
  x = 0
  pmatch tag BankMsg
    Deposit => x = 1
    Deposit => x = 2
    Withdraw => x = 3
    Close => x = 4
  end
  return x
end
"
        ),
        "duplicate arm `Deposit` in `pmatch` on protocol `BankMsg`",
    );

    assert_rejected(
        "unknown variant arm in pmatch",
        &format!(
            "{base_header}
io main ()
  tag = 0
  x = 0
  pmatch tag BankMsg
    Deposit => x = 1
    Refund => x = 2
    _ => x = 3
  end
  return x
end
"
        ),
        "protocol `BankMsg` has no variant `Refund`",
    );

    assert_rejected(
        "unknown variant in Proto.Variant tag constant",
        &format!(
            "{base_header}
io main ()
  return BankMsg.Refund
end
"
        ),
        "protocol `BankMsg` has no variant `Refund`",
    );

    assert_rejected(
        "unknown protocol in pmatch",
        &format!(
            "{base_header}
io main ()
  tag = 0
  pmatch tag GhostMsg
    _ => return 0
  end
  return 0
end
"
        ),
        "unknown protocol `GhostMsg` in `pmatch`",
    );

    // (g) Forged handle provenance STILL rejects forging a `bytes` handle from an ActorRef
    assert_rejected(
        "cannot forge bytes handle from actor_ref",
        &format!(
            "{base_header}
io main ()
  b:bytes = actor_ref BankMsg 1
  return bytes_len b
end
"
        ),
        "forged handle",
    );
}

// =============================================================================
// 4. Protocol Schema Hash, Binary ULTR Roundtrip & Hot-Swap Compatibility
// =============================================================================

#[test]
fn protocol_schema_hash_and_hotswap_compat_e2e() {
    let v1_src = r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Withdraw acct:i64 amt:i64 -> i64
  Close
end

io main ()
  return BankMsg.Close
end
"#;

    let v1_mod = parse_module(v1_src).expect("parse v1");
    let v1_checked = check_module(v1_mod.clone()).expect("check v1");
    let v1_hash = v1_checked.module.content_hash();

    // Deterministic binary ULTR pack/unpack roundtrip preserves protocol schema & hash
    let packed = pack_module(&v1_checked.module).expect("pack v1");
    let unpacked = unpack_module(&packed).expect("unpack v1");
    assert_eq!(unpacked.protocols, v1_checked.module.protocols);
    assert_eq!(unpacked.content_hash(), v1_hash);
    let _ = check_module(unpacked).expect("re-check unpacked v1");

    // 1. Additive evolution: append new variant `Freeze acct:i64` + add brand-new `protocol AuditMsg`
    let v2_additive_src = r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Withdraw acct:i64 amt:i64 -> i64
  Close
  Freeze acct:i64
end

protocol AuditMsg
  Log code:i64
end

io main ()
  return BankMsg.Freeze + AuditMsg.Log
end
"#;
    let v2_additive = parse_module(v2_additive_src).expect("parse v2 additive");
    assert_ne!(
        v1_mod.protocols[0].schema_hash, v2_additive.protocols[0].schema_hash,
        "schema_hash must reflect additive variant"
    );
    assert_eq!(v2_additive.protocols[0].variants[3].tag, 3);

    // Full-module compatibility check + single-file live `apply_patch` MUST PASS!
    v1_checked
        .module
        .check_protocol_compat(&v2_additive)
        .expect("additive protocol evolution must pass check_protocol_compat");
    check_protocol_compatible(&v1_mod.protocols[0], &v2_additive.protocols[0])
        .expect("additive single-protocol check must pass");
    let patched = v1_checked
        .module
        .apply_patch(v2_additive.clone())
        .expect("additive protocol live apply_patch must pass");
    assert_eq!(patched.protocols.len(), 2);
    assert_eq!(patched.protocols[0].variants.len(), 4);
    let _ = check_module(patched).expect("check patched additive module");

    // 2. Breaking change: removing an existing variant (`Close`) -> REJECTED!
    let bad_removed_variant = parse_module(
        r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Withdraw acct:i64 amt:i64 -> i64
end
"#,
    )
    .expect("parse removed variant");
    let err = v1_checked
        .module
        .check_protocol_compat(&bad_removed_variant)
        .expect_err("removing variant must be rejected");
    assert!(err.contains("cannot remove variant(s): Close"), "{err}");
    assert!(
        v1_checked
            .module
            .apply_patch(bad_removed_variant)
            .is_err()
    );

    // 3. Breaking change: changing field arity (`Deposit acct:i64`) -> REJECTED!
    let bad_arity = parse_module(
        r#"protocol BankMsg
  Deposit acct:i64
  Withdraw acct:i64 amt:i64 -> i64
  Close
end
"#,
    )
    .expect("parse changed arity");
    let err = v1_checked
        .module
        .check_protocol_compat(&bad_arity)
        .expect_err("changing arity must be rejected");
    assert!(err.contains("field arity changed from 2 to 1"), "{err}");
    assert!(v1_checked.module.apply_patch(bad_arity).is_err());

    // 4. Breaking change: changing field type (`acct:bytes`) -> REJECTED!
    let bad_field_ty = parse_module(
        r#"protocol BankMsg
  Deposit acct:bytes amt:i64
  Withdraw acct:i64 amt:i64 -> i64
  Close
end
"#,
    )
    .expect("parse changed field type");
    let err = v1_checked
        .module
        .check_protocol_compat(&bad_field_ty)
        .expect_err("changing field type must be rejected");
    assert!(err.contains("changed type from `i64` to `bytes`"), "{err}");

    // 5. Breaking change: changing reply signature (removing `-> i64` on Withdraw) -> REJECTED!
    let bad_ret_sig = parse_module(
        r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Withdraw acct:i64 amt:i64
  Close
end
"#,
    )
    .expect("parse changed ret_ty");
    let err = v1_checked
        .module
        .check_protocol_compat(&bad_ret_sig)
        .expect_err("changing reply signature must be rejected");
    assert!(err.contains("reply signature changed"), "{err}");

    // 6. Breaking change: reordering variants (`Withdraw` before `Deposit`) -> REJECTED!
    let bad_reorder = parse_module(
        r#"protocol BankMsg
  Withdraw acct:i64 amt:i64 -> i64
  Deposit acct:i64 amt:i64
  Close
end
"#,
    )
    .expect("parse reordered");
    let err = v1_checked
        .module
        .check_protocol_compat(&bad_reorder)
        .expect_err("reordering variants must be rejected");
    assert!(err.contains("changed name from `Deposit` to `Withdraw`"), "{err}");

    // 7. Breaking change: removing an active protocol completely -> REJECTED!
    let bad_dropped_proto = parse_module("io main ()\n  return 0\nend\n").expect("parse empty");
    let err = check_protocols_compatible(&v1_checked.module.protocols, &bad_dropped_proto.protocols)
        .expect_err("removing active protocol must be rejected");
    assert!(err.contains("cannot remove active protocol `BankMsg`"), "{err}");
}

// =============================================================================
// 5. Direct In-Memory Cranelift JIT Execution (`pmatch`, multi-variant `|`, nested)
// =============================================================================

#[test]
fn jit_direct_execution_of_pmatch_and_proto_tags_e2e() {
    let src = r#"protocol JobMsg
  Enqueue id:i64 prio:i64
  Cancel id:i64
  Status id:i64 -> i64
  Drain
end

io unwrap_job_id (job:Ref<JobMsg>) -> i64
  return actor_id job
end

io dispatch_job (tag:i64, sub:i64, arg:i64) -> i64
  r = actor_ref JobMsg arg
  pid = unwrap_job_id r
  out = 0
  pmatch tag JobMsg
    Enqueue =>
      # Nested pmatch + multi-variant `|` arm
      pmatch sub JobMsg
        Enqueue | Cancel => out = pid + 100
        Status => out = pid + 200
        Drain => out = pid + 300
      end
    Cancel => out = pid + 10
    Status => out = pid + 20
    Drain => out = JobMsg.Drain * 1000 + pid
  end
  return out
end
"#;

    let checked = check_module(parse_module(src).expect("parse jit dispatch"))
        .expect("check jit dispatch");
    let mut jit = UltraJit::new().expect("init UltraJit");
    jit.compile_module(&checked).expect("compile jit dispatch");
    let f = jit
        .get_native_io(checked.module.content_hash(), "dispatch_job")
        .expect("get_native_io dispatch_job");

    let run = |tag: i64, sub: i64, arg: i64| -> i64 {
        let args = [tag, sub, arg];
        f(args.as_ptr())
    };
    // Enqueue(0) + nested Enqueue(0)|Cancel(1) / Status(2) / Drain(3)
    assert_eq!(run(0, 0, 7), 107);
    assert_eq!(run(0, 1, 7), 107);
    assert_eq!(run(0, 2, 7), 207);
    assert_eq!(run(0, 3, 7), 307);
    // Cancel(1), Status(2), Drain(3)
    assert_eq!(run(1, 0, 7), 17);
    assert_eq!(run(2, 0, 7), 27);
    assert_eq!(run(3, 0, 7), 3007);
}

