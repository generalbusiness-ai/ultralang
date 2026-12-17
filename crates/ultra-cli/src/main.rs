mod spec;

use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process;
use std::time::Instant;
use ultra_check::{ModelCheckConfig, check_module, model_check};
use ultra_ir::{load_module_bytes, pack_module};
use ultra_jit::{UltraJit, Value};
use ultra_rt::LiveRuntime;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: ultra <spec|check|run|play|pack|bench|live> [args...]");
        process::exit(2);
    }

    match args[1].as_str() {
        "spec" => print!("{}", spec::AGENT_SPEC),
        "check" => cmd_check(&args[2..]),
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

fn cmd_check(args: &[String]) {
    let Some(path) = args.first() else {
        eprintln!("usage: ultra check <file.ultra>");
        process::exit(2);
    };
    let start = Instant::now();
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("ERR read `{path}`: {e}");
            process::exit(1);
        }
    };
    let (module, is_bin) = match load_module_bytes(&bytes) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("ERR load: {e}");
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
        eprintln!("usage: ultra pack <in.ultra> <out.ultra>");
        process::exit(2);
    }
    let bytes = fs::read(&args[0]).unwrap_or_else(|e| {
        eprintln!("ERR read `{}`: {e}", args[0]);
        process::exit(1);
    });
    let (module, _) = load_module_bytes(&bytes).unwrap_or_else(|e| {
        eprintln!("ERR parse: {e}");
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
        eprintln!("usage: ultra play <file.ultra> [io_entry]");
        process::exit(2);
    };
    let entry = args.get(1).map_or("main", String::as_str);
    let bytes = fs::read(path).unwrap_or_else(|e| {
        eprintln!("ERR read `{path}`: {e}");
        process::exit(1);
    });
    let (mut rt, boot) = LiveRuntime::boot_bytes(&bytes, ModelCheckConfig::default())
        .unwrap_or_else(|e| {
            eprintln!("ERR boot: {e}");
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
        // Convenience: `ultra run <file.ultra>` runs `io main` with live hot-swap!
        cmd_play(args);
        return;
    }
    if args.len() < 3 {
        eprintln!("usage: ultra run <file.ultra> [<fn_name> <json_args_array>]");
        process::exit(2);
    }
    let path = &args[0];
    let fn_name = &args[1];
    let json_raw = &args[2];

    let bytes = fs::read(path).unwrap_or_else(|e| {
        eprintln!("ERR read `{path}`: {e}");
        process::exit(1);
    });
    let t0 = Instant::now();
    let (module, _) = load_module_bytes(&bytes).unwrap_or_else(|e| {
        eprintln!("ERR load: {e}");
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
        eprintln!("usage: ultra bench <file.ultra> <fn_name> <json_args_array> <iters>");
        process::exit(2);
    }
    let bytes = fs::read(&args[0]).unwrap();
    let fn_name = &args[1];
    let json_args: serde_json::Value = serde_json::from_str(&args[2]).unwrap();
    let iters: usize = args[3].parse().unwrap();

    let t0 = Instant::now();
    let (module, _) = load_module_bytes(&bytes).unwrap();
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
