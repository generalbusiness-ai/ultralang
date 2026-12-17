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
        .arg("live")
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
