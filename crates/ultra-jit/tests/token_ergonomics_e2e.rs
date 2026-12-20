//! End-to-end verification for v0.83-W4 Language Ergonomics & AOT Reactor Fixes:
//!   1. Zero-overhead `fmt "literal {expr} ..."` string interpolation (`{{`/`}}`, auto `bytes` vs
//!      `i64` detection, `{x:s}`/`{x:i}` hints, `print`/`println`) across Host JIT, Cranelift
//!      `--aot`, and zero-`cc` self-hosted `ultrac`.
//!   2. `pmatch` envelope payload destructuring (`pmatch env BankMsg` / `pmatch @env env BankMsg`
//!      with `Deposit acct amt =>`, `Withdraw acct amt @raid @rid =>`, `_` skip, 0-binder ignore,
//!      100% backward-compatible with `pmatch tag BankMsg`) + compile-time arity, `@reply`, and
//!      exhaustiveness error rejection across BOTH Rust and zero-`cc` self-hosted `ultrac`.
//!   3. Cranelift AOT lowering of `net_set_nonblock` / `net_poll_*` / `tcp_read` / `tcp_write` /
//!      `tcp_close` (fixing the `aot.rs:4009` panic with ZERO `STATIC_RT_C` additions), including
//!      live loopback HTTP execution AND building `examples/ultrahttp_actors` cleanly.

#[cfg(unix)]
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::net::TcpStream;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
#[cfg(unix)]
use std::time::Duration;

use ultra_check::check_module;
#[cfg(unix)]
use ultra_ir::load_module_path;
use ultra_ir::{load_module_bytes, parse_module};
use ultra_jit::UltraJit;
use ultra_jit::aot::build_aot_executable;

#[cfg(unix)]
fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn unique_tmp(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "ultra_tok_ergo_{label}_{}_{}",
        std::process::id(),
        stamp
    ))
}

fn assert_rust_rejected(label: &str, src: &str, expected_substr: &str) {
    let err_a = parse_module(src)
        .map_err(|e| e.to_string())
        .and_then(|m| check_module(m).map_err(|e| e.to_string()))
        .expect_err(&format!(
            "parse_module -> check_module MUST reject `{label}`"
        ));
    assert!(
        err_a.to_lowercase().contains(&expected_substr.to_lowercase()),
        "case `{label}` (parse->check) error `{err_a}` did not contain `{expected_substr}`"
    );

    let err_b = load_module_bytes(src.as_bytes())
        .map_err(|e| e.to_string())
        .and_then(|(m, _)| check_module(m).map_err(|e| e.to_string()))
        .expect_err(&format!(
            "load_module_bytes -> check_module MUST reject `{label}`"
        ));
    assert!(
        err_b.to_lowercase().contains(&expected_substr.to_lowercase()),
        "case `{label}` (load->check) error `{err_b}` did not contain `{expected_substr}`"
    );
}

#[cfg(unix)]
fn build_zero_cc_ultrac(work_dir: &Path) -> PathBuf {
    let root = workspace_root();
    let ultrac_dir = root.join("examples").join("ultrac");
    let lib_dir = root.join("lib");

    let (m, _) = load_module_path(&ultrac_dir).expect("load examples/ultrac");
    let checked = check_module(m).expect("check examples/ultrac");
    let s0 = work_dir.join("ultrac_s0");
    build_aot_executable(&checked, &[], &s0).expect("build ultrac S0 via AOT");

    let s1 = work_dir.join("ultrac_s1");
    let out1 = Command::new(&s0)
        .args([
            "build",
            "--native",
            ultrac_dir.to_str().unwrap(),
            "-o",
            s1.to_str().unwrap(),
            "--lib-dir",
            lib_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run ultrac S0 -> S1");
    assert!(
        out1.status.success(),
        "ultrac S0 -> S1 failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out1.stdout),
        String::from_utf8_lossy(&out1.stderr)
    );
    s1
}

// =============================================================================
// 1. `fmt "..."` + `print` / `println` across JIT, Cranelift AOT & zero-cc ultrac
// =============================================================================

const FMT_SUITE_SRC: &str = r#"state Counter
reg buyer 0..20 10
reg seller 0..20 0

tx BUY (amt:1..5)
  guard amt <= buyer
  buyer -= amt
  seller += amt
  1

io make_tag (prefix:bytes, n:i64) -> bytes
  return fmt "{prefix}#{n}"
end

io format_row (name:bytes, score:i64, bonus:i64) -> bytes
  label = if score >= 50 then fmt "PASS" else fmt "FAIL" end
  tag = make_tag name score
  return fmt "{{\"tag\":\"{tag}\",\"status\":\"{label}\",\"total\":{score + bonus},\"name_len\":{bytes_len name}}}"
end

io check_fmt_in_jit () -> i64
  ok = 7
  rej = 2
  # Ensure local variable named `fmt` still works without shadowing conflicts!
  fmt = ok * 10 + rej
  if fmt != 72; return 1; end
  return 0
end

test t_fmt_interp_and_hints
  s = bytes_new 16
  bytes_push s "alice" 5
  row = format_row s 80 15
  assert_eq (bytes_len row) 58
  assert_eq (str_eq (bytes_ptr row) (bytes_len row) "{\"tag\":\"alice#80\",\"status\":\"PASS\",\"total\":95,\"name_len\":5}") 1

  # Explicit `:s` and `:i` hints + nested expressions + `bytes` local
  v = vec_new 4
  vec_push v s
  s2:bytes = vec_get v 0
  b2 = fmt "u={s2:s} x={3 + 4:i} lit={\"hi\"} brace={{}}"
  assert_eq (str_eq (bytes_ptr b2) (bytes_len b2) "u=alice x=7 lit=hi brace={}") 1
end

io main () -> i64
  _r = BUY 4
  ok = 7
  rej = 2
  name = fmt "alice"
  row = format_row name 80 15
  println "ok={ok} rej={rej} buyer={reg_get buyer} seller={reg_get seller} name={name}"
  print (fmt "row={row}\n")
  println "plain"
  println (ok + rej)
  println
  v = vec_new 4
  vec_push v name
  s2:bytes = vec_get v 0
  println "typed={s2} explicit={s2:s} num={ok:i} json={{\"k\":{rej}}}"
  return check_fmt_in_jit
end
"#;

#[test]
fn fmt_and_println_e2e_jit_and_aot() {
    let parsed = parse_module(FMT_SUITE_SRC).expect("parse fmt suite");
    let checked = check_module(parsed).expect("check fmt suite");

    // 1. Host Cranelift JIT: verify pure/scalar helper compiles and executes cleanly.
    let mut jit = UltraJit::new().expect("init UltraJit");
    jit.compile_module(&checked)
        .expect("compile fmt suite in JIT");
    let jit_fn = jit
        .get_native_io(checked.module.content_hash(), "check_fmt_in_jit")
        .expect("check_fmt_in_jit native JIT fn");
    assert_eq!(jit_fn(std::ptr::null()), 0);

    // 2. Host Cranelift AOT: build and verify exact stdout!
    let work = unique_tmp("fmt_aot");
    std::fs::create_dir_all(&work).expect("create work dir");
    let exe = work.join(format!("fmt_suite{}", std::env::consts::EXE_SUFFIX));
    build_aot_executable(&checked, &[], &exe).expect("build AOT fmt suite");
    let out = Command::new(&exe).output().expect("run AOT fmt suite");
    assert!(
        out.status.success(),
        "AOT fmt suite failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected = concat!(
        "ok=7 rej=2 buyer=6 seller=4 name=alice\n",
        "row={\"tag\":\"alice#80\",\"status\":\"PASS\",\"total\":95,\"name_len\":5}\n",
        "plain\n",
        "9\n",
        "\n",
        "typed=alice explicit=alice num=7 json={\"k\":2}\n",
    );
    assert_eq!(stdout, expected, "AOT fmt/println stdout mismatch");
    let _ = std::fs::remove_dir_all(&work);
}

// =============================================================================
// 2. `pmatch` payload destructuring (`Deposit acct amt =>`, `@raid @rid`)
// =============================================================================

const PMATCH_DESTRUCT_SRC: &str = r#"use actor

protocol BankMsg
  Deposit acct:i64 amt:i64
  Withdraw acct:i64 amt:i64 -> i64
  Ping
  Close
end

protocol GreetMsg
  Say text:bytes
  Bye
end

io spawn_bank (sys:ActorSystem) -> Ref<BankMsg>
  pid = asys_spawn sys 1 4 32
  return actor_ref BankMsg pid
end

io bank_step (sys:ActorSystem, bank:Ref<BankMsg>, balances:vec, env:vec, pings:vec) -> i64
  closed = 0
  while 1
    rc = asys_try_recv sys (actor_id bank) env
    if rc != (MB_OK); break; end
    pmatch env BankMsg
      Deposit acct amt =>
        vec_set balances acct ((vec_get balances acct) + amt)
      Withdraw acct amt @raid @rid =>
        cur = vec_get balances acct
        if cur >= amt
          nxt = cur - amt
          vec_set balances acct nxt
          _r = asys_reply sys raid rid BankMsg.Withdraw nxt 0
        else
          _r = asys_reply sys raid rid BankMsg.Withdraw -1 0
        end
      Ping =>
        vec_set pings 0 ((vec_get pings 0) + 1)
      Close =>
        closed = 1
        _s = asys_stop sys (actor_id bank)
    end
  end
  return closed
end

io check_explicit_at_env_and_skip (env:vec) -> i64
  res = 0
  # Explicit `@env` + field skip `_` + 0-binder ignore + OR-pattern!
  pmatch @env env BankMsg
    Deposit _ amt => res = amt + 10
    Withdraw => res = 77
    Ping | Close => res = 99
  end
  return res
end

io check_bytes_field_propagation (env:vec) -> bytes
  out = fmt ""
  pmatch env GreetMsg
    Say text => out = fmt "hello:{text}"
    Bye => out = fmt "bye"
  end
  return out
end

test t_pmatch_destructuring_all_forms
  sched = fsched_new 16
  sys = asys_new sched 16
  client = asys_spawn sys 2 2 32
  bank = spawn_bank sys
  balances = vec_new 4
  for i 0 4; vec_push balances 0; end
  pings = vec_new 2
  vec_push pings 0
  env = vec_new 8
  reply = vec_new 8

  _d0 = psend sys bank BankMsg.Deposit 0 500
  _d1 = psend sys bank BankMsg.Deposit 1 200
  _p0 = psend sys bank BankMsg.Ping
  cid1 = pcall sys client bank BankMsg.Withdraw 0 150
  _c1 = bank_step sys bank balances env pings
  _r1 = asys_recv_reply sys client cid1 reply
  assert_eq (vec_get reply 1) 350

  cid2 = pcall sys client bank BankMsg.Withdraw 1 300
  _c2 = bank_step sys bank balances env pings
  _r2 = asys_recv_reply sys client cid2 reply
  assert_eq (vec_get reply 1) -1

  _cl = psend sys bank BankMsg.Close
  closed = bank_step sys bank balances env pings
  assert_eq closed 1
  assert_eq (vec_get pings 0) 1

  # Explicit `@env`, `_` skip, 0-binder ignore
  e = vec_new 8
  vec_push e BankMsg.Deposit; vec_push e 9; vec_push e 42; vec_push e 0; vec_push e 0
  assert_eq (check_explicit_at_env_and_skip e) 52
  vec_set e 0 BankMsg.Withdraw
  assert_eq (check_explicit_at_env_and_skip e) 77
  vec_set e 0 BankMsg.Ping
  assert_eq (check_explicit_at_env_and_skip e) 99

  # ProtoTy::Bytes field propagation into `fmt "{text}"`
  ge = vec_new 8
  msg = fmt "world"
  vec_push ge GreetMsg.Say; vec_push ge msg; vec_push ge 0; vec_push ge 0; vec_push ge 0
  got = check_bytes_field_propagation ge
  assert_eq (str_eq (bytes_ptr got) (bytes_len got) "hello:world") 1
end

io main () -> i64
  sched = fsched_new 16
  sys = asys_new sched 16
  client = asys_spawn sys 2 2 32
  bank = spawn_bank sys
  balances = vec_new 4
  for i 0 4; vec_push balances 0; end
  pings = vec_new 2
  vec_push pings 0
  env = vec_new 8
  reply = vec_new 8

  _d0 = psend sys bank BankMsg.Deposit 0 500
  _d1 = psend sys bank BankMsg.Deposit 1 200
  _p0 = psend sys bank BankMsg.Ping
  cid1 = pcall sys client bank BankMsg.Withdraw 0 150
  _c1 = bank_step sys bank balances env pings
  _r1 = asys_recv_reply sys client cid1 reply
  w1 = vec_get reply 1

  cid2 = pcall sys client bank BankMsg.Withdraw 1 300
  _c2 = bank_step sys bank balances env pings
  _r2 = asys_recv_reply sys client cid2 reply
  w2 = vec_get reply 1

  _cl = psend sys bank BankMsg.Close
  closed = bank_step sys bank balances env pings

  ge = vec_new 8
  msg = fmt "world"
  vec_push ge GreetMsg.Say; vec_push ge msg; vec_push ge 0; vec_push ge 0; vec_push ge 0
  greet = check_bytes_field_propagation ge

  println "w1={w1} w2={w2} pings={vec_get pings 0} closed={closed} greet={greet}"
  return 0
end
"#;

#[test]
fn pmatch_payload_destructuring_e2e_aot_and_zero_cc() {
    let (m, _) = load_module_bytes(PMATCH_DESTRUCT_SRC.as_bytes()).expect("load pmatch suite");
    let checked = check_module(m).expect("check pmatch suite");

    let work = unique_tmp("pmatch_3way");
    std::fs::create_dir_all(&work).expect("create work dir");

    // 0. Host Cranelift JIT compilation verification
    let mut jit = UltraJit::new().expect("init UltraJit");
    let stats = jit
        .compile_module(&checked)
        .expect("compile pmatch destructuring suite in JIT");
    assert!(
        stats.newly_compiled_native > 0,
        "expected native JIT compilation for pmatch suite"
    );

    // 1. Cranelift AOT
    let aot_exe = work.join(format!("pmatch_aot{}", std::env::consts::EXE_SUFFIX));
    build_aot_executable(&checked, &[], &aot_exe).expect("build pmatch AOT");
    let aot_run = Command::new(&aot_exe).output().expect("run pmatch AOT");
    assert!(
        aot_run.status.success(),
        "pmatch AOT failed: {}",
        String::from_utf8_lossy(&aot_run.stderr)
    );
    let aot_out = String::from_utf8_lossy(&aot_run.stdout).to_string();
    assert_eq!(aot_out, "w1=350 w2=-1 pings=1 closed=1 greet=hello:world\n");

    // 2. Zero-`cc` self-hosted `ultrac` (`env -i PATH=""`) for BOTH `fmt` AND `pmatch` suites!
    #[cfg(unix)]
    {
        let root = workspace_root();
        let lib_dir = root.join("lib");
        let ultrac = build_zero_cc_ultrac(&work);

        for (label, src, expected_stdout, expected_test) in [
            (
                "fmt_suite",
                FMT_SUITE_SRC,
                concat!(
                    "ok=7 rej=2 buyer=6 seller=4 name=alice\n",
                    "row={\"tag\":\"alice#80\",\"status\":\"PASS\",\"total\":95,\"name_len\":5}\n",
                    "plain\n",
                    "9\n",
                    "\n",
                    "typed=alice explicit=alice num=7 json={\"k\":2}\n",
                ),
                "PASS t_fmt_interp_and_hints",
            ),
            (
                "pmatch_suite",
                PMATCH_DESTRUCT_SRC,
                "w1=350 w2=-1 pings=1 closed=1 greet=hello:world\n",
                "PASS t_pmatch_destructuring_all_forms",
            ),
        ] {
            let src_path = work.join(format!("{label}.ultra"));
            std::fs::write(&src_path, src).expect("write suite source");

            let t_out = Command::new(&ultrac)
                .env_clear()
                .env("PATH", "")
                .args([
                    "test",
                    "--native",
                    src_path.to_str().unwrap(),
                    "--lib-dir",
                    lib_dir.to_str().unwrap(),
                ])
                .output()
                .expect("ultrac test --native");
            assert!(
                t_out.status.success(),
                "zero-cc ultrac test failed for {label}:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&t_out.stdout),
                String::from_utf8_lossy(&t_out.stderr)
            );
            assert!(
                String::from_utf8_lossy(&t_out.stdout).contains(expected_test),
                "missing `{expected_test}` in zero-cc ultrac test output for {label}"
            );

            let uc_exe = work.join(format!("{label}_uc"));
            let b_out = Command::new(&ultrac)
                .env_clear()
                .env("PATH", "")
                .args([
                    "build",
                    "--native",
                    src_path.to_str().unwrap(),
                    "-o",
                    uc_exe.to_str().unwrap(),
                    "--lib-dir",
                    lib_dir.to_str().unwrap(),
                ])
                .output()
                .expect("ultrac build --native");
            assert!(
                b_out.status.success(),
                "zero-cc ultrac build failed for {label}:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&b_out.stdout),
                String::from_utf8_lossy(&b_out.stderr)
            );
            let r_out = Command::new(&uc_exe)
                .env_clear()
                .env("PATH", "")
                .output()
                .expect("run zero-cc binary");
            assert!(r_out.status.success(), "zero-cc binary {label} failed");
            assert_eq!(
                String::from_utf8_lossy(&r_out.stdout),
                expected_stdout,
                "zero-cc ultrac stdout mismatch for {label}"
            );
        }

        // 3. Also verify self-hosted `ultrac` rejects invalid `pmatch` arity / `@reply` / `fmt`!
        for (neg_label, neg_src) in [
            (
                "neg_arity_too_few",
                r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit acct => x = acct
    Close => x = 0
  end
  return 0
end
"#,
            ),
            (
                "neg_reply_on_fire_and_forget",
                r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit acct amt @raid => x = raid
    Close => x = 0
  end
  return 0
end
"#,
            ),
            (
                "neg_non_exhaustive",
                r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit acct amt => x = acct + amt
  end
  return 0
end
"#,
            ),
            (
                "neg_fmt_unclosed",
                r#"io main () -> i64
  b = fmt "bad {x"
  return 0
end
"#,
            ),
        ] {
            let p = work.join(format!("{neg_label}.ultra"));
            let out_bin = work.join(format!("{neg_label}_bin"));
            std::fs::write(&p, neg_src).expect("write negative source");
            let res = Command::new(&ultrac)
                .env_clear()
                .env("PATH", "")
                .args([
                    "build",
                    "--native",
                    p.to_str().unwrap(),
                    "-o",
                    out_bin.to_str().unwrap(),
                ])
                .output()
                .expect("run ultrac negative build");
            assert!(
                !res.status.success(),
                "zero-cc ultrac MUST reject `{neg_label}`, but succeeded!"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&work);
}

// =============================================================================
// 3. Compile-Time Negative Tests in Rust (`parse_module` + `load_module_bytes`)
// =============================================================================

#[test]
fn rejects_invalid_fmt_and_pmatch_destructuring_in_rust() {
    // 1. Non-exhaustive `pmatch` with destructuring
    assert_rust_rejected(
        "pmatch_non_exhaustive",
        r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit acct amt => x = acct + amt
  end
  return 0
end
"#,
        "non-exhaustive",
    );

    // 2. Too few payload binders (1 instead of 2)
    assert_rust_rejected(
        "pmatch_arity_too_few",
        r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit acct => x = acct
    Close => x = 0
  end
  return 0
end
"#,
        "binds 1 payload variable(s), but variant declares 2 field(s)",
    );

    // 3. Binding payload on 0-field variant
    assert_rust_rejected(
        "pmatch_arity_on_zero_field",
        r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit acct amt => x = acct + amt
    Close bogus => x = bogus
  end
  return 0
end
"#,
        "binds 1 payload variable(s), but variant declares 0 field(s)",
    );

    // 4. More than 2 payload binders
    assert_rust_rejected(
        "pmatch_arity_over_two",
        r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit a b c => x = a + b + c
    Close => x = 0
  end
  return 0
end
"#,
        "at most 2 payload fields",
    );

    // 5. `@reply` binder on fire-and-forget variant (no `-> ret_type`)
    assert_rust_rejected(
        "pmatch_reply_on_fire_and_forget",
        r#"protocol BankMsg
  Deposit acct:i64 amt:i64
  Close
end
io main () -> i64
  env = vec_new 8
  pmatch env BankMsg
    Deposit acct amt @raid => x = raid
    Close => x = 0
  end
  return 0
end
"#,
        "fire-and-forget",
    );

    // 6. Forged raw integer handle in `{x:s}` rejected by 6-point handle provenance
    assert_rust_rejected(
        "fmt_forged_bytes_hint",
        r#"io main () -> i64
  x = 42
  b = fmt "bad={x:s}"
  return bytes_len b
end
"#,
        "forged handle",
    );

    // 7. Unclosed `{`, unmatched `}`, empty `{}`, unknown `:z` hint
    assert_rust_rejected(
        "fmt_unclosed_brace",
        r#"io main () -> i64
  b = fmt "hello {x"
  return 0
end
"#,
        "unclosed `{`",
    );
    assert_rust_rejected(
        "fmt_unmatched_close_brace",
        r#"io main () -> i64
  b = fmt "hello }"
  return 0
end
"#,
        "unmatched `}`",
    );
    assert_rust_rejected(
        "fmt_empty_hole",
        r#"io main () -> i64
  b = fmt "hello {}"
  return 0
end
"#,
        "empty `{}`",
    );
    assert_rust_rejected(
        "fmt_unknown_hint",
        r#"io main () -> i64
  x = 1
  b = fmt "hello {x:z}"
  return 0
end
"#,
        "unknown `fmt` format hint",
    );
}

// =============================================================================
// 4. Cranelift AOT `net_poll_*` / `fiber` Panic Fix (`aot.rs:4009`) + Live HTTP
// =============================================================================

#[cfg(unix)]
#[test]
fn aot_net_poll_and_fiber_reactor_no_panic_and_live_http() {
    let work = unique_tmp("aot_reactor");
    std::fs::create_dir_all(&work).expect("create work dir");

    // 4a. Build `examples/ultrahttp_actors` (stackless fibers + typed actors + `net_poll_*`)
    // via Cranelift AOT — previously panicked at `crates/ultra-jit/src/aot.rs:4009`!
    let actors_dir = workspace_root().join("examples").join("ultrahttp_actors");
    let (m_actors, _) = load_module_path(&actors_dir).expect("load examples/ultrahttp_actors");
    let checked_actors = check_module(m_actors).expect("check examples/ultrahttp_actors");
    let actors_exe = work.join("ultrahttp_actors_aot");
    build_aot_executable(&checked_actors, &[], &actors_exe)
        .expect("Cranelift AOT MUST compile examples/ultrahttp_actors without panicking");

    // 4b. Live loopback HTTP verification against the Cranelift AOT `ultrahttp_actors` binary!
    let port = 18991u16;
    let mut child = Command::new(&actors_exe)
        .arg(port.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn AOT ultrahttp_actors");

    let mut ready_line = String::new();
    {
        let stdout = child.stdout.take().expect("child stdout");
        let mut reader = BufReader::new(stdout);
        reader
            .read_line(&mut ready_line)
            .expect("read READY line from AOT server");
    }
    assert!(
        ready_line.starts_with("READY"),
        "expected READY line from AOT ultrahttp_actors, got `{ready_line}`"
    );

    let http_get = |path: &str| -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect AOT server");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .expect("set read timeout");
        let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).expect("write HTTP req");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).expect("read HTTP resp");
        resp
    };

    let r_health = http_get("/health");
    assert!(
        r_health.contains("200 OK") && r_health.ends_with("ok\n"),
        "unexpected /health response: {r_health:?}"
    );
    let r_stats = http_get("/stats");
    assert!(
        r_stats.contains("200 OK") && r_stats.contains("\"health_reqs\":1"),
        "unexpected /stats response: {r_stats:?}"
    );
    let r_quit = http_get("/quit");
    assert!(
        r_quit.contains("200 OK") && r_quit.contains("bye"),
        "unexpected /quit response: {r_quit:?}"
    );

    let status = child.wait().expect("wait AOT ultrahttp_actors");
    assert!(status.success(), "AOT ultrahttp_actors exited non-zero");

    let _ = std::fs::remove_dir_all(&work);
}
