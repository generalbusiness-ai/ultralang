use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn live_cli_hotswap_and_rollback_preserve_running_state() {
    let tmp = std::env::temp_dir().join(format!(
        "ultra_live_e2e_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp).unwrap();

    let v1 = r#"
state Quota
reg total_used 0..1000 0
tbl users cap 8 cols 1
rel active cap 16 arity 2

fn cost (x:i64) -> i64
mul x 1

tx ADD_USER (u:0..7)
ex = tbl_has users u
ok = not ex
guard ok
tbl_put users u 1

tx JOIN (u:0..7, g:0..3)
ex = tbl_has users u
guard ex
rel_add active u g

tx USE (u:0..7, amt:1..5)
ex = tbl_has users u
guard ex
c = call cost amt
cur = reg_get total_used
nxt = add cur c
reg_set total_used nxt

tx DROP (u:0..7)
rel_del_where active 0 u
tbl_del users u

inv no_ghosts no_dangling active 0 users
"#;

    let v2 = v1.replace("mul x 1", "mul x 2");
    let v_buggy = v1.replace("rel_del_where active 0 u\n", "");

    let p1 = tmp.join("v1.ultra");
    let p2 = tmp.join("v2.ultra");
    let p_bug = tmp.join("buggy.ultra");
    std::fs::write(&p1, v1).unwrap();
    std::fs::write(&p2, v2).unwrap();
    std::fs::write(&p_bug, v_buggy).unwrap();

    let bin = env!("CARGO_BIN_EXE_ultra");
    let mut child = Command::new(bin)
        .args(["run", "--repl"])
        .arg(&p1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ultra live");

    let script = [
        serde_json::json!({"cmd": "step", "tx": "ADD_USER", "args": [1]}).to_string(),
        serde_json::json!({"cmd": "step", "tx": "JOIN", "args": [1, 2]}).to_string(),
        serde_json::json!({"cmd": "step", "tx": "USE", "args": [1, 3]}).to_string(),
        // Attempt broken hotswap (must be rejected by model checker!)
        serde_json::json!({"cmd": "hotswap_file", "path": p_bug.to_string_lossy()}).to_string(),
        // Valid hotswap doubling cost (1x -> 2x) while running
        serde_json::json!({"cmd": "hotswap_file", "path": p2.to_string_lossy()}).to_string(),
        // Use 3 again -> adds 6 (3 + 6 = 9), proving live state preserved + new native JIT active!
        serde_json::json!({"cmd": "step", "tx": "USE", "args": [1, 3]}).to_string(),
        serde_json::json!({"cmd": "state"}).to_string(),
        // Roll back to v1 -> next USE(1, 3) adds 3 (9 + 3 = 12)
        serde_json::json!({"cmd": "rollback"}).to_string(),
        serde_json::json!({"cmd": "step", "tx": "USE", "args": [1, 3]}).to_string(),
        serde_json::json!({"cmd": "state"}).to_string(),
    ]
    .join("\n")
        + "\n";

    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "ultra live failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let lines: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();

    assert_eq!(lines.len(), 11); // 1 boot + 10 commands
    assert_eq!(lines[0]["ok"], true); // boot
    assert_eq!(lines[4]["ok"], false); // buggy hotswap REJECTED!
    assert!(
        lines[4]["error"]
            .as_str()
            .unwrap()
            .contains("model check failed")
    );
    assert_eq!(lines[5]["ok"], true); // v2 hotswap ACCEPTED!
    assert_eq!(lines[5]["swap"]["epoch"], 1);
    assert!(lines[7]["state"].as_str().unwrap().contains("total_used=9"));
    assert_eq!(lines[8]["ok"], true); // rollback ACCEPTED!
    assert_eq!(lines[8]["rollback"]["epoch"], 2);
    assert!(
        lines[10]["state"]
            .as_str()
            .unwrap()
            .contains("total_used=12")
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn build_standalone_executable_from_file_and_directory() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_build_e2e_{}", std::process::id()));
    let src_dir = tmp.join("src");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&src_dir).unwrap();

    // Multi-file project directory with `main.ultra` + sibling helper `math.ultra`.
    std::fs::write(
        src_dir.join("math.ultra"),
        "fn triple (x:i64) -> i64\nmul x 3\n",
    )
    .unwrap();
    std::fs::write(
        src_dir.join("main.ultra"),
        "fn main (x:i64) -> i64\nt = call triple x\nadd t 1\n",
    )
    .unwrap();

    let exe_dir_out = tmp.join("app_from_dir");
    let status = Command::new(bin)
        .args(["build", src_dir.to_str().unwrap(), "-o", exe_dir_out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "ultra build dir failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );

    let run_out = Command::new(&exe_dir_out).arg("14").output().unwrap();
    assert!(
        run_out.status.success(),
        "standalone exe failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "43");

    // Single-file build: `ultra build single.ultra -o <out>`
    let single = tmp.join("single.ultra");
    std::fs::write(&single, "fn main (a:i64, b:i64) -> i64\nadd a b\n").unwrap();
    let exe_single_out = tmp.join("app_from_file");
    let status2 = Command::new(bin)
        .args(["build", single.to_str().unwrap(), "-o", exe_single_out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        status2.status.success(),
        "ultra build file failed: {}",
        String::from_utf8_lossy(&status2.stderr)
    );
    let run_out2 = Command::new(&exe_single_out)
        .args(["19", "23"])
        .output()
        .unwrap();
    assert!(run_out2.status.success());
    assert_eq!(String::from_utf8_lossy(&run_out2.stdout).trim(), "42");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(target_os = "macos")]
#[test]
fn live_control_socket_swap_pull_snapshot_rollback_and_unpack() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_ctrl_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let v1 = r#"
extern "/usr/lib/libSystem.B.dylib"
ext usleep (us:u32) -> i32

state Daemon
reg counter 0..1000000 0
reg ver 1..10 1
inv counter_ok reg_bound counter >= 0

tx STEP ()
c = reg_get counter
c1 = add c 1
c2 = min c1 1000000
reg_set counter c2
reg_set ver 1

io tick ()
step STEP

io main ()
running = 1
while running
  hotswap_poll
  io_call tick
  usleep 10000
end
"#;

    let v2 = r#"
extern "/usr/lib/libSystem.B.dylib"
ext usleep (us:u32) -> i32

state Daemon
reg counter 0..1000000 0
reg ver 1..10 1
inv counter_ok reg_bound counter >= 0

tx STEP ()
c = reg_get counter
c1 = add c 10
c2 = min c1 1000000
reg_set counter c2
reg_set ver 2

io tick ()
step STEP

io main ()
running = 1
while running
  hotswap_poll
  io_call tick
  usleep 10000
end
"#;

    let v1_path = tmp.join("v1.ultra");
    let v2_path = tmp.join("v2.ultra");
    let exe_v1 = tmp.join("daemon_v1");
    let exe_v2 = tmp.join("daemon_v2");
    let sock = tmp.join("daemon.sock");
    let unpacked_v1 = tmp.join("unpacked_v1.ultra");
    let pulled_live = tmp.join("pulled_live.ultra");
    std::fs::write(&v1_path, v1).unwrap();
    std::fs::write(&v2_path, v2).unwrap();

    // 1. Build standalone executable from v1
    let b = Command::new(bin)
        .args(["build", v1_path.to_str().unwrap(), "-o", exe_v1.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(b.status.success(), "build failed: {}", String::from_utf8_lossy(&b.stderr));

    // 2. Pull source directly out of the built standalone binary & verify re-check
    let u = Command::new(bin)
        .args(["pull", exe_v1.to_str().unwrap(), "-o", unpacked_v1.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(u.status.success(), "pull exe failed: {}", String::from_utf8_lossy(&u.stderr));
    let chk = Command::new(bin)
        .args(["check", unpacked_v1.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk.status.success(), "re-check unpacked failed: {}", String::from_utf8_lossy(&chk.stderr));

    // 3. Launch standalone daemon with live control socket
    let mut child = Command::new(&exe_v1)
        .args(["--live", sock.to_str().unwrap()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    // Wait up to 3s for control socket to appear
    for _ in 0..60 {
        if sock.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sock.exists(), "control socket did not appear");

    // 4. Inspect live process (epoch=0)
    let insp = Command::new(bin)
        .args(["inspect", sock.to_str().unwrap()])
        .output()
        .unwrap();
    let insp_s = String::from_utf8_lossy(&insp.stdout);
    assert!(insp.status.success() && insp_s.contains("epoch=0"), "inspect: {insp_s}");

    // 5. Live hot-swap running standalone binary to v2!
    let sw = Command::new(bin)
        .args(["swap", sock.to_str().unwrap(), v2_path.to_str().unwrap()])
        .output()
        .unwrap();
    let sw_s = String::from_utf8_lossy(&sw.stdout);
    assert!(sw.status.success() && sw_s.contains("epoch=1"), "swap: {sw_s} {}", String::from_utf8_lossy(&sw.stderr));

    // Wait briefly so v2's `STEP` executes and sets `ver=2`
    std::thread::sleep(std::time::Duration::from_millis(80));
    let insp2 = Command::new(bin)
        .args(["inspect", sock.to_str().unwrap()])
        .output()
        .unwrap();
    let insp2_s = String::from_utf8_lossy(&insp2.stdout);
    assert!(insp2_s.contains("ver=2"), "expected live ver=2 after swap, got: {insp2_s}");

    // 6. Pull live-modified source directly out of the running process's memory!
    let pl = Command::new(bin)
        .args(["pull", sock.to_str().unwrap(), "-o", pulled_live.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let pulled_src = std::fs::read_to_string(&pulled_live).unwrap();
    assert!(pulled_src.contains("reg_set ver 2"), "pulled source missing live edit:\n{pulled_src}");

    // 7. Snapshot live-modified process into a brand-new standalone executable via `build --from`!
    let sn = Command::new(bin)
        .args(["build", "--from", sock.to_str().unwrap(), "-o", exe_v2.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(sn.status.success(), "build --from failed: {}", String::from_utf8_lossy(&sn.stderr));
    let u2 = Command::new(bin)
        .args(["pull", exe_v2.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(u2.status.success());
    assert!(String::from_utf8_lossy(&u2.stdout).contains("reg_set ver 2"));

    // 8. Atomic O(1) rollback of live process back to v1!
    let rb = Command::new(bin)
        .args(["rollback", sock.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(rb.status.success(), "rollback failed: {}", String::from_utf8_lossy(&rb.stderr));
    std::thread::sleep(std::time::Duration::from_millis(80));
    let insp3 = Command::new(bin)
        .args(["inspect", sock.to_str().unwrap()])
        .output()
        .unwrap();
    let insp3_s = String::from_utf8_lossy(&insp3.stdout);
    assert!(insp3_s.contains("ver=1"), "expected live ver=1 after rollback, got: {insp3_s}");

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(target_os = "macos")]
#[test]
fn ergonomics_named_cols_buf_u8_if_else_and_single_file_live_patch() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_ergo_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Test:
    // 1. Keyword-named local binding `inv = ...` in fn & io
    // 2. Bare trailing var `res` in fn
    // 3. Named table columns `tbl items cap 8 (kind, val)` + `tbl_get items 0 val`
    // 4. `if eq ... else ... end` + `buf_set_u8`/`buf_get_u8` with dynamic offsets
    // 5. Additive multi-file `state` + single-file live patch (`ultra swap <sock> patch.ultra`)
    let base_src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext usleep (us:u32) -> i32

state App
reg acc 0..1000 0
tbl items cap 8 (kind, val)
inv acc_ok reg_bound acc >= 0

fn invert_bits (x:i64) -> i64
inv = xor x -1
res = xor inv -1
res

tx PUT_ITEM (id:0..7, k:0..9, v:0..100)
tbl_put items id k v

tx SET_ACC (v:0..1000)
reg_set acc v

io compute_once ()
buf = buf_alloc 16
for_range i 0 4
  v = add i 10
  buf_set_u8 buf i v
end
b2 = buf_get_u8 buf 2
inv = call invert_bits b2
if eq inv 12
  step PUT_ITEM 0 1 77
else
  step PUT_ITEM 0 1 1
end
got = tbl_get items 0 val
step SET_ACC got

io main ()
running = 1
while running
  hotswap_poll
  io_call compute_once
  usleep 10000
end
"#;

    // Single-file component patch: adds a NEW reg to `state App` additively and replaces ONLY
    // `compute_once` (no `io main`!) — must auto-patch without disturbing `main`!
    let patch_src = r#"
state App
reg patched 0..1 0

tx MARK_PATCHED ()
reg_set patched 1

io compute_once ()
step MARK_PATCHED
step SET_ACC 555
"#;

    let base_path = tmp.join("base.ultra");
    let patch_path = tmp.join("patch.ultra");
    let exe = tmp.join("app_ergo");
    let sock = tmp.join("app_ergo.sock");
    std::fs::write(&base_path, base_src).unwrap();
    std::fs::write(&patch_path, patch_src).unwrap();

    let b = Command::new(bin)
        .args(["build", base_path.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        b.status.success(),
        "build ergo failed: {}",
        String::from_utf8_lossy(&b.stderr)
    );

    let mut child = Command::new(&exe)
        .args(["--live", sock.to_str().unwrap()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    for _ in 0..60 {
        if sock.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sock.exists());

    std::thread::sleep(std::time::Duration::from_millis(80));
    let insp1 = Command::new(bin)
        .args(["inspect", sock.to_str().unwrap()])
        .output()
        .unwrap();
    let s1 = String::from_utf8_lossy(&insp1.stdout);
    assert!(s1.contains("acc=77"), "expected acc=77 from named col + buf_u8 + if/else, got: {s1}");

    // Check single component patch against live process (`ultra check --against <sock> patch.ultra`)
    let chk = Command::new(bin)
        .args(["check", "--against", sock.to_str().unwrap(), patch_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check --against failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // Live single-file patch swap (`ultra swap <sock> patch.ultra` auto-detects component patch!)
    let sw = Command::new(bin)
        .args(["swap", sock.to_str().unwrap(), patch_path.to_str().unwrap()])
        .output()
        .unwrap();
    let sw_s = String::from_utf8_lossy(&sw.stdout);
    assert!(
        sw.status.success() && sw_s.contains("OK patched"),
        "single-file live patch failed: {sw_s} {}",
        String::from_utf8_lossy(&sw.stderr)
    );

    std::thread::sleep(std::time::Duration::from_millis(80));
    let insp2 = Command::new(bin)
        .args(["inspect", sock.to_str().unwrap()])
        .output()
        .unwrap();
    let s2 = String::from_utf8_lossy(&insp2.stdout);
    assert!(
        s2.contains("acc=555") && s2.contains("patched=1"),
        "expected live patched state acc=555 & patched=1, got: {s2}"
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_buf_i64_native_and_vm_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_buf64_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Exercises:
    // 1. Native Cranelift io_jit with buf_set_i64 / buf_get_i64 (constant offset, dynamic offset,
    //    negative & out-of-bounds safety, and unrolled zero-init)
    // 2. io_vm fallback (uses reg_set / step so it stays in io_vm) with buf_set_i64 / buf_get_i64
    // 3. Lossless binary + format_module round-trip via `ultra compile` + `ultra unpack`
    let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

state S
reg ans -9223372036854775808..9223372036854775807 0

tx SET (v:i64)
reg_set ans v

io native_kernel (idx)
b = buf_alloc 64
buf_set_i64 b 0 -9000000000000000001
off = shl idx 3
buf_set_i64 b off 1234567890123456789
# Out-of-bounds & negative offsets must safely no-op / return 0
buf_set_i64 b -8 999
buf_set_i64 b 60 999
a = buf_get_i64 b 0
c = buf_get_i64 b off
oob1 = buf_get_i64 b -8
oob2 = buf_get_i64 b 60
s = add a c
s2 = add s oob1
add s2 oob2

io main ()
n = io_call native_kernel 3
b = buf_alloc 32
buf_set_i64 b 8 n
got = buf_get_i64 b 8
step SET got
if eq got -7765432109876543212
  puts "OK_BUF64"
else
  puts "MISMATCH_BUF64"
end
id got
"#;

    let path = tmp.join("buf64.ultra");
    let bin_out = tmp.join("buf64.ulb");
    let unpacked = tmp.join("buf64_unpacked.ultra");
    std::fs::write(&path, src).unwrap();

    let run = Command::new(bin)
        .args(["run", path.to_str().unwrap()])
        .output()
        .unwrap();
    let out_s = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && out_s.contains("OK_BUF64"),
        "expected OK_BUF64 in run output, got: {out_s} {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // Check that native_kernel compiled natively via io_jit (`native:1`)
    let chk = Command::new(bin)
        .args(["check", path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_s = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_s.contains("native:2"),
        "expected native:2 in check output, got: {chk_s}"
    );

    // Round-trip build -> unpack -> run
    let cmp = Command::new(bin)
        .args(["build", path.to_str().unwrap(), "-o", bin_out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        cmp.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&cmp.stderr)
    );
    let unp = Command::new(bin)
        .args(["pull", bin_out.to_str().unwrap(), "-o", unpacked.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(unp.status.success(), "pull exe failed");
    let run2 = Command::new(bin)
        .args(["run", unpacked.to_str().unwrap()])
        .output()
        .unwrap();
    let out2 = String::from_utf8_lossy(&run2.stdout);
    assert!(
        run2.status.success() && out2.contains("OK_BUF64"),
        "unpacked run failed: {out2}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_while_inline_sugar_io_header_validation_and_direct_io_call() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_while_hdr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Inline `while lt i n` + optional `-> i64` on io header + native-to-native direct `io_call`
    let good = r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

io sum_to (n) -> i64
i = 0
acc = 0
while lt i n
  set acc add acc i
  set i add i 1
end
id acc

io batch_sum (k, n) -> i64
total = 0
for_range j 0 k
  v = io_call sum_to n
  set total add total v
end
id total

io main ()
res = io_call batch_sum 4 10
if eq res 180
  puts "OK_WHILE_DIRECT"
else
  puts "FAIL_WHILE_DIRECT"
end
id res
"#;
    let good_path = tmp.join("good.ultra");
    std::fs::write(&good_path, good).unwrap();

    let chk = Command::new(bin)
        .args(["check", good_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_s = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_s.contains("native:3"),
        "expected native:3 (all 3 io routines native), got: {chk_s} {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    let run = Command::new(bin)
        .args(["run", good_path.to_str().unwrap()])
        .output()
        .unwrap();
    let run_s = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && run_s.contains("OK_WHILE_DIRECT"),
        "expected OK_WHILE_DIRECT, got: {run_s} {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // 2. Invalid io header without parens (`io bad_fn a, b`) must fail at parse time cleanly!
    let bad = "io bad_fn a, b\nid 0\n";
    let bad_path = tmp.join("bad.ultra");
    std::fs::write(&bad_path, bad).unwrap();
    let bad_chk = Command::new(bin)
        .args(["check", bad_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bad_err = String::from_utf8_lossy(&bad_chk.stderr);
    assert!(
        !bad_chk.status.success() && bad_err.contains("invalid io header"),
        "expected invalid io header parse error, got: {bad_err}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_char_literals_elif_chains_and_typed_ptr_reads() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_char_elif_ptr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

fn is_lower_a (c:i64) -> i64
eq c 'a'

fn hex_mask (x:i64) -> i64
and x 0xFF

io classify (ch)
res = 0
if eq ch '/'
  set res 1
elif eq ch ' '
  set res 2
else if eq ch '\n'
  set res 3
elif eq ch '\''
  set res 4
else
  set res 9
end
id res

io read_struct_native (p)
v32 = ptr_read_i32 p 0
v64 = ptr_read_i64 p 8
z1 = ptr_read_i32 0 0
z2 = ptr_read_i64 0 0
s = add v32 v64
s2 = add s z1
add s2 z2

io main ()
a = call is_lower_a 'a'
h = call hex_mask 0x1234
c1 = io_call classify '/'
c2 = io_call classify ' '
c3 = io_call classify '\n'
c4 = io_call classify '\''
c5 = io_call classify 'z'
b = buf_alloc 16
buf_set_i32 b 0 -42
buf_set_i64 b 8 1000000000000
nr = io_call read_struct_native b
vr32 = ptr_read_i32 b 0
vr64 = ptr_read_i64 b 8
ok1 = eq a 1
ok2 = eq h 0x34
ok3 = eq c1 1
ok4 = eq c2 2
ok5 = eq c3 3
ok6 = eq c4 4
ok7 = eq c5 9
ok8 = eq nr 999999999958
ok9 = eq vr32 -42
ok10 = eq vr64 1000000000000
all = and ok1 ok2
set all and all ok3
set all and all ok4
set all and all ok5
set all and all ok6
set all and all ok7
set all and all ok8
set all and all ok9
set all and all ok10
if all
  puts "OK_CHAR_ELIF_PTR"
else
  puts "FAIL_CHAR_ELIF_PTR"
end
id all
"#;

    let path = tmp.join("char_elif_ptr.ultra");
    std::fs::write(&path, src).unwrap();

    // 2 fns + 2 pure compute ios (`classify`, `read_struct_native`) => native:4
    let chk = Command::new(bin)
        .args(["check", path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_s = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_s.contains("native:5"),
        "expected native:5 (all 2 fns + 3 ios native), got: {chk_s} {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    let run = Command::new(bin)
        .args(["run", path.to_str().unwrap()])
        .output()
        .unwrap();
    let run_s = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && run_s.contains("OK_CHAR_ELIF_PTR"),
        "expected OK_CHAR_ELIF_PTR, got: {run_s} {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_cli_args_and_ptr_write_native_and_standalone() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_cli_ptrw_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext c_malloc = malloc (n:i64) -> ptr
ext c_free = free (p:ptr) -> void
ext c_write = write (fd:i32, buf:ptr, n:i64) -> i64
ext c_exit = exit (code:i32) -> void

# Pure compute io using ptr_write_{u8,i32,i64} + ptr_read_{u8,i32,i64} -> Cranelift native io_jit!
io fill_and_sum (p) -> i64
ptr_write_u8 p 0 0x41
ptr_write_i32 p 4 -77
ptr_write_i64 p 8 123456789012
a = ptr_read_u8 p 0
b = ptr_read_i32 p 4
c = ptr_read_i64 p 8
s1 = add a b
s2 = add s1 c
id s2

io main ()
n = arg_count
p = c_malloc 32
sum = io_call fill_and_sum p
c_free p
ok_n = eq n 2
a0 = arg_ptr 0
l0 = arg_len 0
a1 = arg_ptr 1
l1 = arg_len 1
c0 = ptr_read_u8 a0 0
c1 = ptr_read_u8 a1 0
ok_a = and (eq l0 2) (eq c0 '-')
ok_b = and (eq l1 3) (eq c1 'f')
ok_s = eq sum 123456789000
all = and ok_n ok_s
all = and all ok_a
all = and all ok_b
if all
  c_write 1 a1 l1
  c_write 1 "\n" 1
  c_exit 0
end
c_exit 1
"#;
    // Note: keep flat SSA without parens in `ok_a`/`ok_b`!
    let src = src
        .replace("ok_a = and (eq l0 2) (eq c0 '-')", "ok_l0 = eq l0 2\nok_c0 = eq c0 '-'\nok_a = and ok_l0 ok_c0")
        .replace("ok_b = and (eq l1 3) (eq c1 'f')", "ok_l1 = eq l1 3\nok_c1 = eq c1 'f'\nok_b = and ok_l1 ok_c1");

    let path = tmp.join("cli_tool.ultra");
    let exe = tmp.join("cli_tool_bin");
    std::fs::write(&path, &src).unwrap();

    let chk = Command::new(bin)
        .args(["check", path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_s = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_s.contains("native:2"),
        "expected native:2 (all 2 ios native), got: {chk_s} {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    let bld = Command::new(bin)
        .args(["build", path.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        bld.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );

    // Standalone binary: passes args cleanly, zero stderr noise, exit 0!
    let run = Command::new(&exe)
        .args(["-i", "foo"])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "foo\n");
    assert_eq!(String::from_utf8_lossy(&run.stderr), "");

    // Wrong args -> exit 1!
    let run_fail = Command::new(&exe)
        .args(["only_one"])
        .output()
        .unwrap();
    assert_eq!(run_fail.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&run_fail.stderr), "");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_first_class_strings_and_parenthesized_io_subexpressions() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_str_parens_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext c_write = write (fd:i32, buf:ptr, n:i64) -> i64
ext c_strlen = strlen (s:ptr) -> i64

# Pure compute io with nested parens in assign, if/elif, while, and for_range -> Cranelift io_jit!
io calc_native (a, b) -> i64
acc = add (mul a 3) (sub b 1)
for_range i 0 (add a 1)
  if and (ge i 1) (lt i 3)
    set acc (add acc (mul i 10))
  elif or (eq i 3) (eq i 4)
    set acc (add acc 1)
  end
end
j = 0
while and (lt j b) (lt acc 100)
  set acc (add acc 2)
  set j (add j 1)
end
id acc

# First-class string literal passed via io_call and bound to a local var
io write_cstr (s) -> i64
n = c_strlen s
c_write 1 s n
id n

io main ()
v = io_call calc_native 3 5
msg = "OK_STR_PARENS:"
io_call write_cstr msg
if and (eq v 54) (eq (ptr_read_u8 "Z!" 0) 'Z')
  io_call write_cstr "PASS\n"
else
  io_call write_cstr "FAIL\n"
end
id v
"#;
    let path = tmp.join("str_parens.ultra");
    std::fs::write(&path, src).unwrap();

    let chk = Command::new(bin)
        .args(["check", path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_s = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_s.contains("native:3"),
        "expected native:3 (all 3 ios native), got: {chk_s} {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    let run = Command::new(bin)
        .args(["run", path.to_str().unwrap()])
        .output()
        .unwrap();
    let run_s = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && run_s.contains("OK_STR_PARENS:PASS"),
        "expected OK_STR_PARENS:PASS, got: {run_s} {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_multi_agent_duplicate_symbol_and_diagnostic_hints() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_diag_dup_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let proj = tmp.join("dup_proj");
    std::fs::create_dir_all(&proj).unwrap();

    // 1. Two files defining the same `io` symbol -> caught at merge with filename!
    std::fs::write(proj.join("a.ultra"), "io helper ()\nid 1\n").unwrap();
    std::fs::write(proj.join("main.ultra"), "io helper ()\nid 2\nio main ()\nio_call helper\n").unwrap();
    let dup = Command::new(bin)
        .args(["check", proj.to_str().unwrap()])
        .output()
        .unwrap();
    let dup_err = String::from_utf8_lossy(&dup.stderr);
    assert!(
        !dup.status.success() && dup_err.contains("main.ultra") && dup_err.contains("duplicate `io` definition `helper`"),
        "expected multi-file duplicate io error, got: {dup_err}"
    );

    // 2. Smart hints for extern alias mismatch and missing `io_call`
    let hint1 = tmp.join("hint_alias.ultra");
    std::fs::write(
        &hint1,
        "extern \"/usr/lib/libSystem.B.dylib\"\next c_strlen = strlen (s:ptr) -> i64\nio main ()\nn = strlen \"hi\"\nid n\n",
    )
    .unwrap();
    let r1 = Command::new(bin)
        .args(["check", hint1.to_str().unwrap()])
        .output()
        .unwrap();
    let e1 = String::from_utf8_lossy(&r1.stderr);
    assert!(
        !r1.status.success() && e1.contains("declared under alias `c_strlen`"),
        "expected alias hint, got: {e1}"
    );

    // Unified direct call syntax: calling an `io` without `io_call` now resolves automatically!
    let unified = tmp.join("unified_io.ultra");
    std::fs::write(
        &unified,
        "io helper (x)\nadd x 1\nio main ()\nv = helper 5\nid v\n",
    )
    .unwrap();
    let r2 = Command::new(bin)
        .args(["check", unified.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r2.status.success(),
        "expected unified io call to pass check, got: {}",
        String::from_utf8_lossy(&r2.stderr)
    );

    let hint3 = tmp.join("hint_txonly.ultra");
    std::fs::write(
        &hint3,
        "state S\nreg x 0..10 0\nio main ()\nreg_set x 5\n",
    )
    .unwrap();
    let r3 = Command::new(bin)
        .args(["check", hint3.to_str().unwrap()])
        .output()
        .unwrap();
    let e3 = String::from_utf8_lossy(&r3.stderr);
    assert!(
        !r3.status.success() && e3.contains("`tx`-only state op"),
        "expected tx-only hint, got: {e3}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_unified_calls_and_const_tables_native_and_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_const_unified_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Uses multi-line `const` table, `const_get`/`const_len` in fn/tx/io (incl. provably non-zero div!),
    // AND unified direct calls (no `call`/`io_call`/`step` prefixes!).
    let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

const LUT = [
  10, 20, 30, 40,
  50
]

state Counter
reg acc 0..1000 0
inv acc_ok reg_bound acc <= 1000

fn safe_div (n:0..1000, i:i64) -> i64
d = const_get LUT i
div n d

tx ADD_LUT (i:0..4)
v = const_get LUT i
reg_set acc (min (add (reg_get acc) v) 1000)

tx TICK_TEN ()
reg_set acc (min (add (reg_get acc) 10) 1000)

io native_sum ()
tot = 0
n = const_len LUT
for_range i -1 7
  set tot (add tot (const_get LUT i))
end
tot

io main ()
ADD_LUT 2
TICK_TEN
a = reg_get acc
q = safe_div 100 1
s = native_sum
if and (eq a 40) (and (eq q 5) (eq s 260))
  puts "CONST_UNIFIED_OK"
else
  puts "CONST_UNIFIED_BAD"
end
"#;
    let p = tmp.join("app.ultra");
    std::fs::write(&p, src).unwrap();

    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("native:3") && chk_out.contains("exhaustive:true"),
        "check failed:\nstdout={chk_out}\nstderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // Build standalone executable -> run -> pull source back -> re-check identical hash!
    let exe = tmp.join("app_bin");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld.status.success(), "build failed: {}", String::from_utf8_lossy(&bld.stderr));

    let run = Command::new(&exe).output().unwrap();
    let out = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && out.contains("CONST_UNIFIED_OK"),
        "expected CONST_UNIFIED_OK, got stdout={out:?} stderr={:?}",
        String::from_utf8_lossy(&run.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "re-check pulled failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_infix_expressions_and_memory_format_intrinsics_native_and_vm() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_infix_intrinsics_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

state S
reg val 0..1000 0
inv val_ok reg_bound val <= 1000

fn poly (x:0..50) -> 0..10000
x * x + 2 * x + 1

tx ADD_CHECKED (d:1..100)
cur = reg_get val
guard cur + d <= 1000
reg_set val (cur + d)

io pure_check (hay, hlen, needle, nlen)
p = mem_find hay hlen needle nlen
eq1 = mem_eq hay hay hlen
p * 10 + eq1

io main ()
buf = buf_alloc 64
n = fmt_i64 -12345 buf 64
parsed = parse_i64 buf n
ok_eq = mem_eq buf "-12345" 6
pos = mem_find "hello_ultralang_world" 21 "ultra" 5
pc = pure_check "abcdef" 6 "cde" 3
ADD_CHECKED 7
ADD_CHECKED 3
tot = 0
i = 0
while i < 5
  if i >= 1 && i <= 3
    tot = tot + i * 2
  end
  i = i + 1
end
left_assoc = 10 - 3 - 2
p3 = poly 3
v = reg_get val
if n == 6 && parsed == -12345 && ok_eq == 1 && pos == 6 && pc == 21 && tot == 12 && left_assoc == 5 && p3 == 16 && v == 10
  puts "INFIX_INTRINSICS_OK"
else
  puts "INFIX_INTRINSICS_BAD"
end
"#;
    let p = tmp.join("app.ultra");
    std::fs::write(&p, src).unwrap();

    // 1. Check (verifies 100% native compilation + exhaustive COI model check).
    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("native:3") && chk_out.contains("exhaustive:true"),
        "check failed:\nstdout={chk_out}\nstderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. Run via `ultra run` (eager 100% native ARM64).
    let run1 = Command::new(bin)
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    let out1 = String::from_utf8_lossy(&run1.stdout);
    assert!(
        run1.status.success() && out1.contains("INFIX_INTRINSICS_OK"),
        "ultra run failed: stdout={out1:?} stderr={:?}",
        String::from_utf8_lossy(&run1.stderr)
    );

    // 3. Build standalone executable (2-tier lazy fast-boot exercising io_vm + native pure_check!).
    let exe = tmp.join("infix_bin");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld.status.success(), "build failed: {}", String::from_utf8_lossy(&bld.stderr));

    let run2 = Command::new(&exe).output().unwrap();
    let out2 = String::from_utf8_lossy(&run2.stdout);
    assert!(
        run2.status.success() && out2.contains("INFIX_INTRINSICS_OK"),
        "standalone failed: stdout={out2:?} stderr={:?}",
        String::from_utf8_lossy(&run2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_typed_structs_dot_fields_compound_assign_and_compile_time_safety() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_structs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

struct Packet (tag:u8, flags:u8, len:i32, payload:i64)

io bump_packet (p:Packet, delta)
  p.len += delta
  p.payload *= 2
  p.payload -= 1

io main ()
  pkt = alloc Packet
  pkt.tag = 7
  pkt.flags = 3
  pkt.len = 10
  pkt.payload = 21
  bump_packet pkt 5
  sz = sizeof Packet
  off_len = offsetof Packet len
  off_pay = offsetof Packet payload
  acc = 0
  acc += pkt.tag + pkt.flags + pkt.len + pkt.payload
  if sz == 16 && off_len == 4 && off_pay == 8 && acc == 66
    puts "STRUCT_AOT_OK"
  else
    puts "STRUCT_AOT_BAD"
  end
"#;
    let p = tmp.join("app.ultra");
    std::fs::write(&p, src).unwrap();

    // 1. Check + Run (JIT native) + Build (AOT Mach-O) + Pull roundtrip
    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );
    let r1 = Command::new(bin)
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r1.status.success() && String::from_utf8_lossy(&r1.stdout).contains("STRUCT_AOT_OK"),
        "run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r1.stdout),
        String::from_utf8_lossy(&r1.stderr)
    );
    let exe = tmp.join("pkt_aot");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        bld.status.success() && String::from_utf8_lossy(&bld.stdout).contains("(aot |"),
        "build aot failed: stdout={} stderr={}",
        String::from_utf8_lossy(&bld.stdout),
        String::from_utf8_lossy(&bld.stderr)
    );
    let r2 = Command::new(&exe).output().unwrap();
    assert!(
        r2.status.success() && String::from_utf8_lossy(&r2.stdout).contains("STRUCT_AOT_OK"),
        "aot run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r2.stdout),
        String::from_utf8_lossy(&r2.stderr)
    );

    // 2. Compile-time safety: unknown field must be rejected naming valid fields!
    let bad = tmp.join("bad.ultra");
    std::fs::write(
        &bad,
        "struct Point (x, y)\nio main ()\np = alloc Point\np.z = 1\n",
    )
    .unwrap();
    let bad_chk = Command::new(bin)
        .args(["check", bad.to_str().unwrap()])
        .output()
        .unwrap();
    let bad_err = String::from_utf8_lossy(&bad_chk.stderr);
    assert!(
        !bad_chk.status.success()
            && bad_err.contains("has no field `z`")
            && bad_err.contains("valid fields: x, y"),
        "expected compile-time unknown field error, got: {bad_err}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v06_simd_arrays_match_and_dead_tx_native_vm_and_aot() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v06_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Build 3 distinct 256-entry LUTs exercising all 3 ARM64 NEON vqtbl4q_u8 dispatch paths:
    //    - WS_LUT (hi_zero: only entries < 64 are 1)
    //    - WORD_LUT (hi_one: entries >= 64 are all 1)
    //    - VOWEL_LUT (general 4-bank: 1s across 0..255)
    let mut ws = [0i64; 256];
    for &b in &[9usize, 10, 11, 12, 13, 32] {
        ws[b] = 1;
    }
    let mut word = [1i64; 256];
    for &b in &[9usize, 10, 11, 12, 13, 32] {
        word[b] = 0;
    }
    let mut vowel = [0i64; 256];
    for &b in b"aeiouAEIOU" {
        vowel[b as usize] = 1;
    }
    vowel[200] = 1;
    let fmt_lut = |arr: &[i64; 256]| {
        arr.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };

    let src = format!(
        r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

state M
reg x 0..10 0
inv ok expr (reg_get x) <= 10

tx INC ()
v = reg_get x
guard v < 10
reg_set x (v + 1)

tx DEAD_NEVER ()
v = reg_get x
guard v > 20
reg_set x 0

const WS_LUT = [{ws}]
const WORD_LUT = [{word}]
const VOWEL_LUT = [{vowel}]

io make_arr (n)
  a = array i64 n
  for i 0 n
    a[i] = i * 3 + 1
  end
  a

io sum_arr (xs:i64[])
  n = arr_len xs
  s = 0
  for i 0 n
    xs[i] += 1; s += xs[i]
  end
  # Out-of-bounds reads must safely return 0 and writes must be no-ops!
  xs[-1] = 999; xs[n] = 999
  s + xs[-1] + xs[n]

io classify (k)
  match k
    0 | 1 => 10
    2 => 20
    3 | 4 | 5 =>
      r = k * 10
      r
    _ => -1
  end

io main ()
  # 1. Bounds-checked typed arrays across call boundaries (return + typed param)
  arr = make_arr 5
  s = sum_arr arr
  # (1+1)+(4+1)+(7+1)+(10+1)+(13+1) = 2+5+8+11+14 = 40
  b8 = array u8 100
  b8[0] = 65; b8[99] = 90; b8[100] = 77
  ok_arr = (s == 40) && (arr_len arr == 5) && (b8[0] == 65) && (b8[99] == 90) && (b8[100] == 0)

  # 2. Match + multi-pattern + wildcard + `;` separator
  ok_match = (classify 0 == 10) && (classify 1 == 10) && (classify 2 == 20) && (classify 4 == 40) && (classify 99 == -1)

  # 3. SIMD byte-stream algebra across >64B buffer (exercises NEON 64B & 16B + tail)
  buf = array u8 200
  pos = 0
  for r 0 18
    buf[pos] = 'a'; buf[pos + 1] = 'l'; buf[pos + 2] = 'p'; buf[pos + 3] = 'h'; buf[pos + 4] = 'a'
    buf[pos + 5] = ' '; buf[pos + 6] = 'b'; buf[pos + 7] = 'e'; buf[pos + 8] = 't'; buf[pos + 9] = 'a'
    buf[pos + 10] = 10
    pos += 11
  end
  buf[198] = 'x'; buf[199] = 200

  nl_pos = mem_find_u8 buf 200 10
  nl_cnt = mem_count_u8 buf 200 10
  ws_cnt = mem_count_class buf 200 WS_LUT
  non_ws = mem_count_class buf 200 WORD_LUT
  vow_cnt = mem_count_class buf 200 VOWEL_LUT
  # Stream mem_count_runs in 2 chunks split mid-word (at byte 3!)
  r1 = mem_count_runs buf 3 WORD_LUT 0
  r2 = mem_count_runs (buf + 3) 197 WORD_LUT (r1 & 1)
  words_stream = (r1 >> 1) + (r2 >> 1)
  words_full = (mem_count_runs buf 200 WORD_LUT 0) >> 1

  # Expected: nl_pos=10, nl_cnt=18, ws_cnt=36, non_ws=164, vow_cnt=18*4+1=73, words=37
  ok_simd = (nl_pos == 10) && (nl_cnt == 18) && (ws_cnt == 36) && (non_ws == 164) && (vow_cnt == 73) && (words_stream == 37) && (words_full == 37)

  if ok_arr && ok_match && ok_simd
    puts "V06_ALL_OK"
    0
  else
    puts "V06_FAIL"
    1
  end
"#,
        ws = fmt_lut(&ws),
        word = fmt_lut(&word),
        vowel = fmt_lut(&vowel),
    );

    let p = tmp.join("v06.ultra");
    std::fs::write(&p, &src).unwrap();

    // 1. Check: must verify exhaustively AND detect provably dead transition `DEAD_NEVER`!
    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success()
            && chk_out.contains("exhaustive:true")
            && chk_out.contains("dead_tx:[DEAD_NEVER]"),
        "expected exhaustive + dead_tx:[DEAD_NEVER], got:\nstdout={chk_out}\nstderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. Run via JIT (`ultra run`)
    let r_jit = Command::new(bin)
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r_jit.status.success() && String::from_utf8_lossy(&r_jit.stdout).contains("V06_ALL_OK"),
        "JIT run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_jit.stdout),
        String::from_utf8_lossy(&r_jit.stderr)
    );

    // 3. Build pure AOT Mach-O/ELF binary (`ultra build`) + execute + `ultra pull` roundtrip!
    let exe = tmp.join("v06_aot");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed:\nstdout={bld_out}\nstderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let r_aot = Command::new(&exe).output().unwrap();
    assert!(
        r_aot.status.success() && String::from_utf8_lossy(&r_aot.stdout).contains("V06_ALL_OK"),
        "AOT run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_aot.stdout),
        String::from_utf8_lossy(&r_aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v07_bytes_builder_hashmap_and_neon_find_class_jit_and_aot() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v07_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 3 LUTs testing all 3 ARM64 NEON vqtbl4q_u8 + ctz paths for mem_find_class:
    //  - DELIM_LUT (hi_zero: '\r'=13, '\n'=10, ':'=58)
    //  - NON_WS_LUT (hi_one: all >= 64 are 1, only spaces/tabs/newlines < 64 are 0)
    //  - JSON_LUT (4-bank general: '{','}',':',',','"', plus byte 210)
    let mut delim = [0i64; 256];
    for &b in &[10usize, 13, 58] {
        delim[b] = 1;
    }
    let mut non_ws = [1i64; 256];
    for &b in &[9usize, 10, 13, 32] {
        non_ws[b] = 0;
    }
    let mut json = [0i64; 256];
    for &b in b"{}[],:\"" {
        json[b as usize] = 1;
    }
    json[210] = 1;
    let fmt_lut = |arr: &[i64; 256]| {
        arr.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };

    let src = format!(
        r#"
extern "/usr/lib/libSystem.B.dylib"
ext puts (s:str) -> i32

const DELIM_LUT = [{delim}]
const NON_WS_LUT = [{non_ws}]
const JSON_LUT = [{json}]

io build_greeting (name_ptr, name_len, code)
  b = bytes_new 16
  bytes_push b "HTTP/1.1 "
  bytes_push_i64 b code
  bytes_push b " "
  bytes_push b name_ptr name_len
  bytes_push_u8 b '!'
  b

io make_db ()
  m = map_new
  map_set m "lang" "ultralang"
  map_set_i64 m "ver" 7
  m

io main ()
  # 1. Auto-growing bytes builder returned across call boundary + bytes_clear
  b = build_greeting "OK" 2 200
  ok_b1 = (bytes_len b == 16) && (mem_eq (bytes_ptr b) "HTTP/1.1 200 OK!" 16 == 1)
  bytes_clear b
  bytes_push b "reused"
  ok_b2 = (bytes_len b == 6) && (mem_eq (bytes_ptr b) "reused" 6 == 1)

  # 2. Safe O(1) hash map returned across call boundary: byte vals, i64 vals, overwrite, delete, rehash
  db = make_db
  ok_m1 = (map_len db == 2) && (map_has db "lang" == 1) && (map_has db "nope" == 0)
  ok_m2 = (map_get_len db "lang" == 9) && (mem_eq (map_get_ptr db "lang") "ultralang" 9 == 1)
  ok_m3 = (map_get_i64 db "ver" -1 == 7) && (map_get_i64 db "missing" -99 == -99) && (map_get_len db "missing" == -1)

  # Stress rehash across 200 distinct dynamic keys + delete half!
  kbuf = bytes_new 32
  for i 0 200
    bytes_clear kbuf; bytes_push kbuf "k_"; bytes_push_i64 kbuf i
    map_set_i64 db (bytes_ptr kbuf) (bytes_len kbuf) (i * i)
  end
  ok_rehash = (map_len db == 202)
  for i 0 100
    bytes_clear kbuf; bytes_push kbuf "k_"; bytes_push_i64 kbuf i
    if (map_get_i64 db (bytes_ptr kbuf) (bytes_len kbuf) -1) != i * i
      ok_rehash = 0
    end
    d = map_del db (bytes_ptr kbuf) (bytes_len kbuf)
    if d != 1
      ok_rehash = 0
    end
  end
  ok_del = ok_rehash && (map_len db == 102) && (map_del db "k_0" == 0)
  map_clear db
  ok_clr = (map_len db == 0) && (map_has db "lang" == 0)

  # 3. mem_copy, mem_set, mem_hash, and ARM64 NEON mem_find_class across all 3 LUT paths
  arr = array u8 128
  mem_set arr ' ' 128
  arr[73] = ':'
  arr[74] = 'x'
  arr[95] = 210
  p1 = mem_find_class arr 128 DELIM_LUT
  p2 = mem_find_class arr 128 NON_WS_LUT
  p3 = mem_find_class (arr + 74) 54 JSON_LUT
  p_miss = mem_find_class arr 50 DELIM_LUT
  # Overlapping mem_copy (memmove)
  mem_copy (arr + 2) (arr + 73) 2
  ok_mem = (p1 == 73) && (p2 == 73) && (p3 == 21) && (p_miss == -1) && (arr[2] == ':') && (arr[3] == 'x')
  h1 = mem_hash "ultralang"
  h2 = mem_hash "ultralang"
  h3 = mem_hash "ultralang!"
  ok_hash = (h1 == h2) && (h1 != h3)

  if ok_b1 && ok_b2 && ok_m1 && ok_m2 && ok_m3 && ok_del && ok_clr && ok_mem && ok_hash
    puts "V07_ALL_OK"
    0
  else
    puts "V07_FAIL"
    1
  end
"#,
        delim = fmt_lut(&delim),
        non_ws = fmt_lut(&non_ws),
        json = fmt_lut(&json),
    );

    let p = tmp.join("v07.ultra");
    std::fs::write(&p, &src).unwrap();

    // 1. Check
    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT run
    let r_jit = Command::new(bin)
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r_jit.status.success() && String::from_utf8_lossy(&r_jit.stdout).contains("V07_ALL_OK"),
        "JIT run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_jit.stdout),
        String::from_utf8_lossy(&r_jit.stderr)
    );

    // 3. Pure AOT Mach-O/ELF binary + pull roundtrip
    let exe = tmp.join("v07_aot");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed:\nstdout={bld_out}\nstderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let r_aot = Command::new(&exe).output().unwrap();
    assert!(
        r_aot.status.success() && String::from_utf8_lossy(&r_aot.stdout).contains("V07_ALL_OK"),
        "AOT run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_aot.stdout),
        String::from_utf8_lossy(&r_aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v08_portable_io_map_iter_and_bce_jit_and_aot() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v08_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let fpath = tmp.join("hello.txt");
    let fpath_s = fpath.to_str().unwrap();

    // ZERO `extern` / `ext` declarations! 100% OS-portable UltraLang v0.8!
    let src = format!(
        r#"
io fill_and_sum (n)
  a = array i64 n
  # Provable BCE: `for i 0 (arr_len a)` eliminates ALL bounds checks!
  len_a = arr_len a
  for i 0 len_a
    a[i] = i * 2 + 1
  end
  s = 0
  for i 0 (arr_len a)
    s += a[i]
  end
  # Out-of-bounds outside BCE loop must STILL be checked and return 0!
  s + a[-1] + a[len_a]

io main ()
  # 1. Portable file_write + file_read (zero extern!)
  rc = file_write "{fpath}" "ultra_v08_file_data"
  data = file_read "{fpath}"
  missing = file_read "{fpath}.nope"
  ok_file = (rc == 0) && (data != 0) && (bytes_len data == 19) && (mem_eq (bytes_ptr data) "ultra_v08_file_data" 19 == 1) && (missing == 0)

  # 2. Dense O(1) indexed map iteration after inserts + swap-remove delete
  m = map_new
  map_set_i64 m "a" 10
  map_set_i64 m "b" 20
  map_set_i64 m "c" 30
  map_del m "b"
  sum_v = 0; sum_kl = 0
  ml = map_len m
  for i 0 ml
    sum_v += map_val_i64 m i
    sum_kl += map_key_len m i
  end
  # Also test byte-value map iteration
  mb = map_new
  map_set mb "k1" "hello"
  map_set mb "k2" "world!"
  ok_map = (ml == 2) && (sum_v == 40) && (sum_kl == 2) && (map_key_len m 99 == -1) && (map_val_len mb 0 + map_val_len mb 1 == 11)

  # 3. Provable BCE array loop (sum of first 100 odd numbers = 100^2 = 10000)
  ok_bce = (fill_and_sum 100 == 10000)

  # 4. Monotonic clock_ns + sleep_us
  t0 = clock_ns
  sleep_us 1000
  t1 = clock_ns
  ok_clk = (t1 > t0)

  if ok_file && ok_map && ok_bce && ok_clk
    io_write 1 "V08_PORTABLE_OK\n"
    0
  else
    io_write 1 "V08_FAIL\n"
    1
  end
"#,
        fpath = fpath_s,
    );

    let p = tmp.join("v08.ultra");
    std::fs::write(&p, &src).unwrap();

    // 1. Check (zero externs!)
    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "expected ext:0 check pass, got:\nstdout={chk_out}\nstderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT run
    let r_jit = Command::new(bin)
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r_jit.status.success() && String::from_utf8_lossy(&r_jit.stdout).contains("V08_PORTABLE_OK"),
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_jit.stdout),
        String::from_utf8_lossy(&r_jit.stderr)
    );

    // 3. AOT Mach-O binary + pull roundtrip
    let exe = tmp.join("v08_aot");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let r_aot = Command::new(&exe).output().unwrap();
    assert!(
        r_aot.status.success() && String::from_utf8_lossy(&r_aot.stdout).contains("V08_PORTABLE_OK"),
        "AOT run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_aot.stdout),
        String::from_utf8_lossy(&r_aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v09_vec_mem_cmp_escape_analysis_and_inline_aot() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v09_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp).unwrap();

    // Exercises:
    //  1. Safe auto-growing `vec` (push beyond initial cap, get/set, OOB safety, pop, clear, ptr)
    //  2. Static escape analysis: `init_bag` allocates `vec_new` + `bytes_new` and stores them
    //     into caller's struct `Bag` — MUST NOT be reclaimed on `init_bag` return!
    //  3. `mem_cmp` lexicographical ordering (`<`, `=`, `>`, prefix tie-break)
    //  4. `# comment // with double slash` lexer hygiene
    let src = r#"
# Test comment // with double-slash inside hash comment!
struct Bag (nums, buf)

io init_bag (b:Bag)
  b.nums = vec_new 4
  b.buf = bytes_new 4
  for i 0 100
    vec_push b.nums (i * 3)
  end
  bytes_push b.buf "hello"
  bytes_push_u8 b.buf '!'

io main ()
  bag = alloc Bag
  init_bag bag

  # Verify escaped handles stayed alive and grew cleanly past initial cap 4
  n = vec_len bag.nums
  v0 = vec_get bag.nums 0
  v99 = vec_get bag.nums 99
  oob = vec_get bag.nums 999
  neg = vec_get bag.nums -1
  vec_set bag.nums 50 7777
  v50 = vec_get bag.nums 50
  popped = vec_pop bag.nums
  n_after = vec_len bag.nums

  # Verify mem_cmp (<, ==, >, prefix)
  c1 = mem_cmp "abc" 3 "abd" 3
  c2 = mem_cmp "abc" 3 "abc" 3
  c3 = mem_cmp "abd" 3 "abc" 3
  c4 = mem_cmp "ab" 2 "abc" 3
  c5 = mem_cmp "abc" 3 "ab" 2

  blen = bytes_len bag.buf
  bok = mem_eq (bytes_ptr bag.buf) "hello!" 6

  ok = (n == 100) && (v0 == 0) && (v99 == 297) && (oob == 0) && (neg == 0) && (v50 == 7777) && (popped == 297) && (n_after == 99) && (c1 == -1) && (c2 == 0) && (c3 == 1) && (c4 == -1) && (c5 == 1) && (blen == 6) && (bok == 1)
  if ok != 0
    io_write 1 "V09_ALL_OK\n"
    0
  else
    io_write 1 "V09_FAIL\n"
    1
  end
"#;

    let p = tmp.join("v09.ultra");
    std::fs::write(&p, src).unwrap();

    // 1. Check (zero externs)
    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "expected ext:0 check pass, got:\nstdout={chk_out}\nstderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT run
    let r_jit = Command::new(bin)
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r_jit.status.success() && String::from_utf8_lossy(&r_jit.stdout).contains("V09_ALL_OK"),
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_jit.stdout),
        String::from_utf8_lossy(&r_jit.stderr)
    );

    // 3. AOT Mach-O binary + pull roundtrip
    let exe = tmp.join("v09_aot");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let r_aot = Command::new(&exe).output().unwrap();
    assert!(
        r_aot.status.success() && String::from_utf8_lossy(&r_aot.stdout).contains("V09_ALL_OK"),
        "AOT run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_aot.stdout),
        String::from_utf8_lossy(&r_aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v010_vec_indexing_sort_trunc_str_eq_inline_if_and_bce_jit_and_aot() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v010_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp).unwrap();

    // Exercises all v0.10 features in zero-extern (`ext:0`) JIT + AOT + `ultra pull`:
    //  1. First-class `vec` indexing `v[i]`, `v[i] = x`, `v[i] += x` on locals & `v:vec` params
    //  2. `vec_sort`, `vec_trunc`, inline `vec_pop`, and provable `vec` BCE (`for i 0 (vec_len v)`)
    //  3. Short-circuiting `str_eq ptr len "lit"`, auto-length `mem_cmp`/`mem_cmp_ci`/`mem_find`
    //  4. Short-circuiting inline `if <cond> then <a> [elif ...] else <b> end` expressions
    let src = r#"
lut NON_WS = ~[' ', '\t', '\n', '\r']
lut DIGITS = ['0'..'9']
const HEX_CH = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f']

io sum_vec (v:vec) -> i64
  s = 0
  n = vec_len v
  for i 0 n
    s += v[i]
  end
  s

io classify (x) -> i64
  if x < 0 then -1 elif x == 0 then 0 else 1 end

io main ()
  v = vec_new 8
  vec_push v 40; vec_push v -5; vec_push v 100; vec_push v 10; vec_push v 40
  v[0] += 2
  vec_sort v
  # Sorted: [-5, 10, 40, 42, 100]
  s_all = sum_vec v
  vec_trunc v 3
  # Truncated: [-5, 10, 40] -> sum = 45
  s_tr = sum_vec v
  p_last = vec_pop v
  # Now [-5, 10], p_last = 40

  # Short-circuiting inline if (safe on null pointer!)
  null_p = 0
  safe_r = if null_p != 0 then (ptr_read_u8 null_p 0) else 99 end
  c_neg = classify -7; c_z = classify 0; c_pos = classify 8

  # Short-circuiting str_eq + auto-length mem_cmp / mem_cmp_ci / mem_find
  s = "HelloWorld"
  se1 = str_eq s 10 "HelloWorld"
  se2 = str_eq s 5 "Hello"
  se3 = str_eq s 5 "HelloWorld"
  ci0 = mem_cmp_ci s 10 "helloworld"
  ci1 = mem_cmp_ci "Beta" 4 "alpha"
  mf = mem_find s 10 "World"

  # v0.11: 1-line lut + const char literals + unary -(expr) + v:vec = expr cast
  neg_p = -(s_tr + 5)
  v2:vec = v
  v2_sum = v2[0] + v2[1]
  hit_ws = mem_find_class "   abc" 6 NON_WS
  hit_d = mem_find_class "abc7def" 7 DIGITS
  hex_a = const_get HEX_CH 10

  # v0.12: map_sort (modes 0=key asc, 1=key desc, 2=val_i64 asc, 3=val_i64 desc) + hash index integrity
  m = map_new
  map_set_i64 m "pear" 2
  map_set_i64 m "apple" 5
  map_set_i64 m "banana" 2
  map_sort m 0
  ms0 = str_eq (map_key_ptr m 0) (map_key_len m 0) "apple"
  ms1 = str_eq (map_key_ptr m 2) (map_key_len m 2) "pear"
  map_sort m 1
  ms2 = str_eq (map_key_ptr m 0) (map_key_len m 0) "pear"
  map_sort m 2
  ms3 = str_eq (map_key_ptr m 0) (map_key_len m 0) "banana"
  ms4 = str_eq (map_key_ptr m 1) (map_key_len m 1) "pear"
  map_sort m 3
  ms5 = str_eq (map_key_ptr m 0) (map_key_len m 0) "apple"
  ms6 = str_eq (map_key_ptr m 1) (map_key_len m 1) "banana"
  ms_lu = map_get_i64 m "pear" -1

  ok = (s_all == 187) && (s_tr == 45) && (p_last == 40) && (vec_len v == 2) && (safe_r == 99) && (c_neg == -1) && (c_z == 0) && (c_pos == 1) && (se1 == 1) && (se2 == 1) && (se3 == 0) && (ci0 == 0) && (ci1 == 1) && (mf == 5) && (neg_p == -50) && (v2_sum == 5) && (hit_ws == 3) && (hit_d == 3) && (hex_a == 'a') && (ms0 == 1) && (ms1 == 1) && (ms2 == 1) && (ms3 == 1) && (ms4 == 1) && (ms5 == 1) && (ms6 == 1) && (ms_lu == 2)
  if ok != 0
    io_write 1 "V010_ALL_OK\n"
    0
  else
    io_write 1 "V010_FAIL\n"
    1
  end
"#;

    let p = tmp.join("v010.ultra");
    std::fs::write(&p, src).unwrap();

    // 1. Check (zero externs)
    let chk = Command::new(bin)
        .args(["check", p.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "expected ext:0 check pass, got:\nstdout={chk_out}\nstderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT run
    let r_jit = Command::new(bin)
        .args(["run", p.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        r_jit.status.success() && String::from_utf8_lossy(&r_jit.stdout).contains("V010_ALL_OK"),
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_jit.stdout),
        String::from_utf8_lossy(&r_jit.stderr)
    );

    // 3. AOT binary + pull roundtrip
    let exe = tmp.join("v010_aot");
    let bld = Command::new(bin)
        .args(["build", p.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let r_aot = Command::new(&exe).output().unwrap();
    assert!(
        r_aot.status.success() && String::from_utf8_lossy(&r_aot.stdout).contains("V010_ALL_OK"),
        "AOT run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&r_aot.stdout),
        String::from_utf8_lossy(&r_aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v013_early_return_continue_and_static_undefined_var_check() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v013_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let src_path = tmp.join("main.ultra");
    let exe_path = tmp.join("v013_exe");

    let src = r#"
io make_buf_early (flag)
  b = bytes_new 16
  bytes_push b "early"
  if flag != 0
    return b
  end
  bytes_push b "_late"
  b

io sum_odds_until (limit, stop)
  acc = 0
  for i 0 limit
    if (i % 2) == 0
      continue
    end
    if i >= stop
      return acc
    end
    acc += i
  end
  acc

io while_skip (n)
  i = 0
  s = 0
  while i < n
    i += 1
    if i == 3
      continue
    end
    if i == 6
      return s
    end
    s += i
  end
  return

io main ()
  b1 = make_buf_early 1
  b2 = make_buf_early 0
  s1 = sum_odds_until 20 8
  s2 = while_skip 10
  s3 = while_skip 2
  ok1 = str_eq (bytes_ptr b1) (bytes_len b1) "early"
  ok2 = str_eq (bytes_ptr b2) (bytes_len b2) "early_late"
  ok = (ok1 == 1) && (ok2 == 1) && (s1 == 16) && (s2 == 12) && (s3 == 0)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 (bytes_ptr out) (bytes_len out)
"#;
    std::fs::write(&src_path, src).unwrap();

    let run_out = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "JIT run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "1");

    let build_out = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "AOT build failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let aot_out = Command::new(&exe_path).output().unwrap();
    assert!(aot_out.status.success());
    assert_eq!(String::from_utf8_lossy(&aot_out.stdout).trim(), "1");

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    // Negative compile-time checks: undefined variable + `continue` outside loop!
    let bad_var = tmp.join("bad_var.ultra");
    std::fs::write(&bad_var, "io main ()\n  x = bogus_undeclared_var + 1\n  x\n").unwrap();
    let bad_var_out = Command::new(bin)
        .args(["check", bad_var.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!bad_var_out.status.success(), "must reject undefined variable");
    assert!(
        String::from_utf8_lossy(&bad_var_out.stderr).contains("undefined variable `bogus_undeclared_var`"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad_var_out.stderr)
    );

    let bad_cont = tmp.join("bad_cont.ultra");
    std::fs::write(&bad_cont, "io main ()\n  continue\n").unwrap();
    let bad_cont_out = Command::new(bin)
        .args(["check", bad_cont.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!bad_cont_out.status.success(), "must reject continue outside loop");
    assert!(
        String::from_utf8_lossy(&bad_cont_out.stderr).contains("outside of a loop"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad_cont_out.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v014_portable_exit_and_tx_guard_unary_desugaring() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v014_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Zero-extern portable `exit 42` in both JIT and AOT + `ultra pull` roundtrip!
    let exit_src = tmp.join("exit42.ultra");
    let exit_exe = tmp.join("exit42_exe");
    std::fs::write(
        &exit_src,
        "io main ()\n  x = 40 + 2\n  exit x\n",
    )
    .unwrap();
    let chk = Command::new(bin)
        .args(["check", exit_src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success() && String::from_utf8_lossy(&chk.stdout).contains("ext:0"),
        "check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );
    let r_jit = Command::new(bin)
        .args(["run", exit_src.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(r_jit.status.code(), Some(42), "JIT exit code mismatch");
    let bld = Command::new(bin)
        .args(["build", exit_src.to_str().unwrap(), "-o", exit_exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld.status.success(), "AOT build failed: {}", String::from_utf8_lossy(&bld.stderr));
    let r_aot = Command::new(&exit_exe).output().unwrap();
    assert_eq!(r_aot.status.code(), Some(42), "AOT exit code mismatch");

    // 2. Concise `tx` `guard !has`, `guard !(tbl_has ...)`, `guard tbl_has ...`, `guard reg_get ... >= ...`,
    //    and `fn` unary `!x` / `-x` desugar with bit-identical BLAKE3 hashes!
    let sugar_src = r#"
state S
reg bal 0..100 50
tbl users cap 8 (active)
inv nonneg reg_bound bal >= 0

fn neg_and_not (x:0..10, f:b1) -> i64
  a = -x
  b = !f
  a + b

tx ADD (id:0..7, amt:1..10)
  guard !(tbl_has users id)
  guard reg_get bal >= amt
  tbl_put users id 1
  reg_set bal (reg_get bal - amt)
  1

tx DEL (id:0..7)
  guard tbl_has users id
  tbl_del users id
  1
"#;
    let flat_src = r#"
state S
reg bal 0..100 50
tbl users cap 8 (active)
inv nonneg reg_bound bal >= 0

fn neg_and_not (x:0..10, f:b1) -> i64
  a = neg x
  b = not f
  add a b

tx ADD (id:0..7, amt:1..10)
  t0 = tbl_has users id
  t1 = not t0
  guard t1
  t2 = reg_get bal
  t3 = ge t2 amt
  guard t3
  tbl_put users id 1
  t4 = reg_get bal
  t5 = sub t4 amt
  reg_set bal t5
  id 1

tx DEL (id:0..7)
  t0 = tbl_has users id
  guard t0
  tbl_del users id
  id 1
"#;
    let m_sugar = ultra_ir::parser::parse_module(sugar_src).expect("parse sugar");
    let m_flat = ultra_ir::parser::parse_module(flat_src).expect("parse flat");
    assert_eq!(
        m_sugar.content_hash(),
        m_flat.content_hash(),
        "guard/unary sugar must preserve canonical BLAKE3 content hash"
    );

    let p_sugar = tmp.join("sugar.ultra");
    std::fs::write(&p_sugar, sugar_src).unwrap();
    let chk_s = Command::new(bin)
        .args(["check", p_sugar.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk_s.status.success() && String::from_utf8_lossy(&chk_s.stdout).contains("exhaustive:true"),
        "sugar check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&chk_s.stdout),
        String::from_utf8_lossy(&chk_s.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v015_file_append_io_read_all_and_map_add_i64() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v015_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let log_path = tmp.join("app.log");
    let src_path = tmp.join("main.ultra");
    let exe_path = tmp.join("v015_exe");
    let src = r#"
io main ()
  p = arg_ptr 0
  pl = arg_len 0
  r1 = file_write p pl "hello" 5
  r2 = file_append p pl "_world" 6
  fb = file_read p pl
  stdin_b = io_read_all 0

  m = map_new
  v1 = map_add_i64 m "alpha" 10
  v2 = map_add_i64 m "alpha" 5
  v3 = map_add_i64 m "beta" -3
  map_sort m 3
  top_is_alpha = str_eq (map_key_ptr m 0) (map_key_len m 0) "alpha"

  ok_f = str_eq (bytes_ptr fb) (bytes_len fb) "hello_world"
  ok_s = str_eq (bytes_ptr stdin_b) (bytes_len stdin_b) "from_stdin_123"
  h_long = mem_hash "0123456789abcdef_payload_check"
  ok = (r1 == 0) && (r2 == 0) && (ok_f == 1) && (ok_s == 1) && (v1 == 10) && (v2 == 15) && (v3 == -3) && (top_is_alpha == 1)
  out = bytes_new 64
  bytes_push_i64 out ok
  bytes_push_u8 out ' '
  bytes_push_i64 out h_long
  bytes_push_u8 out '\n'
  io_write 1 (bytes_ptr out) (bytes_len out)
"#;
    std::fs::write(&src_path, src).unwrap();

    // 1. JIT run with piped stdin
    let mut child = Command::new(bin)
        .args(["run", src_path.to_str().unwrap(), "--", log_path.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child.stdin.as_mut().unwrap().write_all(b"from_stdin_123").unwrap();
    }
    let jit_out = child.wait_with_output().unwrap();
    let jit_str = String::from_utf8_lossy(&jit_out.stdout).trim().to_string();
    assert!(
        jit_out.status.success() && jit_str.starts_with("1 "),
        "JIT failed: stdout={jit_str} stderr={}",
        String::from_utf8_lossy(&jit_out.stderr)
    );

    // 2. AOT build + run with piped stdin + exact JIT/AOT hash parity + pull roundtrip
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld.status.success(), "AOT build failed: {}", String::from_utf8_lossy(&bld.stderr));
    let mut child2 = Command::new(&exe_path)
        .arg(log_path.to_str().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child2.stdin.as_mut().unwrap().write_all(b"from_stdin_123").unwrap();
    }
    let aot_out = child2.wait_with_output().unwrap();
    let aot_str = String::from_utf8_lossy(&aot_out.stdout).trim().to_string();
    assert!(
        aot_out.status.success() && aot_str == jit_str,
        "AOT failed or hash diverged: jit={jit_str} aot={aot_str} stderr={}",
        String::from_utf8_lossy(&aot_out.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v017_for_lines_and_for_split_nested_continue_break() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v017_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io main ()
  # 1. Nested for_lines (bytes handle) + for_split (ptr, len, delim) + continue + break
  b = bytes_new 128
  bytes_push b "alpha,10,20\n#skip,999\n\nbeta,5,15\nSTOP,100\ngamma,50\n"
  m = map_new
  nlines = 0
  for_lines lp ll in b
    nlines += 1
    if ll == 0 || (ptr_read_u8 lp 0) == '#'
      continue
    end
    col = 0
    kp = 0
    kl = 0
    stop = 0
    for_split fp fl in lp ll ','
      if col == 0
        if (str_eq fp fl "STOP") != 0
          stop = 1
          break
        end
        kp = fp; kl = fl
      else
        map_add_i64 m kp kl (parse_i64 fp fl)
      end
      col += 1
    end
    if stop != 0
      break
    end
  end

  # 2. Empty bytes + no-trailing-newline slice (ptr, len) form
  empty = bytes_new 8
  ecnt = 0
  for_lines ep el in empty
    ecnt += 1
  end
  no_nl = bytes_new 32
  bytes_push no_nl "x:y:z"
  parts = 0
  for_split pp pl in no_nl ':'
    parts += pl
  end

  va = map_get_i64 m "alpha" 0
  vb = map_get_i64 m "beta" 0
  vg = map_get_i64 m "gamma" -1
  ok = (nlines == 5) && (va == 30) && (vb == 20) && (vg == -1) && (ecnt == 0) && (parts == 3)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 (bytes_ptr out) (bytes_len out)
"#;

    let src_path = tmp.join("v017.ultra");
    let exe_path = tmp.join("v017_bin");
    std::fs::write(&src_path, src).unwrap();

    // 1. Check + JIT run
    let chk = Command::new(bin).args(["check", src_path.to_str().unwrap()]).output().unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));
    let jit = Command::new(bin).args(["run", src_path.to_str().unwrap()]).output().unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 2. AOT build + run + pull roundtrip
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld.status.success(), "AOT build failed: {}", String::from_utf8_lossy(&bld.stderr));
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin).args(["check", pulled.to_str().unwrap()]).output().unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v018_dir_list_path_stat_and_env_get() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v018_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let tree = tmp.join("tree");
    let sub = tree.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(tree.join("a.txt"), b"hello").unwrap();
    std::fs::write(sub.join("b.txt"), b"1234567890").unwrap();

    let src = r#"
io main ()
  root_p = arg_ptr 0
  root_l = arg_len 0
  st_dir = path_stat root_p root_l
  st_miss = path_stat "/definitely_nonexistent_ultra_v018_path"

  # Build "<root>/a.txt" and stat it
  pb = bytes_new 128
  bytes_push pb root_p root_l
  bytes_push pb "/a.txt"
  st_file = path_stat (bytes_ptr pb) (bytes_len pb)

  # List root directory using dir_list + dir_list_typed + for_lines
  dl = dir_list root_p root_l
  saw_a = 0
  saw_sub = 0
  cnt = 0
  for_lines np nl in dl
    cnt += 1
    if (str_eq np nl "a.txt") != 0; saw_a = 1; end
    if (str_eq np nl "sub") != 0; saw_sub = 1; end
  end
  dt = dir_list_typed root_p root_l
  saw_tf = 0
  saw_td = 0
  for_lines lp ll in dt
    if (str_eq lp ll "f\ta.txt") != 0; saw_tf = 1; end
    if (str_eq lp ll "d\tsub") != 0; saw_td = 1; end
  end

  # Portable env_get (set + unset)
  ev = env_get "ULTRA_V018_TOKEN"
  ev_ok = (ev != 0) && (str_eq (bytes_ptr ev) (bytes_len ev) "ok_42") != 0
  ev_miss = env_get "ULTRA_V018_UNSET_999"

  ok = (st_dir == -2) && (st_miss == -1) && (st_file == 5) && (cnt == 2) && (saw_a == 1) && (saw_sub == 1) && (saw_tf == 1) && (saw_td == 1) && (ev_ok == 1) && (ev_miss == 0)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 (bytes_ptr out) (bytes_len out)
"#;

    let src_path = tmp.join("v018.ultra");
    let exe_path = tmp.join("v018_bin");
    std::fs::write(&src_path, src).unwrap();

    let chk = Command::new(bin).args(["check", src_path.to_str().unwrap()]).output().unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));

    // 1. JIT run
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap(), "--", tree.to_str().unwrap()])
        .env("ULTRA_V018_TOKEN", "ok_42")
        .env_remove("ULTRA_V018_UNSET_999")
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 2. AOT build + run + pull roundtrip
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(bld.status.success(), "AOT build failed: {}", String::from_utf8_lossy(&bld.stderr));
    let aot = Command::new(&exe_path)
        .arg(tree.to_str().unwrap())
        .env("ULTRA_V018_TOKEN", "ok_42")
        .env_remove("ULTRA_V018_UNSET_999")
        .output()
        .unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin).args(["check", pulled.to_str().unwrap()]).output().unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v021_portable_regex_compile_match_find() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v021_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io make_re () -> i64
  # Escaping regex handle must survive frame reclamation!
  re_compile "[0-9]+" 1

io main ()
  r_num = make_re
  r_ci = re_compile "hello[[:space:]]+world" 3
  r_lit = re_compile "needle" 1
  r_neg = re_compile "[^0-9]+" 1
  r_bad = re_compile "[unclosed" 1

  m1 = re_match r_num "abc 4291 xyz"
  m2 = re_match r_num "no digits here"
  m3 = re_match r_ci "Say HELLO   WoRLd!"
  m4 = re_match r_lit "haystack needle end"
  m5 = re_match r_lit "haystack missing"
  s_neg = re_find r_neg "123abc456"
  sn_st = s_neg >> 32
  sn_ml = s_neg & 0xFFFFFFFF

  span = re_find r_num "abc 4291 xyz"
  st = span >> 32
  ml = span & 0xFFFFFFFF
  miss = re_find r_num "only letters"

  # Slice form (non-NUL-terminated sub-slice inside larger buffer!)
  b = bytes_new 32
  bytes_push b "xx987yy"
  s2 = re_find r_num ((bytes_ptr b) + 1) 4
  st2 = s2 >> 32
  ml2 = s2 & 0xFFFFFFFF

  ok = (r_num != 0) && (r_ci != 0) && (r_lit != 0) && (r_neg != 0) && (r_bad == 0) && (m1 == 1) && (m2 == 0) && (m3 == 1) && (m4 == 1) && (m5 == 0) && (sn_st == 3) && (sn_ml == 3) && (st == 4) && (ml == 4) && (miss == -1) && (st2 == 1) && (ml2 == 3)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 (bytes_ptr out) (bytes_len out)
"#;

    let src_path = tmp.join("v021.ultra");
    let exe_path = tmp.join("v021_bin");
    std::fs::write(&src_path, src).unwrap();

    let chk = Command::new(bin).args(["check", src_path.to_str().unwrap()]).output().unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));

    // 1. JIT run
    let jit = Command::new(bin).args(["run", src_path.to_str().unwrap()]).output().unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 2. AOT build + run + pull roundtrip
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin).args(["check", pulled.to_str().unwrap()]).output().unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v025_slice_str_eq_and_bytes_handle_shorthands() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v025_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io make_chunk () -> i64
  c = bytes_new 16
  bytes_push c "_world"
  c

io main ()
  # 1. 5-token `str_eq p1 l1 p2 l2` (equal, unequal content, unequal lengths, empty/null slices)
  a = bytes_new 16
  bytes_push a "hello"
  b = bytes_new 16
  bytes_push b "hello"
  c = bytes_new 16
  bytes_push c "hxllo"
  d = bytes_new 16
  bytes_push d "hello!"
  e1 = bytes_new 8
  e2 = bytes_new 8

  eq_same = str_eq (bytes_ptr a) (bytes_len a) (bytes_ptr b) (bytes_len b)
  eq_diff = str_eq (bytes_ptr a) (bytes_len a) (bytes_ptr c) (bytes_len c)
  eq_len  = str_eq (bytes_ptr a) (bytes_len a) (bytes_ptr d) (bytes_len d)
  eq_emp  = str_eq (bytes_ptr e1) (bytes_len e1) (bytes_ptr e2) (bytes_len e2)
  eq_null = str_eq 0 0 0 0
  eq_n0   = str_eq 0 0 (bytes_ptr a) 0
  eq_ne1  = str_eq 0 0 (bytes_ptr a) (bytes_len a)
  eq_ne2  = str_eq (bytes_ptr a) (bytes_len a) 0 0

  # Inside `if (str_eq p1 l1 p2 l2) != 0` and bare `if str_eq p1 l1 p2 l2`
  cond_ok = 0
  if (str_eq (bytes_ptr a) (bytes_len a) (bytes_ptr b) (bytes_len b)) != 0
    if str_eq 0 0 0 0
      cond_ok = 1
    end
  end
  if (str_eq (bytes_ptr a) (bytes_len a) (bytes_ptr d) (bytes_len d)) != 0
    cond_ok = 0
  end

  # 2. `bytes_push dst src_bytes` (non-empty handle, empty handle, paren call handle, literal)
  dst = bytes_new 32
  bytes_push dst a
  bytes_push dst e1
  bytes_push dst (make_chunk)
  bytes_push dst "!"
  bp_ok = str_eq (bytes_ptr dst) (bytes_len dst) "hello_world!"

  # 3. `io_write fd src_bytes` in BOTH statement and expression positions (+ empty bytes handle)
  s1 = bytes_new 16
  bytes_push s1 "STMT:"
  io_write 1 s1

  s2 = bytes_new 16
  bytes_push s2 "EXPR:"
  n2 = io_write 1 s2

  n0 = io_write 1 e1

  s3 = bytes_new 16
  bytes_push s3 "VAL="
  w3_ok = (io_write 1 s3) == 4

  ok = (eq_same == 1) && (eq_diff == 0) && (eq_len == 0) && (eq_emp == 1) && (eq_null == 1) && (eq_n0 == 1) && (eq_ne1 == 0) && (eq_ne2 == 0) && (cond_ok == 1) && (bp_ok == 1) && (n2 == 5) && (n0 == 0) && (w3_ok == 1)
  res = bytes_new 8
  bytes_push_i64 res ok
  bytes_push_u8 res '\n'
  io_write 1 res
"#;

    let src_path = tmp.join("v025.ultra");
    let exe_path = tmp.join("v025_bin");
    std::fs::write(&src_path, src).unwrap();

    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));

    // 1. JIT run (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    let jit_out = String::from_utf8_lossy(&jit.stdout);
    assert!(
        jit.status.success() && jit_out == "STMT:EXPR:VAL=1\n",
        "JIT failed: stdout={jit_out:?} stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );

    // 2. Native AOT (`ultra build`, asserting `(aot |`) + run + pull roundtrip
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    let aot_out = String::from_utf8_lossy(&aot.stdout);
    assert!(
        aot.status.success() && aot_out == "STMT:EXPR:VAL=1\n",
        "AOT failed: stdout={aot_out:?} stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v026_bytes_handle_polymorphism() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v026_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let tree = tmp.join("tree");
    let sub = tree.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let lit_file = tmp.join("lit_data.txt");

    let src = format!(
        r#"
io main ()
  dir_buf = bytes_new 128
  bytes_push dir_buf (arg_ptr 0) (arg_len 0)

  path_buf = bytes_new 128
  bytes_push path_buf dir_buf
  bytes_push path_buf "/note.txt"

  data_buf = bytes_new 32
  bytes_push data_buf "hello_v026"

  # 1. file_write & file_append with bytes handles in BOTH statement and expression positions
  file_write path_buf data_buf
  rc_app = file_append path_buf "!"
  extra = bytes_new 8
  bytes_push extra "_ok"
  file_append path_buf extra

  # Also test "lit" + data_buf and path_buf + "lit" forms
  rc_lit1 = file_write "{lit_file}" data_buf
  rc_lit2 = file_append "{lit_file}" extra
  lit_path = bytes_new 128
  bytes_push lit_path "{lit_file}"
  f_lit = file_read lit_path
  lit_ok = (rc_lit1 == 0) && (rc_lit2 == 0) && (f_lit != 0) && (str_eq (bytes_ptr f_lit) (bytes_len f_lit) "hello_v026_ok") != 0

  # 2. file_read path_buf (RHS) + path_stat in RHS and inline expression
  f = file_read path_buf
  read_ok = (f != 0) && (str_eq (bytes_ptr f) (bytes_len f) "hello_v026!_ok") != 0
  st_file = path_stat path_buf
  st_ok = (st_file == 14) && ((path_stat dir_buf) == -2)

  # 3. dir_list dir_buf and dir_list_typed dir_buf
  dl = dir_list dir_buf
  saw_note = 0
  saw_sub = 0
  for_lines np nl in dl
    if (str_eq np nl "note.txt") != 0; saw_note = 1; end
    if (str_eq np nl "sub") != 0; saw_sub = 1; end
  end
  dt = dir_list_typed dir_buf
  saw_tn = 0
  saw_ts = 0
  for_lines lp ll in dt
    if (str_eq lp ll "f\tnote.txt") != 0; saw_tn = 1; end
    if (str_eq lp ll "d\tsub") != 0; saw_ts = 1; end
  end
  dir_ok = (saw_note == 1) && (saw_sub == 1) && (saw_tn == 1) && (saw_ts == 1)

  # 4. env_get env_buf (set & unset)
  env_buf = bytes_new 32
  bytes_push env_buf "ULTRA_V026_KEY"
  ev = env_get env_buf
  miss_buf = bytes_new 32
  bytes_push miss_buf "ULTRA_V026_MISSING_KEY"
  ev_ok = (ev != 0) && (str_eq (bytes_ptr ev) (bytes_len ev) "poly_ok") != 0 && ((env_get miss_buf) == 0)

  # 5. re_compile pat_buf 1 (plus default flags, re_match/re_find with bytes handle)
  pat_buf = bytes_new 32
  bytes_push pat_buf "[a-z]+_v[0-9]+"
  re1 = re_compile pat_buf 1
  re2 = re_compile pat_buf
  m1 = re_match re1 f
  sp = re_find re2 f
  st = sp >> 32
  ml = sp & 0xFFFFFFFF
  re_ok = (re1 != 0) && (re2 != 0) && (m1 == 1) && (st == 0) && (ml == 10)

  # 6. Statement form `file_write path_buf "lit"` + re-read check
  rc_ow = file_write path_buf "final"
  f2 = file_read path_buf
  ow_ok = (rc_ow == 0) && (f2 != 0) && (str_eq (bytes_ptr f2) (bytes_len f2) "final") != 0

  ok = (rc_app == 0) && (lit_ok == 1) && (read_ok == 1) && (st_ok == 1) && (dir_ok == 1) && (ev_ok == 1) && (re_ok == 1) && (ow_ok == 1)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#,
        lit_file = lit_file.to_str().unwrap(),
    );

    let src_path = tmp.join("v026.ultra");
    let exe_path = tmp.join("v026_bin");
    std::fs::write(&src_path, &src).unwrap();

    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));

    // 1. JIT run (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap(), "--", tree.to_str().unwrap()])
        .env("ULTRA_V026_KEY", "poly_ok")
        .env_remove("ULTRA_V026_MISSING_KEY")
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 2. Native AOT (`ultra build`, asserting `(aot |`) + run + pull roundtrip
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path)
        .arg(tree.to_str().unwrap())
        .env("ULTRA_V026_KEY", "poly_ok")
        .env_remove("ULTRA_V026_MISSING_KEY")
        .output()
        .unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pl.status.success(), "pull failed: {}", String::from_utf8_lossy(&pl.stderr));
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk2.status.success(), "pulled re-check failed: {}", String::from_utf8_lossy(&chk2.stderr));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v027_regex_multilit_and_icase_fast_paths() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v027_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io main ()
  # 1. Case-insensitive pure literal (re_compile "Needle" 3)
  re_ic = re_compile "Needle" 3
  sp1 = re_find re_ic "haystack with nEeDlE inside"
  ic1 = (re_ic != 0) && ((sp1 >> 32) == 14) && ((sp1 & 0xFFFFFFFF) == 6)
  # Long haystack (> 32B) to exercise NEON 32B/16B path + tail
  sp1_long = re_find re_ic "0123456789abcdef0123456789abcdef0123456789NEEDLE_tail"
  ic2 = ((sp1_long >> 32) == 42) && ((sp1_long & 0xFFFFFFFF) == 6)
  # Non-letter first byte icase literal (memchr path)
  re_ic_dig = re_compile "42AbC" 3
  sp1_dig = re_find re_ic_dig "xxxxxxxxxxxxxxxxxxxx42aBc_end"
  ic3 = (re_ic_dig != 0) && ((sp1_dig >> 32) == 20) && ((sp1_dig & 0xFFFFFFFF) == 5)
  # No-match and short-haystack (< lit_len) edge cases
  ic_miss = (re_find re_ic "no match anywhere in this long line of text 0123456789") == -1
  ic_short = (re_find re_ic "need") == -1 && (re_find re_ic "") == -1 && (re_match re_ic "ne") == 0
  ok_ic = (ic1 == 1) && (ic2 == 1) && (ic3 == 1) && (ic_miss == 1) && (ic_short == 1)

  # 2. Multi-literal ERE CS (CRITICAL|FATAL|PANIC) — 3 distinct first bytes
  re_alt = re_compile "CRITICAL|FATAL|PANIC" 1
  sp_c = re_find re_alt "2026-01-01 INFO ok; 2026-01-01 CRITICAL disk full"
  sp_f = re_find re_alt "2026-01-01 00:00:00.0000000000000000 FATAL crash"
  sp_p = re_find re_alt "short PANIC!"
  alt_cs_miss = (re_find re_alt "2026-01-01 fatal panic critical lowercase only") == -1
  alt_short = (re_find re_alt "FATA") == -1 && (re_find re_alt "") == -1
  ok_alt = (re_alt != 0) && ((sp_c >> 32) == 31) && ((sp_c & 0xFFFFFFFF) == 8) && ((sp_f >> 32) == 37) && ((sp_f & 0xFFFFFFFF) == 5) && ((sp_p >> 32) == 6) && ((sp_p & 0xFFFFFFFF) == 5) && (alt_cs_miss == 1) && (alt_short == 1)

  # 3. Wrapped multi-literal ERE CS (foo|bar|baz) — 2 distinct first bytes
  re_wrap = re_compile "(foo|bar|baz)" 1
  sp_w1 = re_find re_wrap "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz_baz_foo"
  sp_w2 = re_find re_wrap "xy_foo"
  w_miss = (re_find re_wrap "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz_qux") == -1
  w_short = (re_find re_wrap "fo") == -1
  ok_wrap = (re_wrap != 0) && ((sp_w1 >> 32) == 35) && ((sp_w1 & 0xFFFFFFFF) == 3) && ((sp_w2 >> 32) == 3) && ((sp_w2 & 0xFFFFFFFF) == 3) && (w_miss == 1) && (w_short == 1)

  # 4. Multi-literal ERE ICASE (alpha|beta|gamma) — 3 icase first letters
  re_ml_ic = re_compile "alpha|beta|gamma" 3
  sp_mi1 = re_find re_ml_ic "0123456789012345678901234567890123456789_GaMmA_end"
  sp_mi2 = re_find re_ml_ic "xxBeTa"
  mi_miss = (re_find re_ml_ic "0123456789012345678901234567890123456789_delta_omega") == -1
  mi_short = (re_find re_ml_ic "bet") == -1
  ok_ml_ic = (re_ml_ic != 0) && ((sp_mi1 >> 32) == 41) && ((sp_mi1 & 0xFFFFFFFF) == 5) && ((sp_mi2 >> 32) == 2) && ((sp_mi2 & 0xFFFFFFFF) == 4) && (mi_miss == 1) && (mi_short == 1)

  # 5. Single-first-byte (memchr) & 5-first-byte (NEON LUT >= 64B) MultiLit
  re_one = re_compile "apple|apricot|avocado" 1
  sp_one = re_find re_one "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx_apricot"
  re_lut = re_compile "cat|dog|elk|fox|gnu" 1
  sp_lut = re_find re_lut "0123456789012345678901234567890123456789012345678901234567890123456789_gnu"
  lut_miss = (re_find re_lut "0123456789012345678901234567890123456789012345678901234567890123456789_owl") == -1
  ok_extra = ((sp_one >> 32) == 37) && ((sp_one & 0xFFFFFFFF) == 7) && ((sp_lut >> 32) == 71) && ((sp_lut & 0xFFFFFFFF) == 3) && (lut_miss == 1)

  # 6. POSIX ERE leftmost-longest tie-breaking: "ab|abc" on "xxabc" -> start=2, len=3!
  re_ll = re_compile "ab|abc" 1
  sp_ll1 = re_find re_ll "xxabc"
  sp_ll2 = re_find re_ll "abc"
  sp_ll3 = re_find re_ll "xxabd"
  re_ll_ic = re_compile "ab|abc" 3
  sp_ll4 = re_find re_ll_ic "xxABC"
  ok_ll = ((sp_ll1 >> 32) == 2) && ((sp_ll1 & 0xFFFFFFFF) == 3) && ((sp_ll2 >> 32) == 0) && ((sp_ll2 & 0xFFFFFFFF) == 3) && ((sp_ll3 >> 32) == 2) && ((sp_ll3 & 0xFFFFFFFF) == 2) && ((sp_ll4 >> 32) == 2) && ((sp_ll4 & 0xFFFFFFFF) == 3)

  # 7. BRE fallback sanity: flags=0 treats "|" literally (must NOT match "a" alone)
  re_bre = re_compile "a|b" 0
  ok_bre = (re_bre != 0) && ((re_match re_bre "a") == 0) && ((re_match re_bre "x a|b y") == 1)

  ok = (ok_ic == 1) && (ok_alt == 1) && (ok_wrap == 1) && (ok_ml_ic == 1) && (ok_extra == 1) && (ok_ll == 1) && (ok_bre == 1)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("v027.ultra");
    let exe_path = tmp.join("v027_bin");
    std::fs::write(&src_path, src).unwrap();

    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(chk.status.success(), "check failed: {}", String::from_utf8_lossy(&chk.stderr));

    // 1. JIT run (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 2. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v028_portable_tcp_listen_connect_accept_close() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v028_tcp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"io main ()
  # 1. Bind ephemeral port 0 and discover assigned port via tcp_port
  lfd = tcp_listen 0
  port = tcp_port lfd
  ok_listen = (lfd >= 0) && (port >= 1) && (port <= 65535)

  # 2. Connect via string literal `"127.0.0.1"` -> accept -> PING / PONG -> close
  cfd = tcp_connect "127.0.0.1" port
  sfd = tcp_accept lfd
  w1 = io_write cfd "PING"
  sbuf = buf_alloc 64
  r1 = io_read sfd sbuf 64
  ok_ping = (cfd >= 0) && (sfd >= 0) && (w1 == 4) && (r1 == 4) && (str_eq sbuf r1 "PING")

  w2 = io_write sfd "PONG"
  cbuf = buf_alloc 64
  r2 = io_read cfd cbuf 64
  ok_pong = (w2 == 4) && (r2 == 4) && (str_eq cbuf r2 "PONG")

  # Close both expression form (`rc = io_close ...`) and statement form (`io_close ...`)
  rc_c = io_close cfd
  io_close sfd

  # 3. Connect via bytes-handle shorthand (`localhost`) AND explicit `ptr len` form (`127.0.0.1`)
  hbuf = bytes_new 16
  bytes_push hbuf "localhost"
  c2 = tcp_connect hbuf port
  s2 = tcp_accept lfd
  ok_buf = (c2 >= 0) && (s2 >= 0)
  io_close c2
  io_close s2

  hraw = bytes_new 16
  bytes_push hraw "127.0.0.1"
  c3 = tcp_connect (bytes_ptr hraw) (bytes_len hraw) port
  s3 = tcp_accept lfd
  ok_ptr = (c3 >= 0) && (s3 >= 0)
  io_close c3
  io_close s3

  # 4. Close listener + verify error paths
  rc_l = io_close lfd
  ok_close = (rc_c == 0) && (rc_l == 0) && ((io_close -1) == -1) && ((tcp_port -1) == -1)

  ok = (ok_listen == 1) && (ok_ping == 1) && (ok_pong == 1) && (ok_buf == 1) && (ok_ptr == 1) && (ok_close == 1)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("v028_tcp.ultra");
    let exe_path = tmp.join("v028_tcp_bin");
    std::fs::write(&src_path, src).unwrap();

    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 1. JIT run (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 2. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 3. `ultra pull` roundtrip (pull from AOT exe -> re-check -> re-run)
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "pulled re-run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v029_tx_return_and_repl_schema_hint() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v029_tx_ret_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
state Room
reg bonus 0..100 5
tbl clients cap 8 cols 1
rel members cap 32 arity 2

tx JOIN (cid:0..7, ch:0..3)
tbl_put clients cid 1
rel_add members cid ch
return cid + ch + bonus

tx CHECK_MEMBER (cid:0..7, ch:0..3)
r = rel_has members cid ch
emit 0 r
return r

tx CHECK_DIRECT (cid:0..7, ch:0..3)
return rel_has members cid ch

tx SUM_PARENS (a:0..10, b:0..10)
return (a + b)

inv no_ghosts no_dangling members 0 clients
"#;

    let path = tmp.join("room.ultra");
    std::fs::write(&path, src).unwrap();

    let mut child = Command::new(bin)
        .args(["run", "--repl"])
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ultra run --repl");

    let script = [
        // 1. Before JOIN: CHECK_MEMBER emits (0, 0) AND returns 0 (not 1 from emit!)
        serde_json::json!({"cmd": "step", "tx": "CHECK_MEMBER", "args": [1, 2]}).to_string(),
        // 2. Direct `return rel_has members cid ch` returns 0
        serde_json::json!({"cmd": "step", "tx": "CHECK_DIRECT", "args": [1, 2]}).to_string(),
        // 3. JOIN returns 1 + 2 + 5 = 8
        serde_json::json!({"cmd": "step", "tx": "JOIN", "args": [1, 2]}).to_string(),
        // 4. After JOIN: CHECK_MEMBER emits (0, 1) AND returns 1
        serde_json::json!({"cmd": "step", "tx": "CHECK_MEMBER", "args": [1, 2]}).to_string(),
        // 5. Direct `return rel_has members cid ch` returns 1
        serde_json::json!({"cmd": "step", "tx": "CHECK_DIRECT", "args": [1, 2]}).to_string(),
        // 6. `return (a + b)` returns 0 and non-zero
        serde_json::json!({"cmd": "step", "tx": "SUM_PARENS", "args": [0, 0]}).to_string(),
        serde_json::json!({"cmd": "step", "tx": "SUM_PARENS", "args": [6, 7]}).to_string(),
        // 7. Malformed JSON inputs must return schema hint
        r#"{"tx":"JOIN","args":[1,2]}"#.to_string(),
        "not even json".to_string(),
        // 8. REPL stays alive and serves valid commands afterwards
        serde_json::json!({"cmd": "state"}).to_string(),
    ]
    .join("\n")
        + "\n";

    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "ultra run --repl failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let lines: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 11, "expected 1 boot + 10 responses, got: {lines:?}");

    assert_eq!(lines[0]["ok"], true);
    // CHECK_MEMBER before JOIN -> return_val == 0 despite earlier `emit 0 r`
    assert_eq!(lines[1]["ok"], true);
    assert_eq!(lines[1]["step"]["committed"], true);
    assert_eq!(lines[1]["step"]["return_val"], 0);
    assert_eq!(lines[1]["step"]["emitted"], serde_json::json!([[0, 0]]));
    // CHECK_DIRECT before JOIN -> 0
    assert_eq!(lines[2]["step"]["return_val"], 0);
    // JOIN -> 8
    assert_eq!(lines[3]["step"]["return_val"], 8);
    // CHECK_MEMBER after JOIN -> 1 + emitted [[0, 1]]
    assert_eq!(lines[4]["step"]["return_val"], 1);
    assert_eq!(lines[4]["step"]["emitted"], serde_json::json!([[0, 1]]));
    // CHECK_DIRECT after JOIN -> 1
    assert_eq!(lines[5]["step"]["return_val"], 1);
    // SUM_PARENS(0,0) -> 0 and SUM_PARENS(6,7) -> 13
    assert_eq!(lines[6]["step"]["return_val"], 0);
    assert_eq!(lines[7]["step"]["return_val"], 13);

    // Malformed JSON errors include expected JSON schema hint
    for idx in [8usize, 9usize] {
        assert_eq!(lines[idx]["ok"], false);
        let err = lines[idx]["error"].as_str().unwrap();
        assert!(
            err.contains("invalid json cmd:")
                && err.contains(r#"{"cmd":"step","tx":"NAME","args":[...]}"#)
                && err.contains(r#"{"cmd":"state"}"#),
            "expected schema hint in repl error, got: {err}"
        );
    }

    // Subsequent valid state command still succeeds
    assert_eq!(lines[10]["ok"], true);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v030_portable_io_poll_multiclient_nonblock() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v030_poll_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"io main ()
  # 1. Bind ephemeral TCP listener and switch it to non-blocking
  lfd = tcp_listen 0
  port = tcp_port lfd
  rc_nb_l = io_set_nonblock lfd 1
  ok_listen = (lfd >= 0) && (port >= 1) && (port <= 65535) && (rc_nb_l == 0)

  # 2. Idle non-blocking accept returns -2 (EAGAIN) and immediate poll returns 0
  eagain0 = tcp_accept lfd
  fds = vec_new 8
  ready = vec_new 8
  vec_push fds lfd
  p_idle0 = io_poll fds ready 0
  ok_idle0 = (eagain0 == -2) && (p_idle0 == 0) && ((vec_len ready) == 0)

  # 3. Connect TWO clients c1 and c2 concurrently to 127.0.0.1:port
  c1 = tcp_connect "127.0.0.1" port
  c2 = tcp_connect "127.0.0.1" port
  ok_conn = (c1 >= 0) && (c2 >= 0)

  # 4. Poll listener readability via io_poll, accept BOTH s1 and s2, verify next accept returns -2
  p_l = io_poll fds ready 2000
  ok_poll_l = (p_l == 1) && ((vec_len ready) == 1) && (ready[0] == 0)
  s1 = tcp_accept lfd
  if s1 == -2
    io_poll fds ready 2000
    s1 = tcp_accept lfd
  end
  s2 = tcp_accept lfd
  if s2 == -2
    io_poll fds ready 2000
    s2 = tcp_accept lfd
  end
  eagain_acc = tcp_accept lfd
  ok_acc = (s1 >= 0) && (s2 >= 0) && (eagain_acc == -2)

  # 5. Set s1 (expr form) and s2 (stmt form) non-blocking; verify idle io_read returns -2
  rc_nb1 = io_set_nonblock s1 1
  io_set_nonblock s2 1
  buf = buf_alloc 64
  rbuf = buf_alloc 64
  r_idle1 = io_read s1 buf 64
  r_idle2 = io_read s2 buf 64
  ok_nb_s = (rc_nb1 == 0) && (r_idle1 == -2) && (r_idle2 == -2)

  # 6. Multiplex [s1, s2]: write from c2 FIRST (out-of-order concurrent multiplexing!)
  vec_clear fds
  vec_push fds s1
  vec_push fds s2
  p_idle_s = io_poll fds ready 0
  w_c2 = io_write c2 "FROM_C2"
  p_c2 = io_poll fds ready 2000
  n2 = io_read s2 buf 64
  r_s2_eagain = io_read s2 buf 64
  w_s2 = io_write s2 "ACK_C2"
  nr2 = io_read c2 rbuf 64
  ok_c2 = (p_idle_s == 0) && (w_c2 == 7) && (p_c2 == 1) && ((vec_len ready) == 1) && (ready[0] == 1) && (n2 == 7) && (str_eq buf n2 "FROM_C2") && (r_s2_eagain == -2) && (w_s2 == 6) && (nr2 == 6) && (str_eq rbuf nr2 "ACK_C2")

  # 7. Now write from c1 -> poll wakes index 0 (s1) -> read -> verify idle -2 -> reply -> read on c1
  w_c1 = io_write c1 "FROM_C1"
  p_c1 = io_poll fds ready 2000
  n1 = io_read s1 buf 64
  r_s1_eagain = io_read s1 buf 64
  w_s1 = io_write s1 "ACK_C1"
  nr1 = io_read c1 rbuf 64
  ok_c1 = (w_c1 == 7) && (p_c1 == 1) && ((vec_len ready) == 1) && (ready[0] == 0) && (n1 == 7) && (str_eq buf n1 "FROM_C1") && (r_s1_eagain == -2) && (w_s1 == 6) && (nr1 == 6) && (str_eq rbuf nr1 "ACK_C1")

  # 8. Clear nonblock flag on s1, check error paths, and close all fds cleanly
  rc_clr = io_set_nonblock s1 0
  rc_err_nb = io_set_nonblock -1 1
  rc_err_poll = io_poll 0 ready 0
  rc1 = io_close c1
  rc2 = io_close c2
  rs1 = io_close s1
  rs2 = io_close s2
  rl = io_close lfd
  ok_clean = (rc_clr == 0) && (rc_err_nb == -1) && (rc_err_poll == -1) && (rc1 == 0) && (rc2 == 0) && (rs1 == 0) && (rs2 == 0) && (rl == 0)

  ok = (ok_listen == 1) && (ok_idle0 == 1) && (ok_conn == 1) && (ok_poll_l == 1) && (ok_acc == 1) && (ok_nb_s == 1) && (ok_c2 == 1) && (ok_c1 == 1) && (ok_clean == 1)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("v030_poll.ultra");
    let exe_path = tmp.join("v030_poll_bin");
    std::fs::write(&src_path, src).unwrap();

    // 1. Check (`ultra check`)
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip (pull from AOT exe -> re-check -> re-run)
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "pulled re-run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v031_portable_dir_create_rename_remove() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v031_fs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let lit_root = tmp.join("lit_tree");
    let lit_nested = lit_root.join("a/b/c");
    let lit_f1 = lit_nested.join("f1.txt");
    let lit_f2 = lit_nested.join("f2.txt");
    let lit_f3 = lit_nested.join("f3.txt");
    let lit_empty = lit_nested.join("empty.txt");
    let lit_dir_b = lit_root.join("a/b");
    let lit_dir_a = lit_root.join("a");

    let src = format!(
        r#"
io main ()
  # 1. Literal dir_create (nested a/b/c), idempotent re-create, and error on regular file
  rc_mk1 = dir_create "{lit_nested}"
  rc_mk2 = dir_create "{lit_nested}"
  st_dir = path_stat "{lit_nested}"

  # 2. file_write inside nested dir + small-file & empty-file file_read check
  rc_w1 = file_write "{lit_f1}" "hello_v031_atomic"
  rc_we = file_write "{lit_empty}" ""
  fe = file_read "{lit_empty}"
  empty_ok = (rc_we == 0) && (fe != 0) && ((bytes_len fe) == 0)
  rc_mk_on_file = dir_create "{lit_f1}"
  mk_ok = (rc_mk1 == 0) && (rc_mk2 == 0) && (st_dir == -2) && (rc_w1 == 0) && (rc_mk_on_file == -1) && (empty_ok == 1)

  # 3. Literal path_rename (statement & expression) + content preserved + old gone
  rc_rn1 = path_rename "{lit_f1}" "{lit_f2}"
  st_old1 = path_stat "{lit_f1}"
  f2 = file_read "{lit_f2}"
  rn_lit_ok = (rc_rn1 == 0) && (st_old1 == -1) && (f2 != 0) && (str_eq (bytes_ptr f2) (bytes_len f2) "hello_v031_atomic") != 0

  # 4. Mixed literal/bytes/ptr-len path_rename forms + statement form
  b_f3 = bytes_new 128
  bytes_push b_f3 "{lit_f3}"
  rc_rn2 = path_rename "{lit_f2}" b_f3
  f3 = file_read b_f3
  rn_mix1_ok = (rc_rn2 == 0) && ((path_stat "{lit_f2}") == -1) && (f3 != 0) && (str_eq (bytes_ptr f3) (bytes_len f3) "hello_v031_atomic") != 0

  # Move back using `buf "lit"` and then `ptr len "lit"` and `"lit" ptr len`
  rc_rn3 = path_rename b_f3 "{lit_f2}"
  rc_rn4 = path_rename (bytes_ptr b_f3) (bytes_len b_f3) "{lit_f1}"
  rc_rn5 = path_rename "{lit_f2}" (bytes_ptr b_f3) (bytes_len b_f3)
  rn_mix2_ok = (rc_rn3 == 0) && (rc_rn4 == -1) && (rc_rn5 == 0) && ((path_stat b_f3) == 17)

  # 5. Bytes-handle dir_create (statement + expr), file_write, path_rename (buf buf), path_remove
  base = bytes_new 128
  bytes_push base (arg_ptr 0) (arg_len 0)

  dyn_dir = bytes_new 128
  bytes_push dyn_dir base
  bytes_push dyn_dir "/x/y/z"
  dir_create dyn_dir
  rc_dyn_dup = dir_create dyn_dir

  src_b = bytes_new 128
  bytes_push src_b dyn_dir
  bytes_push src_b "/orig.txt"
  dst_b = bytes_new 128
  bytes_push dst_b dyn_dir
  bytes_push dst_b "/moved.txt"

  file_write src_b "payload_bytes_v031"
  path_rename src_b dst_b
  fdst = file_read dst_b
  dyn_rn_ok = (rc_dyn_dup == 0) && ((path_stat src_b) == -1) && (fdst != 0) && (str_eq (bytes_ptr fdst) (bytes_len fdst) "payload_bytes_v031") != 0

  # 6. path_remove: non-empty dir fails, remove file succeeds, remove empty dirs succeeds, missing fails
  rc_rm_nonempty = path_remove dyn_dir
  rc_rm_dst = path_remove dst_b
  rc_rm_dyn_z = path_remove dyn_dir
  rc_rm_missing = path_remove dst_b
  dyn_rm_ok = (rc_rm_nonempty == -1) && (rc_rm_dst == 0) && (rc_rm_dyn_z == 0) && (rc_rm_missing == -1)

  # Clean up literal tree using statement & expression path_remove so reruns are idempotent
  path_remove "{lit_empty}"
  rc_rm_f3 = path_remove b_f3
  rc_rm_c = path_remove "{lit_nested}"
  rc_rm_b = path_remove "{lit_dir_b}"
  rc_rm_a = path_remove "{lit_dir_a}"
  rc_rm_r = path_remove "{lit_root}"
  lit_rm_ok = (rc_rm_f3 == 0) && (rc_rm_c == 0) && (rc_rm_b == 0) && (rc_rm_a == 0) && (rc_rm_r == 0) && ((path_stat "{lit_root}") == -1)

  ok = (mk_ok == 1) && (rn_lit_ok == 1) && (rn_mix1_ok == 1) && (rn_mix2_ok == 1) && (dyn_rn_ok == 1) && (dyn_rm_ok == 1) && (lit_rm_ok == 1)
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#,
        lit_root = lit_root.to_str().unwrap(),
        lit_nested = lit_nested.to_str().unwrap(),
        lit_f1 = lit_f1.to_str().unwrap(),
        lit_f2 = lit_f2.to_str().unwrap(),
        lit_f3 = lit_f3.to_str().unwrap(),
        lit_empty = lit_empty.to_str().unwrap(),
        lit_dir_b = lit_dir_b.to_str().unwrap(),
        lit_dir_a = lit_dir_a.to_str().unwrap(),
    );

    let src_path = tmp.join("v031_fs.ultra");
    let exe_path = tmp.join("v031_fs_bin");
    std::fs::write(&src_path, &src).unwrap();

    // 1. Check (`ultra check`)
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit_dir = tmp.join("run_jit");
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap(), "--", jit_dir.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot_dir = tmp.join("run_aot");
    let aot = Command::new(&exe_path)
        .arg(aot_dir.to_str().unwrap())
        .output()
        .unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip (pull from AOT exe -> re-check -> re-run)
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let pull_dir = tmp.join("run_pull");
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap(), "--", pull_dir.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "pulled re-run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v032_portable_crc32_and_sha256() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v032_crypto_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io hash_helper (buf)
  # Returned bytes handle must survive frame-scoped arena reclamation!
  mem_sha256 buf

io main ()
  # 1. IEEE 802.3 CRC-32 vectors: empty, "123456789" == 0xCBF43926, streaming, bytes handle, >128B
  c_empty = mem_crc32 ""
  c_vec = mem_crc32 "123456789"
  c_stream = mem_crc32 "56789" (mem_crc32 "1234")
  b_all = bytes_new 16
  bytes_push b_all "123456789"
  c_buf = mem_crc32 b_all
  b_p1 = bytes_new 8
  bytes_push b_p1 "1234"
  b_p2 = bytes_new 8
  bytes_push b_p2 "56789"
  c_p1 = mem_crc32 b_p1
  c_buf_stream = mem_crc32 (bytes_ptr b_p2) (bytes_len b_p2) c_p1

  b_long = bytes_new 160
  for i 0 130
    bytes_push_u8 b_long 'a'
  end
  c_long = mem_crc32 b_long
  c_long_part = mem_crc32 (bytes_ptr b_long) 65 0
  c_long_stream = mem_crc32 ((bytes_ptr b_long) + 65) 65 c_long_part

  crc_ok = (c_empty == 0) && (c_vec == 3421780262) && (c_stream == 3421780262) && (c_buf == 3421780262) && (c_buf_stream == 3421780262) && (c_long == 1594272290) && (c_long_stream == 1594272290)

  # 2. FIPS 180-4 SHA-256 vectors: empty, "abc", 56-byte NIST, 130-byte multi-block, bytes handle + helper return
  h_empty = mem_sha256 ""
  h_abc = mem_sha256 "abc"
  h_56 = mem_sha256 "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
  h_long = mem_sha256 b_long
  h_long_ptr = mem_sha256 (bytes_ptr b_long) (bytes_len b_long)

  b_abc = bytes_new 8
  bytes_push b_abc "abc"
  h_helper = hash_helper b_abc

  sha_ok = (bytes_len h_empty == 64) && (str_eq (bytes_ptr h_empty) (bytes_len h_empty) "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855") != 0
  sha_ok = sha_ok && (str_eq (bytes_ptr h_abc) (bytes_len h_abc) "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad") != 0
  sha_ok = sha_ok && (str_eq (bytes_ptr h_56) (bytes_len h_56) "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1") != 0
  sha_ok = sha_ok && (str_eq (bytes_ptr h_long) (bytes_len h_long) "1e3c4f4750c8c29bbfa9ced317788176b156d342e57f7777f62fd7221a44312f") != 0
  sha_ok = sha_ok && (str_eq (bytes_ptr h_long_ptr) (bytes_len h_long_ptr) "1e3c4f4750c8c29bbfa9ced317788176b156d342e57f7777f62fd7221a44312f") != 0
  sha_ok = sha_ok && (str_eq (bytes_ptr h_helper) (bytes_len h_helper) "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad") != 0

  ok = crc_ok && sha_ok
  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("crypto.ultra");
    let exe_path = tmp.join("crypto_bin");
    std::fs::write(&src_path, src).unwrap();

    // 1. `ultra check`
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip (pull from AOT exe -> re-check -> re-run)
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "pulled re-run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v033_portable_mem_compress_decompress() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v033_zlib_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io compress_helper (buf)
  # Returned bytes handle must survive frame-scoped arena reclamation!
  mem_compress buf

io decompress_helper (buf)
  # Returned bytes handle must survive frame-scoped arena reclamation!
  mem_decompress buf

io main ()
  # 1. All 3 formats roundtrip: raw DEFLATE (0), zlib (1), gzip default (2) + levels 1 & 9
  c_raw = mem_compress "hello raw deflate!" 0
  d_raw = mem_decompress (bytes_ptr c_raw) (bytes_len c_raw) 0
  raw_ok = (c_raw != 0) && (d_raw != 0) && (str_eq (bytes_ptr d_raw) (bytes_len d_raw) "hello raw deflate!") != 0

  c_zlib = mem_compress "hello zlib stream!" 1
  d_zlib = mem_decompress (bytes_ptr c_zlib) (bytes_len c_zlib) 1
  zlib_ok = (c_zlib != 0) && (d_zlib != 0) && (ptr_read_u8 (bytes_ptr c_zlib) 0 == 120) && (str_eq (bytes_ptr d_zlib) (bytes_len d_zlib) "hello zlib stream!") != 0

  c_gz = mem_compress "hello gzip default!"
  d_gz = mem_decompress c_gz
  gz_magic = (ptr_read_u8 (bytes_ptr c_gz) 0 == 31) && (ptr_read_u8 (bytes_ptr c_gz) 1 == 139)
  gz_ok = (c_gz != 0) && (d_gz != 0) && gz_magic && (str_eq (bytes_ptr d_gz) (bytes_len d_gz) "hello gzip default!") != 0

  # Level 1 (fast) and level 9 (best) via bits 4..8: 2 | (lvl << 4)
  m_fast = 2 | (1 << 4)
  m_best = 2 | (9 << 4)
  c_fast = mem_compress "level test payload level test payload" m_fast
  d_fast = mem_decompress c_fast
  c_best = mem_compress "level test payload level test payload" m_best
  d_best = mem_decompress (bytes_ptr c_best) (bytes_len c_best) m_best
  lvl_ok = (c_fast != 0) && (d_fast != 0) && (str_eq (bytes_ptr d_fast) (bytes_len d_fast) "level test payload level test payload") != 0
  lvl_ok = lvl_ok && (c_best != 0) && (d_best != 0) && (str_eq (bytes_ptr d_best) (bytes_len d_best) "level test payload level test payload") != 0

  # 2. Empty input across all 3 formats (valid non-zero handle with bytes_len == 0 after decompress)
  e_raw_c = mem_compress "" 0
  e_raw_d = mem_decompress (bytes_ptr e_raw_c) (bytes_len e_raw_c) 0
  e_zl_c = mem_compress "" 1
  e_zl_d = mem_decompress (bytes_ptr e_zl_c) (bytes_len e_zl_c) 1
  e_gz_c = mem_compress ""
  e_gz_d = mem_decompress e_gz_c
  empty_ok = (e_raw_c != 0) && (bytes_len e_raw_c > 0) && (e_raw_d != 0) && (bytes_len e_raw_d == 0)
  empty_ok = empty_ok && (e_zl_c != 0) && (bytes_len e_zl_c > 0) && (e_zl_d != 0) && (bytes_len e_zl_d == 0)
  empty_ok = empty_ok && (e_gz_c != 0) && (bytes_len e_gz_c > 0) && (e_gz_d != 0) && (bytes_len e_gz_d == 0)

  # 3. Large compressible payload (>64 KB = 80,000 bytes) verifying high compression ratio & exact roundtrip
  big = bytes_new 81920
  for i 0 2000
    bytes_push big "ultralang-v0.33-portable-zlib-payload!!\n"
  end
  big_crc = mem_crc32 big
  big_gz = mem_compress big
  big_gz_d = mem_decompress big_gz
  big_fast = mem_compress (bytes_ptr big) (bytes_len big) m_fast
  big_best = mem_compress (bytes_ptr big) (bytes_len big) m_best
  big_zl = mem_compress (bytes_ptr big) (bytes_len big) 1
  big_zl_d = mem_decompress (bytes_ptr big_zl) (bytes_len big_zl) 1
  big_raw = mem_compress (bytes_ptr big) (bytes_len big) 0
  big_raw_d = mem_decompress (bytes_ptr big_raw) (bytes_len big_raw) 0

  big_ok = (bytes_len big == 80000) && (big_gz != 0) && (bytes_len big_gz < 1024)
  big_ok = big_ok && (big_gz_d != 0) && (bytes_len big_gz_d == 80000) && (mem_crc32 big_gz_d == big_crc)
  big_ok = big_ok && (big_fast != 0) && (big_best != 0) && (bytes_len big_best <= bytes_len big_fast)
  big_ok = big_ok && (big_zl != 0) && (bytes_len big_zl < 1024) && (big_zl_d != 0) && (bytes_len big_zl_d == 80000) && (mem_crc32 big_zl_d == big_crc)
  big_ok = big_ok && (big_raw != 0) && (bytes_len big_raw < 1024) && (big_raw_d != 0) && (bytes_len big_raw_d == 80000) && (mem_crc32 big_raw_d == big_crc)

  # 4. Multi-member gzip concatenation (RFC 1952)
  mm = bytes_new 128
  mm1 = mem_compress "part-one "
  mm2 = mem_compress "part-two"
  bytes_push mm mm1
  bytes_push mm mm2
  mm_d = mem_decompress mm
  mm_ok = (mm_d != 0) && (str_eq (bytes_ptr mm_d) (bytes_len mm_d) "part-one part-two") != 0

  # 5. Corrupt / truncated / wrong-format / empty / invalid-mode error handling -> must return 0
  err_empty = mem_decompress ""
  err_garbage = mem_decompress "definitely not a valid gzip stream"
  err_trunc = mem_decompress (bytes_ptr c_gz) ((bytes_len c_gz) - 4) 2
  # Flip a byte in the CRC/payload of a copy of c_gz
  corrupt = bytes_new 64
  bytes_push corrupt c_gz
  last_off = (bytes_len corrupt) - 1
  orig_b = ptr_read_u8 (bytes_ptr corrupt) last_off
  ptr_write_u8 (bytes_ptr corrupt) last_off (orig_b ^ 255)
  err_corrupt = mem_decompress corrupt
  err_mismatch = mem_decompress (bytes_ptr c_gz) (bytes_len c_gz) 1
  # Trailing garbage on zlib/raw deflate must fail
  zl_trail = bytes_new 64
  bytes_push zl_trail c_zlib
  bytes_push zl_trail "JUNK"
  err_trail = mem_decompress (bytes_ptr zl_trail) (bytes_len zl_trail) 1
  err_bad_mode = mem_compress "abc" 3
  err_bad_lvl = mem_compress "abc" (2 | (10 << 4))
  err_ok = (err_empty == 0) && (err_garbage == 0) && (err_trunc == 0) && (err_corrupt == 0) && (err_mismatch == 0) && (err_trail == 0) && (err_bad_mode == 0) && (err_bad_lvl == 0)

  # 6. Escaping helper returns (both compress and decompress survive frame reclamation)
  msg = bytes_new 32
  bytes_push msg "escaping-helper-payload-12345"
  hc = compress_helper msg
  hd = decompress_helper hc
  esc_ok = (hc != 0) && (hd != 0) && (str_eq (bytes_ptr hd) (bytes_len hd) "escaping-helper-payload-12345") != 0

  ok = raw_ok && zlib_ok && gz_ok && lvl_ok && empty_ok && big_ok && mm_ok && err_ok && esc_ok
  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("zlib_test.ultra");
    let exe_path = tmp.join("zlib_bin");
    std::fs::write(&src_path, src).unwrap();

    // 1. `ultra check`
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args(["build", src_path.to_str().unwrap(), "-o", exe_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip (pull from AOT exe -> re-check -> re-run)
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args(["pull", exe_path.to_str().unwrap(), "-o", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "pulled re-run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v034_portable_proc_exec() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v034_proc_exec_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io main ()
  # 1. Literal command + stdout capture into bytes handle (3-token form)
  out = bytes_new 64
  rc1 = proc_exec "printf 'hello world'" out
  ok1 = (rc1 == 0) && (str_eq (bytes_ptr out) (bytes_len out) "hello world") != 0

  # Append semantics: second proc_exec appends onto existing out buffer
  rc1b = proc_exec "printf '!'" out
  ok1b = (rc1b == 0) && (str_eq (bytes_ptr out) (bytes_len out) "hello world!") != 0

  # 2. Bytes-handle command + capture (3-token bytes-handle shorthand)
  cmd_buf = bytes_new 64
  bytes_push cmd_buf "printf 'from-buf:%s' 12345"
  out2 = bytes_new 64
  rc2 = proc_exec cmd_buf out2
  ok2 = (rc2 == 0) && (str_eq (bytes_ptr out2) (bytes_len out2) "from-buf:12345") != 0

  # 3. Non-zero exit code (2-token literal form, inherited stdio)
  rc3 = proc_exec "exit 42"
  ok3 = (rc3 == 42)

  # Statement-position forms (both literal and bytes-handle 2-token inherit)
  proc_exec "true"
  stmt_cmd = bytes_new 16
  bytes_push stmt_cmd "true"
  proc_exec stmt_cmd

  # 4. Canonical 4-token form `proc_exec ptr len 0` (inherited stdout!)
  inh_cmd = bytes_new 64
  bytes_push inh_cmd "printf 'INHERITED_OK\\n'"
  rc4 = proc_exec (bytes_ptr inh_cmd) (bytes_len inh_cmd) 0
  ok4 = (rc4 == 0)

  # 5. Binary + multi-KB stdout capture (>8 KB across pipe chunks, including NUL & 0xFF bytes!)
  big = bytes_new 64
  rc5 = proc_exec "printf '\\377\\000\\252'; dd if=/dev/zero bs=1024 count=12 2>/dev/null; printf '\\125\\000\\001'" big
  bp = bytes_ptr big
  bl = bytes_len big
  ok5 = (rc5 == 0) && (bl == 12294)
  ok5 = ok5 && (ptr_read_u8 bp 0 == 255) && (ptr_read_u8 bp 1 == 0) && (ptr_read_u8 bp 2 == 170)
  ok5 = ok5 && (ptr_read_u8 bp 6000 == 0) && (ptr_read_u8 bp 12290 == 0)
  ok5 = ok5 && (ptr_read_u8 bp 12291 == 85) && (ptr_read_u8 bp 12292 == 0) && (ptr_read_u8 bp 12293 == 1)

  ok = ok1 && ok1b && ok2 && ok3 && ok4 && ok5
  res = bytes_new 8
  bytes_push_i64 res ok
  bytes_push_u8 res '\n'
  io_write 1 res
"#;

    let src_path = tmp.join("proc_exec_test.ultra");
    let exe_path = tmp.join("proc_exec_bin");
    std::fs::write(&src_path, src).unwrap();

    // 1. `ultra check`
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout) == "INHERITED_OK\n1\n",
        "JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args([
            "build",
            src_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout) == "INHERITED_OK\n1\n",
        "AOT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip (pull from AOT exe -> re-check -> re-run)
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let pulled_src = std::fs::read_to_string(&pulled).unwrap();
    assert!(
        pulled_src.contains("proc_exec "),
        "pulled source should contain canonical proc_exec: {pulled_src}"
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout) == "INHERITED_OK\n1\n",
        "pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v035_safe_bytes_indexing_and_bce() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v035_bytes_bce_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Create a >100 KB file so AOT `file_read` uses read-only `mmap` (`is_mmap = 1`).
    let big_file = tmp.join("big_mmap.bin");
    let big_data = vec![b'a'; 128 * 1024];
    std::fs::write(&big_file, &big_data).unwrap();

    let src = r#"
io sum_bytes (b:bytes) -> i64
  acc = 0
  n = bytes_len b
  for i in 0..n
    acc += b[i]
  end
  return acc

io main ()
  # 1. In-place ASCII uppercasing inside a BCE loop (`n = bytes_len b; for i in 0..n`)
  b = bytes_new 32
  bytes_push b "hello, Ultra 123!"
  n = bytes_len b
  for i in 0..n
    c = b[i]
    if c >= 'a' && c <= 'z'
      b[i] = c - 32
    end
  end
  ok_upper = str_eq (bytes_ptr b) (bytes_len b) "HELLO, ULTRA 123!"

  # 2. Out-of-bounds reads safely return 0 (never crash)
  oob1 = b[-1]
  oob2 = b[n]
  oob3 = b[999999]
  oob4 = bytes_get 0 0
  ok_oob_r = (oob1 == 0) && (oob2 == 0) && (oob3 == 0) && (oob4 == 0)

  # 3. Out-of-bounds writes safely no-op without corrupting memory
  b[-1] = 65
  b[n] = 65
  bytes_set 0 0 65
  ok_oob_w = str_eq (bytes_ptr b) (bytes_len b) "HELLO, ULTRA 123!"

  # 4. Writing to a >100 KB mmap'd `file_read` buffer does NOT crash (safe no-op)
  mf = file_read (arg_ptr 0) (arg_len 0)
  mn = bytes_len mf
  before0 = mf[0]
  bytes_set mf 0 90
  mf[1] = 90
  # Also exercise BCE `emit_bytes_set_unchecked` on read-only mmap buffer
  for i in 0..mn
    if i < 4
      mf[i] = 88
    end
  end
  after0 = mf[0]
  after1 = mf[1]
  ok_mmap = (mf != 0) && (mn == 131072) && (before0 == 'a') && (after0 == 'a') && (after1 == 'a')

  # 5. Helper with `:bytes` parameter annotation using `b[i]`
  s_hi = bytes_new 8
  bytes_push s_hi "ABC"
  # 65 + 66 + 67 = 198
  ok_helper = (sum_bytes s_hi) == 198

  ok = ok_upper && ok_oob_r && ok_oob_w && ok_mmap && ok_helper
  out = bytes_new 64
  bytes_push out b
  bytes_push_u8 out '\n'
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("bytes_bce.ultra");
    let exe_path = tmp.join("bytes_bce_bin");
    std::fs::write(&src_path, src).unwrap();
    let expected = "HELLO, ULTRA 123!\n1\n";

    // 1. `ultra check`
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args([
            "run",
            src_path.to_str().unwrap(),
            "--",
            big_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout) == expected,
        "JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args([
            "build",
            src_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path)
        .arg(big_file.to_str().unwrap())
        .output()
        .unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout) == expected,
        "AOT failed: status={:?} stdout={:?} stderr={}",
        aot.status,
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip (pull from AOT exe -> verify canonical ops -> re-check -> re-run)
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let pulled_src = std::fs::read_to_string(&pulled).unwrap();
    assert!(
        pulled_src.contains("bytes_get ") && pulled_src.contains("bytes_set "),
        "pulled source should contain canonical bytes_get & bytes_set:\n{pulled_src}"
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args([
            "run",
            pulled.to_str().unwrap(),
            "--",
            big_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout) == expected,
        "pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v035_pure_ultra_stdlib_use() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v035_stdlib_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    let proj = tmp.join("app");
    std::fs::create_dir_all(&proj).unwrap();

    // 1. Unknown stdlib module produces a clear parse error listing available modules
    let bad_path = tmp.join("bad_use.ultra");
    std::fs::write(&bad_path, "use std/foo\nio main ()\n  id 0\n").unwrap();
    let bad = Command::new(bin)
        .args(["check", bad_path.to_str().unwrap()])
        .output()
        .unwrap();
    let bad_err = String::from_utf8_lossy(&bad.stderr);
    assert!(
        !bad.status.success()
            && bad_err.contains("module `std/foo` not found")
            && bad_err.contains("std/str")
            && bad_err.contains("std/math"),
        "expected unknown module error listing available libs, got: {bad_err}"
    );

    // 2. Multi-file project with repeated `use std/str` across files + `use std/math`
    let helper_src = r#"
use std/str

io normalize_upper (b:bytes)
  str_upper_in_place b
"#;
    let main_src = r#"
use std/str
use std/str
use std/math

io main ()
  # str_lower_in_place & str_upper_in_place (via helper across files)
  b = bytes_new 32
  bytes_push b "HeLLo, Ultra 42!"
  str_lower_in_place b
  ok_lo = str_eq (bytes_ptr b) (bytes_len b) "hello, ultra 42!"
  normalize_upper b
  ok_hi = str_eq (bytes_ptr b) (bytes_len b) "HELLO, ULTRA 42!"

  # str_starts_with & str_ends_with
  bp = bytes_ptr b
  bn = bytes_len b
  ok_sw = (str_starts_with bp bn "HELLO" 5) == 1 && (str_starts_with bp bn "WORLD" 5) == 0 && (str_starts_with bp bn "" 0) == 1 && (str_starts_with bp bn "HELLO, ULTRA 42! EXTRA" 22) == 0
  ok_ew = (str_ends_with bp bn "42!" 3) == 1 && (str_ends_with bp bn "99!" 3) == 0 && (str_ends_with bp bn "" 0) == 1 && (str_ends_with bp bn "01234567890123456789" 20) == 0

  # str_trim_start & str_trim_len
  t = bytes_new 32
  bytes_push t " \t\r\n  ultra lang \n\t "
  tp = bytes_ptr t
  tn = bytes_len t
  off = str_trim_start tp tn
  tlen = str_trim_len tp tn
  ok_trim = (off == 6) && (tlen == 10) && (str_eq (tp + off) tlen "ultra lang")

  # all-whitespace & empty trim edge cases
  ws = bytes_new 8
  bytes_push ws " \t\r\n"
  ok_ws = (str_trim_start (bytes_ptr ws) (bytes_len ws)) == 4 && (str_trim_len (bytes_ptr ws) (bytes_len ws)) == 0 && (str_trim_len tp 0) == 0

  # std/math pure `fn` helpers
  ok_math = (abs_i64 (-42)) == 42 && (abs_i64 0) == 0 && (abs_i64 17) == 17 && (clamp_i64 (-5) 0 100) == 0 && (clamp_i64 55 0 100) == 55 && (clamp_i64 999 0 100) == 100 && (min_i64 7 (-3)) == -3 && (max_i64 7 (-3)) == 7

  ok = ok_lo && ok_hi && ok_sw && ok_ew && ok_trim && ok_ws && ok_math
  out = bytes_new 64
  bytes_push out (tp + off) tlen
  bytes_push_u8 out '\n'
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    std::fs::write(proj.join("helper.ultra"), helper_src).unwrap();
    std::fs::write(proj.join("main.ultra"), main_src).unwrap();
    let expected = "ultra lang\n1\n";

    // 3. `ultra check` (verifies zero externs and valid IR/types)
    let chk = Command::new(bin)
        .args(["check", proj.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 4. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", proj.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout) == expected,
        "JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 5. Native AOT (`ultra build`, asserting `(aot |`) + run
    let exe_path = tmp.join("stdlib_app_bin");
    let bld = Command::new(bin)
        .args([
            "build",
            proj.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout) == expected,
        "AOT failed: status={:?} stdout={:?} stderr={}",
        aot.status,
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 6. `ultra pull` roundtrip: verify canonical IR & identical BLAKE3 content hash!
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (orig_mod, _) = ultra_ir::load_module_path(&proj).expect("load orig dir");
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled file");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original `use std/...` module"
    );

    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout) == expected,
        "pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v036_anon_inv_map_bytes_and_tx_domain_guards() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v036_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
state Room
reg active 0..16 0
tbl clients cap 16 cols 1
rel members cap 64 arity 2

inv no_dangling members 0 clients
inv reg_bound active >= 0
inv count_eq tbl clients active

tx CONNECT (cid:0..15)
  guard !tbl_has clients cid
  tbl_put clients cid 1
  active += 1
  1

tx JOIN (cid:0..15, ch:0..7)
  guard tbl_has clients cid
  rel_add members cid ch
  1

tx DISCONNECT (cid:0..15)
  guard tbl_has clients cid && active > 0
  rel_del_where members 0 cid
  tbl_del clients cid
  active -= 1
  1

io main ()
  # 1. Sound tx parameter domain enforcement (cid:0..15)
  r_hi = CONNECT 99
  r_lo = CONNECT (-1)
  c_before = tbl_count clients
  r_ok = CONNECT 5
  c_after = tbl_count clients
  j_oob = JOIN 5 99
  j_ok = JOIN 5 3
  ok_tx = (r_hi == 0) && (r_lo == 0) && (c_before == 0) && (r_ok == 1) && (c_after == 1) && (j_oob == 0) && (j_ok == 1) && (rel_count members == 1)

  # 2. Uniform $S (bytes handle) polymorphism for ALL map_* ops
  m = map_new
  kb = bytes_new 16
  bytes_push kb "alpha"
  mb = bytes_new 16
  bytes_push mb "missing"
  vb = bytes_new 16
  bytes_push vb "hello_val"

  # map_add_i64 (expr & stmt), map_set_i64, map_get_i64 (default 0 & explicit def), map_has, map_del
  c1 = map_add_i64 m kb 3
  map_add_i64 m kb 4
  g1 = map_get_i64 m kb
  map_set_i64 m kb 10
  g2 = map_get_i64 m kb -1
  gm0 = map_get_i64 m mb
  gm9 = map_get_i64 m mb -9
  h1 = 0
  if (map_has m kb) != 0
    h1 = 1
  end
  d1 = map_del m kb
  h2 = map_has m kb
  ok_i64 = (c1 == 3) && (g1 == 7) && (g2 == 10) && (gm0 == 0) && (gm9 == -9) && (h1 == 1) && (d1 == 1) && (h2 == 0)

  # map_set m kb vb, map_set m kb "lit", map_set m "lit" vb, map_get_ptr/len m kb
  map_set m kb vb
  p1 = map_get_ptr m kb
  l1 = map_get_len m kb
  ok_sv1 = (l1 == 9) && (str_eq p1 l1 "hello_val")
  map_set m kb "lit_val"
  ok_sv2 = (map_get_len m kb == 7) && (str_eq (map_get_ptr m kb) (map_get_len m kb) "lit_val")
  map_set m "lit_key" vb
  ok_sv3 = (map_get_len m "lit_key" == 9) && (str_eq (map_get_ptr m "lit_key") (map_get_len m "lit_key") "hello_val")

  ok = ok_tx && ok_i64 && ok_sv1 && ok_sv2 && ok_sv3
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("v036.ultra");
    let exe_path = tmp.join("v036_bin");
    std::fs::write(&src_path, src).unwrap();

    // 1. `ultra check`: anonymous invariants pass BFS (honestly `exhaustive:false` since
    //    `clients cap 16`, `members cap 64`, `cid:0..15`, `ch:0..7` exceed default full-domain bounds).
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("exhaustive:false"),
        "check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. `--repl`: out-of-range tx args abort cleanly without mutating state; in-range commits!
    let mut child = Command::new(bin)
        .args(["run", "--repl"])
        .arg(&src_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ultra run --repl");
    let repl_script = [
        serde_json::json!({"cmd": "step", "tx": "CONNECT", "args": [99]}).to_string(),
        serde_json::json!({"cmd": "step", "tx": "CONNECT", "args": [-1]}).to_string(),
        serde_json::json!({"cmd": "state"}).to_string(),
        serde_json::json!({"cmd": "step", "tx": "CONNECT", "args": [5]}).to_string(),
        serde_json::json!({"cmd": "state"}).to_string(),
    ]
    .join("\n")
        + "\n";
    child
        .stdin
        .take()
        .unwrap()
        .write_all(repl_script.as_bytes())
        .unwrap();
    let repl_out = child.wait_with_output().unwrap();
    assert!(
        repl_out.status.success(),
        "repl failed: {}",
        String::from_utf8_lossy(&repl_out.stderr)
    );
    let rlines: Vec<serde_json::Value> = String::from_utf8(repl_out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rlines.len(), 6, "expected 1 boot + 5 repl responses: {rlines:?}");
    // CONNECT(99) -> aborted, return_val 0
    assert_eq!(rlines[1]["ok"], true);
    assert_eq!(rlines[1]["step"]["committed"], false);
    assert_eq!(rlines[1]["step"]["return_val"], 0);
    // CONNECT(-1) -> aborted, return_val 0
    assert_eq!(rlines[2]["ok"], true);
    assert_eq!(rlines[2]["step"]["committed"], false);
    assert_eq!(rlines[2]["step"]["return_val"], 0);
    // State unchanged after OOB aborts
    let s3 = rlines[3]["state"].as_str().unwrap_or("");
    assert!(
        s3.contains("active=0") && s3.contains("clients={}"),
        "expected empty state after OOB aborts, got: {s3:?}"
    );
    // CONNECT(5) -> committed, return_val 1
    assert_eq!(rlines[4]["ok"], true);
    assert_eq!(rlines[4]["step"]["committed"], true);
    assert_eq!(rlines[4]["step"]["return_val"], 1);
    let s5 = rlines[5]["state"].as_str().unwrap_or("");
    assert!(
        s5.contains("active=1") && s5.contains("5: [1]"),
        "expected client 5 in state, got: {s5:?}"
    );

    // 3. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 4. Native AOT (`ultra build`, asserting `(aot |`) + run
    let bld = Command::new(bin)
        .args([
            "build",
            src_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "AOT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 5. `ultra pull` roundtrip
    let pulled = tmp.join("pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v036_cli_ux_and_std_glob() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v036_ux_glob_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. `ultra --help`, `ultra -h`, `ultra help` -> exit 0 listing all 8 subcommands
    for flag in ["--help", "-h", "help"] {
        let out = Command::new(bin).arg(flag).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "ultra {flag} failed: status={:?} stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        for sub in [
            "spec", "check", "run", "build", "inspect", "swap", "rollback", "pull",
        ] {
            assert!(
                stdout.contains(sub),
                "ultra {flag} missing subcommand `{sub}` in:\n{stdout}"
            );
        }
    }

    // 2. `ultra run <path> <fn> '{"a":[40,41]}'` -> clear JSON-array error & exit 1
    let fn_path = tmp.join("pure.ultra");
    std::fs::write(&fn_path, "fn sum_all (a:[N]i64) -> i64\n  sum a\n").unwrap();
    let bad_run = Command::new(bin)
        .args(["run", fn_path.to_str().unwrap(), "sum_all", r#"{"a":[40,41]}"#])
        .output()
        .unwrap();
    assert_eq!(bad_run.status.code(), Some(1), "expected exit 1 on JSON object args");
    let bad_err = String::from_utf8_lossy(&bad_run.stderr);
    assert!(
        bad_err.contains("ERR run: sum_all expects a JSON array of positional args")
            && bad_err.contains("got JSON object"),
        "unexpected stderr for JSON object args: {bad_err:?}"
    );

    // 3. `std/glob.ultra` itself passes `ultra check` with `ext:0`
    let std_glob = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../lib/std/glob.ultra");
    let chk_std = Command::new(bin)
        .args(["check", std_glob.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_std_out = String::from_utf8_lossy(&chk_std.stdout);
    assert!(
        chk_std.status.success() && chk_std_out.contains("ext:0"),
        "std/glob.ultra check failed: stdout={chk_std_out} stderr={}",
        String::from_utf8_lossy(&chk_std.stderr)
    );

    // 4. `use std/glob` (`glob_match`) across JIT, native AOT `(aot |`, and `ultra pull` roundtrip
    let app_src = r#"use std/glob

io main ()
  ok1 = (glob_match "*.ultra" 7 "main.ultra" 10) == 1 && (glob_match "*.ultra" 7 "main.rs" 7) == 0
  ok2 = (glob_match "a?c" 3 "abc" 3) == 1 && (glob_match "a?c" 3 "ac" 2) == 0 && (glob_match "a?c" 3 "abbc" 4) == 0
  ok3 = (glob_match "[a-z][0-9]" 10 "k7" 2) == 1 && (glob_match "[a-z][0-9]" 10 "K7" 2) == 0
  ok4 = (glob_match "[!0-9]*" 7 "foo" 3) == 1 && (glob_match "[!0-9]*" 7 "9foo" 4) == 0
  ok5 = (glob_match "[^a-c]*" 7 "z9" 2) == 1 && (glob_match "[^a-c]*" 7 "b9" 2) == 0
  ok6 = (glob_match "\\*\\?\\[a\\]" 9 "*?[a]" 5) == 1 && (glob_match "\\*\\?\\[a\\]" 9 "xyz" 3) == 0
  ok7 = (glob_match "*" 1 "" 0) == 1 && (glob_match "" 0 "" 0) == 1 && (glob_match "" 0 "x" 1) == 0
  ok8 = (glob_match "a*b*c" 5 "axxxbyyyc" 9) == 1 && (glob_match "[]a]" 4 "]" 1) == 1 && (glob_match "[abc" 4 "[abc" 4) == 1
  ok = ok1 && ok2 && ok3 && ok4 && ok5 && ok6 && ok7 && ok8
  out = bytes_new 16
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;
    let app_path = tmp.join("glob_app.ultra");
    let exe_path = tmp.join("glob_app_bin");
    std::fs::write(&app_path, app_src).unwrap();

    // Check
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "glob_app check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // JIT
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "glob_app JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // Native AOT (`(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "glob_app AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "glob_app AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // `ultra pull` roundtrip & identical BLAKE3 content hash
    let pulled = tmp.join("glob_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "glob_app pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original `use std/glob` module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "glob_app pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v037_aot_io_inliner_soundness_and_speed() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v037_inliner_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Exercises:
    // - nested helper-calling-helper (step_outer -> mix_mid -> fold_leaf)
    // - variable-shadowing hygiene (caller & callees all mutate locals named `x`, `i`, `n`)
    // - conditional local initialization inside a callee invoked in a loop
    // - value-returning `if ... else ...` tail in a callee
    // - `use std/str` (`str_lower_in_place` / `str_upper_in_place`) inside a tight loop
    // - recursive callee (`tri_rec`) & allocating callee (`alloc_len`) preserved un-inlined
    let src = r#"use std/str

io fold_leaf (x, i, n)
  if (i & 1) != 0
    bonus = 7
  end
  x = x ^ (i * 3 + 1)
  n = n + 1
  if (x & 3) == 0
    x + bonus + n
  else
    x + bonus
  end

io mix_mid (x, i, n)
  a = fold_leaf x i n
  i = i + 100
  n = n + 200
  x = a ^ (i - 100)
  x

io step_outer (x, i, n)
  t = mix_mid x i n
  x = t + (i & 15)
  x

io tri_rec (n)
  if n <= 0
    0
  else
    n + (tri_rec (n - 1))
  end

io alloc_len (k)
  tmp = bytes_new 32
  bytes_push_i64 tmp k
  bytes_len tmp

io main ()
  x = 12345
  i = 77
  n = 999
  acc = 0
  for k in 0..200000
    acc = step_outer acc k 13
  end
  # Caller's x, i, n must be untouched by callee shadowing!
  hygiene_ok = (x == 12345) && (i == 77) && (n == 999)

  # `std/str` helpers in a tight loop
  buf = bytes_new 32
  bytes_push buf "AbCdEf09XyZ!" 12
  for r in 0..5000
    str_lower_in_place buf
    str_upper_in_place buf
  end
  str_lower_in_place buf
  str_ok = mem_eq (bytes_ptr buf) "abcdef09xyz!" 12

  # Recursive & allocating helpers stay sound
  rec_val = tri_rec 20
  alloc_sum = 0
  for m in 0..2000
    alloc_sum = alloc_sum + (alloc_len m)
  end

  out = bytes_new 128
  bytes_push_i64 out acc
  bytes_push_u8 out ' '
  bytes_push_i64 out hygiene_ok
  bytes_push_u8 out ' '
  bytes_push_i64 out str_ok
  bytes_push_u8 out ' '
  bytes_push_i64 out rec_val
  bytes_push_u8 out ' '
  bytes_push_i64 out alloc_sum
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("inliner_app.ultra");
    let exe_path = tmp.join("inliner_app_bin");
    std::fs::write(&app_path, src).unwrap();

    // 1. Check (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "inliner_app check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success(),
        "inliner_app JIT failed: stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );
    let jit_out = String::from_utf8_lossy(&jit.stdout).trim().to_string();
    let parts: Vec<&str> = jit_out.split_whitespace().collect();
    assert_eq!(parts.len(), 5, "unexpected JIT output: {jit_out:?}");
    assert_eq!(parts[1], "1", "caller variable hygiene failed: {jit_out:?}");
    assert_eq!(parts[2], "1", "std/str loop failed: {jit_out:?}");
    assert_eq!(parts[3], "210", "recursive helper failed: {jit_out:?}");

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "inliner_app AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success(),
        "inliner_app AOT run failed: stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );
    let aot_out = String::from_utf8_lossy(&aot.stdout).trim().to_string();
    assert_eq!(
        aot_out, jit_out,
        "AOT output must match JIT output bit-for-bit (AOT={aot_out:?}, JIT={jit_out:?})"
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 canonical hash
    let pulled = tmp.join("inliner_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "inliner_app pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original un-inlined module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == jit_out,
        "pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v037_pure_stdlib_bytes_fmt_sort() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v037_stdlib_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"use std/bytes
use std/fmt
use std/sort

io main ()
  # 1. std/bytes: bytes_eq, bytes_index_u8, bytes_count_u8, bytes_reverse_in_place, bytes_slice_copy
  a = bytes_new 16
  bytes_push a "abracadabra"
  b = bytes_new 16
  bytes_push b "abracadabra"
  c = bytes_new 16
  bytes_push c "abracadabrb"
  ok = (bytes_eq a b) == 1
  ok = ok && ((bytes_eq a a) == 1)
  ok = ok && ((bytes_eq a c) == 0)
  ok = ok && ((bytes_index_u8 a 'c') == 4)
  ok = ok && ((bytes_index_u8 a 'z') == -1)
  ok = ok && ((bytes_count_u8 a 'a') == 5)
  ok = ok && ((bytes_count_u8 a 'z') == 0)

  sl = bytes_slice_copy a 4 4
  ok = ok && (str_eq (bytes_ptr sl) (bytes_len sl) "cada")
  sl_clamped = bytes_slice_copy a -3 3
  ok = ok && (str_eq (bytes_ptr sl_clamped) (bytes_len sl_clamped) "abr")
  sl_empty = bytes_slice_copy a 99 5
  ok = ok && ((bytes_len sl_empty) == 0)

  bytes_reverse_in_place a
  ok = ok && (str_eq (bytes_ptr a) (bytes_len a) "arbadacarba")

  # 2. std/fmt: fmt_push_repeat, fmt_push_hex_u64, fmt_push_pad_i64
  f1 = bytes_new 32
  fmt_push_repeat f1 '*' 4
  fmt_push_u8_check = bytes_len f1
  ok = ok && (fmt_push_u8_check == 4) && (str_eq (bytes_ptr f1) (bytes_len f1) "****")

  f2 = bytes_new 32
  fmt_push_hex_u64 f2 0
  bytes_push_u8 f2 ':'
  fmt_push_hex_u64 f2 0xdeadbeef
  ok = ok && (str_eq (bytes_ptr f2) (bytes_len f2) "0:deadbeef")

  f3 = bytes_new 64
  fmt_push_pad_i64 f3 42 5 '0'
  bytes_push_u8 f3 ','
  fmt_push_pad_i64 f3 -7 5 '0'
  bytes_push_u8 f3 ','
  fmt_push_pad_i64 f3 12 4 ' '
  ok = ok && (str_eq (bytes_ptr f3) (bytes_len f3) "00042,-0007,  12")

  # 3. std/sort: vec_is_sorted, vec_binary_search, vec_dedup_in_place
  v = vec_new 16
  vec_push v 9
  vec_push v 2
  vec_push v 5
  vec_push v 2
  vec_push v 9
  vec_push v 5
  vec_push v 1
  ok = ok && ((vec_is_sorted v) == 0)

  vec_sort v
  ok = ok && ((vec_is_sorted v) == 1)
  new_len = vec_dedup_in_place v
  ok = ok && (new_len == 4) && ((vec_len v) == 4)
  ok = ok && (v[0] == 1) && (v[1] == 2) && (v[2] == 5) && (v[3] == 9)
  ok = ok && ((vec_binary_search v 1) == 0)
  ok = ok && ((vec_binary_search v 5) == 2)
  ok = ok && ((vec_binary_search v 9) == 3)
  ok = ok && ((vec_binary_search v 4) == -1)

  # Tight loop exercising AOT inliner on std/bytes + std/sort helpers
  hits = 0
  for k in 0..1000
    idx = vec_binary_search v 5
    cnt = bytes_count_u8 a 'a'
    hits += idx + cnt
  end
  ok = ok && (hits == 7000)

  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("stdlib_v037_app.ultra");
    let exe_path = tmp.join("stdlib_v037_bin");
    std::fs::write(&app_path, src).unwrap();

    // 1. Check (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "stdlib_v037 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "stdlib_v037 JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "stdlib_v037 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "stdlib_v037 AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("stdlib_v037_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "stdlib_v037 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original `use std/bytes+fmt+sort` module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "stdlib_v037 pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v038_checker_safety_licm_and_std_parse_utf8() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v038_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Part 1: Static checker rejects io arity mismatch, undefined io call, and duplicate io param.
    let bad_arity = tmp.join("bad_arity.ultra");
    std::fs::write(
        &bad_arity,
        r#"io add2 (a, b)
  return a + b

io main ()
  x = add2 1
  return x
"#,
    )
    .unwrap();
    let out = Command::new(bin)
        .args(["check", bad_arity.to_str().unwrap()])
        .output()
        .unwrap();
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success() && msg.contains("expects 2 arg(s), got 1"),
        "expected io arity mismatch diagnostic, got: {msg}"
    );

    let undef_io = tmp.join("undef_io.ultra");
    std::fs::write(
        &undef_io,
        r#"io main ()
  x = io_call missing_helper 1 2
  return x
"#,
    )
    .unwrap();
    let out = Command::new(bin)
        .args(["check", undef_io.to_str().unwrap()])
        .output()
        .unwrap();
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success() && msg.contains("unknown io `missing_helper`"),
        "expected undefined io call diagnostic, got: {msg}"
    );

    let dup_param = tmp.join("dup_param.ultra");
    std::fs::write(
        &dup_param,
        r#"io bad_dup (x, x)
  return x
"#,
    )
    .unwrap();
    let out = Command::new(bin)
        .args(["check", dup_param.to_str().unwrap()])
        .output()
        .unwrap();
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success() && msg.contains("duplicate parameter `x`"),
        "expected duplicate io parameter diagnostic, got: {msg}"
    );

    // Part 2: `use std/parse` + `use std/utf8` + LICM (`bytes[i]`/`vec[i]`) + guard-clause inlining
    let src = r#"use std/parse
use std/utf8

io main ()
  ok = 1

  # 1. std/parse ASCII classifiers (early-return guard-clause helpers)
  ok = ok && ((is_ascii_digit '0') == 1) && ((is_ascii_digit '9') == 1)
  ok = ok && ((is_ascii_digit 'a') == 0) && ((is_ascii_digit '/') == 0)
  ok = ok && ((is_ascii_alpha 'a') == 1) && ((is_ascii_alpha 'Z') == 1)
  ok = ok && ((is_ascii_alpha '5') == 0) && ((is_ascii_alpha '_') == 0)
  ok = ok && ((is_ascii_alnum '7') == 1) && ((is_ascii_alnum 'M') == 1)
  ok = ok && ((is_ascii_alnum '-') == 0)
  ok = ok && ((is_ascii_space ' ') == 1) && ((is_ascii_space '\t') == 1)
  ok = ok && ((is_ascii_space '\n') == 1) && ((is_ascii_space '\r') == 1)
  ok = ok && ((is_ascii_space 'x') == 0)

  # 2. std/parse: parse_hex_u64 & parse_u64_strict
  h1 = bytes_new 16
  bytes_push h1 "0xdeadBEEF"
  ok = ok && ((parse_hex_u64 (bytes_ptr h1) (bytes_len h1)) == 3735928559)
  h2 = bytes_new 16
  bytes_push h2 "FF"
  ok = ok && ((parse_hex_u64 (bytes_ptr h2) (bytes_len h2)) == 255)
  h3 = bytes_new 16
  bytes_push h3 "0X"
  ok = ok && ((parse_hex_u64 (bytes_ptr h3) (bytes_len h3)) == -1)
  h4 = bytes_new 16
  bytes_push h4 "12g4"
  ok = ok && ((parse_hex_u64 (bytes_ptr h4) (bytes_len h4)) == -1)

  u1 = bytes_new 32
  bytes_push u1 "9223372036854775807"
  ok = ok && ((parse_u64_strict (bytes_ptr u1) (bytes_len u1)) == 9223372036854775807)
  u2 = bytes_new 32
  bytes_push u2 "9223372036854775808"
  ok = ok && ((parse_u64_strict (bytes_ptr u2) (bytes_len u2)) == -1)
  u3 = bytes_new 16
  bytes_push u3 "12a4"
  ok = ok && ((parse_u64_strict (bytes_ptr u3) (bytes_len u3)) == -1)
  u4 = bytes_new 8
  ok = ok && ((parse_u64_strict (bytes_ptr u4) (bytes_len u4)) == -1)

  # 3. std/utf8: valid 1B-4B UTF-8 + emoji (A + é + € + 🚀 = 4 chars, 10 bytes)
  valid = bytes_new 16
  bytes_push_u8 valid 65
  bytes_push_u8 valid 195
  bytes_push_u8 valid 169
  bytes_push_u8 valid 226
  bytes_push_u8 valid 130
  bytes_push_u8 valid 172
  bytes_push_u8 valid 240
  bytes_push_u8 valid 159
  bytes_push_u8 valid 154
  bytes_push_u8 valid 128
  ok = ok && ((utf8_is_valid valid) == 1)
  ok = ok && ((utf8_char_count valid) == 4)

  # Invalid: overlong 2B (0xC0 0xAF)
  ov2 = bytes_new 4
  bytes_push_u8 ov2 192
  bytes_push_u8 ov2 175
  ok = ok && ((utf8_is_valid ov2) == 0)

  # Invalid: overlong 3B (0xE0 0x80 0xAF)
  ov3 = bytes_new 4
  bytes_push_u8 ov3 224
  bytes_push_u8 ov3 128
  bytes_push_u8 ov3 175
  ok = ok && ((utf8_is_valid ov3) == 0)

  # Invalid: UTF-16 surrogate U+D800 (0xED 0xA0 0x80)
  surr = bytes_new 4
  bytes_push_u8 surr 237
  bytes_push_u8 surr 160
  bytes_push_u8 surr 128
  ok = ok && ((utf8_is_valid surr) == 0)

  # Invalid: above U+10FFFF (0xF4 0x90 0x80 0x80)
  hi4 = bytes_new 4
  bytes_push_u8 hi4 244
  bytes_push_u8 hi4 144
  bytes_push_u8 hi4 128
  bytes_push_u8 hi4 128
  ok = ok && ((utf8_is_valid hi4) == 0)

  # Invalid: truncated 4B sequence (0xF0 0x9F 0x9A)
  trunc4 = bytes_new 4
  bytes_push_u8 trunc4 240
  bytes_push_u8 trunc4 159
  bytes_push_u8 trunc4 154
  ok = ok && ((utf8_is_valid trunc4) == 0)

  # Invalid: stray continuation byte (0x80)
  stray = bytes_new 4
  bytes_push_u8 stray 128
  ok = ok && ((utf8_is_valid stray) == 0)

  # 4. Tight loops exercising AOT BCE+LICM (`bytes[i]` & `vec[i]`) + early-return inlining
  buf = bytes_new 256
  v = vec_new 256
  for i in 0..200
    c = '0' + (i % 10)
    bytes_push_u8 buf c
    vec_push v (i + 1)
  end
  digits = 0
  n_buf = bytes_len buf
  for i in 0..n_buf
    digits += is_ascii_digit (buf[i])
  end
  ok = ok && (digits == 200)

  vsum = 0
  n_v = vec_len v
  for i in 0..n_v
    vsum += v[i]
  end
  ok = ok && (vsum == 20100)

  u_hits = 0
  for k in 0..500
    u_hits += utf8_char_count valid
  end
  ok = ok && (u_hits == 2000)

  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("v038_app.ultra");
    let exe_path = tmp.join("v038_bin");
    std::fs::write(&app_path, src).unwrap();

    // 1. Check (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v038 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "v038 JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v038 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "v038 AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v038_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v038 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original `use std/parse+utf8` module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "v038 pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v039_aot_constprop_while_bce_and_std_base64_csv() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v039_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"use encoding/base64
use std/csv
use std/bytes
use std/str
use std/utf8

io _check_b64 (raw_p, raw_n, exp_p, exp_n)
  raw = bytes_new raw_n
  if raw_n > 0
    bytes_push raw raw_p raw_n
  end
  exp = bytes_new exp_n
  if exp_n > 0
    bytes_push exp exp_p exp_n
  end
  enc = base64_encode raw
  if enc == 0
    return 0
  end
  if (bytes_eq enc exp) == 0
    return 0
  end
  dec = base64_decode enc
  if dec == 0
    return 0
  end
  return bytes_eq dec raw

io main ()
  ok = 1

  # 1. std/base64: RFC 4648 Section 10 test vectors (encode + decode roundtrip)
  ok = ok && (_check_b64 "" 0 "" 0)
  ok = ok && (_check_b64 "f" 1 "Zg==" 4)
  ok = ok && (_check_b64 "fo" 2 "Zm8=" 4)
  ok = ok && (_check_b64 "foo" 3 "Zm9v" 4)
  ok = ok && (_check_b64 "foob" 4 "Zm9vYg==" 8)
  ok = ok && (_check_b64 "fooba" 5 "Zm9vYmE=" 8)
  ok = ok && (_check_b64 "foobar" 6 "Zm9vYmFy" 8)

  # Binary bytes: [0x00, 0xFF, 0x80] -> "AP+A" and full 0..255 roundtrip
  bin3 = bytes_new 3
  bytes_push_u8 bin3 0
  bytes_push_u8 bin3 255
  bytes_push_u8 bin3 128
  enc3 = base64_encode bin3
  ok = ok && (enc3 != 0) && (str_eq (bytes_ptr enc3) (bytes_len enc3) "AP+A")
  dec3 = base64_decode enc3
  ok = ok && (dec3 != 0) && ((bytes_eq dec3 bin3) == 1)

  all256 = bytes_new 256
  for i in 0..256
    bytes_push_u8 all256 i
  end
  enc256 = base64_encode all256
  ok = ok && (enc256 != 0) && ((bytes_len enc256) == 344)
  dec256 = base64_decode enc256
  ok = ok && (dec256 != 0) && ((bytes_eq dec256 all256) == 1)

  # Strict RFC 4648 invalid rejection
  bad1 = bytes_new 8; bytes_push bad1 "abc"
  ok = ok && ((base64_decode bad1) == 0)
  bad2 = bytes_new 8; bytes_push bad2 "Zg=!"
  ok = ok && ((base64_decode bad2) == 0)
  bad3 = bytes_new 8; bytes_push bad3 "Z=g="
  ok = ok && ((base64_decode bad3) == 0)
  bad4 = bytes_new 8; bytes_push bad4 "===="
  ok = ok && ((base64_decode bad4) == 0)
  bad5 = bytes_new 8; bytes_push bad5 "Zh=="
  ok = ok && ((base64_decode bad5) == 0)
  bad6 = bytes_new 8; bytes_push bad6 "Zm9="
  ok = ok && ((base64_decode bad6) == 0)

  # 2. std/csv: RFC 4180 writer + parser roundtrip (plain, comma, doubled quotes, newline)
  f0 = bytes_new 16; bytes_push f0 "hello"
  f1 = bytes_new 16; bytes_push f1 "a,b"
  f2 = bytes_new 16
  bytes_push f2 "say "
  bytes_push_u8 f2 '"'
  bytes_push f2 "hi"
  bytes_push_u8 f2 '"'
  f3 = bytes_new 16
  bytes_push f3 "line1"
  bytes_push_u8 f3 '\n'
  bytes_push f3 "line2"

  row = bytes_new 128
  csv_write_field row (bytes_ptr f0) (bytes_len f0)
  bytes_push_u8 row ','
  csv_write_field row (bytes_ptr f1) (bytes_len f1)
  bytes_push_u8 row ','
  csv_write_field row (bytes_ptr f2) (bytes_len f2)
  bytes_push_u8 row ','
  csv_write_field row (bytes_ptr f3) (bytes_len f3)

  # Verify wire format has expected quoted comma & doubled "" escape
  exp_wire = bytes_new 128
  bytes_push exp_wire "hello,"
  bytes_push_u8 exp_wire '"'; bytes_push exp_wire "a,b"; bytes_push_u8 exp_wire '"'
  bytes_push_u8 exp_wire ','
  bytes_push_u8 exp_wire '"'; bytes_push exp_wire "say "
  bytes_push_u8 exp_wire '"'; bytes_push_u8 exp_wire '"'
  bytes_push exp_wire "hi"
  bytes_push_u8 exp_wire '"'; bytes_push_u8 exp_wire '"'
  bytes_push_u8 exp_wire '"'
  bytes_push_u8 exp_wire ','
  bytes_push_u8 exp_wire '"'; bytes_push exp_wire "line1"; bytes_push_u8 exp_wire '\n'; bytes_push exp_wire "line2"; bytes_push_u8 exp_wire '"'
  ok = ok && ((bytes_eq row exp_wire) == 1)

  # Parse fields back with csv_next_field
  cell = bytes_new 64
  pos = csv_next_field row 0 cell
  ok = ok && (pos > 0) && ((bytes_eq cell f0) == 1)
  pos = csv_next_field row pos cell
  ok = ok && (pos > 0) && ((bytes_eq cell f1) == 1)
  pos = csv_next_field row pos cell
  ok = ok && (pos > 0) && ((bytes_eq cell f2) == 1)
  pos = csv_next_field row pos cell
  ok = ok && (pos == -1) && ((bytes_eq cell f3) == 1)

  # Empty middle field & CRLF termination + trailing comma
  crlf = bytes_new 16
  bytes_push crlf "x,,z"
  bytes_push_u8 crlf '\r'
  bytes_push_u8 crlf '\n'
  pos = csv_next_field crlf 0 cell
  ok = ok && (pos == 2) && (str_eq (bytes_ptr cell) (bytes_len cell) "x")
  pos = csv_next_field crlf pos cell
  ok = ok && (pos == 3) && ((bytes_len cell) == 0)
  pos = csv_next_field crlf pos cell
  ok = ok && (pos == -1) && (str_eq (bytes_ptr cell) (bytes_len cell) "z")

  trail = bytes_new 8; bytes_push trail "k,"
  pos = csv_next_field trail 0 cell
  ok = ok && (pos == 2) && (str_eq (bytes_ptr cell) (bytes_len cell) "k")
  pos = csv_next_field trail pos cell
  ok = ok && (pos == -1) && ((bytes_len cell) == 0)

  # 3. AOT v0.39 optimizations: while i < n BCE+LICM + inlined constprop str_starts_with + utf8_is_valid
  wb = bytes_new 256
  wv = vec_new 256
  for k in 0..200
    bytes_push_u8 wb (k % 100)
    vec_push wv (k + 1)
  end
  bn = bytes_len wb
  bsum = 0
  bi = 0
  while bi < bn
    bsum += wb[bi]
    bi += 1
  end
  ok = ok && (bsum == 9900)

  vn = vec_len wv
  vsum = 0
  vi = 0
  while vi < vn
    vsum += wv[vi]
    vi += 1
  end
  ok = ok && (vsum == 20100)

  hay = bytes_new 32; bytes_push hay "ultralang_v039"
  sw_hits = 0
  for k in 0..500
    sw_hits += str_starts_with (bytes_ptr hay) (bytes_len hay) "ultra" 5
  end
  ok = ok && (sw_hits == 500)
  ok = ok && ((utf8_is_valid hay) == 1)

  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("v039_app.ultra");
    let exe_path = tmp.join("v039_bin");
    std::fs::write(&app_path, src).unwrap();

    // 1. Check (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v039 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "v039 JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v039 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "v039 AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v039_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v039 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original `use std/base64+csv` module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "v039 pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v040_named_cols_for_runs_and_aot_fn_inline() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v040_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"state V040Room
tbl clients cap 2 (authed, role)
rel members cap 4 arity 2
inv no_dangling members 0 clients
inv authed_only col_implies_no_rel clients authed 0 members 0

tx CONNECT (cid:0..1)
  guard !(tbl_has clients cid)
  tbl_put clients cid 0 1
  return 1

tx AUTH (cid:0..1)
  guard tbl_has clients cid
  tbl_set clients cid authed 1
  return 1

tx PROMOTE (cid:0..1, r:1..2)
  guard tbl_has clients cid && tbl_get clients cid authed == 1
  tbl_set clients cid role r
  return 1

tx JOIN (cid:0..1, ch:0..1)
  guard tbl_has clients cid && tbl_get clients cid authed == 1
  guard !(rel_has members cid ch)
  rel_add members cid ch
  return 1

tx DROP (cid:0..1)
  guard tbl_has clients cid
  rel_del_where members 0 cid
  tbl_del clients cid
  return 1

tx HAS (cid:0..1, ch:0..1)
  return (rel_has members cid ch)

lut WORD = ['a'..'z', 'A'..'Z', '0'..'9', '_']

fn mix_step (acc:i64, x:i64) -> i64
  a = acc ^ (x * 2654435761)
  b = (a >> 7) ^ a
  b + 17

io main ()
  ok = 1

  # 1. Named columns across tx + io tbl_get + col_implies_no_rel
  ok = ok && (CONNECT 1 == 1)
  ok = ok && (tbl_get clients 1 authed == 0)
  ok = ok && (tbl_get clients 1 role == 1)
  ok = ok && (JOIN 1 0 == 0)
  ok = ok && (AUTH 1 == 1)
  ok = ok && (tbl_get clients 1 authed == 1)
  ok = ok && (PROMOTE 1 2 == 1)
  ok = ok && (tbl_get clients 1 role == 2)
  ok = ok && (JOIN 1 0 == 1)
  ok = ok && (HAS 1 0 == 1)
  ok = ok && (DROP 1 == 1)
  ok = ok && (HAS 1 0 == 0)

  # 2. for_runs SIMD runs on bytes handle (with continue & break) + ptr/len form
  txt = bytes_new 64
  bytes_push txt "  alpha, x, beta_2, stop_here, tail  "
  runs = 0
  total_len = 0
  for_runs p l in txt WORD
    if l == 1
      continue
    end
    if str_eq p l "stop_here"
      break
    end
    runs += 1
    total_len += l
  end
  ok = ok && (runs == 2) && (total_len == 11)

  all_runs = 0
  for_runs p2 l2 in (bytes_ptr txt) (bytes_len txt) WORD
    all_runs += 1
  end
  ok = ok && (all_runs == 5)

  # 3. Pure fn call inside tight io loop (inlined in AOT)
  acc = 42
  for i in 0..200
    acc = mix_step acc i
  end
  acc2 = 42
  for i in 0..200
    a = acc2 ^ (i * 2654435761)
    b = (a >> 7) ^ a
    acc2 = b + 17
  end
  ok = ok && (acc == acc2)

  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("v040_app.ultra");
    let exe_path = tmp.join("v040_bin");
    std::fs::write(&app_path, src).unwrap();

    // 0. Bit-identical canonical BLAKE3 hash vs numeric-indexed equivalent
    let numeric_src = src
        .replace(
            "inv authed_only col_implies_no_rel clients authed 0 members 0",
            "inv authed_only col_implies_no_rel clients 0 0 members 0",
        )
        .replace("tbl_set clients cid authed 1", "tbl_set clients cid 0 1")
        .replace("tbl_set clients cid role r", "tbl_set clients cid 1 r")
        .replace("tbl_get clients cid authed", "tbl_get clients cid 0")
        .replace("tbl_get clients 1 authed", "tbl_get clients 1 0")
        .replace("tbl_get clients 1 role", "tbl_get clients 1 1");
    let (named_mod, _) = ultra_ir::load_module_path(&app_path).expect("load named");
    let numeric_path = tmp.join("v040_numeric.ultra");
    std::fs::write(&numeric_path, &numeric_src).unwrap();
    let (numeric_mod, _) = ultra_ir::load_module_path(&numeric_path).expect("load numeric");
    assert_eq!(
        named_mod.content_hash(),
        numeric_mod.content_hash(),
        "named columns must canonicalize to bit-identical BLAKE3 hash vs numeric indices"
    );

    // 1. `ultra check` (`exhaustive:true` and `ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("exhaustive:true") && chk_out.contains("ext:0"),
        "v040 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "v040 JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v040 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "v040 AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v040_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v040 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        named_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v0.40 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "v040 pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v041_inline_push_promotion_and_clear() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v041_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Create a >= 64 KiB file so `file_read` returns a read-only mmap UltraBytes (`is_mmap == 1`).
    let mmap_path = tmp.join("ro_mmap.bin");
    let mut mmap_bytes = vec![65u8; 70_000];
    mmap_bytes[69_999] = 90;
    std::fs::write(&mmap_path, &mmap_bytes).unwrap();
    let mmap_path_str = mmap_path.to_str().unwrap();

    let src = format!(
        r#"io copy_shift (b:bytes, out:bytes)
  n = bytes_len b
  i = 0
  while i < n
    c = b[i]
    bytes_push_u8 out ((c + 1) & 255)
    i += 1
  end
  bytes_len out

io push_early_break ()
  b = bytes_new 8
  for i 0 1000
    bytes_push_u8 b (i & 255)
    if i == 123
      break
    end
  end
  ok = (bytes_len b == 124) && (b[0] == 0) && (b[123] == 123)
  ok

io push_early_return (early)
  b = bytes_new 8
  for i 0 1000
    bytes_push_u8 b (i & 255)
    if i == 123
      if early != 0
        return (bytes_len b * 1000 + b[123])
      end
      break
    end
  end
  bytes_len b * 1000 + b[123]

io main ()
  ok = 1

  # 1. bytes_push_u8 grow from 16 -> 50k
  b = bytes_new 16
  for i 0 50000
    bytes_push_u8 b ((i * 7 + 3) & 255)
  end
  ok = ok && (bytes_len b == 50000)
  for i 0 50000
    if b[i] != ((i * 7 + 3) & 255)
      ok = 0
    end
  end

  # 2. bytes_push_u8 & bytes_clear on NULL handle
  z = 0
  bytes_push_u8 z 65
  for i 0 32
    bytes_push_u8 z (i & 255)
  end
  bytes_clear z
  ok = ok && (bytes_len z == 0)

  # 3. Read-only mmap + bytes_clear + re-push (and direct push on fresh mmap)
  m = file_read "{mmap_path_str}"
  ok = ok && (bytes_len m == 70000) && (m[0] == 65) && (m[69999] == 90)
  bytes_clear m
  ok = ok && (bytes_len m == 0)
  for i 0 1024
    bytes_push_u8 m ((i * 5 + 1) & 255)
  end
  ok = ok && (bytes_len m == 1024)
  for i 0 1024
    if m[i] != ((i * 5 + 1) & 255)
      ok = 0
    end
  end

  m2 = file_read "{mmap_path_str}"
  for i 0 100
    bytes_push_u8 m2 (i & 255)
  end
  ok = ok && (bytes_len m2 == 70100) && (m2[0] == 65) && (m2[69999] == 90) && (m2[70000] == 0) && (m2[70099] == 99)

  # 4. Self-alias out == b (must not read stale data ptr across realloc)
  a = bytes_new 8
  for i 0 128
    bytes_push_u8 a (i & 255)
  end
  dst = bytes_new 8
  l_distinct = copy_shift a dst
  l_self = copy_shift a a
  ok = ok && (l_distinct == 128) && (l_self == 256)
  for i 0 128
    if (dst[i] != ((i + 1) & 255)) || (a[i] != (i & 255)) || (a[128 + i] != ((i + 1) & 255))
      ok = 0
    end
  end

  # 5. Early break and early return write-back from promoted push loops
  eb = push_early_break
  ok = ok && (eb == 1)
  er1 = push_early_return 1
  er0 = push_early_return 0
  ok = ok && (er1 == 124123)
  ok = ok && (er0 == 124123)

  # 6. vec_push grow -> 20k, NULL, vec_clear + re-push
  v = vec_new 8
  for i 0 20000
    vec_push v (i * 3 - 7)
  end
  ok = ok && (vec_len v == 20000)
  for i 0 20000
    if v[i] != (i * 3 - 7)
      ok = 0
    end
  end

  vz = 0
  vec_push vz 42
  for i 0 32
    vec_push vz i
  end
  vec_clear vz
  ok = ok && (vec_len vz == 0)

  vec_clear v
  ok = ok && (vec_len v == 0)
  for i 0 5000
    vec_push v (i * 11 + 5)
  end
  ok = ok && (vec_len v == 5000)
  for i 0 5000
    if v[i] != (i * 11 + 5)
      ok = 0
    end
  end

  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#
    );

    let app_path = tmp.join("v041_app.ultra");
    let exe_path = tmp.join("v041_bin");
    std::fs::write(&app_path, &src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v041 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "v041 JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v041 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "v041 AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v041_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v041 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v041 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "v041 pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v042_aot_const_bytes_push_and_const_get_bce() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v042_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Create a >= 64 KiB file so `file_read` returns a read-only mmap UltraBytes (`is_mmap == 1`).
    let mmap_path = tmp.join("ro_mmap_v042.bin");
    let mut mmap_bytes = vec![b'X'; 70_000];
    mmap_bytes[0] = b'A';
    mmap_bytes[69_999] = b'Z';
    std::fs::write(&mmap_path, &mmap_bytes).unwrap();
    let mmap_path_str = mmap_path.to_str().unwrap();

    // 16-entry and 64-entry const tables for `const_get` range BCE + OOB safety tests.
    let t16 = (0..16)
        .map(|i| (i * 11 + 5).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let t64 = (0..64)
        .map(|i| (i * 7 + 3).to_string())
        .collect::<Vec<_>>()
        .join(", ");

    let src = format!(
        r#"const T16 = [{t16}]
const T64 = [{t64}]

fn lut_masked (x:i64) -> i64
  m = x & 63
  const_get T64 m

io test_const_get_bce_and_safety (flag, neg_oob, hi_oob)
  ok = 1

  # 1a. Proven in-bounds lookups from `b[i]` (0..255), `& 63` (0..63), `ptr_read_u8`, and `for i 0 64`
  b = bytes_new 64
  for i 0 64
    bytes_push_u8 b i
  end
  s_bytes = 0
  s_ptr = 0
  p = bytes_ptr b
  for i 0 64
    c = b[i]
    k = c & 63
    s_bytes += const_get T64 k
    u = ptr_read_u8 p i
    s_ptr += const_get T64 (u & 63)
  end
  # Sum(i=0..63) of (7*i + 3) = 7*(63*64/2) + 3*64 = 14112 + 192 = 14304
  ok = ok && (s_bytes == 14304) && (s_ptr == 14304)

  # 1b. Inlined fn const_get + literal in-bounds & out-of-bounds clamping (clamps to [0, len-1])
  ok = ok && (lut_masked 19 == (19 * 7 + 3))
  ok = ok && (const_get T16 0 == 5) && (const_get T16 15 == 170)
  ok = ok && (const_get T16 -1 == 5) && (const_get T16 16 == 170) && (const_get T16 999 == 170)

  # 1c. Runtime OOB safety (clamping) & branch merge (both branches bounded)
  ok = ok && (const_get T64 neg_oob == 3) && (const_get T64 hi_oob == 444)
  idx = 0
  if flag != 0
    idx = (neg_oob & 15)
  else
    idx = (hi_oob & 63)
  end
  # Both branches bounded (< 64) -> valid lookup
  ok = ok && (const_get T64 idx == (idx * 7 + 3))

  # 1d. Loop mutation invalidation: `k` starts bounded (0), then gets mutated past 15 in loop.
  # Range tracking MUST invalidate `k` inside the loop so OOB reads clamp safely to T16[15]=170!
  k = 0
  l_sum = 0
  for step 0 25
    l_sum += const_get T16 k
    k += 1
  end
  # Sum(k=0..15) of (11*k + 5) = 1400; k=16..24 (9 iters) clamp to 170 -> 1400 + 1530 = 2930.
  ok = ok && (l_sum == 2930)

  # Also test negative mutation inside while loop: m=-1..-5 (5 iters) clamp to T16[0]=5
  m = 5
  n_sum = 0
  while m >= -5
    n_sum += const_get T16 m
    m -= 1
  end
  # Sum(m=0..5) of (11*m + 5) = 195; m=-1..-5 clamp to 5 -> 195 + 25 = 220.
  ok = ok && (n_sum == 220)

  ok

io test_bytes_push_const_inline_and_promoted ()
  ok = 1

  # 2a. All constant lengths 1..=16 via Str literals (inline fast path + realloc from cap=4)
  s = bytes_new 4
  bytes_push s "1" 1
  bytes_push s "22" 2
  bytes_push s "333" 3
  bytes_push s "4444" 4
  bytes_push s "55555" 5
  bytes_push s "666666" 6
  bytes_push s "7777777" 7
  bytes_push s "88888888" 8
  bytes_push s "999999999" 9
  bytes_push s "aaaaaaaaaa" 10
  bytes_push s "bbbbbbbbbbb" 11
  bytes_push s "cccccccccccc" 12
  bytes_push s "ddddddddddddd" 13
  bytes_push s "eeeeeeeeeeeeee" 14
  bytes_push s "fffffffffffffff" 15
  bytes_push s "0123456789abcdef" 16
  # Total = 1+2+...+16 = 136
  ok = ok && (bytes_len s == 136)
  ok = ok && (s[0] == '1') && (s[1] == '2') && (s[3] == '3') && (s[6] == '4')
  ok = ok && (s[10] == '5') && (s[15] == '6') && (s[21] == '7') && (s[28] == '8')
  ok = ok && (s[36] == '9') && (s[45] == 'a') && (s[55] == 'b') && (s[66] == 'c')
  ok = ok && (s[78] == 'd') && (s[91] == 'e') && (s[105] == 'f')
  ok = ok && (s[120] == '0') && (s[135] == 'f')

  # 2b. Runtime `ptr` constant-length pushes 1..=16 (realloc from cap=4)
  src = bytes_new 64
  bytes_push src "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789" 36
  sp = bytes_ptr src
  r = bytes_new 4
  bytes_push r (sp + 0) 1
  bytes_push r (sp + 1) 2
  bytes_push r (sp + 3) 3
  bytes_push r (sp + 6) 4
  bytes_push r (sp + 10) 5
  bytes_push r (sp + 15) 6
  bytes_push r (sp + 21) 7
  bytes_push r (sp + 0) 8
  bytes_push r (sp + 8) 9
  bytes_push r (sp + 17) 10
  bytes_push r (sp + 0) 12
  bytes_push r (sp + 12) 15
  bytes_push r (sp + 20) 16
  # Total = 1+2+3+4+5+6+7+8+9+10+12+15+16 = 98
  ok = ok && (bytes_len r == 98)
  ok = ok && (r[0] == 'A') && (r[27] == '1') && (r[28] == 'A') && (r[82] == 'U') && (r[97] == '9')

  # 2c. NULL handle `h` and NULL `ptr` safety (both outside & inside promoted loop)
  z = 0
  bytes_push z "hello" 5
  bytes_push z (sp + 0) 8
  ok = ok && (bytes_len z == 0)

  null_p = 0
  np_b = bytes_new 8
  bytes_push np_b "ok" 2
  bytes_push np_b null_p 4
  bytes_push np_b null_p 16
  ok = ok && (bytes_len np_b == 2) && (np_b[0] == 'o') && (np_b[1] == 'k')

  # 2d. Promoted loop combining `bytes_push_u8` + const-len `bytes_push` (Str + runtime ptr + NULL ptr)
  # Starts with tiny cap=8 and grows past 20 KB across multiple reallocs!
  lp = bytes_new 8
  for i 0 800
    bytes_push_u8 lp '['
    bytes_push lp "k=" 2
    bytes_push lp (sp + (i & 15)) 5
    bytes_push lp null_p 4
    bytes_push lp ",tail=0123456789" 16
    bytes_push_u8 lp ']'
  end
  # Each iteration pushes 1 + 2 + 5 + 0 + 16 + 1 = 25 bytes => 800 * 25 = 20000 bytes
  ok = ok && (bytes_len lp == 20000)
  ok = ok && (lp[0] == '[') && (lp[1] == 'k') && (lp[2] == '=') && (lp[3] == 'A') && (lp[24] == ']')
  # Last iteration i=799 -> i&15 = 15 -> 'P'
  last = 799 * 25
  ok = ok && (lp[last] == '[') && (lp[last + 3] == 'P') && (lp[last + 23] == '9') && (lp[last + 24] == ']')

  # 2e. Read-only `mmap` handle: direct inline const push AND promoted loop const push
  m1 = file_read "{mmap_path_str}"
  ok = ok && (bytes_len m1 == 70000) && (m1[0] == 'A') && (m1[69999] == 'Z')
  bytes_push m1 "TAIL!" 5
  bytes_push m1 (sp + 0) 16
  ok = ok && (bytes_len m1 == 70021)
  ok = ok && (m1[0] == 'A') && (m1[69999] == 'Z') && (m1[70000] == 'T') && (m1[70004] == '!') && (m1[70005] == 'A') && (m1[70020] == 'P')

  m2 = file_read "{mmap_path_str}"
  for i 0 20
    bytes_push_u8 m2 ':'
    bytes_push m2 "abc" 3
    bytes_push m2 (sp + 26) 8
  end
  # 70000 + 20 * 12 = 70240
  ok = ok && (bytes_len m2 == 70240)
  ok = ok && (m2[69999] == 'Z') && (m2[70000] == ':') && (m2[70001] == 'a') && (m2[70004] == '0') && (m2[70239] == '7')

  # 2f. Early break write-back in promoted loop with mixed `bytes_push_u8` + const `bytes_push`
  eb = bytes_new 4
  for i 0 500
    bytes_push eb "row:" 4
    bytes_push_u8 eb ('0' + (i & 7))
    if i == 31
      break
    end
  end
  ok = ok && (bytes_len eb == 160) && (eb[0] == 'r') && (eb[159] == '7')

  ok

io main ()
  ok1 = test_const_get_bce_and_safety 1 -17 1000
  ok2 = test_const_get_bce_and_safety 0 -17 1000
  ok3 = test_bytes_push_const_inline_and_promoted
  ok = ok1 && ok2 && ok3
  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#
    );

    let app_path = tmp.join("v042_app.ultra");
    let exe_path = tmp.join("v042_bin");
    std::fs::write(&app_path, &src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v042 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "v042 JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v042 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "v042 AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v042_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v042 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v042 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "v042 pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v043_aot_rot_ushr_and_lut_base64() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v043_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"use encoding/base64
use std/bytes

fn sha512_sigma0 (x:i64) -> i64
  r28 = ((x >> 28) & 0x0000000FFFFFFFFF) | (x << 36)
  r34 = (x << 30) | ((x >> 34) & 0x000000003FFFFFFF)
  r39 = ((x >> 39) & 0x0000000001FFFFFF) ^ (x << 25)
  r28 ^ r34 ^ r39

fn sha512_sigma1 (x:i64) -> i64
  r14 = ((x >> 14) & 0x0003FFFFFFFFFFFF) | (x << 50)
  r18 = ((x >> 18) & 0x00003FFFFFFFFFFF) | (x << 46)
  r41 = (x << 23) | ((x >> 41) & 0x00000000007FFFFF)
  r14 ^ r18 ^ r41

fn sha256_s0_clean (y:i64) -> i64
  w = y & 0xFFFFFFFF
  r7 = (w >> 7) | ((w & 0x7F) << 25)
  r18 = (w >> 18) | ((w & 0x3FFFF) << 14)
  s3 = w >> 3
  r7 ^ r18 ^ s3

io test_rot_ushr_peepholes (x, y, z, take_full)
  ok = 1
  min64 = 1 << 63
  neg1 = -1

  # 1a. 64-bit ushr on negative / high-bit-set inputs
  ok = ok && (((neg1 >> 1) & 0x7FFFFFFFFFFFFFFF) == 0x7FFFFFFFFFFFFFFF)
  ok = ok && (((neg1 >> 32) & 0xFFFFFFFF) == 0xFFFFFFFF)
  ok = ok && (((neg1 >> 63) & 1) == 1)
  ok = ok && (((min64 >> 1) & 0x7FFFFFFFFFFFFFFF) == (1 << 62))
  ok = ok && (((min64 >> 63) & 1) == 1)
  ok = ok && (((x >> 16) & 0x0000FFFFFFFFFFFF) == 280223976814164)

  # 1b. 64-bit rotr (OR, XOR, swapped operand order) in io & pure fn
  r8 = ((x >> 8) & 0x00FFFFFFFFFFFFFF) | (x << 56)
  r16 = (x << 48) ^ ((x >> 16) & 0x0000FFFFFFFFFFFF)
  r_min = ((min64 >> 63) & 1) | (min64 << 1)
  r_one = ((1 >> 1) & 0x7FFFFFFFFFFFFFFF) | (1 << 63)
  r_neg = ((neg1 >> 17) & 0x00007FFFFFFFFFFF) | (neg1 << 47)
  ok = ok && (r8 == 1224658842671273010)
  ok = ok && (r16 == 3607663525500581460)
  ok = ok && (r_min == 1)
  ok = ok && (r_one == min64)
  ok = ok && (r_neg == -1)
  ok = ok && ((sha512_sigma0 x) == 5204619585009040980)
  ok = ok && ((sha512_sigma1 x) == -8575716958325396840)

  # 1c. 32-bit ushr & clean / outer-masked / demanded-Low32 rotr on high-bit inputs
  u32_a = (y & 0xFFFFFFFF) >> 4
  u32_b = (y >> 4) & 0x0FFFFFFF
  ok = ok && (u32_a == 267242409) && (u32_b == 267242409)

  clean32 = ((y & 0xFFFFFFFF) >> 8) | ((y & 0xFF) << 24)
  outer32 = (((y & 0xFFFFFFFF) >> 8) | (y << 24)) & 0xFFFFFFFF
  ok = ok && (clean32 == 2566839482) && (outer32 == 2566839482)

  # Backward demanded-bits Low32 chain (unmasked intermediate rotr32 consumed under & 0xFFFFFFFF)
  d_r7 = ((y & 0xFFFFFFFF) >> 7) | (y << 25)
  d_r18 = ((y & 0xFFFFFFFF) >> 18) | (y << 14)
  d_s0 = (d_r7 ^ d_r18 ^ ((y & 0xFFFFFFFF) >> 3)) & 0xFFFFFFFF
  ok = ok && (d_s0 == 8393105) && ((sha256_s0_clean y) == 8393105)

  # 1d. Upper-bit preservation under Full64 demand (unmasked Rotr32Dirty MUST keep upper 32 bits)
  dirty_y = ((y & 0xFFFFFFFF) >> 8) | (y << 24)
  dirty_z = ((z & 0xFFFFFFFF) >> 8) | (z << 24)
  ok = ok && (dirty_y == -320255964554054)
  ok = ok && (((dirty_y >> 32) & 0xFFFFFFFF) == 0xFFFEDCBA)
  ok = ok && (dirty_z == 8718648622624726202)
  ok = ok && (((dirty_z >> 32) & 0xFFFFFFFF) == 0x78FEDCBA)

  # 1e. Join lattice soundness: one branch demands Low32, other demands Full64 -> must preserve upper 32 bits
  mixed = ((z & 0xFFFFFFFF) >> 8) | (z << 24)
  joined_ok = 0
  if take_full == 1
    joined_ok = (mixed == 8718648622624726202)
  else
    joined_ok = ((mixed & 0xFFFFFFFF) == 2566839482)
  end
  ok = ok && joined_ok

  # 1f. Loop-carried 64-bit rotate mix (verifies SSA BitDef stays sound across loop back-edges)
  acc = x
  for i 0 16
    acc = ((((acc >> 13) & 0x0007FFFFFFFFFFFF) | (acc << 51)) ^ (acc + i))
  end
  # Compare against identical independent computation with non-peephole reference
  ref = x
  for i 0 16
    lo_s = (ref >> 13) & 0x0007FFFFFFFFFFFF
    hi_s = ref << 51
    ref = ((lo_s | hi_s) ^ (ref + i))
  end
  ok = ok && (acc == ref) && (acc != x)

  return ok

io _b64_expect (raw_p, raw_n, exp_p, exp_n)
  raw = bytes_new raw_n
  if raw_n > 0
    bytes_push raw raw_p raw_n
  end
  exp = bytes_new exp_n
  if exp_n > 0
    bytes_push exp exp_p exp_n
  end
  enc = base64_encode raw
  if enc == 0
    return 0
  end
  if (bytes_eq enc exp) == 0
    return 0
  end
  dec = base64_decode enc
  if dec == 0
    return 0
  end
  return bytes_eq dec raw

io test_lut_base64 ()
  ok = 1
  # 2a. Null handle & RFC 4648 Section 10 vectors
  ok = ok && ((base64_encode 0) == 0) && ((base64_decode 0) == 0)
  ok = ok && (_b64_expect "" 0 "" 0)
  ok = ok && (_b64_expect "f" 1 "Zg==" 4)
  ok = ok && (_b64_expect "fo" 2 "Zm8=" 4)
  ok = ok && (_b64_expect "foo" 3 "Zm9v" 4)
  ok = ok && (_b64_expect "foob" 4 "Zm9vYg==" 8)
  ok = ok && (_b64_expect "fooba" 5 "Zm9vYmE=" 8)
  ok = ok && (_b64_expect "foobar" 6 "Zm9vYmFy" 8)

  # 2b. Valid canonical pad-bit cases (low 4 bits == 0 for '==', low 2 bits == 0 for '=')
  v1 = bytes_new 4; bytes_push v1 "AA=="
  d1:bytes = base64_decode v1
  ok = ok && (d1 != 0) && (bytes_len d1 == 1) && (d1[0] == 0)
  v2 = bytes_new 4; bytes_push v2 "/w=="
  d2:bytes = base64_decode v2
  ok = ok && (d2 != 0) && (bytes_len d2 == 1) && (d2[0] == 255)
  v3 = bytes_new 4; bytes_push v3 "AAA="
  d3:bytes = base64_decode v3
  ok = ok && (d3 != 0) && (bytes_len d3 == 2) && (d3[0] == 0) && (d3[1] == 0)
  v4 = bytes_new 4; bytes_push v4 "//8="
  d4:bytes = base64_decode v4
  ok = ok && (d4 != 0) && (bytes_len d4 == 2) && (d4[0] == 255) && (d4[1] == 255)

  # 2c. Invalid non-canonical pad bits & malformed inputs MUST return 0
  bad_len = bytes_new 4; bytes_push bad_len "abc"
  ok = ok && ((base64_decode bad_len) == 0)
  bad_chr = bytes_new 4; bytes_push bad_chr "ab$d"
  ok = ok && ((base64_decode bad_chr) == 0)
  bad_mid = bytes_new 4; bytes_push bad_mid "a=aa"
  ok = ok && ((base64_decode bad_mid) == 0)
  bad_pad2_a = bytes_new 4; bytes_push bad_pad2_a "AB=="
  ok = ok && ((base64_decode bad_pad2_a) == 0)
  bad_pad2_b = bytes_new 4; bytes_push bad_pad2_b "AP=="
  ok = ok && ((base64_decode bad_pad2_b) == 0)
  bad_pad1_a = bytes_new 4; bytes_push bad_pad1_a "AAB="
  ok = ok && ((base64_decode bad_pad1_a) == 0)
  bad_pad1_b = bytes_new 4; bytes_push bad_pad1_b "AA/="
  ok = ok && ((base64_decode bad_pad1_b) == 0)
  bad_hi = bytes_new 4
  bytes_push_u8 bad_hi 'A'
  bytes_push_u8 bad_hi 'A'
  bytes_push_u8 bad_hi 'A'
  bytes_push_u8 bad_hi 200
  ok = ok && ((base64_decode bad_hi) == 0)

  # 2d. Multi-length binary roundtrip (1..1024 covering rem=0,1,2 and all 256 byte values)
  for sz 1021 1025
    buf = bytes_new sz
    for i 0 sz
      bytes_push_u8 buf ((i * 73 + 19) & 255)
    end
    enc = base64_encode buf
    dec = base64_decode enc
    ok = ok && (enc != 0) && (dec != 0) && ((bytes_eq dec buf) == 1)
  end

  return ok

io main ()
  ok1 = test_rot_ushr_peepholes -81985529216486896 -19088744 1311768469143599768 1
  ok2 = test_rot_ushr_peepholes -81985529216486896 -19088744 1311768469143599768 0
  ok3 = test_lut_base64
  ok = ok1 && ok2 && ok3
  out = bytes_new 8
  bytes_push_i64 out ok
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("v043_app.ultra");
    let exe_path = tmp.join("v043_bin");
    std::fs::write(&app_path, src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v043 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success() && String::from_utf8_lossy(&jit.stdout).trim() == "1",
        "v043 JIT failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit.stdout),
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`)
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v043 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success() && String::from_utf8_lossy(&aot.stdout).trim() == "1",
        "v043 AOT run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&aot.stdout),
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v043_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v043 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v043 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout).trim() == "1",
        "v043 pulled re-run failed: stdout={:?} stderr={}",
        String::from_utf8_lossy(&jit2.stdout),
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v044_aot_strength_red_and_inline_push_i64() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v044_e2e_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Create a 70 KiB file so `file_read` genuinely uses read-only `mmap` (>= 64 KiB threshold).
    let mmap_file = tmp.join("mmap_70k.txt");
    let mut mmap_seed = Vec::with_capacity(70_000);
    mmap_seed.extend_from_slice(b"MMAP_HEAD:");
    mmap_seed.resize(70_000, b'A');
    std::fs::write(&mmap_file, &mmap_seed).unwrap();
    let mmap_path = mmap_file.to_string_lossy().replace('\\', "\\\\");

    let src = format!(
        r#"fn pure_strength_check (x:i64) -> i64
  m1 = mul x 8
  m2 = mul 16 x
  m3 = mul x 1
  m4 = mul x 0
  m5 = mul x -1
  u = and x 0x7FFFFFFFFFFFFFFF
  d1 = divz u 8
  d2 = divz u 10
  d3 = divz u 100
  d4 = divz u 3
  d5 = divz u 1000000007
  r1 = mod u 16
  r2 = mod u 10
  r3 = rem u 7
  s1 = divz x 8
  s2 = divz x 10
  s3 = divz x -3
  s4 = mod x 16
  s5 = mod x 10
  s6 = rem x 7
  s7 = divz x -1
  s8 = rem x -1
  a0 = xor m1 m2
  a1 = xor a0 m3
  a2 = xor a1 m4
  a3 = xor a2 m5
  a4 = xor a3 d1
  a5 = xor a4 d2
  a6 = xor a5 d3
  a7 = xor a6 d4
  a8 = xor a7 d5
  a9 = xor a8 r1
  a10 = xor a9 r2
  a11 = xor a10 r3
  a12 = xor a11 s1
  a13 = xor a12 s2
  a14 = xor a13 s3
  a15 = xor a14 s4
  a16 = xor a15 s5
  a17 = xor a16 s6
  a18 = xor a17 s7
  xor a18 s8

io test_strength_case (x)
  acc = 0
  # Constant mul: power-of-2 (both operand orders), 0, 1, -1, large pow2
  acc = (acc * 1315423911) ^ (x * 2) ^ (4 * x) ^ (x * 8) ^ (16 * x) ^ (x * 1024) ^ (x * 4611686018427387904) ^ (x * 0) ^ (x * 1) ^ (x * -1)
  # Signed (unknown sign) div/mod: 0, 1, -1, pow2, non-pow2, negative, large
  acc = (acc * 1315423911) ^ (x / 0) ^ (x / 1) ^ (x / -1) ^ (x / 2) ^ (x / 3) ^ (x / 7) ^ (x / 8) ^ (x / 10) ^ (x / 100) ^ (x / -3) ^ (x / -8) ^ (x / -10) ^ (x / 4611686018427387904) ^ (x / 9223372036854775807)
  acc = (acc * 1315423911) ^ (x % 0) ^ (x % 1) ^ (x % 2) ^ (x % 3) ^ (x % 7) ^ (x % 8) ^ (x % 10) ^ (x % 16) ^ (x % 100) ^ (x % -3) ^ (x % -8) ^ (x % -10) ^ (x % 4611686018427387904) ^ (x % 9223372036854775807)
  # Path-sensitive non_neg_cond_vars narrowing (`if x >= 0` & `while v > 0`)
  p = 0
  if x >= 0
    p = (x / 2) ^ (x / 3) ^ (x / 8) ^ (x / 10) ^ (x / 100) ^ (x / 1000000007) ^ (x % 2) ^ (x % 8) ^ (x % 10) ^ (x % 100) ^ (x % 1000000007)
  end
  acc = (acc * 1315423911) ^ p
  # Proven non-negative via mask & while-loop narrowing
  u = x & 0x7FFFFFFFFFFFFFFF
  acc = (acc * 1315423911) ^ (u / 2) ^ (u / 3) ^ (u / 5) ^ (u / 7) ^ (u / 8) ^ (u / 10) ^ (u / 100) ^ (u / 1000) ^ (u / 1000000007) ^ (u / 4611686018427387904) ^ (u / 9223372036854775807)
  acc = (acc * 1315423911) ^ (u % 2) ^ (u % 3) ^ (u % 5) ^ (u % 7) ^ (u % 8) ^ (u % 10) ^ (u % 16) ^ (u % 100) ^ (u % 1000) ^ (u % 1000000007) ^ (u % 4611686018427387904) ^ (u % 9223372036854775807)
  v = u
  dsum = 0
  while v > 0
    dsum = dsum * 31 + (v % 10)
    v = v / 10
  end
  acc = acc ^ dsum
  # Proven non-negative via `for i 0 256`
  fsum = 0
  for i 0 256
    fsum = fsum + (i / 10) + (i % 10) + (i / 8) + (i % 16) + (i / 3) + (i % 7)
  end
  return acc ^ fsum ^ (pure_strength_check x)

io main ()
  out = bytes_new 0
  # 1. Strength reduction across edge cases: 0, 1, -1, pow2, non-pow2, i64::MIN, i64::MAX
  cases = vec_new 32
  vec_push cases 0
  vec_push cases 1
  vec_push cases -1
  vec_push cases 2
  vec_push cases -2
  vec_push cases 3
  vec_push cases -3
  vec_push cases 7
  vec_push cases -7
  vec_push cases 8
  vec_push cases -8
  vec_push cases 10
  vec_push cases -10
  vec_push cases 16
  vec_push cases -16
  vec_push cases 99
  vec_push cases -99
  vec_push cases 100
  vec_push cases -100
  vec_push cases 1000000007
  vec_push cases -1000000007
  vec_push cases 4611686018427387904
  vec_push cases -4611686018427387904
  vec_push cases 9223372036854775806
  vec_push cases 9223372036854775807
  vec_push cases -9223372036854775807
  vec_push cases (1 << 63)
  nc = vec_len cases
  for i 0 nc
    bytes_push_i64 out (test_strength_case cases[i])
    bytes_push_u8 out '\n'
  end

  # 2. Inline bytes_push_i64 edge cases: NULL no-op, 0, 1..9, multi-digit, negative, i64::MIN, i64::MAX, cap 0 growth
  null_h = 0
  bytes_push_i64 null_h 0
  bytes_push_i64 null_h 123456789
  bytes_push_i64 null_h (1 << 63)

  b0 = bytes_new 0
  bytes_push_i64 b0 0
  bytes_push_u8 b0 ','
  for d 1 10
    bytes_push_i64 b0 d
    bytes_push_u8 b0 ','
  end
  bytes_push_i64 b0 10
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 99
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 100
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 99999999
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 100000000
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 9223372036854775807
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 -1
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 -9
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 -10
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 -99
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 -100
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 -9223372036854775807
  bytes_push_u8 b0 ','
  bytes_push_i64 b0 (1 << 63)
  bytes_push_u8 b0 '\n'

  # 3. Promoted loop-carried bytes_push_i64 starting from cap 0 and cap 16
  b_cap0 = bytes_new 0
  for i 0 1024
    bytes_push_i64 b_cap0 i
    bytes_push_u8 b_cap0 ','
  end
  bytes_push_u8 b_cap0 '\n'

  b_cap16 = bytes_new 16
  for i 0 64
    v = (1 << 63) + i * 288230376151711744
    bytes_push_i64 b_cap16 v
    bytes_push_u8 b_cap16 ','
  end
  bytes_push_u8 b_cap16 '\n'

  # 4. Read-only mmap (>= 64 KiB) via file_read: non-promoted & promoted loop push_i64
  m1 = file_read "{mmap_path}"
  bytes_push_i64 m1 -42
  bytes_push_u8 m1 ','
  bytes_push_i64 m1 (1 << 63)
  m1_ok = (bytes_len m1 == 70024) && (str_eq (bytes_ptr m1 + 70000) 24 "-42,-9223372036854775808")

  m2 = file_read "{mmap_path}"
  for i 0 5
    bytes_push_i64 m2 i
    bytes_push_u8 m2 ','
  end
  m2_ok = (bytes_len m2 == 70010) && (str_eq (bytes_ptr m2 + 70000) 10 "0,1,2,3,4,")

  io_write 1 out
  io_write 1 b0
  io_write 1 b_cap0
  io_write 1 b_cap16
  res = bytes_new 8
  bytes_push_i64 res (m1_ok && m2_ok)
  bytes_push_u8 res '\n'
  io_write 1 res
"#
    );

    let app_path = tmp.join("v044_app.ultra");
    let exe_path = tmp.join("v044_bin");
    std::fs::write(&app_path, &src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v044 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success(),
        "v044 JIT failed: stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );
    let jit_stdout = String::from_utf8(jit.stdout).expect("utf8 JIT stdout");
    assert!(
        jit_stdout.ends_with("\n1\n") && jit_stdout.contains("0,1,2,3,4,5,6,7,8,9,10,99,100,99999999,100000000,9223372036854775807,-1,-9,-10,-99,-100,-9223372036854775807,-9223372036854775808\n"),
        "v044 JIT output missing expected lines: tail={:?}",
        &jit_stdout[jit_stdout.len().saturating_sub(256)..]
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) & byte-for-byte parity with JIT
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v044 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success(),
        "v044 AOT run failed: stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );
    let aot_stdout = String::from_utf8(aot.stdout).expect("utf8 AOT stdout");
    assert_eq!(
        aot_stdout, jit_stdout,
        "v044 AOT output must match JIT byte-for-byte"
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v044_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v044 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v044 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8(jit2.stdout).unwrap() == jit_stdout,
        "v044 pulled re-run failed: stderr={}",
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v045_aot_inline_parse_i64_and_branchless_ifconv() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v045_e2e_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
io my_min (a, b)
  if a < b
    a
  else
    b
  end

io my_max (a, b)
  if a > b
    a
  else
    b
  end

io my_abs (x)
  r = x
  if r < 0
    r = 0 - r
  end
  r

io my_clamp (x, lo, hi)
  v = x
  if v < lo
    v = lo
  end
  if v > hi
    v = hi
  end
  v

io safe_div_guard (x, d)
  q = -1
  if d != 0
    q = x / d
  end
  r = -2
  if d != 0
    r = x % d
  end
  q * 1000 + r

io side_effect_guard (flag, log:bytes)
  v = 0
  if flag != 0
    bytes_push_u8 log 'X'
    v = 77
  else
    v = 11
  end
  v

io push_parsed (out:bytes, p, n)
  bytes_push_i64 out (parse_i64 p n)
  bytes_push_u8 out '\n'

io push_lit (out:bytes, s, n)
  bytes_push_i64 out (parse_i64 s n)
  bytes_push_u8 out '\n'

io main ()
  out = bytes_new 8192

  # 1. Inline SWAR parse_i64: NULL, empty, negative len
  push_parsed out 0 0
  push_parsed out 0 8
  push_lit out "" 0
  push_lit out "12345678" 0
  push_lit out "12345678" -5

  # Whitespace, signs, non-whitespace control chars
  push_lit out "   " 3
  push_lit out " \t\r\n42" 6
  push_lit out "  \t -12345678" 13
  push_lit out "  +987654321" 12
  push_lit out "+" 1
  push_lit out "-" 1
  push_lit out "+0" 2
  push_lit out "-0" 2
  push_lit out "--5" 3
  push_lit out "+-5" 3
  # Non-whitespace control char (VT = 11, FF = 12) must stop parsing and yield 0
  ctrl = bytes_new 8
  bytes_push_u8 ctrl 11
  bytes_push ctrl "42"
  push_parsed out (bytes_ptr ctrl) (bytes_len ctrl)
  ctrl2 = bytes_new 8
  bytes_push_u8 ctrl2 12
  bytes_push ctrl2 "42"
  push_parsed out (bytes_ptr ctrl2) (bytes_len ctrl2)

  # Every length 1..=25 (pos & neg) hitting byte tail, SWAR4, SWAR8, multi-SWAR8, & 64-bit wrapping overflow
  digits = "1234567890123456789012345"
  for n 1 26
    # Build padded buffer with trailing '9' sentinel right after slice to catch over-reads
    buf = bytes_new 64
    pad = n % 8
    for k 0 pad
      bytes_push_u8 buf 'Z'
    end
    bytes_push buf digits n
    bytes_push buf "99999999"
    push_parsed out (bytes_ptr buf + pad) n

    nbuf = bytes_new 64
    for k 0 pad
      bytes_push_u8 nbuf 'Z'
    end
    bytes_push_u8 nbuf '-'
    bytes_push nbuf digits n
    bytes_push nbuf "99999999"
    push_parsed out (bytes_ptr nbuf + pad) (n + 1)
  end

  # SWAR4/SWAR8 boundary edges & lane poisoning ('/'=0x2F, ':'=0x3A, letters, leading zeros)
  push_lit out "9999" 4
  push_lit out "99999999" 8
  push_lit out "100000000" 9
  push_lit out "0000000042" 10
  push_lit out "-00000000000000000001" 21
  push_lit out "123/5678" 8
  push_lit out "1234567:" 8
  push_lit out "1234x678" 8
  push_lit out "12a4" 4
  push_lit out "7/99" 4
  push_lit out "12345678:99" 11
  push_lit out "123456789012/456" 16

  # i64::MAX, i64::MIN, and exact overflow boundaries
  push_lit out "9223372036854775807" 19
  push_lit out "-9223372036854775808" 20
  push_lit out "9223372036854775808" 19
  push_lit out "-9223372036854775809" 20
  push_lit out "9999999999999999999999999" 25
  push_lit out "-9999999999999999999999999" 26

  # 2. Branchless if-conversion: min, max, abs, clamp in tight loop
  acc = 0
  for i 0 256
    x = i - 128
    a = my_abs x
    c = my_clamp x -40 40
    mn = my_min a c
    mx = my_max a c
    acc += mn * 3 + mx
  end
  bytes_push_i64 out acc
  bytes_push_u8 out '\n'

  # Branchless to_lower over mixed ASCII including boundary bytes '@', 'A', 'Z', '[', 'a', 'z'
  txt = bytes_new 64
  bytes_push txt "@AZ[Hello, UltraLang v0.45!]az{"
  tn = bytes_len txt
  for i 0 tn
    ch = txt[i]
    if ch >= 'A' && ch <= 'Z'
      ch = ch + 32
    end
    txt[i] = ch
  end
  bytes_push out txt
  bytes_push_u8 out '\n'

  # 3. Non-speculative soundness: guarded Div/Mod with d==0 must NEVER trap
  bytes_push_i64 out (safe_div_guard 100 0)
  bytes_push_u8 out ','
  bytes_push_i64 out (safe_div_guard 100 7)
  bytes_push_u8 out ','
  bytes_push_i64 out (safe_div_guard -100 7)
  bytes_push_u8 out '\n'

  # Non-speculative soundness: guarded side-effect must NOT execute when flag==0
  log = bytes_new 16
  r0 = side_effect_guard 0 log
  r1 = side_effect_guard 1 log
  r2 = side_effect_guard 0 log
  bytes_push_i64 out r0
  bytes_push_u8 out ','
  bytes_push_i64 out r1
  bytes_push_u8 out ','
  bytes_push_i64 out r2
  bytes_push_u8 out ','
  bytes_push_i64 out (bytes_len log)
  bytes_push_u8 out ','
  bytes_push out log
  bytes_push_u8 out '\n'

  io_write 1 out
"#;

    let app_path = tmp.join("v045_app.ultra");
    let exe_path = tmp.join("v045_bin");
    std::fs::write(&app_path, src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v045 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success(),
        "v045 JIT failed: stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );
    let jit_stdout = String::from_utf8(jit.stdout).expect("utf8 JIT stdout");
    assert!(
        jit_stdout.contains("@az[hello, ultralang v0.45!]az{\n")
            && jit_stdout.contains("-1002,14002,-13995\n")
            && jit_stdout.ends_with("11,77,11,1,X\n")
            && jit_stdout.contains("9223372036854775807\n-9223372036854775808\n"),
        "v045 JIT output missing expected markers: tail={:?}",
        &jit_stdout[jit_stdout.len().saturating_sub(320)..]
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) & byte-for-byte parity with JIT
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v045 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success(),
        "v045 AOT run failed: stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );
    let aot_stdout = String::from_utf8(aot.stdout).expect("utf8 AOT stdout");
    assert_eq!(
        aot_stdout, jit_stdout,
        "v045 AOT output must match JIT byte-for-byte"
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v045_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v045 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v045 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8(jit2.stdout).unwrap() == jit_stdout,
        "v045 pulled re-run failed: stderr={}",
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v046_aot_inline_mem_eq_cmp_and_memset() {
    use std::fmt::Write as _;

    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v046_e2e_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let mut src = String::from(
        r#"
io emit_tri (out:bytes, a, al, b, bl, el)
  e = mem_eq a b el
  c = mem_cmp a al b bl
  ci = mem_cmp_ci a al b bl
  bytes_push_i64 out e
  bytes_push_u8 out ','
  bytes_push_i64 out c
  bytes_push_u8 out ','
  bytes_push_i64 out ci
  bytes_push_u8 out '\n'

io check_canary (p, off, n, exp_fill)
  bad = 0
  for i 0 64
    got = ptr_read_u8 p i
    exp = if i >= off && i < off + n then exp_fill else 204 end
    if got != exp
      bad += 1
    end
  end
  bad

io main ()
  out = bytes_new 65536

  # 1. Dynamic mem_eq / mem_cmp / mem_cmp_ci across lengths 0..=128
  #    with varying alignment (n % 7) and sentinel tail bytes (0xAA vs 0x55).
  a_buf = bytes_new 256
  b_buf = bytes_new 256
  for i 0 160
    bytes_push_u8 a_buf 0
    bytes_push_u8 b_buf 0
  end
  ap0 = bytes_ptr a_buf
  bp0 = bytes_ptr b_buf

  for n 0 129
    off_a = n % 7
    off_b = (n * 3 + 1) % 7
    pa = ap0 + off_a
    pb = bp0 + off_b
    for k 0 n
      ch = 33 + ((k * 17 + n) % 90)
      ptr_write_u8 pa k ch
      ptr_write_u8 pb k ch
    end
    # Differing sentinels right after slice to catch any over-read past len
    ptr_write_u8 pa n 170
    ptr_write_u8 pb n 85

    # Equal distinct ptrs, p1 == p2, and unequal lengths (prefix)
    emit_tri out pa n pb n n
    emit_tri out pa n pa n n
    if n > 0
      emit_tri out pa (n - 1) pb n (n - 1)
      emit_tri out pa n pb (n - 1) (n - 1)
      emit_tri out pa (n - 1) pa n (n - 1)
      emit_tri out pa n pa (n - 1) (n - 1)
    end

    # Single-byte mismatch at 0, mid, last (both < and >)
    if n > 0
      orig0 = ptr_read_u8 pb 0
      ptr_write_u8 pb 0 (orig0 + 1)
      emit_tri out pa n pb n n
      emit_tri out pb n pa n n
      ptr_write_u8 pb 0 orig0

      mid = n / 2
      origm = ptr_read_u8 pb mid
      ptr_write_u8 pb mid (origm + 1)
      emit_tri out pa n pb n n
      emit_tri out pb n pa n n
      ptr_write_u8 pb mid origm

      last = n - 1
      origl = ptr_read_u8 pb last
      ptr_write_u8 pb last (origl + 1)
      emit_tri out pa n pb n n
      emit_tri out pb n pa n n
      ptr_write_u8 pb last origl
    end
  end

  # 2. High bytes 0x80..0xFF (unsigned ordering) across short, SWAR, and cold lengths
  hi_lens = vec_new 8
  vec_push hi_lens 1
  vec_push hi_lens 3
  vec_push hi_lens 7
  vec_push hi_lens 8
  vec_push hi_lens 12
  vec_push hi_lens 64
  vec_push hi_lens 65
  for li 0 (vec_len hi_lens)
    n = hi_lens[li]
    for k 0 n
      ptr_write_u8 ap0 k 128
      ptr_write_u8 bp0 k 128
    end
    pos = n - 1
    # 0x7F (127) < 0x80 (128) < 0xFE (254) < 0xFF (255)
    ptr_write_u8 ap0 pos 127
    ptr_write_u8 bp0 pos 128
    emit_tri out ap0 n bp0 n n
    emit_tri out bp0 n ap0 n n
    ptr_write_u8 ap0 pos 128
    ptr_write_u8 bp0 pos 255
    emit_tri out ap0 n bp0 n n
    emit_tri out bp0 n ap0 n n
    ptr_write_u8 ap0 pos 0
    ptr_write_u8 bp0 pos 255
    emit_tri out ap0 n bp0 n n
    ptr_write_u8 ap0 pos 254
    ptr_write_u8 bp0 pos 255
    emit_tri out ap0 n bp0 n n
  end

  # 3. ASCII case boundaries ('@', 'A', 'Z', '[', '`', 'a', 'z', '{', 0x00, 0x7F, 0x80, 0xFF)
  bnd = vec_new 16
  vec_push bnd 0
  vec_push bnd 64
  vec_push bnd 65
  vec_push bnd 90
  vec_push bnd 91
  vec_push bnd 96
  vec_push bnd 97
  vec_push bnd 122
  vec_push bnd 123
  vec_push bnd 127
  vec_push bnd 128
  vec_push bnd 255
  bn = vec_len bnd
  for i 0 bn
    for j 0 bn
      ptr_write_u8 ap0 0 bnd[i]
      ptr_write_u8 bp0 0 bnd[j]
      emit_tri out ap0 1 bp0 1 1
    end
  end

  # Mixed-case equal & boundary-differing strings across 3, 7, 8, 12, 17, 64, 65, 80
  ci_lens = vec_new 8
  vec_push ci_lens 3
  vec_push ci_lens 7
  vec_push ci_lens 8
  vec_push ci_lens 12
  vec_push ci_lens 17
  vec_push ci_lens 64
  vec_push ci_lens 65
  vec_push ci_lens 80
  for li 0 (vec_len ci_lens)
    n = ci_lens[li]
    for k 0 n
      base = 65 + (k % 26)
      ptr_write_u8 ap0 k base
      ptr_write_u8 bp0 k (base + 32)
    end
    emit_tri out ap0 n bp0 n n
    emit_tri out bp0 n ap0 n n
    # Boundary diff at last byte: '[' (91) vs 'a' (97), '`' (96) vs 'A' (65), '{' (123) vs 'Z' (90)
    ptr_write_u8 ap0 (n - 1) 91
    ptr_write_u8 bp0 (n - 1) 97
    emit_tri out ap0 n bp0 n n
    ptr_write_u8 ap0 (n - 1) 96
    ptr_write_u8 bp0 (n - 1) 65
    emit_tri out ap0 n bp0 n n
    ptr_write_u8 ap0 (n - 1) 123
    ptr_write_u8 bp0 (n - 1) 90
    emit_tri out ap0 n bp0 n n
  end

  # 4. NULL pointers, zero & negative lengths, p1 == p2 edge cases
  z = 0
  emit_tri out z 0 z 0 0
  emit_tri out z 5 z 5 5
  emit_tri out z 5 ap0 5 5
  emit_tri out ap0 5 z 5 5
  emit_tri out z -3 z -1 -2
  emit_tri out z 0 ap0 4 0
  emit_tri out ap0 4 z 0 0
  emit_tri out ap0 -5 bp0 -5 -5
  emit_tri out ap0 -1 bp0 3 0
  emit_tri out ap0 3 bp0 -1 0
  emit_tri out z 0 z 0 -1
  emit_tri out ap0 0 ap0 0 0

  # 5. Constant-length mem_eq (1..=16) with string literals & runtime pointers
  lit = "0123456789abcdef"
  bytes_push_i64 out (mem_eq lit "0123456789abcdef" 16)
  bytes_push_i64 out (mem_eq lit "0123456789abcdeX" 16)
  bytes_push_i64 out (mem_eq lit "01234567" 8)
  bytes_push_i64 out (mem_eq lit "0123456X" 8)
  bytes_push_i64 out (mem_eq lit "0123" 4)
  bytes_push_i64 out (mem_eq lit "012X" 4)
  bytes_push_i64 out (mem_eq lit "0" 1)
  bytes_push_i64 out (mem_eq lit "X" 1)
  bytes_push_i64 out (mem_eq z "01234567" 8)
  bytes_push_u8 out '\n'

  # 6. Small constant mem_set (1..=32, plus 0, -3, 33, and NULL)
  sb = bytes_new 64
  for i 0 64
    bytes_push_u8 sb 204
  end
  sp = bytes_ptr sb
  mem_set z 65 1
  mem_set z 65 8
  mem_set z 65 32
  mem_set sp 65 0
  mem_set sp 65 -3
  bad_total = check_canary sp 0 0 204
"#,
    );

    // Emit constant-length mem_set checks for every n in 1..=33 (both literal and dynamic byte)
    for n in 1usize..=33 {
        let off = (n % 7) + 1;
        let lit_byte: i64 = match n % 5 {
            0 => 0,
            1 => 0x5A,
            2 => 0xFF,
            3 => -1,
            _ => 0x1AB,
        };
        let exp_lit = lit_byte & 0xFF;
        let dyn_byte: i64 = match n % 4 {
            0 => 0x41,
            1 => 0x80,
            2 => -2,
            _ => 0x2345,
        };
        let exp_dyn = dyn_byte & 0xFF;
        let _ = writeln!(src, "  mem_set sp 204 64");
        let _ = writeln!(src, "  mem_set (sp + {off}) {lit_byte} {n}");
        let _ = writeln!(src, "  bad_total += check_canary sp {off} {n} {exp_lit}");
        let _ = writeln!(src, "  mem_set sp 204 64");
        let _ = writeln!(src, "  rb = {dyn_byte} + bad_total");
        let _ = writeln!(src, "  mem_set (sp + {off}) rb {n}");
        let _ = writeln!(src, "  bad_total += check_canary sp {off} {n} {exp_dyn}");
    }

    src.push_str(
        r#"  bytes_push out "memset_bad="
  bytes_push_i64 out bad_total
  bytes_push_u8 out '\n'
  io_write 1 out
"#,
    );

    let app_path = tmp.join("v046_app.ultra");
    let exe_path = tmp.join("v046_bin");
    std::fs::write(&app_path, &src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v046 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success(),
        "v046 JIT failed: stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );
    let jit_stdout = String::from_utf8(jit.stdout).expect("utf8 JIT stdout");
    assert!(
        jit_stdout.contains("101010100\n") && jit_stdout.ends_with("memset_bad=0\n"),
        "v046 JIT output missing expected markers: tail={:?}",
        &jit_stdout[jit_stdout.len().saturating_sub(240)..]
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) & byte-for-byte parity with JIT
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v046 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success(),
        "v046 AOT run failed: stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );
    let aot_stdout = String::from_utf8(aot.stdout).expect("utf8 AOT stdout");
    assert_eq!(
        aot_stdout, jit_stdout,
        "v046 AOT output must match JIT byte-for-byte"
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v046_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v046 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v046 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8(jit2.stdout).unwrap() == jit_stdout,
        "v046 pulled re-run failed: stderr={}",
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v047_bit_compound_assign_and_aot_memfind_map() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v047_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"
state V047
reg mask 0..63 5
inv mask_ok reg_bound mask <= 63

tx BITOPS (a:0..7, s:0..2)
  t = a
  t |= 2
  t &= 15
  t ^= 3
  t <<= s
  t >>= 1
  mask |= t
  mask &= 63
  mask ^= a
  mask <<= 1
  mask >>= 1
  return mask

struct Bits (bits:i64, tag:u8)

io make_key (dst:bytes, klen, seed)
  bytes_clear dst
  for i 0 klen
    bytes_push_u8 dst (33 + ((seed * 31 + i * 17) % 90))
  end

io main ()
  out = bytes_new 16384

  # 1. Bitwise & shift compound assignments across tx regs, io locals, struct.field, b[i]/v[i]/a[i]
  r0 = BITOPS 3 1
  r1 = BITOPS 6 2
  r2 = BITOPS 5 0
  rm = reg_get mask
  bytes_push out "tx="
  bytes_push_i64 out r0; bytes_push_u8 out ','
  bytes_push_i64 out r1; bytes_push_u8 out ','
  bytes_push_i64 out r2; bytes_push_u8 out ','
  bytes_push_i64 out rm; bytes_push_u8 out '\n'

  # io local (positive + negative arithmetic shift)
  x = 13
  x |= 0x60
  x &= 0x77
  x ^= 0x15
  x <<= 3
  x >>= 2
  nx = -128
  nx >>= 3
  nx |= 5
  nx &= -2
  nx ^= 3
  nx <<= 1

  # struct.field (i64 + u8)
  st = alloc Bits
  st.bits = 0x1234
  st.bits |= 0x00F0
  st.bits &= 0x0FFF
  st.bits ^= 0x0555
  st.bits <<= 4
  st.bits >>= 2
  st.tag = 0x15
  st.tag |= 0x42
  st.tag &= 0x7F
  st.tag ^= 0x0F
  st.tag <<= 1
  st.tag >>= 2

  # bytes b[i]
  b = bytes_new 8
  bytes_push_u8 b 0x25
  bytes_push_u8 b 0x80
  b[0] |= 0x18
  b[0] &= 0x3F
  b[0] ^= 0x05
  b[0] <<= 2
  b[0] >>= 1
  b[1] >>= 2
  b[1] |= 0x03

  # vec v[i]
  v = vec_new 4
  vec_push v 0x111
  vec_push v -64
  v[0] |= 0x0F0
  v[0] &= 0x1FF
  v[0] ^= 0x055
  v[0] <<= 3
  v[0] >>= 1
  v[1] >>= 2
  v[1] ^= 7

  # array a[i] (i64[] + u8[])
  ai = array i64 4
  ai[2] = 0x305
  ai[2] |= 0x0FA
  ai[2] &= 0x3FF
  ai[2] ^= 0x123
  ai[2] <<= 2
  ai[2] >>= 1
  au = array u8 4
  au[1] = 0x2A
  au[1] |= 0x51
  au[1] &= 0x7F
  au[1] ^= 0x11
  au[1] <<= 1
  au[1] >>= 1

  bytes_push out "io="
  bytes_push_i64 out x; bytes_push_u8 out ','
  bytes_push_i64 out nx; bytes_push_u8 out ','
  bytes_push_i64 out st.bits; bytes_push_u8 out ','
  bytes_push_i64 out st.tag; bytes_push_u8 out ','
  bytes_push_i64 out b[0]; bytes_push_u8 out ','
  bytes_push_i64 out b[1]; bytes_push_u8 out ','
  bytes_push_i64 out v[0]; bytes_push_u8 out ','
  bytes_push_i64 out v[1]; bytes_push_u8 out ','
  bytes_push_i64 out ai[2]; bytes_push_u8 out ','
  bytes_push_i64 out au[1]; bytes_push_u8 out '\n'

  # 2. Inline SWAR mem_find_u8 (0..=200B, carry traps, high bytes, >255/neg targets, NULL)
  buf = bytes_new 256
  for i 0 224
    bytes_push_u8 buf 0x55
  end
  bp = bytes_ptr buf
  mf_hash = 1469598103934665603

  # Every length 0..=200 with start/mid/end/absent targets (both dynamic byte and literal '\n')
  for n 0 201
    off = n & 7
    p = bp + off
    mem_set p 0x55 n
    # Absent
    r_abs = mem_find_u8 p n '\n'
    mf_hash = (mf_hash ^ (r_abs + 7)) * 1099511628211
    if n > 0
      # Start
      ptr_write_u8 p 0 '\n'
      r_s = mem_find_u8 p n '\n'
      mf_hash = (mf_hash ^ (r_s + 13)) * 1099511628211
      ptr_write_u8 p 0 0x55
      # Mid
      mid = n / 2
      ptr_write_u8 p mid 0xAB
      tc = 0xAB
      r_m = mem_find_u8 p n tc
      mf_hash = (mf_hash ^ (r_m + 29)) * 1099511628211
      ptr_write_u8 p mid 0x55
      # End
      last = n - 1
      ptr_write_u8 p last 0x00
      r_e = mem_find_u8 p n 0
      mf_hash = (mf_hash ^ (r_e + 41)) * 1099511628211
      ptr_write_u8 p last 0x55
    end
  end

  # SWAR carry/borrow trap patterns (0x00/0x01/0x7F/0x80/0x81/0xFE/0xFF adjacent pairs)
  traps = vec_new 8
  vec_push traps 0x00
  vec_push traps 0x01
  vec_push traps 0x02
  vec_push traps 0x7F
  vec_push traps 0x80
  vec_push traps 0x81
  vec_push traps 0xFE
  vec_push traps 0xFF
  tn = vec_len traps
  trap_bad = 0
  for fi 0 tn
    fill_b = traps[fi]
    for ti 0 tn
      if fi != ti
        targ = traps[ti]
        for ln 1 73
          mem_set bp fill_b ln
          if (mem_find_u8 bp ln targ) != -1
            trap_bad += 1
          end
          pos = ln - 1
          ptr_write_u8 bp pos targ
          if (mem_find_u8 bp ln targ) != pos
            trap_bad += 1
          end
          if ln > 9
            ptr_write_u8 bp 7 targ
            if (mem_find_u8 bp ln targ) != 7
              trap_bad += 1
            end
          end
        end
      end
    end
  end

  # Masked target values (>255 / negative) & NULL / negative length guards
  mem_set bp 0x55 32
  ptr_write_u8 bp 11 0x41
  ptr_write_u8 bp 19 0xFF
  z = 0
  c_hi = 0x141
  c_neg = -1
  mf_edge = 0
  if (mem_find_u8 bp 32 c_hi) == 11; mf_edge |= 1; end
  if (mem_find_u8 bp 32 c_neg) == 19; mf_edge |= 2; end
  if (mem_find_u8 z 0 0x41) == -1; mf_edge |= 4; end
  if (mem_find_u8 z 16 0x41) == -1; mf_edge |= 8; end
  if (mem_find_u8 z -5 0x41) == -1; mf_edge |= 16; end
  if (mem_find_u8 bp -1 0x41) == -1; mf_edge |= 32; end
  if (mem_find_u8 bp 0 0x41) == -1; mf_edge |= 64; end

  bytes_push out "mf="
  bytes_push_i64 out mf_hash; bytes_push_u8 out ','
  bytes_push_i64 out trap_bad; bytes_push_u8 out ','
  bytes_push_i64 out mf_edge; bytes_push_u8 out '\n'

  # 3. Inline map_get_i64 / map_has (empty, 0..=64B keys, collisions, tombstones, zero/neg vals, NULL)
  m = map_new
  map_bad = 0
  if (map_has m "missing") != 0; map_bad |= 1; end
  if (map_get_i64 m "missing" -77) != -77; map_bad |= 2; end
  if (map_has z "missing") != 0; map_bad |= 4; end
  if (map_get_i64 z "missing" 99) != 99; map_bad |= 8; end

  # Empty key (0B) + NULL key ptr with len 0 / >0 / <0 (before & after inserting "") + string-valued key
  if (map_has m z 5) != 0; map_bad |= 16; end
  if (map_get_i64 m z 5 -9) != -9; map_bad |= 32; end
  if (map_has m z -3) != 0; map_bad |= 64; end
  map_set_i64 m "" 12345
  if (map_has m "") != 1; map_bad |= 128; end
  if (map_get_i64 m "" -1) != 12345; map_bad |= 256; end
  if (map_has m z 0) != 1; map_bad |= 512; end
  if (map_get_i64 m z 0 -1) != 12345; map_bad |= 1024; end
  if (map_has m z 5) != 1; map_bad |= 2048; end
  if (map_get_i64 m z 5 -9) != 12345; map_bad |= 4096; end
  if (map_has m z -3) != 1; map_bad |= 8192; end
  map_set m "str_only" "hello"
  if (map_has m "str_only") != 1; map_bad |= 16384; end
  if (map_get_i64 m "str_only" -88) != -88; map_bad |= 32768; end

  # Insert 260 keys across lengths 1..=64 (forcing resizes + probe chains), including val=0 & negative vals
  kb = bytes_new 80
  for idx 0 260
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 1)
    val = if idx % 13 == 0 then 0 elif idx % 3 == 0 then -1000000 - idx else idx * 1000 + klen end
    map_set_i64 m kb val
  end

  # Verify all 260 hits + near-miss mutations (first/mid/last byte flipped)
  for idx 0 260
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 1)
    exp = if idx % 13 == 0 then 0 elif idx % 3 == 0 then -1000000 - idx else idx * 1000 + klen end
    if (map_has m kb) != 1; map_bad += 10000; end
    if (map_get_i64 m kb -999999) != exp; map_bad += 10000; end
    # Flip last byte -> guaranteed miss (ASCII 33..122 flipped to 0x01)
    orig = kb[klen - 1]
    kb[klen - 1] = 1
    if (map_has m kb) != 0; map_bad += 10000; end
    if (map_get_i64 m kb -555) != -555; map_bad += 10000; end
    kb[klen - 1] = orig
    # Flip first byte -> guaranteed miss
    orig0 = kb[0]
    kb[0] = 2
    if (map_has m (bytes_ptr kb) (bytes_len kb)) != 0; map_bad += 10000; end
    if (map_get_i64 m (bytes_ptr kb) (bytes_len kb) 777) != 777; map_bad += 10000; end
    kb[0] = orig0
  end

  # Delete all even keys -> create dense tombstones across probe chains
  for idx 0 260
    if (idx & 1) == 0
      klen = 1 + (idx % 64)
      make_key kb klen (idx + 1)
      map_del m kb
    end
  end

  # Verify deleted even keys miss, surviving odd keys behind tombstones still hit
  for idx 0 260
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 1)
    if (idx & 1) == 0
      if (map_has m kb) != 0; map_bad += 100000; end
      if (map_get_i64 m kb -4242) != -4242; map_bad += 100000; end
    else
      exp = if idx % 13 == 0 then 0 elif idx % 3 == 0 then -1000000 - idx else idx * 1000 + klen end
      if (map_has m kb) != 1; map_bad += 100000; end
      if (map_get_i64 m kb -999999) != exp; map_bad += 100000; end
    end
  end

  # Re-insert every 4th key (reusing tombstones) with fresh values including 0
  for idx 0 260
    if (idx & 3) == 0
      klen = 1 + (idx % 64)
      make_key kb klen (idx + 1)
      nval = if idx == 0 then 0 else idx * -77 end
      map_set_i64 m kb nval
    end
  end

  sum_map = 0
  for idx 0 260
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 1)
    h = map_has m kb
    gv = map_get_i64 m kb -31337
    if (idx & 3) == 0
      nval = if idx == 0 then 0 else idx * -77 end
      if h != 1 || gv != nval; map_bad += 1000000; end
    elif (idx & 1) == 0
      if h != 0 || gv != -31337; map_bad += 1000000; end
    else
      exp = if idx % 13 == 0 then 0 elif idx % 3 == 0 then -1000000 - idx else idx * 1000 + klen end
      if h != 1 || gv != exp; map_bad += 1000000; end
    end
    sum_map += gv + h
  end

  bytes_push out "map="
  bytes_push_i64 out map_bad; bytes_push_u8 out ','
  bytes_push_i64 out sum_map; bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("v047_app.ultra");
    let exe_path = tmp.join("v047_bin");
    std::fs::write(&app_path, src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0` and `exhaustive:true`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success()
            && chk_out.contains("ext:0")
            && chk_out.contains("exhaustive:true"),
        "v047 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success(),
        "v047 JIT failed: stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );
    let jit_stdout = String::from_utf8(jit.stdout).expect("utf8 JIT stdout");
    assert!(
        jit_stdout.contains(",0,127\n") && jit_stdout.contains("map=0,"),
        "v047 JIT output missing expected zero-error markers: {jit_stdout:?}"
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) & byte-for-byte parity with JIT
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v047 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success(),
        "v047 AOT run failed: stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );
    let aot_stdout = String::from_utf8(aot.stdout).expect("utf8 AOT stdout");
    assert_eq!(
        aot_stdout, jit_stdout,
        "v047 AOT output must match JIT byte-for-byte"
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v047_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v047 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v047 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8(jit2.stdout).unwrap() == jit_stdout,
        "v047 pulled re-run failed: stderr={}",
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v048_aot_inline_map_add_set_and_str_get() {
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v048_map_e2e_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let bin = env!("CARGO_BIN_EXE_ultra");

    let src = r#"
io make_key (b:bytes, klen, seed)
  bytes_clear b
  for i 0 klen
    ch = 33 + ((seed * 31 + i * 17 + klen * 7) % 89)
    bytes_push_u8 b ch
  end

io make_val (b:bytes, vlen, seed)
  bytes_clear b
  for i 0 vlen
    ch = 48 + ((seed * 13 + i * 23 + vlen * 5) % 74)
    bytes_push_u8 b ch
  end

io main ()
  out = bytes_new 256
  z = 0
  bad = 0

  # 1. NULL handle guards (map_add_i64, map_set_i64, map_get_ptr, map_get_len)
  if (map_add_i64 z "k" 5) != 0; bad |= 1; end
  map_set_i64 z "k" 5
  if (map_get_ptr z "k") != 0; bad |= 2; end
  if (map_get_len z "k") != -1; bad |= 4; end

  # 2. Empty string vlen == 0 vs miss -1, plus NULL key ptr / 0B key / negative len
  m = map_new
  if (map_get_len m "absent") != -1; bad |= 8; end
  if (map_get_ptr m "absent") != 0; bad |= 16; end
  if (map_get_len m z 0) != -1; bad |= 32; end
  if (map_get_ptr m z 0) != 0; bad |= 64; end
  if (map_get_len m z 5) != -1; bad |= 128; end
  if (map_get_len m z -3) != -1; bad |= 256; end

  map_set m "empty" ""
  if (map_get_len m "empty") != 0; bad |= 512; end
  if (map_get_ptr m "empty") == 0; bad |= 1024; end
  if (map_has m "empty") != 1; bad |= 2048; end
  if (map_get_i64 m "empty" -77) != -77; bad |= 4096; end

  map_set m "hello" "world!"
  hp = map_get_ptr m "hello"
  hl = map_get_len m "hello"
  if hl != 6 || hp == 0 || (mem_eq hp "world!" 6) != 1; bad |= 8192; end

  # Empty 0B key & NULL key aliasing (before & after setting "")
  map_set m "" ""
  if (map_get_len m "") != 0 || (map_get_ptr m "") == 0; bad |= 16384; end
  if (map_get_len m z 0) != 0 || (map_get_ptr m z 0) == 0; bad |= 32768; end
  if (map_get_len m z 9) != 0 || (map_get_len m z -4) != 0; bad |= 65536; end
  map_set_i64 m z 5 77
  if (map_get_i64 m "" -1) != 77 || (map_get_len m "") != -1 || (map_get_ptr m "") != 0; bad |= 131072; end
  if (map_add_i64 m z -2 3) != 80 || (map_get_i64 m z 0 -1) != 80; bad |= 262144; end

  # 3. is_int transitions (string -> set_i64 -> string -> add_i64 -> empty string -> add_i64)
  # Test both inline (<=32B) and cold (>32B) keys
  tr_bad = 0
  tk = bytes_new 64
  for mode 0 2
    tlen = if mode == 0 then 9 else 44 end
    make_key tk tlen (900 + mode)
    map_set m tk "alpha"
    tp0 = map_get_ptr m tk
    tl0 = map_get_len m tk
    if tl0 != 5 || tp0 == 0 || (mem_eq tp0 "alpha" 5) != 1; tr_bad |= 1; end
    if (map_get_i64 m tk -99) != -99; tr_bad |= 2; end

    # string -> int via map_set_i64
    map_set_i64 m tk 42
    if (map_get_i64 m tk -99) != 42; tr_bad |= 4; end
    if (map_get_len m tk) != -1 || (map_get_ptr m tk) != 0; tr_bad |= 8; end

    # int -> int inline via map_set_i64 & map_add_i64
    map_set_i64 m tk -15
    if (map_get_i64 m tk 0) != -15; tr_bad |= 16; end
    if (map_add_i64 m tk 20) != 5 || (map_get_i64 m tk 0) != 5; tr_bad |= 32; end

    # int -> string -> int via map_add_i64
    map_set m tk "beta99"
    tp1 = map_get_ptr m tk
    tl1 = map_get_len m tk
    if tl1 != 6 || tp1 == 0 || (mem_eq tp1 "beta99" 6) != 1; tr_bad |= 64; end
    if (map_add_i64 m tk 7) != 7 || (map_get_i64 m tk -1) != 7; tr_bad |= 128; end
    if (map_get_len m tk) != -1 || (map_get_ptr m tk) != 0; tr_bad |= 256; end

    # int -> empty string -> int via map_add_i64
    map_set m tk ""
    if (map_get_len m tk) != 0 || (map_get_ptr m tk) == 0; tr_bad |= 512; end
    if (map_add_i64 m tk -11) != -11 || (map_get_i64 m tk 0) != -11; tr_bad |= 1024; end
    if (map_get_len m tk) != -1 || (map_get_ptr m tk) != 0; tr_bad |= 2048; end
  end

  # 4. Wrapping i64 overflow on inline & cold keys
  ovf_bad = 0
  max_i64 = 9223372036854775807
  min_i64 = max_i64 + 1
  for mode 0 2
    olen = if mode == 0 then 8 else 40 end
    make_key tk olen (1200 + mode)
    map_set_i64 m tk max_i64
    r1 = map_add_i64 m tk 1
    if r1 != min_i64 || (map_get_i64 m tk 0) != min_i64; ovf_bad |= 1; end
    r2 = map_add_i64 m tk -1
    if r2 != max_i64 || (map_get_i64 m tk 0) != max_i64; ovf_bad |= 2; end
    r3 = map_add_i64 m tk max_i64
    if r3 != -2 || (map_get_i64 m tk 0) != -2; ovf_bad |= 4; end
    r4 = map_add_i64 m tk 2
    if r4 != 0 || (map_get_i64 m tk -1) != 0; ovf_bad |= 8; end
  end

  # 5. Exhaustive key lengths 0..=64 (inline 1..=32 + cold 0 and 33..=64)
  len_bad = 0
  lm = map_new
  sm = map_new
  kb = bytes_new 80
  vb = bytes_new 80
  for klen 0 65
    make_key kb klen (3000 + klen)
    # First insert via map_add_i64 (miss -> cold), then hit inline via map_add_i64 & map_set_i64
    a1 = map_add_i64 lm kb (klen + 10)
    a2 = map_add_i64 lm kb (klen * 2)
    if a1 != klen + 10 || a2 != klen * 3 + 10; len_bad += 1; end
    map_set_i64 lm kb (klen * 100 - 50)
    if (map_get_i64 lm kb -1) != klen * 100 - 50; len_bad += 1; end
    if (map_add_i64 lm kb 50) != klen * 100; len_bad += 1; end
    # String map across all key lengths 0..=64 (including empty vals every 8th length)
    vlen = if (klen & 7) == 0 then 0 else (klen % 29) + 1 end
    make_val vb vlen (4000 + klen)
    map_set sm kb vb
    gp = map_get_ptr sm kb
    gl = map_get_len sm kb
    if gl != vlen || gp == 0; len_bad += 1; end
    if vlen > 0 && (mem_eq gp (bytes_ptr vb) vlen) != 1; len_bad += 1; end
  end
  if (map_len lm) != 65 || (map_len sm) != 65; len_bad += 100; end

  # 6. 2,000-key multi-rehash + tombstones after map_del + re-insert + map_clear
  big = map_new
  sbig = map_new
  rehash_bad = 0
  for idx 0 2000
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 17)
    r = map_add_i64 big kb (idx + 1)
    if r != idx + 1; rehash_bad += 1; end
  end
  if (map_len big) != 2000; rehash_bad += 1000; end

  # Second pass: inline hit map_add_i64 on all 2,000 keys, then inline map_set_i64 on every 3rd
  for idx 0 2000
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 17)
    r = map_add_i64 big kb 10
    if r != idx + 11; rehash_bad += 1; end
    if (idx % 3) == 0
      map_set_i64 big kb (idx * -5)
    end
  end

  # Verify all 2,000 keys
  for idx 0 2000
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 17)
    exp = if (idx % 3) == 0 then idx * -5 else idx + 11 end
    if (map_get_i64 big kb -999999) != exp; rehash_bad += 1; end
  end

  # Populate 256 string keys in sbig (including empty values every 7th)
  for idx 0 256
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 5000)
    vlen = if (idx % 7) == 0 then 0 else (idx % 37) + 1 end
    make_val vb vlen (idx + 6000)
    map_set sbig kb vb
  end

  # Delete all even keys from big (1,000 tombstones) and sbig (128 tombstones)
  for idx 0 2000
    if (idx & 1) == 0
      klen = 1 + (idx % 64)
      make_key kb klen (idx + 17)
      map_del big kb
    end
  end
  for idx 0 256
    if (idx & 1) == 0
      klen = 1 + (idx % 64)
      make_key kb klen (idx + 5000)
      map_del sbig kb
    end
  end

  # Update surviving odd keys behind tombstones inline (map_add_i64 / map_set_i64)
  # and re-insert every 4th deleted key via map_add_i64 / map_set_i64
  tomb_bad = 0
  for idx 0 2000
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 17)
    if (idx & 1) == 1
      prev = if (idx % 3) == 0 then idx * -5 else idx + 11 end
      if (idx % 5) == 0
        map_set_i64 big kb (prev + 1000)
        if (map_get_i64 big kb -999999) != prev + 1000; tomb_bad += 1; end
      else
        nv = map_add_i64 big kb 7
        if nv != prev + 7 || (map_get_i64 big kb -999999) != prev + 7; tomb_bad += 1; end
      end
    elif (idx & 3) == 0
      if (idx & 4) == 0
        nv = map_add_i64 big kb (idx + 3)
        if nv != idx + 3; tomb_bad += 1; end
        nv2 = map_add_i64 big kb 1
        if nv2 != idx + 4; tomb_bad += 1; end
      else
        map_set_i64 big kb (idx * 2)
        if (map_get_i64 big kb -999999) != idx * 2; tomb_bad += 1; end
        map_set_i64 big kb (idx * 2 + 1)
        if (map_get_i64 big kb -999999) != idx * 2 + 1; tomb_bad += 1; end
      end
    else
      if (map_has big kb) != 0 || (map_get_len big kb) != -1 || (map_get_ptr big kb) != 0; tomb_bad += 1; end
    end
  end
  if (map_len big) != 1500; tomb_bad += 1000; end

  # Verify sbig behind tombstones (deleted even -> -1/0, surviving odd -> exact bytes incl vlen==0)
  for idx 0 256
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 5000)
    gp = map_get_ptr sbig kb
    gl = map_get_len sbig kb
    if (idx & 1) == 0
      if gl != -1 || gp != 0; tomb_bad += 1; end
    else
      vlen = if (idx % 7) == 0 then 0 else (idx % 37) + 1 end
      make_val vb vlen (idx + 6000)
      if gl != vlen || gp == 0; tomb_bad += 1; end
      if vlen > 0 && (mem_eq gp (bytes_ptr vb) vlen) != 1; tomb_bad += 1; end
    end
  end

  # Rolling checksum over surviving big values
  chk = 0
  for idx 0 2000
    klen = 1 + (idx % 64)
    make_key kb klen (idx + 17)
    chk += map_get_i64 big kb -13
  end

  # 7. map_clear + post-clear miss checks + fresh repopulation
  clr_bad = 0
  map_clear big
  map_clear sbig
  if (map_len big) != 0 || (map_len sbig) != 0; clr_bad |= 1; end
  make_key kb 10 18
  if (map_has big kb) != 0 || (map_get_i64 big kb -55) != -55; clr_bad |= 2; end
  make_key kb 10 5001
  if (map_get_len sbig kb) != -1 || (map_get_ptr sbig kb) != 0; clr_bad |= 4; end

  # Repopulate after map_clear
  if (map_add_i64 big "fresh" 10) != 10; clr_bad |= 8; end
  if (map_add_i64 big "fresh" 25) != 35; clr_bad |= 16; end
  map_set_i64 big "fresh" 99
  if (map_get_i64 big "fresh" 0) != 99; clr_bad |= 32; end
  map_set sbig "e" ""
  map_set sbig "s" "ok!"
  if (map_get_len sbig "e") != 0 || (map_get_ptr sbig "e") == 0; clr_bad |= 64; end
  sp = map_get_ptr sbig "s"
  if (map_get_len sbig "s") != 3 || sp == 0 || (mem_eq sp "ok!" 3) != 1; clr_bad |= 128; end
  if (map_len big) != 1 || (map_len sbig) != 2; clr_bad |= 256; end

  bytes_push out "v048="
  bytes_push_i64 out bad; bytes_push_u8 out ','
  bytes_push_i64 out tr_bad; bytes_push_u8 out ','
  bytes_push_i64 out ovf_bad; bytes_push_u8 out ','
  bytes_push_i64 out len_bad; bytes_push_u8 out ','
  bytes_push_i64 out rehash_bad; bytes_push_u8 out ','
  bytes_push_i64 out tomb_bad; bytes_push_u8 out ','
  bytes_push_i64 out clr_bad; bytes_push_u8 out ','
  bytes_push_i64 out chk; bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let app_path = tmp.join("v048_app.ultra");
    let exe_path = tmp.join("v048_bin");
    std::fs::write(&app_path, src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");

    // 1. `ultra check` (`ext:0`)
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success() && chk_out.contains("ext:0"),
        "v048 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit.status.success(),
        "v048 JIT failed: stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );
    let jit_stdout = String::from_utf8(jit.stdout).expect("utf8 JIT stdout");
    assert!(
        jit_stdout.starts_with("v048=0,0,0,0,0,0,0,"),
        "v048 JIT output missing expected zero-error prefix: {jit_stdout:?}"
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) & byte-for-byte parity with JIT
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v048 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    assert!(
        aot.status.success(),
        "v048 AOT run failed: stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );
    let aot_stdout = String::from_utf8(aot.stdout).expect("utf8 AOT stdout");
    assert_eq!(
        aot_stdout, jit_stdout,
        "v048 AOT output must match JIT byte-for-byte"
    );

    // 4. `ultra pull` roundtrip & bit-identical BLAKE3 content hash
    let pulled = tmp.join("v048_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v048 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v048 module"
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8(jit2.stdout).unwrap() == jit_stdout,
        "v048 pulled re-run failed: stderr={}",
        String::from_utf8_lossy(&jit2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v049_first_class_test_blocks_and_ultra_test_cli() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!(
        "ultra_v049_test_cli_e2e_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Stateful + pure fn + io + `use std/*` app with inline `test` blocks.
    // Verifies:
    // - fresh `tx` state isolation between consecutive tests
    // - `use std/str` & `use std/math` work inside `test` without importing stdlib's tests
    // - JIT and `--aot` modes both pass all 3 user tests
    // - `--filter` runs only matching tests
    // - `ultra build` strips all test symbols while preserving `main`
    // - `ultra pull` roundtrips canonical source (incl. tests) with bit-identical BLAKE3 hash
    let app_src = r#"use std/str
use std/math

state Counter
reg count 0..100 0
inv non_neg reg_bound count ge 0
tx ADD (d:1..10)
  guard count + d <= 100
  count += d
  return count

fn double_i64 (x:i64) -> i64
  x + x

io helper_sum (a, b)
  return a + b

io main ()
  step ADD 7
  o = bytes_new 16
  bytes_push o "main=" 5
  bytes_push_i64 o (reg_get count)
  bytes_push_u8 o '\n'
  io_write 1 o

test tx_isolation_first
  assert_eq (reg_get count) 0
  r = step ADD 5
  assert_eq r 5
  assert_eq (reg_get count) 5
  assert_ne (reg_get count) 0
end

test tx_isolation_second
  # Must start fresh at 0 — mutation from tx_isolation_first must NOT leak!
  assert_eq (reg_get count) 0
  step ADD 3
  assert_eq (reg_get count) 3
end

test fn_io_and_stdlib_helpers
  assert_eq (double_i64 21) 42
  assert_eq (helper_sum 10 32) 42
  assert_eq (clamp_i64 999 0 100) 100
  assert_eq (str_starts_with "ultralang" 9 "ultra" 5) 1
  assert (str_ends_with "ultralang" 9 "lang" 4)
end
"#;

    let app_path = tmp.join("v049_app.ultra");
    let exe_path = tmp.join("v049_app_bin");
    std::fs::write(&app_path, app_src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&app_path).expect("load orig");
    assert_eq!(
        orig_mod.tests.len(),
        3,
        "use std/* must not leak stdlib tests into user module"
    );

    // 1a. `ultra check` passes with `ext:0` and `exhaustive:true`
    let chk = Command::new(bin)
        .args(["check", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success()
            && chk_out.contains("ext:0")
            && chk_out.contains("exhaustive:true"),
        "v049 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 1b. `ultra test` (JIT) runs exactly the 3 user tests (stdlib tests isolated)
    let jit_t = Command::new(bin)
        .args(["test", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let jit_t_out = String::from_utf8_lossy(&jit_t.stdout);
    assert!(
        jit_t.status.success()
            && jit_t_out.contains("PASS tx_isolation_first")
            && jit_t_out.contains("PASS tx_isolation_second")
            && jit_t_out.contains("PASS fn_io_and_stdlib_helpers")
            && jit_t_out.contains("OK tests: 3 passed, 0 failed (jit |"),
        "v049 JIT test failed: stdout={jit_t_out} stderr={}",
        String::from_utf8_lossy(&jit_t.stderr)
    );

    // 1c. `ultra test --aot` runs all 3 user tests in native AOT with fresh process state per test
    let aot_t = Command::new(bin)
        .args(["test", "--aot", app_path.to_str().unwrap()])
        .output()
        .unwrap();
    let aot_t_out = String::from_utf8_lossy(&aot_t.stdout);
    assert!(
        aot_t.status.success()
            && aot_t_out.contains("PASS tx_isolation_first")
            && aot_t_out.contains("PASS tx_isolation_second")
            && aot_t_out.contains("PASS fn_io_and_stdlib_helpers")
            && aot_t_out.contains("OK tests: 3 passed, 0 failed (aot |"),
        "v049 AOT test failed: stdout={aot_t_out} stderr={}",
        String::from_utf8_lossy(&aot_t.stderr)
    );

    // 1d. `ultra test --filter` selects only matching tests
    let flt_t = Command::new(bin)
        .args(["test", app_path.to_str().unwrap(), "--filter", "isolation"])
        .output()
        .unwrap();
    let flt_t_out = String::from_utf8_lossy(&flt_t.stdout);
    assert!(
        flt_t.status.success()
            && flt_t_out.contains("PASS tx_isolation_first")
            && flt_t_out.contains("PASS tx_isolation_second")
            && !flt_t_out.contains("fn_io_and_stdlib_helpers")
            && flt_t_out.contains("OK tests: 2 passed, 0 failed (jit |"),
        "v049 --filter test failed: stdout={flt_t_out} stderr={}",
        String::from_utf8_lossy(&flt_t.stderr)
    );

    // 2. Failing `assert`, `assert_eq`, and `assert_ne` exit 1 with line-number diagnostics (JIT + AOT)
    let fail_src = r#"test fail_assert_cond
  x = 0
  assert x
end

test fail_assert_eq
  assert_eq 41 42
end

test fail_assert_ne
  assert_ne 7 7
end

test still_passes
  assert_eq 1 1
end
"#;
    let fail_path = tmp.join("v049_fail.ultra");
    std::fs::write(&fail_path, fail_src).unwrap();

    for extra_args in [&[][..], &["--aot"][..]] {
        let mut cmd = Command::new(bin);
        cmd.arg("test").args(extra_args).arg(fail_path.to_str().unwrap());
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            out.status.code(),
            Some(1),
            "failing tests ({extra_args:?}) must exit 1: stdout={stdout} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            stdout.contains("FAIL fail_assert_cond")
                && stdout.contains("line 3: assert failed")
                && stdout.contains("FAIL fail_assert_eq")
                && stdout.contains("line 7: assert_eq failed: got 41 != expected 42")
                && stdout.contains("FAIL fail_assert_ne")
                && stdout.contains("line 11: assert_ne failed: got 7 == 7")
                && stdout.contains("PASS still_passes")
                && stdout.contains("FAIL tests: 1 passed, 3 failed"),
            "unexpected failure diagnostics ({extra_args:?}): stdout={stdout}"
        );
    }

    // 3. `ultra build` excludes all test symbols from the compiled native AOT executable
    let bld = Command::new(bin)
        .args([
            "build",
            app_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v049 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let run_exe = Command::new(&exe_path).output().unwrap();
    assert!(
        run_exe.status.success()
            && String::from_utf8_lossy(&run_exe.stdout) == "main=7\n",
        "v049 built binary failed: stdout={} stderr={}",
        String::from_utf8_lossy(&run_exe.stdout),
        String::from_utf8_lossy(&run_exe.stderr)
    );
    if let Ok(nm_out) = Command::new("nm").arg(&exe_path).output()
        && nm_out.status.success()
    {
        let syms = String::from_utf8_lossy(&nm_out.stdout);
        assert!(
            !syms.contains("__ultra_test_")
                && !syms.contains("tx_isolation_first")
                && !syms.contains("fn_io_and_stdlib_helpers"),
            "ultra build must emit zero test symbols in native binary"
        );
    }

    // 4. `ultra pull` roundtrips tests losslessly with bit-identical BLAKE3 content hash
    let pulled = tmp.join("v049_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v049 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "pulled source BLAKE3 content hash must match original v049 module with tests"
    );
    let pulled_t = Command::new(bin)
        .args(["test", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    let pulled_t_out = String::from_utf8_lossy(&pulled_t.stdout);
    assert!(
        pulled_t.status.success() && pulled_t_out.contains("OK tests: 3 passed, 0 failed"),
        "v049 pulled ultra test failed: stdout={pulled_t_out} stderr={}",
        String::from_utf8_lossy(&pulled_t.stderr)
    );

    // 5. `ultra test lib/` passes ALL pure-UltraLang library modules (JIT + AOT)
    let std_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib");
    let std_jit = Command::new(bin)
        .args(["test", std_dir.to_str().unwrap()])
        .output()
        .unwrap();
    let std_jit_out = String::from_utf8_lossy(&std_jit.stdout);
    assert!(
        std_jit.status.success() && std_jit_out.contains(", 0 failed (jit |"),
        "ultra test std/ (JIT) failed: stdout={std_jit_out} stderr={}",
        String::from_utf8_lossy(&std_jit.stderr)
    );
    for mod_file in [
        "base64.ultra::",
        "bytes.ultra::",
        "csv.ultra::",
        "fmt.ultra::",
        "glob.ultra::",
        "math.ultra::",
        "parse.ultra::",
        "sort.ultra::",
        "str.ultra::",
        "utf8.ultra::",
    ] {
        assert!(
            std_jit_out.contains(mod_file),
            "ultra test std/ missing module `{mod_file}`: stdout={std_jit_out}"
        );
    }

    let std_aot = Command::new(bin)
        .args(["test", "--aot", std_dir.to_str().unwrap()])
        .output()
        .unwrap();
    let std_aot_out = String::from_utf8_lossy(&std_aot.stdout);
    assert!(
        std_aot.status.success() && std_aot_out.contains(", 0 failed (aot |"),
        "ultra test --aot std/ failed: stdout={std_aot_out} stderr={}",
        String::from_utf8_lossy(&std_aot.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_v050_aot_cse_and_struct_field_licm() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_v050_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let src = r#"state V050State
reg cnt 0..100 7
inv cnt_bound reg_bound cnt <= 100
tx INC (d:1..5)
  guard cnt + d <= 100
  cnt += d
  return cnt

struct Cfg
  a:i64
  b:i64
  scale:i32
  tag:u8

struct Acc
  total:i64

io mutate_buf (b:bytes)
  bytes_push_u8 b 42
  return 0

io cse_case (x, y, flag, b:bytes, v:vec)
  bytes_push_u8 b 11
  bytes_push_u8 b 22
  vec_push v 10
  vec_push v 20

  # Duplicate pure arithmetic (commutative + non-commutative) & bytes/vec header reads
  s1 = x + y
  s2 = y + x
  m1 = x * y
  m2 = y * x
  d1 = x - y
  d2 = x - y
  p1 = bytes_ptr b
  p2 = bytes_ptr b
  l1 = bytes_len b
  l2 = bytes_len b
  vp1 = vec_ptr v
  vp2 = vec_ptr v
  vl1 = vec_len v
  vl2 = vec_len v

  # Sound invalidation on local redefinition & container mutation
  x = x + 1
  s3 = x + y
  bytes_push_u8 b 33
  l3 = bytes_len b
  vec_push v 30
  vl3 = vec_len v

  # Sound invalidation across branches
  pre_if = x + y
  if flag != 0
    x = x + 10
    in_then = x + y
  else
    in_else = x + y
  end
  post_if = x + y

  # Sound invalidation across ForRange & While loops
  fsum = 0
  for i in 0..4
    fl1 = bytes_len b
    fl2 = bytes_len b
    fsum = fsum + fl1 + fl2 + (i + 1)
  end
  w = 0
  wsum = 0
  while w < 3
    wsum = wsum + w + (x + y)
    w = w + 1
  end

  # Sound RegGet CSE + StepTx invalidation + IoCall aliasing invalidation
  r1 = reg_get cnt
  r2 = reg_get cnt
  _ = step INC 3
  r3 = reg_get cnt

  fresh_b = bytes_new 8
  bytes_push_u8 fresh_b 9
  fb1 = bytes_len fresh_b
  _ = mutate_buf b
  l4 = bytes_len b
  fb2 = bytes_len fresh_b

  peq = (p1 == p2) + (vp1 == vp2)
  return s1 + s2 + m1 + m2 + d1 + d2 + l1 + l2 + l3 + l4 + vl1 + vl2 + vl3 + s3 + pre_if + post_if + fsum + wsum + r1 + r2 + r3 + fb1 + fb2 + peq

io licm_for (cfg:Cfg, n)
  acc = 0
  for i in 0..n
    acc = acc + cfg.a + cfg.b + cfg.scale + cfg.tag + i
  end
  return acc

io licm_while (cfg:Cfg, n)
  acc = 0
  i = 0
  while i < n
    acc = acc + cfg.a * cfg.scale + cfg.b + cfg.tag
    i = i + 1
  end
  return acc

io licm_buf_and_fresh (cfg:Cfg, n)
  loc = alloc Cfg
  loc.a = 13
  loc.b = 29
  loc.scale = (0 - 3)
  loc.tag = 200
  st = alloc Acc
  st.total = 0
  for i in 0..n
    st.total = st.total + (buf_get_i64 loc 0) + (buf_get_i64 loc 8) + loc.scale + (buf_get_u8 loc 20) + cfg.a
  end
  return st.total

io licm_mut_soundness (n)
  # 1. Direct struct mutation inside loop
  s1 = alloc Cfg
  s1.a = 1
  acc1 = 0
  for i in 0..n
    acc1 = acc1 + s1.a
    s1.a = s1.a + 2
  end

  # 2. Aliased struct mutation inside loop
  s2 = alloc Cfg
  s2.a = 10
  alias:Cfg = s2
  acc2 = 0
  for i in 0..n
    acc2 = acc2 + s2.a
    alias.a = alias.a + 3
  end

  # 3. Raw ptr_write mutation inside loop
  s3 = alloc Cfg
  s3.a = 5
  acc3 = 0
  for i in 0..n
    acc3 = acc3 + s3.a
    ptr_write_i64 s3 0 (s3.a + 4)
  end

  # 4. Untyped ptr_read across bytes_set mutation inside loop
  b = bytes_new 16
  bytes_push_u8 b 10
  p = bytes_ptr b
  acc4 = 0
  for i in 0..n
    acc4 = acc4 + (ptr_read_u8 p 0)
    bytes_set b 0 (10 + i + 1)
  end

  return acc1 + acc2 + acc3 + acc4

io main ()
  b1 = bytes_new 16
  v1 = vec_new 8
  c1 = cse_case 4 6 1 b1 v1
  b2 = bytes_new 16
  v2 = vec_new 8
  c2 = cse_case 4 6 0 b2 v2

  cfg = alloc Cfg
  cfg.a = 100
  cfg.b = 200
  cfg.scale = 5
  cfg.tag = 250

  # Valid struct ForRange + While + buf_get/fresh RO + mutable Acc
  l1 = licm_for cfg 10
  l2 = licm_while cfg 10
  l3 = licm_buf_and_fresh cfg 6

  # 0-iteration & >0-iteration NULL struct safety + 0-iteration invalid ptr safety
  z1 = licm_for 0 0
  z2 = licm_while 0 0
  z3 = licm_for 0 5
  z4 = licm_while 0 5
  z5 = licm_for 42 0
  z6 = licm_while 42 0

  # Direct, aliased, ptr_write, and bytes_set mutation soundness
  m1 = licm_mut_soundness 6

  out = bytes_new 64
  bytes_push_i64 out c1
  bytes_push_u8 out ','
  bytes_push_i64 out c2
  bytes_push_u8 out ','
  bytes_push_i64 out l1
  bytes_push_u8 out ','
  bytes_push_i64 out l2
  bytes_push_u8 out ','
  bytes_push_i64 out l3
  bytes_push_u8 out ','
  bytes_push_i64 out (z1 + z2 + z3 + z4 + z5 + z6)
  bytes_push_u8 out ','
  bytes_push_i64 out m1
  bytes_push_u8 out '\n'
  io_write 1 out
"#;

    let src_path = tmp.join("v050_cse_licm.ultra");
    let exe_path = tmp.join("v050_cse_licm_bin");
    std::fs::write(&src_path, src).unwrap();
    let (orig_mod, _) = ultra_ir::load_module_path(&src_path).expect("load orig v050");

    // 1. `ultra check` (`ext:0`, `exhaustive:true`)
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    let chk_out = String::from_utf8_lossy(&chk.stdout);
    assert!(
        chk.status.success()
            && chk_out.contains("ext:0")
            && chk_out.contains("exhaustive:true"),
        "v050 check failed: stdout={chk_out} stderr={}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. JIT (`ultra run`)
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    let jit_out = String::from_utf8_lossy(&jit.stdout).to_string();
    assert!(
        jit.status.success() && !jit_out.trim().is_empty(),
        "v050 JIT failed: stdout={jit_out} stderr={}",
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Native AOT (`ultra build`, asserting `(aot |`) + bit-identical stdout vs JIT
    let bld = Command::new(bin)
        .args([
            "build",
            src_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "v050 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    let aot_out = String::from_utf8_lossy(&aot.stdout).to_string();
    assert!(
        aot.status.success() && aot_out == jit_out,
        "v050 AOT output mismatch: jit={jit_out:?} aot={aot_out:?} stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );

    // Sanity-check exact analytical values for LICM/NULL/mutation parts:
    // l1=5595, l2=9500, l3=6*(13+29-3+200+100)=2034, z_sum=10,
    // m1 = (1+3+5+7+9+11) + (10+13+16+19+22+25) + (5+9+13+17+21+25) + (10+11+12+13+14+15) = 36+105+90+75 = 306
    assert!(
        aot_out.ends_with(",5595,9500,2034,10,306\n"),
        "unexpected v050 LICM analytical output: {aot_out:?}"
    );

    // 4. `ultra pull` roundtrip -> bit-identical BLAKE3 content hash + re-check + re-run
    let pulled = tmp.join("v050_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "v050 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled v050");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "v050 pulled source BLAKE3 hash must match original bit-for-bit"
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "v050 pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );
    let jit2 = Command::new(bin)
        .args(["run", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        jit2.status.success() && String::from_utf8_lossy(&jit2.stdout) == jit_out,
        "v050 pulled re-run mismatch: orig={jit_out:?} pulled={:?}",
        String::from_utf8_lossy(&jit2.stdout)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_rfd0018_hardware_atomics_and_os_threads() {
    let bin = env!("CARGO_BIN_EXE_ultra");
    let tmp = std::env::temp_dir().join(format!("ultra_rfd0018_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Comprehensive RFD0018 multi-threaded stress suite:
    //  1. 8-thread fetch_add contention (200,000 atomic increments, zero lost updates)
    //  2. 8-thread CAS + fence spinlock (80,000 critical-section non-atomic increments)
    //  3. 4-thread lock-free Treiber stack push via CAS (1,000 nodes -> exact sum 499,500)
    //  4. Release/acquire u32 + i64 producer/consumer handoff (1,000 rounds -> sum 1,499,500)
    //  5. thread_join return propagation (incl. negative), invalid/double-join -> -1, cpu_count >= 1
    let src = r#"io worker_fetch_add (sp:i64)
  i = 0
  while i < 25000
    _ = atomic_fetch_add_i64 sp 0 1
    i += 1
  end
  return 25000

io worker_spinlock (sp:i64)
  i = 0
  while i < 10000
    while (atomic_cas_i64 sp 8 0 1) != 0
    end
    atomic_fence
    cur = ptr_read_i64 sp 16
    ptr_write_i64 sp 16 (cur + 1)
    atomic_fence
    atomic_store_i64 sp 8 0
    i += 1
  end
  return 10000

io worker_treiber_push (arg:i64)
  sp = ptr_read_i64 arg 0
  start_id = ptr_read_i64 arg 8
  count = ptr_read_i64 arg 16
  nodes = ptr_read_i64 sp 56
  i = 0
  while i < count
    nid = start_id + i
    noff = nid * 16
    ptr_write_i64 nodes noff nid
    done = 0
    while done == 0
      head = atomic_load_i64 sp 48
      ptr_write_i64 nodes (noff + 8) head
      atomic_fence
      prev = atomic_cas_i64 sp 48 head (nid + 1)
      if prev == head
        done = 1
      end
    end
    i += 1
  end
  return count

io worker_handoff_consumer (sp:i64)
  sum = 0
  round = 0
  while round < 1000
    while (atomic_load_u32 sp 24) != 1
    end
    val = atomic_load_i64 sp 32
    sum += val
    atomic_store_u32 sp 24 2
    round += 1
  end
  atomic_store_i64 sp 40 sum
  return sum

io worker_ret_val (arg:i64)
  return arg * 7 + 13

io main ()
  ncpu = cpu_count
  assert (ncpu >= 1)

  state = bytes_new 256
  sp = bytes_ptr state
  i = 0
  while i < 256
    ptr_write_u8 sp i 0
    i += 1
  end

  # Invalid tid join safety before any spawn
  assert_eq (thread_join 0) -1
  assert_eq (thread_join -1) -1
  assert_eq (thread_join 999) -1
  assert_eq (thread_join 999999) -1

  # 1. Fetch-add contention: 8 threads x 25,000 = 200,000
  tids = vec_new 16
  w = 0
  while w < 8
    t = thread_spawn worker_fetch_add sp
    assert (t > 0)
    vec_push tids t
    w += 1
  end
  w = 0
  while w < 8
    assert_eq (thread_join tids[w]) 25000
    w += 1
  end
  fa_total = atomic_load_i64 sp 0
  assert_eq fa_total 200000
  # Double-join must safely return -1
  assert_eq (thread_join tids[0]) -1

  # 2. CAS + fence spinlock: 8 threads x 10,000 = 80,000
  vec_clear tids
  w = 0
  while w < 8
    t = thread_spawn worker_spinlock sp
    assert (t > 0)
    vec_push tids t
    w += 1
  end
  w = 0
  while w < 8
    assert_eq (thread_join tids[w]) 10000
    w += 1
  end
  sl_total = ptr_read_i64 sp 16
  assert_eq sl_total 80000

  # 3. Lock-free Treiber stack via CAS: 4 threads x 250 nodes = 1,000 nodes
  nodes_buf = bytes_new 16384
  np = bytes_ptr nodes_buf
  ptr_write_i64 sp 48 0
  ptr_write_i64 sp 56 np
  args_buf = bytes_new 256
  ap = bytes_ptr args_buf
  vec_clear tids
  w = 0
  while w < 4
    off = w * 24
    ptr_write_i64 ap off sp
    ptr_write_i64 ap (off + 8) (w * 250)
    ptr_write_i64 ap (off + 16) 250
    t = thread_spawn worker_treiber_push (ap + off)
    assert (t > 0)
    vec_push tids t
    w += 1
  end
  w = 0
  while w < 4
    assert_eq (thread_join tids[w]) 250
    w += 1
  end
  pop_cnt = 0
  pop_sum = 0
  cur_h = atomic_load_i64 sp 48
  while cur_h != 0
    nid = cur_h - 1
    pop_sum += ptr_read_i64 np (nid * 16)
    cur_h = ptr_read_i64 np (nid * 16 + 8)
    pop_cnt += 1
  end
  assert_eq pop_cnt 1000
  assert_eq pop_sum 499500

  # 4. Release/acquire u32 + i64 handoff (1,000 rounds)
  tc = thread_spawn worker_handoff_consumer sp
  assert (tc > 0)
  expected_sum = 0
  round = 0
  while round < 1000
    payload = round * 3 + 1
    expected_sum += payload
    atomic_store_i64 sp 32 payload
    atomic_store_u32 sp 24 1
    while (atomic_load_u32 sp 24) != 2
    end
    round += 1
  end
  c_ret = thread_join tc
  assert_eq c_ret expected_sum
  assert_eq (atomic_load_i64 sp 40) expected_sum

  # 5. Return value propagation (including negative values) & double-join
  tr1 = thread_spawn worker_ret_val 10
  tr2 = thread_spawn worker_ret_val -8
  assert (tr1 > 0 && tr2 > 0)
  assert_eq (thread_join tr1) 83
  assert_eq (thread_join tr2) -43
  assert_eq (thread_join tr1) -1
  assert_eq (thread_join tr2) -1

  out = bytes_new 128
  bytes_push out "PASS fa="
  bytes_push_i64 out fa_total
  bytes_push out " sl="
  bytes_push_i64 out sl_total
  bytes_push out " treiber="
  bytes_push_i64 out pop_sum
  bytes_push out " handoff="
  bytes_push_i64 out c_ret
  bytes_push out " cpu_ok="
  bytes_push_i64 out (if ncpu >= 1 then 1 else 0 end)
  bytes_push out "\n"
  io_write 1 (bytes_ptr out) (bytes_len out)
  return 0
"#;
    let src_path = tmp.join("rfd0018_e2e.ultra");
    std::fs::write(&src_path, src).unwrap();

    // 1. Parse + static type/signature check
    let (orig_mod, _) = ultra_ir::load_module_path(&src_path).expect("load rfd0018");
    let chk = Command::new(bin)
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk.status.success(),
        "rfd0018 check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. Cranelift JIT run
    let jit = Command::new(bin)
        .args(["run", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    let jit_out = String::from_utf8_lossy(&jit.stdout).to_string();
    assert!(
        jit.status.success()
            && jit_out == "PASS fa=200000 sl=80000 treiber=499500 handoff=1499500 cpu_ok=1\n",
        "rfd0018 JIT failed: status={:?} stdout={jit_out:?} stderr={}",
        jit.status,
        String::from_utf8_lossy(&jit.stderr)
    );

    // 3. Cranelift AOT build & execute
    let exe_path = tmp.join("rfd0018_aot");
    let bld = Command::new(bin)
        .args([
            "build",
            src_path.to_str().unwrap(),
            "-o",
            exe_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let bld_out = String::from_utf8_lossy(&bld.stdout);
    assert!(
        bld.status.success() && bld_out.contains("(aot |"),
        "rfd0018 AOT build failed: stdout={bld_out} stderr={}",
        String::from_utf8_lossy(&bld.stderr)
    );
    let aot = Command::new(&exe_path).output().unwrap();
    let aot_out = String::from_utf8_lossy(&aot.stdout).to_string();
    assert!(
        aot.status.success() && aot_out == jit_out,
        "rfd0018 AOT output mismatch: jit={jit_out:?} aot={aot_out:?} stderr={}",
        String::from_utf8_lossy(&aot.stderr)
    );

    // 4. `ultra pull` roundtrip -> bit-identical BLAKE3 content hash + re-check + re-run
    let pulled = tmp.join("rfd0018_pulled.ultra");
    let pl = Command::new(bin)
        .args([
            "pull",
            exe_path.to_str().unwrap(),
            "-o",
            pulled.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pl.status.success(),
        "rfd0018 pull failed: {}",
        String::from_utf8_lossy(&pl.stderr)
    );
    let (pulled_mod, _) = ultra_ir::load_module_path(&pulled).expect("load pulled rfd0018");
    assert_eq!(
        orig_mod.content_hash(),
        pulled_mod.content_hash(),
        "rfd0018 pulled source BLAKE3 hash must match original bit-for-bit"
    );
    let chk2 = Command::new(bin)
        .args(["check", pulled.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        chk2.status.success(),
        "rfd0018 pulled re-check failed: {}",
        String::from_utf8_lossy(&chk2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
