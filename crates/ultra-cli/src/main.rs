mod spec;
mod test_cmd;

use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;
use ultra_check::{ModelCheckConfig, check_module, model_check};
use ultra_ir::{
    ULTRA_MAGIC, format_module, load_module_bytes, load_module_bytes_raw, load_module_path,
    pack_module, unpack_module,
};
use ultra_jit::{UltraJit, Value};
use ultra_rt::LiveRuntime;
use ultra_rt::control::{
    ControlReq, decode_hex, default_sock_path, encode_hex, resolve_target_sock, send_control_req,
};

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

fn stmts_use_hotswap_poll(stmts: &[ultra_ir::IoStmt]) -> bool {
    stmts.iter().any(|s| match s {
        ultra_ir::IoStmt::Let { expr, .. }
        | ultra_ir::IoStmt::Set { expr, .. }
        | ultra_ir::IoStmt::Expr(expr) => matches!(expr, ultra_ir::IoExpr::HotswapPoll),
        ultra_ir::IoStmt::If {
            body, else_body, ..
        } => stmts_use_hotswap_poll(body) || stmts_use_hotswap_poll(else_body),
        ultra_ir::IoStmt::While { body, .. }
        | ultra_ir::IoStmt::ForRange { body, .. }
        | ultra_ir::IoStmt::ForTbl { body, .. } => stmts_use_hotswap_poll(body),
        _ => false,
    })
}

fn module_uses_hotswap_poll(m: &ultra_ir::Module) -> bool {
    m.ios.iter().any(|io| stmts_use_hotswap_poll(&io.body))
}

fn run_embedded(payload: &[u8], cli_args: &[String]) {
    // Parse optional runtime flags (`--watch <path>`, `--live <sock>`) before `--` without
    // clobbering user CLI args for standalone drop-in tools.
    let mut watch_path: Option<PathBuf> = env::var_os("ULTRA_WATCH").map(PathBuf::from);
    let mut sock_path: Option<PathBuf> = env::var_os("ULTRA_LIVE_SOCK").map(PathBuf::from);
    let mut explicit_live = watch_path.is_some()
        || sock_path.is_some()
        || env::var_os("ULTRA_LIVE_LOG").is_some();
    let mut user_args: Vec<String> = Vec::new();
    let mut i = 0;
    let mut after_sep = false;
    while i < cli_args.len() {
        if !after_sep && cli_args[i] == "--" {
            after_sep = true;
            user_args.push(cli_args[i].clone());
            i += 1;
        } else if !after_sep && cli_args[i] == "--watch" && i + 1 < cli_args.len() {
            watch_path = Some(PathBuf::from(&cli_args[i + 1]));
            explicit_live = true;
            i += 2;
        } else if !after_sep && cli_args[i] == "--live" && i + 1 < cli_args.len() {
            sock_path = Some(PathBuf::from(&cli_args[i + 1]));
            explicit_live = true;
            i += 2;
        } else {
            user_args.push(cli_args[i].clone());
            i += 1;
        }
    }

    // Module was already typechecked + model-checked at `ultra build` time; skip redundant BFS
    // on launch for instant startup.
    let fast_mc = ModelCheckConfig {
        max_states: 0,
        ..ModelCheckConfig::default()
    };
    let (mut rt, boot) = LiveRuntime::boot_bytes_lazy(payload, fast_mc).unwrap_or_else(|e| {
        eprintln!("ERR boot embedded program: {e}");
        process::exit(1);
    });
    rt.set_cli_args(&user_args);

    if rt.active_module().ios.iter().any(|io| io.name == "main") {
        let want_sock =
            sock_path.is_some() || watch_path.is_some() || module_uses_hotswap_poll(rt.active_module());
        let sock = want_sock
            .then(|| sock_path.unwrap_or_else(|| default_sock_path(process::id())));
        if explicit_live && let Some(s) = &sock {
            eprintln!(
                "[ultra live] pid={} sock={} {}",
                process::id(),
                s.display(),
                boot.new_hash
            );
        }
        if let Err(e) =
            rt.run_io_with_control("main", &[], watch_path.as_deref(), sock.as_deref())
        {
            eprintln!("ERR io `main`: {e}");
            process::exit(1);
        }
        return;
    }

    // If no `io main`, run pure `fn main` with CLI args.
    let vals: Vec<Value> = user_args
        .iter()
        .map(|a| {
            a.parse::<i64>().map(Value::Scalar).unwrap_or_else(|_| {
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

fn print_help() {
    println!(
        "ultra — ultralang compiler, model checker & live runtime\n\
         \n\
         usage: ultra <subcommand> [args...]\n\
         \n\
         subcommands:\n\
         \x20 spec                              Print compact agent language specification\n\
         \x20 check [--against pid|sock] <path> Typecheck, model-check & JIT-verify\n\
         \x20 test <path...> [--filter p] [--aot] Run unit test blocks\n\
         \x20 run <path> [entry] [-- args..]    Run io live | <path> <fn> '<json_arr>' | --repl | --bench\n\
         \x20 build <path|--from pid|sock> [-o] Build standalone executable\n\
         \x20 inspect <pid|sock>                Inspect live running process state\n\
         \x20 swap <pid|sock> <path>            Hot-swap / patch live process\n\
         \x20 rollback <pid|sock>               Roll back live process to previous epoch\n\
         \x20 pull <pid|sock|exe> [-o out]      Recover canonical .ultra source"
    );
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if let Some(payload) = embedded_payload() {
        run_embedded(&payload, &args[1..]);
        return;
    }

    if args.len() < 2 {
        eprintln!(
            "usage: ultra <spec|check|test|run|build|inspect|swap|rollback|pull> [args...]"
        );
        process::exit(2);
    }

    match args[1].as_str() {
        "--help" | "-h" | "help" => print_help(),
        "spec" => print!("{}", spec::AGENT_SPEC),
        "check" => cmd_check(&args[2..]),
        "test" => test_cmd::cmd_test(&args[2..]),
        "run" => cmd_run(&args[2..]),
        "build" => cmd_build(&args[2..]),
        "inspect" => cmd_inspect(&args[2..]),
        "swap" => cmd_swap(&args[2..]),
        "rollback" => cmd_rollback(&args[2..]),
        "pull" => cmd_pull(&args[2..]),
        other => {
            eprintln!("unknown subcommand `{other}`");
            process::exit(2);
        }
    }
}

/// Writes a standalone executable by embedding `packed` ULTR bytes into a copy of `current_exe()`.
fn write_standalone_exe(packed: &[u8], out_path: &Path) -> Result<usize, String> {
    if packed.len() > EMBED_CAPACITY {
        return Err(format!(
            "packed program ({} bytes) exceeds standalone embed limit ({} bytes)",
            packed.len(),
            EMBED_CAPACITY
        ));
    }
    let self_exe = env::current_exe().map_err(|e| format!("locate current exe: {e}"))?;
    let mut exe_bytes =
        fs::read(&self_exe).map_err(|e| format!("read runtime `{}`: {e}", self_exe.display()))?;

    let needle = embed_magic();
    let matches: Vec<usize> = exe_bytes
        .windows(needle.len())
        .enumerate()
        .filter_map(|(i, w)| (w == needle).then_some(i))
        .collect();
    if matches.len() != 1 {
        return Err(format!(
            "expected 1 embed slot in runtime binary, found {}",
            matches.len()
        ));
    }
    let slot_off = matches[0];
    let len_off = slot_off + 16;
    let data_off = len_off + 8;
    if data_off + EMBED_CAPACITY > exe_bytes.len() {
        return Err("embed slot truncated in runtime binary".into());
    }
    exe_bytes[len_off..data_off].copy_from_slice(&(packed.len() as u64).to_le_bytes());
    exe_bytes[data_off..data_off + packed.len()].copy_from_slice(packed);

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create dir `{}`: {e}", parent.display()))?;
    }
    fs::write(out_path, &exe_bytes)
        .map_err(|e| format!("write `{}`: {e}", out_path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        fs::set_permissions(out_path, perms)
            .map_err(|e| format!("chmod `{}`: {e}", out_path.display()))?;
    }

    #[cfg(target_os = "macos")]
    {
        let status = process::Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(out_path)
            .stdout(process::Stdio::null())
            .stderr(process::Stdio::null())
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            eprintln!("WARN: ad-hoc `codesign` failed on `{}`", out_path.display());
        }
    }

    Ok(exe_bytes.len())
}

/// Extracts packed `ULTR` payload bytes from either a standalone executable or a raw packed file.
fn extract_embedded_from_file(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = fs::read(path).map_err(|e| format!("read `{}`: {e}", path.display()))?;
    if bytes.len() >= 4 && &bytes[..4] == ULTRA_MAGIC {
        return Ok(bytes);
    }
    let needle = embed_magic();
    let Some(slot_off) = bytes.windows(needle.len()).position(|w| w == needle) else {
        return Err(format!(
            "`{}` is neither a packed ULTR file nor a built ultra executable",
            path.display()
        ));
    };
    let len_off = slot_off + 16;
    let data_off = len_off + 8;
    if data_off > bytes.len() {
        return Err("corrupted embed header".into());
    }
    let len = u64::from_le_bytes(bytes[len_off..data_off].try_into().unwrap()) as usize;
    if len == 0 || data_off + len > bytes.len() {
        return Err(format!(
            "`{}` has no embedded program (len={len})",
            path.display()
        ));
    }
    Ok(bytes[data_off..data_off + len].to_vec())
}

fn cmd_inspect(args: &[String]) {
    let Some(target) = args.first() else {
        eprintln!("usage: ultra inspect <pid | sock_path>");
        process::exit(2);
    };
    let sock = resolve_target_sock(target);
    let resp = send_control_req(&sock, &ControlReq::Inspect).unwrap_or_else(|e| {
        eprintln!("ERR inspect: {e}");
        process::exit(1);
    });
    if !resp.ok {
        eprintln!("ERR inspect: {}", resp.error.unwrap_or_default());
        process::exit(1);
    }
    println!(
        "OK pid={} epoch={} {} | fns:{} txs:{} invs:{} ios:{}",
        resp.pid.unwrap_or(0),
        resp.epoch.unwrap_or(0),
        resp.hash.unwrap_or_default(),
        resp.fns.unwrap_or(0),
        resp.txs.unwrap_or(0),
        resp.invs.unwrap_or(0),
        resp.ios.unwrap_or(0),
    );
    if let Some(st) = resp.state {
        println!("state: {st}");
    }
}

fn cmd_swap(args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: ultra swap <pid | sock_path> <file.ultra | dir> [--patch | --replace]");
        process::exit(2);
    }
    let sock = resolve_target_sock(&args[0]);
    let in_path = Path::new(&args[1]);
    let force_patch = args.iter().any(|a| a == "--patch");
    let force_replace = args.iter().any(|a| a == "--replace");

    let use_patch = if force_patch {
        true
    } else if force_replace || in_path.is_dir() {
        false
    } else {
        // Single file: auto-patch if it's a component file (does not define `io main`).
        let bytes = fs::read(in_path).unwrap_or_else(|e| {
            eprintln!("ERR read `{}`: {e}", args[1]);
            process::exit(1);
        });
        let (part, _) = load_module_bytes_raw(&bytes).unwrap_or_else(|e| {
            eprintln!("ERR parse `{}`: {e}", args[1]);
            process::exit(1);
        });
        !part.ios.iter().any(|io| io.name == "main")
    };

    let (req, mode_label) = if use_patch {
        let bytes = fs::read(in_path).unwrap_or_else(|e| {
            eprintln!("ERR read `{}`: {e}", args[1]);
            process::exit(1);
        });
        let (part, _) = load_module_bytes_raw(&bytes).unwrap_or_else(|e| {
            eprintln!("ERR parse `{}`: {e}", args[1]);
            process::exit(1);
        });
        let packed = pack_module(&part).unwrap_or_else(|e| {
            eprintln!("ERR pack patch: {e}");
            process::exit(1);
        });
        (
            ControlReq::Patch {
                packed_hex: encode_hex(&packed),
            },
            "patched",
        )
    } else {
        let (module, _) = load_module_path(in_path).unwrap_or_else(|e| {
            eprintln!("ERR load `{}`: {e}", args[1]);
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
        (
            ControlReq::Swap {
                packed_hex: encode_hex(&packed),
            },
            "swapped",
        )
    };

    let resp = send_control_req(&sock, &req).unwrap_or_else(|e| {
        eprintln!("ERR swap: {e}");
        process::exit(1);
    });
    if !resp.ok {
        eprintln!("ERR swap rejected: {}", resp.error.unwrap_or_default());
        process::exit(1);
    }
    println!(
        "OK {mode_label} pid={} epoch={} {} (mc:{} states, {}us)",
        resp.pid.unwrap_or(0),
        resp.epoch.unwrap_or(0),
        resp.hash.unwrap_or_default(),
        resp.states_explored.unwrap_or(0),
        resp.swap_us.unwrap_or(0),
    );
}

fn cmd_rollback(args: &[String]) {
    let Some(target) = args.first() else {
        eprintln!("usage: ultra rollback <pid | sock_path>");
        process::exit(2);
    };
    let sock = resolve_target_sock(target);
    let resp = send_control_req(&sock, &ControlReq::Rollback).unwrap_or_else(|e| {
        eprintln!("ERR rollback: {e}");
        process::exit(1);
    });
    if !resp.ok {
        eprintln!("ERR rollback: {}", resp.error.unwrap_or_default());
        process::exit(1);
    }
    println!(
        "OK rolled back pid={} epoch={} {}",
        resp.pid.unwrap_or(0),
        resp.epoch.unwrap_or(0),
        resp.hash.unwrap_or_default(),
    );
}

fn cmd_pull(args: &[String]) {
    let Some(target) = args.first() else {
        eprintln!("usage: ultra pull <pid | sock_path | built_exe> [-o <out.ultra>]");
        process::exit(2);
    };
    let out_file = args
        .iter()
        .position(|a| a == "-o")
        .and_then(|i| args.get(i + 1));

    let is_pid = target.chars().all(|c| c.is_ascii_digit());
    let is_regular_file = !is_pid && fs::metadata(target).map(|m| m.is_file()).unwrap_or(false);
    if is_regular_file {
        let payload = extract_embedded_from_file(Path::new(target)).unwrap_or_else(|e| {
            eprintln!("ERR pull `{target}`: {e}");
            process::exit(1);
        });
        let module = unpack_module(&payload).unwrap_or_else(|e| {
            eprintln!("ERR pull IR: {e}");
            process::exit(1);
        });
        let hash = module.content_hash();
        let src = format_module(&module);
        if let Some(out) = out_file {
            fs::write(out, &src).unwrap_or_else(|e| {
                eprintln!("ERR write `{out}`: {e}");
                process::exit(1);
            });
            println!("OK pulled `{target}` -> `{out}` ({} bytes, {hash})", src.len());
        } else {
            print!("{src}");
        }
        return;
    }

    let sock = resolve_target_sock(target);
    let resp = send_control_req(&sock, &ControlReq::Pull).unwrap_or_else(|e| {
        eprintln!("ERR pull: {e}");
        process::exit(1);
    });
    if !resp.ok {
        eprintln!("ERR pull: {}", resp.error.unwrap_or_default());
        process::exit(1);
    }
    let src = resp.source.unwrap_or_default();
    if let Some(out) = out_file {
        fs::write(out, &src).unwrap_or_else(|e| {
            eprintln!("ERR write `{out}`: {e}");
            process::exit(1);
        });
        println!(
            "OK pulled pid={} epoch={} {} -> `{out}` ({} bytes)",
            resp.pid.unwrap_or(0),
            resp.epoch.unwrap_or(0),
            resp.hash.unwrap_or_default(),
            src.len()
        );
    } else {
        print!("{src}");
    }
}

fn cmd_build(args: &[String]) {
    if args.first().map(String::as_str) == Some("--from") {
        let Some(target) = args.get(1) else {
            eprintln!("usage: ultra build --from <pid | sock_path> -o <out_exe>");
            process::exit(2);
        };
        let Some(out_file) = args
            .iter()
            .position(|a| a == "-o")
            .and_then(|i| args.get(i + 1))
        else {
            eprintln!("usage: ultra build --from <pid | sock_path> -o <out_exe>");
            process::exit(2);
        };
        let start = Instant::now();
        let sock = resolve_target_sock(target);
        let resp = send_control_req(&sock, &ControlReq::Pull).unwrap_or_else(|e| {
            eprintln!("ERR build --from pull: {e}");
            process::exit(1);
        });
        if !resp.ok {
            eprintln!("ERR build --from: {}", resp.error.unwrap_or_default());
            process::exit(1);
        }
        let hex = resp.packed_hex.unwrap_or_default();
        let packed = decode_hex(&hex).unwrap_or_else(|e| {
            eprintln!("ERR build --from decode: {e}");
            process::exit(1);
        });
        let (module, _) = load_module_bytes(&packed).unwrap_or_else(|e| {
            eprintln!("ERR build --from verify: {e}");
            process::exit(1);
        });
        let hash = module.content_hash();
        let exe_len = write_standalone_exe(&packed, Path::new(out_file)).unwrap_or_else(|e| {
            eprintln!("ERR build --from write: {e}");
            process::exit(1);
        });
        println!(
            "OK built `{out_file}` from pid={} epoch={} ({hash} | payload:{}B exe:{exe_len}B | {}us)",
            resp.pid.unwrap_or(0),
            resp.epoch.unwrap_or(0),
            packed.len(),
            start.elapsed().as_micros()
        );
        return;
    }

    let Some(input) = args.first() else {
        eprintln!("usage: ultra build <file.ultra | dir | --from <pid|sock>> [-o <out_exe>]");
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
    let (mode_tag, exe_len) = if ultra_jit::aot::is_aot_eligible(&checked) {
        match ultra_jit::aot::build_aot_executable(&checked, &packed, &out_path) {
            Ok(sz) => ("aot", sz),
            Err(_) => (
                "jit",
                write_standalone_exe(&packed, &out_path).unwrap_or_else(|e| {
                    eprintln!("ERR build: {e}");
                    process::exit(1);
                }),
            ),
        }
    } else {
        (
            "jit",
            write_standalone_exe(&packed, &out_path).unwrap_or_else(|e| {
                eprintln!("ERR build: {e}");
                process::exit(1);
            }),
        )
    };

    let elapsed_us = start.elapsed().as_micros();
    println!(
        "OK built `{}` from `{input}` ({mode_tag} | {hash} | payload:{}B exe:{exe_len}B mc:{} states | {elapsed_us}us)",
        out_path.display(),
        packed.len(),
        mc.states_explored
    );
}

fn cmd_check(args: &[String]) {
    let mut against: Option<String> = None;
    let mut path_arg: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--against" && i + 1 < args.len() {
            against = Some(args[i + 1].clone());
            i += 2;
        } else {
            path_arg = Some(&args[i]);
            i += 1;
        }
    }
    let Some(path) = path_arg else {
        eprintln!("usage: ultra check [--against <pid|sock>] <file.ultra | dir>");
        process::exit(2);
    };
    let start = Instant::now();
    let (module, is_bin) = if let Some(target) = against {
        let sock = resolve_target_sock(&target);
        let resp = send_control_req(&sock, &ControlReq::Pull).unwrap_or_else(|e| {
            eprintln!("ERR pull live `{target}`: {e}");
            process::exit(1);
        });
        if !resp.ok {
            eprintln!("ERR pull live: {}", resp.error.unwrap_or_default());
            process::exit(1);
        }
        let base_bytes = decode_hex(&resp.packed_hex.unwrap_or_default()).unwrap_or_else(|e| {
            eprintln!("ERR decode live module: {e}");
            process::exit(1);
        });
        let (base_mod, _) = load_module_bytes(&base_bytes).unwrap_or_else(|e| {
            eprintln!("ERR load live module: {e}");
            process::exit(1);
        });
        let patch_raw = fs::read(path).unwrap_or_else(|e| {
            eprintln!("ERR read `{path}`: {e}");
            process::exit(1);
        });
        let (patch_mod, is_b) = load_module_bytes_raw(&patch_raw).unwrap_or_else(|e| {
            eprintln!("ERR parse `{path}`: {e}");
            process::exit(1);
        });
        let merged = base_mod.apply_patch(patch_mod).unwrap_or_else(|e| {
            eprintln!("ERR patch `{path}` against `{target}`: {e}");
            process::exit(1);
        });
        (merged, is_b)
    } else {
        match load_module_path(Path::new(path)) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("ERR load `{path}`: {e}");
                process::exit(1);
            }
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
    let dead_note = if mc.dead_transitions.is_empty() {
        String::new()
    } else {
        format!(", dead_tx:[{}]", mc.dead_transitions.join(","))
    };
    println!(
        "OK {hash} ({}) | fns:{} (native:{}) txs:{} invs:{} (states:{}, exhaustive:{}{dead_note}) ext:{} io:{} | total:{total_us}us",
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

fn run_io_live(args: &[String]) {
    let Some(path) = args.first() else {
        eprintln!("usage: ultra run <file.ultra | dir> [io_entry] [-- <cli_args...>]");
        process::exit(2);
    };
    let sep = args.iter().position(|a| a == "--");
    let (entry, user_args): (&str, &[String]) = match sep {
        Some(pos) => {
            let e = if pos > 1 { args[1].as_str() } else { "main" };
            (e, &args[pos + 1..])
        }
        None => (args.get(1).map_or("main", String::as_str), &[]),
    };
    let (mut rt, boot) = LiveRuntime::boot_path(Path::new(path), ModelCheckConfig::default())
        .unwrap_or_else(|e| {
            eprintln!("ERR boot `{path}`: {e}");
            process::exit(1);
        });
    rt.set_cli_args(user_args);
    let sock = env::var_os("ULTRA_LIVE_SOCK")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_sock_path(process::id()));
    eprintln!(
        "[ultra run] pid={} sock={} booted {} ({}us, mc:{} states) watching `{path}` for live hotswaps",
        process::id(),
        sock.display(),
        boot.new_hash,
        boot.total_us,
        boot.model_check.states_explored
    );
    if let Err(e) = rt.run_io_with_control(entry, &[], Some(Path::new(path)), Some(&sock)) {
        eprintln!("ERR io `{entry}`: {e}");
        process::exit(1);
    }
}

fn cmd_run(args: &[String]) {
    if args.is_empty() {
        eprintln!(
            "usage: ultra run <file.ultra | dir> [io_entry] [-- <args...>] | <path> <fn> <json_args> | --repl <path> | --bench <iters> <path> <fn> <json_args>"
        );
        process::exit(2);
    }
    if args[0] == "--repl" {
        run_live_repl(&args[1..]);
        return;
    }
    if args[0] == "--bench" {
        run_bench(&args[1..]);
        return;
    }
    if args.len() == 3
        && args[1] != "--"
        && args[2].trim_start().starts_with('{')
    {
        eprintln!(
            "ERR run: {} expects a JSON array of positional args, e.g. '[[1,2,3]]' (got JSON object)",
            args[1]
        );
        process::exit(1);
    }
    let is_pure_fn_call = args.len() == 3
        && args[1] != "--"
        && args[2].trim_start().starts_with('[');
    if !is_pure_fn_call {
        run_io_live(args);
        return;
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

fn run_bench(args: &[String]) {
    if args.len() < 4 {
        eprintln!("usage: ultra run --bench <iters> <file.ultra | dir> <fn_name> <json_args_array>");
        process::exit(2);
    }
    let iters: usize = args[0].parse().unwrap();
    let path = &args[1];
    let fn_name = &args[2];
    let json_args: serde_json::Value = serde_json::from_str(&args[3]).unwrap();

    let t0 = Instant::now();
    let (module, _) = load_module_path(Path::new(path)).unwrap();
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

fn run_live_repl(args: &[String]) {
    let Some(path) = args.first() else {
        eprintln!("usage: ultra run --repl <file.ultra | dir>");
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
                        error: format!(
                            "invalid json cmd: {e} (expected {{\"cmd\":\"step\",\"tx\":\"NAME\",\"args\":[...]}} or {{\"cmd\":\"state\"}})"
                        )
                    })
                    .unwrap()
                );
                let _ = stdout.flush();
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
