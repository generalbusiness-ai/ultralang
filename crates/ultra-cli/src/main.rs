mod spec;

use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;
use ultra_check::{ModelCheckConfig, check_module, model_check};
use ultra_ir::{load_module_path, pack_module};
use ultra_jit::{UltraJit, Value};
use ultra_rt::LiveRuntime;

const EMBED_CAPACITY: usize = 1024 * 1024; // 1 MiB packed ULTR graph payload

#[repr(C, align(8))]
struct EmbedSlot {
    magic: [u8; 16],
    len: u64,
    data: [u8; EMBED_CAPACITY],
}

/// Static payload slot patched in-place by `ultra build` (zero linker / zero Mach-O header edits).
/// Stored in writable `__DATA,__data` (`static mut`) so LLVM never constant-folds its bytes to 0.
#[used]
static mut EMBED_SLOT: EmbedSlot = EmbedSlot {
    // Stored directly; `embed_magic()` constructs the same 16 bytes via XOR at runtime so this
    // byte sequence occurs EXACTLY ONCE in the compiled binary.
    magic: *b"ULTRA_EMBED_V1!!",
    len: 0,
    data: [0u8; EMBED_CAPACITY],
};

fn embed_magic() -> [u8; 16] {
    // XOR with 0x5A so the literal `"ULTRA_EMBED_V1!!"` does not appear a second time in `.rodata`.
    const MASKED: [u8; 16] = [
        b'U' ^ 0x5A,
        b'L' ^ 0x5A,
        b'T' ^ 0x5A,
        b'R' ^ 0x5A,
        b'A' ^ 0x5A,
        b'_' ^ 0x5A,
        b'E' ^ 0x5A,
        b'M' ^ 0x5A,
        b'B' ^ 0x5A,
        b'E' ^ 0x5A,
        b'D' ^ 0x5A,
        b'_' ^ 0x5A,
        b'V' ^ 0x5A,
        b'1' ^ 0x5A,
        b'!' ^ 0x5A,
        b'!' ^ 0x5A,
    ];
    let mut out = [0u8; 16];
    for (i, &b) in MASKED.iter().enumerate() {
        out[i] = std::hint::black_box(b) ^ 0x5A;
    }
    out
}

fn embedded_payload() -> Option<Vec<u8>> {
    #[allow(unsafe_code)]
    unsafe {
        let slot_ptr = std::hint::black_box(std::ptr::addr_of!(EMBED_SLOT));
        let len = std::ptr::read_volatile(std::ptr::addr_of!((*slot_ptr).len)) as usize;
        if len == 0 || len > EMBED_CAPACITY {
            return None;
        }
        let data_ptr = std::ptr::addr_of!((*slot_ptr).data) as *const u8;
        let slice = std::slice::from_raw_parts(std::hint::black_box(data_ptr), len);
        Some(slice.to_vec())
    }
}

fn run_embedded(payload: &[u8], cli_args: &[String]) {
    // Module was already typechecked + model-checked at `ultra build` time; skip redundant BFS
    // on launch for instant startup.
    let fast_mc = ModelCheckConfig {
        max_states: 0,
        ..ModelCheckConfig::default()
    };
    let (mut rt, _) = LiveRuntime::boot_bytes(payload, fast_mc).unwrap_or_else(|e| {
        eprintln!("ERR boot embedded program: {e}");
        process::exit(1);
    });
    if rt.run_io("main", &[], None).is_ok() {
        return;
    }
    // If no `io main`, try running a pure `main` function with integer CLI args.
    let vals: Vec<Value> = cli_args
        .iter()
        .map(|a| {
            a.parse::<i64>()
                .map(Value::Scalar)
                .unwrap_or_else(|_| {
                    serde_json::from_str::<serde_json::Value>(a)
                        .ok()
                        .and_then(|j| Value::from_json(&j).ok())
                        .unwrap_or(Value::Scalar(0))
                })
        })
        .collect();
    match rt.call_fn("main", &vals) {
        Ok(v) => println!("{}", v.to_json()),
        Err(e) => {
            eprintln!("ERR embedded program has no runnable `io main` or `fn main`: {e}");
            process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if let Some(payload) = embedded_payload() {
        run_embedded(&payload, &args[1..]);
        return;
    }

    if args.len() < 2 {
        eprintln!("usage: ultra <spec|check|build|run|play|pack|bench|live> [args...]");
        process::exit(2);
    }

    match args[1].as_str() {
        "spec" => print!("{}", spec::AGENT_SPEC),
        "check" => cmd_check(&args[2..]),
        "build" => cmd_build(&args[2..]),
        "run" => cmd_run(&args[2..]),
        "play" => cmd_play(&args[2..]),
        "pack" => cmd_pack(&args[2..]),
        "bench" => cmd_bench(&args[2..]),
        "live" => cmd_live(&args[2..]),
        other => {
            eprintln!("unknown subcommand `{other}`");
            process::exit(2);
        }
    }
}

fn cmd_build(args: &[String]) {
    let Some(input) = args.first() else {
        eprintln!("usage: ultra build <file.ultra | dir> [-o <out_exe>]");
        process::exit(2);
    };
    let in_path = Path::new(input);
    let out_path: PathBuf = if let Some(pos) = args.iter().position(|a| a == "-o") {
        let Some(o) = args.get(pos + 1) else {
            eprintln!("ERR `-o` requires an output path");
            process::exit(2);
        };
        PathBuf::from(o)
    } else if in_path.is_dir() {
        let name = in_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && *s != "." && *s != "..")
            .unwrap_or("main");
        PathBuf::from(name)
    } else {
        PathBuf::from(
            in_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("main"),
        )
    };

    let start = Instant::now();
    let (module, _) = match load_module_path(in_path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("ERR load `{input}`: {e}");
            process::exit(1);
        }
    };
    let hash = module.content_hash();
    let checked = match check_module(module) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ERR check: {e}");
            process::exit(1);
        }
    };
    let mc = match model_check(&checked, ModelCheckConfig::default()) {
        Ok(p) => p,
        Err(fail) => {
            eprintln!("ERR inv `{}` violated: {}", fail.invariant, fail.reason);
            eprintln!("state: {}", fail.failing_state);
            process::exit(1);
        }
    };
    let packed = match pack_module(&checked.module) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ERR pack: {e}");
            process::exit(1);
        }
    };
    if packed.len() > EMBED_CAPACITY {
        eprintln!(
            "ERR packed program ({} bytes) exceeds standalone embed limit ({} bytes)",
            packed.len(),
            EMBED_CAPACITY
        );
        process::exit(1);
    }

    let self_exe = env::current_exe().unwrap_or_else(|e| {
        eprintln!("ERR locate current executable: {e}");
        process::exit(1);
    });
    let mut exe_bytes = fs::read(&self_exe).unwrap_or_else(|e| {
        eprintln!("ERR read runtime binary `{}`: {e}", self_exe.display());
        process::exit(1);
    });

    let needle = embed_magic();
    let matches: Vec<usize> = exe_bytes
        .windows(needle.len())
        .enumerate()
        .filter_map(|(i, w)| (w == needle).then_some(i))
        .collect();
    if matches.len() != 1 {
        eprintln!(
            "ERR expected 1 embed slot in runtime binary, found {}",
            matches.len()
        );
        process::exit(1);
    }
    let slot_off = matches[0];
    let len_off = slot_off + 16;
    let data_off = len_off + 8;
    if data_off + EMBED_CAPACITY > exe_bytes.len() {
        eprintln!("ERR embed slot truncated in runtime binary");
        process::exit(1);
    }
    exe_bytes[len_off..data_off].copy_from_slice(&(packed.len() as u64).to_le_bytes());
    exe_bytes[data_off..data_off + packed.len()].copy_from_slice(&packed);

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).unwrap_or_else(|e| {
            eprintln!("ERR create dir `{}`: {e}", parent.display());
            process::exit(1);
        });
    }
    fs::write(&out_path, &exe_bytes).unwrap_or_else(|e| {
        eprintln!("ERR write `{}`: {e}", out_path.display());
        process::exit(1);
    });

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        fs::set_permissions(&out_path, perms).unwrap_or_else(|e| {
            eprintln!("ERR chmod `{}`: {e}", out_path.display());
            process::exit(1);
        });
    }

    #[cfg(target_os = "macos")]
    {
        let status = process::Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&out_path)
            .stdout(process::Stdio::null())
            .stderr(process::Stdio::null())
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            eprintln!("WARN: ad-hoc `codesign` failed on `{}`", out_path.display());
        }
    }

    let elapsed_us = start.elapsed().as_micros();
    println!(
        "OK built `{}` from `{input}` ({hash} | payload:{}B exe:{}B mc:{} states | {elapsed_us}us)",
        out_path.display(),
        packed.len(),
        exe_bytes.len(),
        mc.states_explored
    );
}

fn cmd_check(args: &[String]) {
    let Some(path) = args.first() else {
        eprintln!("usage: ultra check <file.ultra | dir>");
        process::exit(2);
    };
    let start = Instant::now();
    let (module, is_bin) = match load_module_path(Path::new(path)) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("ERR load `{path}`: {e}");
            process::exit(1);
        }
    };
    let hash = module.content_hash();
    let checked = match check_module(module) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ERR check: {e}");
            process::exit(1);
        }
    };
    let mc = match model_check(&checked, ModelCheckConfig::default()) {
        Ok(p) => p,
        Err(fail) => {
            eprintln!("ERR inv `{}` violated: {}", fail.invariant, fail.reason);
            eprintln!("trace ({} steps):", fail.trace.len());
            for (i, step) in fail.trace.iter().enumerate() {
                eprintln!("  {}. {step}", i + 1);
            }
            eprintln!("state: {}", fail.failing_state);
            process::exit(1);
        }
    };
    let mut jit = UltraJit::new().unwrap_or_else(|e| {
        eprintln!("ERR jit init: {e}");
        process::exit(1);
    });
    let jit_stats = jit.compile_module(&checked).unwrap_or_else(|e| {
        eprintln!("ERR jit compile: {e}");
        process::exit(1);
    });
    let total_us = start.elapsed().as_micros();
    println!(
        "OK {hash} ({}) | fns:{} (native:{}) txs:{} invs:{} (states:{}, exhaustive:{}) ext:{} io:{} | total:{total_us}us",
        if is_bin { "bin" } else { "utf8" },
        checked.fns.len(),
        jit_stats.newly_compiled_native,
        checked.txs.len(),
        mc.invariants_checked,
        mc.states_explored,
        mc.exhaustive,
        checked.module.externs.len(),
        checked.module.ios.len(),
    );
    for f in &checked.fns {
        let slots: Vec<String> = f
            .slot_types
            .iter()
            .enumerate()
            .map(|(i, ty)| format!("@{i}:{ty}"))
            .collect();
        println!("  fn {}: {}", f.def.name, slots.join(" "));
    }
}

fn cmd_pack(args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: ultra pack <in.ultra | dir> <out.ultra>");
        process::exit(2);
    }
    let (module, _) = load_module_path(Path::new(&args[0])).unwrap_or_else(|e| {
        eprintln!("ERR load `{}`: {e}", args[0]);
        process::exit(1);
    });
    let checked = check_module(module).unwrap_or_else(|e| {
        eprintln!("ERR check: {e}");
        process::exit(1);
    });
    let packed = pack_module(&checked.module).unwrap_or_else(|e| {
        eprintln!("ERR pack: {e}");
        process::exit(1);
    });
    fs::write(&args[1], &packed).unwrap_or_else(|e| {
        eprintln!("ERR write `{}`: {e}", args[1]);
        process::exit(1);
    });
    println!(
        "OK packed {} -> {} ({} bytes, {})",
        args[0],
        args[1],
        packed.len(),
        checked.module.content_hash()
    );
}

fn cmd_play(args: &[String]) {
    let Some(path) = args.first() else {
        eprintln!("usage: ultra play <file.ultra | dir> [io_entry]");
        process::exit(2);
    };
    let entry = args.get(1).map_or("main", String::as_str);
    let (mut rt, boot) = LiveRuntime::boot_path(Path::new(path), ModelCheckConfig::default())
        .unwrap_or_else(|e| {
            eprintln!("ERR boot `{path}`: {e}");
            process::exit(1);
        });
    eprintln!(
        "[ultra play] booted {} ({}us, mc:{} states) watching `{path}` for live hotswaps",
        boot.new_hash, boot.total_us, boot.model_check.states_explored
    );
    if let Err(e) = rt.run_io(entry, &[], Some(Path::new(path))) {
        eprintln!("ERR io `{entry}`: {e}");
        process::exit(1);
    }
}

fn cmd_run(args: &[String]) {
    if args.len() == 1 {
        // Convenience: `ultra run <file.ultra | dir>` runs `io main` with live hot-swap!
        cmd_play(args);
        return;
    }
    if args.len() < 3 {
        eprintln!("usage: ultra run <file.ultra | dir> [<fn_name> <json_args_array>]");
        process::exit(2);
    }
    let path = &args[0];
    let fn_name = &args[1];
    let json_raw = &args[2];

    let t0 = Instant::now();
    let (module, _) = load_module_path(Path::new(path)).unwrap_or_else(|e| {
        eprintln!("ERR load `{path}`: {e}");
        process::exit(1);
    });
    let checked = check_module(module).unwrap_or_else(|e| {
        eprintln!("ERR check: {e}");
        process::exit(1);
    });
    let mut jit = UltraJit::new().unwrap_or_else(|e| {
        eprintln!("ERR jit: {e}");
        process::exit(1);
    });
    jit.compile_module(&checked).unwrap_or_else(|e| {
        eprintln!("ERR jit compile: {e}");
        process::exit(1);
    });
    let compile_us = t0.elapsed().as_micros();

    let json_args: serde_json::Value = serde_json::from_str(json_raw).unwrap_or_else(|e| {
        eprintln!("ERR args json: {e}");
        process::exit(1);
    });
    let arr = json_args.as_array().unwrap_or_else(|| {
        eprintln!("ERR args must be a JSON array, e.g. `[[1,2,3]]`");
        process::exit(1);
    });
    let values: Vec<Value> = arr
        .iter()
        .map(|v| {
            Value::from_json(v).unwrap_or_else(|e| {
                eprintln!("ERR arg value: {e}");
                process::exit(1);
            })
        })
        .collect();

    let t1 = Instant::now();
    let out = jit.run_fn(&checked, fn_name, &values).unwrap_or_else(|e| {
        eprintln!("ERR run: {e}");
        process::exit(1);
    });
    let exec_us = t1.elapsed().as_micros();

    let resp = serde_json::json!({
        "ok": true,
        "result": out.to_json(),
        "compile_us": compile_us,
        "exec_us": exec_us,
    });
    println!("{resp}");
}

fn cmd_bench(args: &[String]) {
    if args.len() < 4 {
        eprintln!("usage: ultra bench <file.ultra | dir> <fn_name> <json_args_array> <iters>");
        process::exit(2);
    }
    let fn_name = &args[1];
    let json_args: serde_json::Value = serde_json::from_str(&args[2]).unwrap();
    let iters: usize = args[3].parse().unwrap();

    let t0 = Instant::now();
    let (module, _) = load_module_path(Path::new(&args[0])).unwrap();
    let checked = check_module(module).unwrap();
    let mut jit = UltraJit::new().unwrap();
    jit.compile_module(&checked).unwrap();
    let compile_us = t0.elapsed().as_micros();

    let values: Vec<Value> = json_args
        .as_array()
        .unwrap()
        .iter()
        .map(|v| Value::from_json(v).unwrap())
        .collect();

    let t1 = Instant::now();
    let mut last = Value::Scalar(0);
    for _ in 0..iters {
        last = jit.run_fn(&checked, fn_name, &values).unwrap();
    }
    let total_us = t1.elapsed().as_micros();
    let ns_per_iter = (t1.elapsed().as_nanos()) / (iters.max(1) as u128);
    println!(
        "{}",
        serde_json::json!({
            "compile_us": compile_us,
            "iters": iters,
            "total_us": total_us,
            "ns_per_iter": ns_per_iter,
            "result": last.to_json(),
        })
    );
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum LiveCmd {
    Step { tx: String, args: Vec<i64> },
    Call { func: String, args: Vec<serde_json::Value> },
    Hotswap { src: String },
    HotswapFile { path: String },
    Rollback,
    State,
}

#[derive(Debug, Serialize)]
struct LiveErr {
    ok: bool,
    error: String,
}

fn cmd_live(args: &[String]) {
    let Some(path) = args.first() else {
        eprintln!("usage: ultra live <file.ultra>");
        process::exit(2);
    };
    let bytes = fs::read(path).unwrap_or_else(|e| {
        eprintln!("ERR read `{path}`: {e}");
        process::exit(1);
    });
    let (mut rt, boot) = LiveRuntime::boot_bytes(&bytes, ModelCheckConfig::default())
        .unwrap_or_else(|e| {
            eprintln!("ERR boot: {e}");
            process::exit(1);
        });
    println!("{}", serde_json::json!({ "ok": true, "event": "boot", "report": boot }));

    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cmd: LiveCmd = match serde_json::from_str(trimmed) {
            Ok(c) => c,
            Err(e) => {
                let _ = writeln!(
                    stdout,
                    "{}",
                    serde_json::to_string(&LiveErr {
                        ok: false,
                        error: format!("invalid json cmd: {e}")
                    })
                    .unwrap()
                );
                continue;
            }
        };
        let out = match cmd {
            LiveCmd::Step { tx, args } => match rt.step(&tx, &args) {
                Ok(rep) => serde_json::json!({ "ok": true, "step": rep }),
                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
            },
            LiveCmd::Call { func, args } => {
                let parsed: Result<Vec<Value>, _> = args.iter().map(Value::from_json).collect();
                match parsed.and_then(|v| {
                    rt.call_fn(&func, &v)
                        .map_err(|e| ultra_jit::EvalError::Jit(e.to_string()))
                }) {
                    Ok(v) => serde_json::json!({ "ok": true, "result": v.to_json() }),
                    Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
                }
            }
            LiveCmd::Hotswap { src } => match rt.hotswap(&src, ModelCheckConfig::default()) {
                Ok(rep) => serde_json::json!({ "ok": true, "swap": rep }),
                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
            },
            LiveCmd::HotswapFile { path } => match fs::read(&path) {
                Ok(b) => match rt.hotswap_bytes(&b, ModelCheckConfig::default()) {
                    Ok(rep) => serde_json::json!({ "ok": true, "swap": rep }),
                    Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
                },
                Err(e) => serde_json::json!({ "ok": false, "error": format!("read `{path}`: {e}") }),
            },
            LiveCmd::Rollback => match rt.rollback() {
                Ok(rep) => serde_json::json!({ "ok": true, "rollback": rep }),
                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
            },
            LiveCmd::State => serde_json::json!({
                "ok": true,
                "epoch": rt.epoch(),
                "hash": rt.active_hash().to_string(),
                "steps": rt.steps_executed(),
                "state": rt.state_summary(),
            }),
        };
        let _ = writeln!(stdout, "{out}");
        let _ = stdout.flush();
    }
}
