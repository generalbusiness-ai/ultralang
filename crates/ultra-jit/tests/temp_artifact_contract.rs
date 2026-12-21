#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#![allow(unsafe_code)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use ultra_check::check_module;
use ultra_ir::parse_module;
use ultra_jit::aot::build_aot_executable;
use ultra_jit::temp_artifact::{
    ultra_temp_artifact_dispose, ultra_temp_artifact_new, ultra_temp_artifact_seal,
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!(
            "ultra-temp-contract-space ' λ-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir(&p).unwrap();
        Self(std::fs::canonicalize(p).unwrap())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn build(source: &str, output: &Path) {
    let checked = check_module(parse_module(source).unwrap()).unwrap();
    build_aot_executable(&checked, &[], output).unwrap();
}
fn create(parent: &Path) -> (i64, PathBuf) {
    let bytes = parent.as_os_str().as_encoded_bytes();
    let mut out = [0xa5u8; 4096];
    let cap = ultra_temp_artifact_new(
        bytes.as_ptr() as i64,
        bytes.len() as i64,
        out.as_mut_ptr() as i64,
        out.len() as i64,
    );
    assert!(cap > 0, "new returned {cap}");
    let n = out.iter().position(|&x| x == 0).unwrap();
    assert!(n > 0 && n <= 4095);
    (cap, PathBuf::from(std::str::from_utf8(&out[..n]).unwrap()))
}

#[test]
fn temp_artifact_aot_live_sealed_exec_exact_length_cloexec_and_both_policies() {
    let scratch = Scratch::new();
    let child = scratch.0.join("child");
    let consumer = scratch.0.join("consumer");
    build(include_str!("fixtures/temp_artifact_child.ultra"), &child);
    build(
        include_str!("fixtures/temp_artifact_lifecycle.ultra"),
        &consumer,
    );
    // AOT must embed exactly the same relocation-free body as host/global_asm
    // and the generated self-hosted instruction table, not merely behave alike.
    let table = include_str!("../../../lib/compiler/native_temp_artifact.ultra")
        .split_once("const _TEMP_ARTIFACT_WORDS = [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0;
    let expected_core: Vec<u8> = table
        .split(',')
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .flat_map(|word| word.parse::<u32>().unwrap().to_le_bytes())
        .collect();
    let artifact = std::fs::read(&consumer).unwrap();
    assert_eq!(
        artifact
            .windows(expected_core.len())
            .filter(|window| *window == expected_core.as_slice())
            .count(),
        1
    );
    for policy in ["0", "1"] {
        let output = Command::new(&consumer)
            .args([scratch.0.as_os_str(), child.as_os_str(), policy.as_ref()])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{:?}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.starts_with("child-ok\nPATH="));
        assert!(text.contains("PATH_ATTEMPT_RESULT=127\n"));
        assert!(text.contains(&format!("CLEANUP={policy}\nSTALE=-1\n")));
        let path = text.lines().find_map(|x| x.strip_prefix("PATH=")).unwrap();
        let n: usize = text
            .lines()
            .find_map(|x| x.strip_prefix("LENGTH="))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(path.len(), n, "exact length excludes NUL");
        let path = PathBuf::from(path);
        assert_eq!(path.exists(), policy == "1");
        if policy == "1" {
            assert_eq!(
                std::fs::read(&path).unwrap(),
                std::fs::read(&child).unwrap()
            );
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o700
            );
            // Own retained fixture only, not general runtime cleanup authority.
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_dir(path.parent().unwrap()).unwrap();
        } else {
            assert!(!path.parent().unwrap().exists());
        }
    }
}

#[test]
fn temp_artifact_runtime_validation_failed_state_and_observed_replacements() {
    let scratch = Scratch::new();
    for (parent, capacity) in [
        (b"relative".as_slice(), 4096),
        (b"/private/tmp\0suffix".as_slice(), 4096),
        (b"/private/tmp".as_slice(), 1),
    ] {
        let mut out = [0xa5u8; 4096];
        assert_eq!(
            ultra_temp_artifact_new(
                parent.as_ptr() as i64,
                parent.len() as i64,
                out.as_mut_ptr() as i64,
                capacity
            ),
            -1
        );
        assert_eq!(out, [0xa5u8; 4096]);
    }
    for cap in [0, 1, -1, i64::MAX] {
        assert_eq!(ultra_temp_artifact_dispose(cap, 0), -1);
    }
    let (cap, path) = create(&scratch.0);
    assert_eq!(ultra_temp_artifact_seal(cap, 0, 1), -1);
    assert_eq!(ultra_temp_artifact_seal(cap, 0, -1), -1);
    assert_eq!(ultra_temp_artifact_dispose(cap, -1), -1);
    // Deliberately invalid payload is passed to kernel write, never dereferenced
    // by Rust or assembly. This tests EFAULT, not general raw-pointer safety.
    assert_eq!(ultra_temp_artifact_seal(cap, 1, 64), -3);
    assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), -1);
    assert_eq!(ultra_temp_artifact_dispose(cap, 0), 0);
    assert!(!path.exists());
    let (cap, path) = create(&scratch.0);
    let parked = path.with_file_name("parked");
    std::fs::rename(&path, &parked).unwrap();
    std::fs::write(&path, b"foreign-before-seal").unwrap();
    assert_eq!(
        ultra_temp_artifact_seal(cap, b"payload".as_ptr() as i64, 7),
        -3
    );
    assert_eq!(ultra_temp_artifact_dispose(cap, 0), -3);
    assert_eq!(std::fs::read(&path).unwrap(), b"foreign-before-seal");
    assert!(std::fs::read(&parked).unwrap().is_empty());
    let (cap, path) = create(&scratch.0);
    assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), 0);
    let directory = path.parent().unwrap();
    let extra = directory.join("foreign-extra");
    std::fs::write(&extra, b"keep").unwrap();
    assert_eq!(ultra_temp_artifact_dispose(cap, 0), -3);
    assert_eq!(std::fs::read(&extra).unwrap(), b"keep");
    assert!(directory.exists());
    // Real kernel unlink refusal, not a mocked cleanup status.
    let (cap, path) = create(&scratch.0);
    assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), 0);
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(
        unsafe { libc::chflags(c_path.as_ptr(), libc::UF_IMMUTABLE) },
        0
    );
    let cleanup = ultra_temp_artifact_dispose(cap, 0);
    // Clear our exact self-authored fixture flag before any assertion can panic.
    let clear = unsafe { libc::chflags(c_path.as_ptr(), 0) };
    assert_eq!(clear, 0);
    assert_eq!(cleanup, -3);
    assert!(path.exists());
    assert_eq!(ultra_temp_artifact_dispose(cap, 0), -1);
    // Empty write then real fchmod refusal: Failed, not Sealed; close-only works.
    let (cap, path) = create(&scratch.0);
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(
        unsafe { libc::chflags(c_path.as_ptr(), libc::UF_IMMUTABLE) },
        0
    );
    let sealed = ultra_temp_artifact_seal(cap, 0, 0);
    let cleanup = ultra_temp_artifact_dispose(cap, 1);
    let clear = unsafe { libc::chflags(c_path.as_ptr(), 0) };
    assert_eq!(clear, 0);
    assert_eq!(sealed, -3);
    assert_eq!(cleanup, 1);
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn temp_artifact_exact_registry_and_parser_roundtrip() {
    let entries = ultra_jit::io_jit::builtin_net_ext_entries();
    use ultra_jit::io_jit::*;
    let actual: std::collections::HashMap<_, _> = entries
        .iter()
        .map(|(name, pointer)| (*name, *pointer as usize))
        .collect();
    let expected = [
        ("tcp_read", ultra_net_tcp_read as *const () as usize),
        ("tcp_write", ultra_net_tcp_write as *const () as usize),
        ("tcp_close", ultra_io_close as *const () as usize),
        (
            "net_set_nonblock",
            ultra_net_set_nonblock as *const () as usize,
        ),
        ("net_poll_new", ultra_net_poll_new as *const () as usize),
        ("net_poll_add", ultra_net_poll_add as *const () as usize),
        ("net_poll_wait", ultra_net_poll_wait as *const () as usize),
        ("net_poll_close", ultra_io_close as *const () as usize),
        ("fd_open", ultra_fd_open as *const () as usize),
        (
            "mem_sha256_blocks",
            ultra_mem_sha256_blocks as *const () as usize,
        ),
        (
            "file_write_new",
            ultra_jit::file_write_new::ultra_file_write_new as *const () as usize,
        ),
        ("proc_execv", ultra_proc_execv as *const () as usize),
        (
            "temp_artifact_new",
            ultra_temp_artifact_new as *const () as usize,
        ),
        (
            "temp_artifact_seal",
            ultra_temp_artifact_seal as *const () as usize,
        ),
        (
            "temp_artifact_dispose",
            ultra_temp_artifact_dispose as *const () as usize,
        ),
    ];
    assert_eq!(entries.len(), 15);
    assert_eq!(actual.len(), 15);
    assert_eq!(actual, expected.into_iter().collect());
    let module = parse_module(include_str!("fixtures/temp_artifact_lifecycle.ultra")).unwrap();
    check_module(module.clone()).unwrap();
    let formatted = ultra_ir::format_module(&module);
    check_module(parse_module(&formatted).unwrap()).unwrap();
    assert!(parse_module("io main ()\n x = temp_artifact_dispose 0\nend\n").is_err());
}

mod jit_route {
    use super::*;
    use std::ffi::c_void;
    use ultra_jit::{IoHostVtable, UltraJit};
    extern "C" fn unary(_: *mut c_void, _: usize) -> i64 {
        -5
    }
    extern "C" fn has(_: *mut c_void, _: usize, _: i64) -> i64 {
        -5
    }
    extern "C" fn get(_: *mut c_void, _: usize, _: i64, _: usize) -> i64 {
        -5
    }
    extern "C" fn call(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
        -5
    }
    extern "C" fn ext(_: *mut c_void, index: usize, args: *const i64, count: usize) -> i64 {
        let a = unsafe { std::slice::from_raw_parts(args, count) };
        match ultra_jit::io_jit::builtin_net_ext_entries()[index].0 {
            "temp_artifact_new" => ultra_temp_artifact_new(a[0], a[1], a[2], a[3]),
            "temp_artifact_seal" => ultra_temp_artifact_seal(a[0], a[1], a[2]),
            "temp_artifact_dispose" => ultra_temp_artifact_dispose(a[0], a[1]),
            "proc_execv" => ultra_jit::io_jit::ultra_proc_execv(a[0], a[1], a[2]),
            name => panic!("unexpected callback {name}"),
        }
    }
    extern "C" fn buf(_: *mut c_void, _: u32, _: i64, _: i64, _: i64) -> i64 {
        -5
    }
    extern "C" fn arg(_: *mut c_void, _: u32, _: i64) -> i64 {
        -5
    }
    extern "C" fn poll(_: *mut c_void) -> i64 {
        0
    }
    extern "C" fn begin(_: *mut c_void, _: usize, _: *mut i64) -> *const i64 {
        std::ptr::null()
    }
    extern "C" fn end(_: *mut c_void) {}
    static HOST: IoHostVtable = IoHostVtable {
        reg_get: unary,
        tbl_has: has,
        tbl_get: get,
        tbl_count: unary,
        rel_count: unary,
        step_tx: call,
        ext_call: ext,
        io_call: call,
        fn_call: call,
        buf_alloc: unary,
        buf_op: buf,
        arg_op: arg,
        hotswap_poll: poll,
        for_tbl_begin: begin,
        for_tbl_end: end,
    };

    #[test]
    fn temp_artifact_real_effectful_jit_extcalls_and_live_exec() {
        let scratch = Scratch::new();
        let child = scratch.0.join("jit-child");
        build("io main ()\n exit 127\nend\n", &child);
        let image = std::fs::read(child).unwrap();
        let source = "io make (pp, pl, out)\n return temp_artifact_new pp pl out 4096\nend\nio seal (cap, dp, dl)\n return temp_artifact_seal cap dp dl\nend\nio dispose (cap, policy)\n return temp_artifact_dispose cap policy\nend\nio launch (pp, pl, argv:vec)\n return proc_execv pp pl argv\nend\n";
        let checked = check_module(parse_module(source).unwrap()).unwrap();
        let mut jit = UltraJit::new().unwrap();
        jit.compile_module(&checked).unwrap();
        let hash = checked.module.content_hash();
        let make = jit.get_native_effectful_io(hash, "make").unwrap();
        let seal = jit.get_native_effectful_io(hash, "seal").unwrap();
        let dispose = jit.get_native_effectful_io(hash, "dispose").unwrap();
        let launch = jit.get_native_effectful_io(hash, "launch").unwrap();
        let parent = scratch.0.as_os_str().as_encoded_bytes();
        let mut path = [0xa5u8; 4096];
        let args = [
            parent.as_ptr() as i64,
            parent.len() as i64,
            path.as_mut_ptr() as i64,
        ];
        let cap = make(std::ptr::null_mut(), &HOST, args.as_ptr());
        assert!(cap > 0);
        let n = path.iter().position(|&x| x == 0).unwrap();
        let args = [cap, image.as_ptr() as i64, image.len() as i64];
        assert_eq!(seal(std::ptr::null_mut(), &HOST, args.as_ptr()), 0);
        let argv = ultra_jit::io_jit::ultra_vec_new(0);
        let args = [path.as_ptr() as i64, n as i64, argv];
        assert_eq!(launch(std::ptr::null_mut(), &HOST, args.as_ptr()), 127);
        let args = [cap, 0];
        assert_eq!(dispose(std::ptr::null_mut(), &HOST, args.as_ptr()), 0);
        assert_eq!(dispose(std::ptr::null_mut(), &HOST, args.as_ptr()), -1);
    }
}

#[test]
#[ignore = "private owned child fixture; guarded argv required"]
fn temp_artifact_owned_signal_child() {
    if std::env::args().any(|arg| arg == "__ULTRA_TEMP_OWNED_SIGNAL_GUARD") {
        unsafe { libc::raise(libc::SIGTERM) };
        unreachable!("default SIGTERM must terminate this owned child");
    }
}

#[test]
fn temp_artifact_normal_child_signal_return_still_disposes() {
    let scratch = Scratch::new();
    let image = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let (cap, path) = create(&scratch.0);
    assert_eq!(
        ultra_temp_artifact_seal(cap, image.as_ptr() as i64, image.len() as i64),
        0
    );
    let arguments = [
        "--exact",
        "temp_artifact_owned_signal_child",
        "--ignored",
        "--skip",
        "__ULTRA_TEMP_OWNED_SIGNAL_GUARD",
    ];
    let argv = ultra_jit::io_jit::ultra_vec_new(0);
    for value in arguments {
        ultra_jit::io_jit::ultra_vec_push(argv, value.as_ptr() as i64);
        ultra_jit::io_jit::ultra_vec_push(argv, value.len() as i64);
    }
    let span = path.as_os_str().as_encoded_bytes();
    let result = ultra_jit::io_jit::ultra_proc_execv(span.as_ptr() as i64, span.len() as i64, argv);
    let cleanup = ultra_temp_artifact_dispose(cap, 0);
    assert_eq!(result, 128 + i64::from(libc::SIGTERM));
    assert_eq!(cleanup, 0);
    assert!(!path.parent().unwrap().exists());
}

#[test]
fn temp_artifact_forced_termination_leaves_private_residue() {
    use std::io::BufRead;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;
    let scratch = Scratch::new();
    let hold = scratch.0.join("owned-supervisor");
    build(include_str!("fixtures/temp_artifact_hold.ultra"), &hold);
    let mut child = Command::new(hold)
        .arg(&scratch.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = std::io::BufReader::new(stdout).read_line(&mut line);
        let _ = send.send((read, line));
    });
    let received = receive.recv_timeout(std::time::Duration::from_secs(10));
    // kill/wait only this owned child; never scan a prefix or infer PID ownership.
    let killed = child.kill();
    let status = child.wait().unwrap();
    killed.unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    let (read, line) = received.unwrap();
    read.unwrap();
    let path = PathBuf::from(line.trim_end_matches('\n'));
    assert_eq!(path.parent().unwrap().parent().unwrap(), scratch.0);
    assert_eq!(path.file_name().unwrap(), "program");
    assert!(path.exists());
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    // Exact self-authored fixture cleanup is not a runtime crash-recovery policy.
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(path.parent().unwrap()).unwrap();
}

#[test]
fn temp_artifact_concurrent_creators_and_directory_replacement() {
    let scratch = Scratch::new();
    let paths = std::sync::Mutex::new(std::collections::HashSet::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..8 {
                    let (cap, path) = create(&scratch.0);
                    assert!(paths.lock().unwrap().insert(path.clone()));
                    assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), 0);
                    assert_eq!(ultra_temp_artifact_dispose(cap, 0), 0);
                    assert!(!path.exists());
                }
            });
        }
    });
    let (cap, path) = create(&scratch.0);
    assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), 0);
    let directory = path.parent().unwrap();
    let parked = directory.with_extension("parked");
    std::fs::rename(directory, &parked).unwrap();
    std::fs::create_dir(directory).unwrap();
    std::fs::write(directory.join("foreign"), b"do not remove").unwrap();
    assert_eq!(ultra_temp_artifact_dispose(cap, 0), -3);
    assert_eq!(
        std::fs::read(directory.join("foreign")).unwrap(),
        b"do not remove"
    );
    assert!(parked.join("program").exists());
}
