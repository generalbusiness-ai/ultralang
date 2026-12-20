//! Focused launch contract, no CLI cutover. Fixtures are private temporary files.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use ultra_check::check_module;
use ultra_ir::parse_module;
use ultra_jit::aot::build_aot_executable;
use ultra_jit::io_jit::{builtin_net_ext_entries, ultra_proc_execv, ultra_vec_new, ultra_vec_push};
use ultra_jit::{IoHostVtable, UltraJit};

const LAUNCHER: &str = include_str!("fixtures/proc_execv_launcher.ultra");

const CHILD: &str = include_str!("fixtures/proc_execv_child.ultra");

struct Fixtures(PathBuf);
impl Fixtures {
    fn new() -> Self {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("ultra-execv-{}-{id}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Fixtures {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn build(source: &str, path: &Path) {
    let module = parse_module(source).unwrap();
    let checked = check_module(module).unwrap();
    build_aot_executable(&checked, &[], path).unwrap();
}

fn raw_launch(path: &[u8], arguments: &[&[u8]]) -> i64 {
    let vector = ultra_vec_new((arguments.len() * 2) as i64);
    for argument in arguments {
        ultra_vec_push(vector, argument.as_ptr() as i64);
        ultra_vec_push(vector, argument.len() as i64);
    }
    ultra_proc_execv(path.as_ptr() as i64, path.len() as i64, vector)
}

#[test]
fn execv_real_127_errors_validation_and_no_shell_fallback() {
    let fixtures = Fixtures::new();
    let program = fixtures.path("program space 'quote' ;literal");
    build("io main () -> i64\n  exit 127\n  return 0\nend\n", &program);
    assert_eq!(raw_launch(program.as_os_str().as_encoded_bytes(), &[]), 127);
    let text = fixtures.path("plain-executable-text");
    let marker = fixtures.path("must-not-exist");
    std::fs::write(&text, format!("touch '{}'\nexit 127\n", marker.display())).unwrap();
    std::fs::set_permissions(&text, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        raw_launch(text.as_os_str().as_encoded_bytes(), &[]),
        -(libc::ENOEXEC as i64)
    );
    assert!(!marker.exists(), "ENOEXEC must not invoke a shell");
    std::fs::set_permissions(&text, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        raw_launch(text.as_os_str().as_encoded_bytes(), &[]),
        -(libc::EACCES as i64)
    );
    assert_eq!(
        raw_launch(fixtures.path("missing").as_os_str().as_encoded_bytes(), &[]),
        -(libc::ENOENT as i64)
    );
    assert_eq!(
        raw_launch(b"true", &[]),
        -(libc::ENOENT as i64),
        "no PATH search"
    );
    let vector = ultra_vec_new(4);
    ultra_vec_push(vector, 0);
    assert_eq!(
        ultra_proc_execv(b"/usr/bin/true".as_ptr() as i64, 13, vector),
        -22,
        "odd vector"
    );
    ultra_vec_push(vector, 1);
    assert_eq!(
        ultra_proc_execv(b"/usr/bin/true".as_ptr() as i64, 13, vector),
        -22,
        "null nonempty span"
    );
    let vector = ultra_vec_new(2);
    ultra_vec_push(vector, 0);
    ultra_vec_push(vector, -1);
    assert_eq!(
        ultra_proc_execv(b"/usr/bin/true".as_ptr() as i64, 13, vector),
        -22
    );
    let vector = ultra_vec_new(2);
    ultra_vec_push(vector, 0);
    ultra_vec_push(vector, 0);
    assert_eq!(
        ultra_proc_execv(b"/usr/bin/true".as_ptr() as i64, 13, vector),
        0,
        "null empty span"
    );
    let vector = ultra_vec_new(2);
    ultra_vec_push(vector, -2);
    ultra_vec_push(vector, 10);
    assert_eq!(
        ultra_proc_execv(b"/usr/bin/true".as_ptr() as i64, 13, vector),
        -22,
        "overflow span"
    );
}

fn assert_core_identity(artifact: &Path) {
    let table = include_str!("../../../lib/compiler/native_execv.ultra")
        .split_once("const _EXECV_WORDS = [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0;
    let core: Vec<u8> = table
        .split(',')
        .filter(|word| !word.trim().is_empty())
        .flat_map(|word| word.trim().parse::<u32>().unwrap().to_le_bytes())
        .collect();
    assert_eq!(
        std::fs::read(artifact)
            .unwrap()
            .windows(core.len())
            .filter(|window| *window == core)
            .count(),
        1
    );
}

fn assert_boundaries(launcher: &Path, child: &Path) {
    let args = [
        "",
        "a b",
        "'single' \"double\"",
        ";$()&|<>*?",
        "line1\nline2",
        "λ🦀",
        "--flag=value",
    ];
    let mut process = Command::new(launcher)
        .arg(child)
        .args(args)
        .env("ULTRA_EXECV_TEST", "inherited λ")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    process
        .stdin
        .take()
        .unwrap()
        .write_all(b"stdin-bytes\0\xff")
        .unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output);
    let mut expected = Vec::new();
    for arg in args {
        expected.extend_from_slice(format!("{}:{arg}|", arg.len()).as_bytes());
    }
    expected.extend_from_slice("inherited λ".as_bytes());
    expected.extend_from_slice(b"stdin-bytes\0\xffRC=127\n");
    assert_eq!(output.stdout, expected);
    assert_eq!(output.stderr, b"child-stderr");
}

#[test]
fn execv_aot_literal_boundaries_env_and_inherited_stdio() {
    let fixtures = Fixtures::new();
    let child = fixtures.path("child");
    let launcher = fixtures.path("launcher");
    build(CHILD, &child);
    build(LAUNCHER, &launcher);
    assert_core_identity(&launcher);
    assert_boundaries(&launcher, &child);
    let validation = fixtures.path("validation");
    build(
        include_str!("fixtures/proc_execv_validation.ultra"),
        &validation,
    );
    assert!(
        Command::new(validation)
            .arg("/usr/bin/true")
            .status()
            .unwrap()
            .success()
    );
}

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
    let entries = builtin_net_ext_entries();
    assert_eq!(entries[index].0, "proc_execv");
    assert_eq!(count, 3);
    let args = unsafe { std::slice::from_raw_parts(args, count) };
    ultra_proc_execv(args[0], args[1], args[2])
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
fn execv_jit_actual_extcall_and_parallel_foreign_exec() {
    let checked = check_module(
        parse_module("io launch (p, n, args:vec) -> i64\n  return proc_execv p n args\nend\n")
            .unwrap(),
    )
    .unwrap();
    let mut jit = UltraJit::new().unwrap();
    jit.compile_module(&checked).unwrap();
    let entry = jit
        .get_native_effectful_io(checked.module.content_hash(), "launch")
        .unwrap();
    let foreign = std::thread::spawn(|| {
        for _ in 0..32 {
            assert!(Command::new("/usr/bin/true").status().unwrap().success());
        }
    });
    for _ in 0..32 {
        let vector = ultra_vec_new(0);
        let args = [b"/usr/bin/true".as_ptr() as i64, 13, vector];
        assert_eq!(entry(std::ptr::null_mut(), &HOST, args.as_ptr()), 0);
    }
    foreign.join().unwrap();
}

#[test]
fn execv_typecheck_rejects_forged_vector_and_bad_arity() {
    assert!(
        check_module(parse_module("io bad ()\n  return proc_execv 0 1 2\nend\n").unwrap()).is_err()
    );
    assert!(parse_module("io bad ()\n  return proc_execv 0 1\nend\n").is_err());
}

#[test]
fn execv_cranelift_reference_s3_runtime_parity() {
    let fixtures = Fixtures::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let compiler = root.join("examples/ultrac");
    let lib = root.join("lib");
    let (module, _) = ultra_ir::load_module_path(&compiler).unwrap();
    let checked = check_module(module).unwrap();
    let s1 = fixtures.path("ultrac-s1");
    build_aot_executable(&checked, &[], &s1).unwrap();
    let s2 = fixtures.path("ultrac-s2");
    let s3 = fixtures.path("ultrac-s3");
    for (producer, output) in [(&s1, &s2), (&s2, &s3)] {
        let mut command = Command::new(producer);
        // Rust REFERENCE only: Cranelift S1 retains the chmod/PATH dependency.
        // Pinned-S0 native-only proof lives in proc_execv_native.py.
        if producer == &s2 {
            command.env_clear().env("PATH", "");
        }
        let output_log = command
            .args(["build", "--native"])
            .arg(&compiler)
            .arg("-o")
            .arg(output)
            .arg("--lib-dir")
            .arg(&lib)
            .output()
            .unwrap();
        assert!(
            output_log.status.success(),
            "{}",
            String::from_utf8_lossy(&output_log.stderr)
        );
    }
    assert_eq!(std::fs::read(&s2).unwrap(), std::fs::read(&s3).unwrap());
    let child = fixtures.path("child-aot");
    build(CHILD, &child);
    let source = fixtures.path("launcher.ultra");
    std::fs::write(&source, LAUNCHER).unwrap();
    let launcher = fixtures.path("launcher-s3");
    let output = Command::new(&s3)
        .env_clear()
        .env("PATH", "")
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&launcher)
        .arg("--lib-dir")
        .arg(&lib)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_boundaries(&launcher, &child);
}

#[test]
fn execv_closed_stdio_and_fd_pressure() {
    use std::os::unix::process::CommandExt;
    let fixtures = Fixtures::new();
    let child = fixtures.path("closed-child");
    build(
        include_str!("fixtures/proc_execv_closed_child.ultra"),
        &child,
    );
    let launcher = fixtures.path("closed-launcher");
    build(
        include_str!("fixtures/proc_execv_closed_launcher.ultra"),
        &launcher,
    );
    let mut command = Command::new(&launcher);
    command.arg(&child);
    unsafe {
        command.pre_exec(|| {
            for fd in 0..3 {
                libc::close(fd);
            }
            Ok(())
        });
    }
    assert!(command.status().unwrap().success());
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "execv_isolated_resource_probe",
            "--ignored",
            "--nocapture",
        ])
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
#[ignore = "private subprocess fixture; invoked by execv_closed_stdio_and_fd_pressure"]
fn execv_isolated_resource_probe() {
    // This isolated process owns all its children. Never wait(-1) in a shared
    // test runner, and never signal an arbitrary PID.
    let missing = b"/ultra-execv-resource-probe-missing";
    for _ in 0..64 {
        assert_eq!(raw_launch(missing, &[]), -2);
    }
    // Failed-spawn internal reaping may finish asynchronously after the syscall
    // returns. No failed child may become a waitable zombie in this process.
    for attempt in 0..1000 {
        let mut status = 0;
        let result = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        if result == -1 {
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );
            break;
        }
        assert_eq!(result, 0, "failed spawn left a waitable child");
        assert!(attempt < 999, "kernel failed-spawn cleanup did not finish");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let mut status = 0;
    let mut original = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut original) },
        0
    );
    let limited = libc::rlimit {
        rlim_cur: original.rlim_cur.min(64),
        rlim_max: original.rlim_max,
    };
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limited) }, 0);
    let mut descriptors = Vec::new();
    loop {
        let fd = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            break;
        }
        descriptors.push(fd);
    }
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::EMFILE)
    );
    let result = raw_launch(b"/usr/bin/true", &[]);
    for fd in descriptors {
        assert_eq!(unsafe { libc::close(fd) }, 0);
    }
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &original) },
        0
    );
    assert_eq!(result, 0, "kernel-spawn needs no spare pipe descriptors");
    assert_eq!(unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ECHILD)
    );
    probe_wait_interruption();
    // A caller-configured auto-reaper is an explicit ownership violation, but
    // it must still return negative ECHILD, never fabricate a child status.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    let result = raw_launch(b"/usr/bin/true", &[]);
    unsafe {
        libc::signal(libc::SIGCHLD, previous);
    }
    assert_eq!(result, -(libc::ECHILD as i64));
}

static SIGNALS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
extern "C" fn count_signal(_: i32) {
    SIGNALS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn probe_wait_interruption() {
    let thread = unsafe { libc::pthread_self() };
    let mut previous: libc::sigaction = unsafe { std::mem::zeroed() };
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = count_signal as *const () as usize;
    action.sa_flags = 0; // specifically not SA_RESTART
    assert_eq!(
        unsafe { libc::sigaction(libc::SIGUSR1, &action, &mut previous) },
        0
    );
    let sender = std::thread::spawn(move || {
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            assert_eq!(unsafe { libc::pthread_kill(thread, libc::SIGUSR1) }, 0);
        }
    });
    let executable = std::env::current_exe().unwrap();
    let result = raw_launch(
        executable.as_os_str().as_encoded_bytes(),
        &[
            b"--exact",
            b"execv_sleep_fixture",
            b"--ignored",
            b"--nocapture",
        ],
    );
    sender.join().unwrap();
    assert_eq!(
        unsafe { libc::sigaction(libc::SIGUSR1, &previous, std::ptr::null_mut()) },
        0
    );
    assert_eq!(result, 17);
    assert!(SIGNALS.load(std::sync::atomic::Ordering::Relaxed) > 0);
    let result = raw_launch(
        executable.as_os_str().as_encoded_bytes(),
        &[
            b"--exact",
            b"execv_signal_fixture",
            b"--ignored",
            b"--nocapture",
        ],
    );
    assert_eq!(result, 128 + libc::SIGTERM as i64);
}

#[test]
#[ignore = "private subprocess fixture, never run in the shared test runner"]
fn execv_sleep_fixture() {
    std::thread::sleep(std::time::Duration::from_millis(150));
    std::process::exit(17);
}

#[test]
#[ignore = "private subprocess fixture, signals only itself"]
fn execv_signal_fixture() {
    unsafe {
        libc::raise(libc::SIGTERM);
    }
}

#[test]
fn execv_sandbox_denial_is_negative_errno() {
    if !Path::new("/usr/bin/sandbox-exec").exists() {
        eprintln!("sandbox-exec unavailable: sandbox-denial test not exercised");
        return;
    }
    let fixtures = Fixtures::new();
    let launcher = fixtures.path("launcher");
    let child = fixtures.path("denied-child");
    build(LAUNCHER, &launcher);
    build("io main ()\n  exit 127\nend\n", &child);
    let profile = format!(
        "(version 1)(allow default)(deny process-exec (literal {}))",
        serde_json::to_string(std::fs::canonicalize(&child).unwrap().to_str().unwrap()).unwrap()
    );
    let output = Command::new("/usr/bin/sandbox-exec")
        .args(["-p", &profile])
        .arg(&launcher)
        .arg(&child)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "sandbox fixture setup failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"RC=-1\n");
}
