//! Fresh-only artifact contract tests; no user files, CLI integration, or benchmarks.
#![cfg(all(
    any(target_os = "macos", target_os = "linux"),
    target_pointer_width = "64"
))]

use std::ffi::c_void;
use std::os::unix::{
    ffi::OsStrExt,
    fs::{PermissionsExt, symlink},
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicU64, Ordering},
};

use ultra_check::check_module;
use ultra_ir::{format_module, parse_module};
use ultra_jit::file_write_new::ultra_file_write_new;
use ultra_jit::{IoHostVtable, UltraJit, aot::build_aot_executable};

const SOURCE: &str = include_str!("fixtures/file_write_new.ultra");
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "ultra-fresh-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test directory: {e}"),
            }
        }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, data: &[u8], mode: i64) -> i64 {
    let p = path.as_os_str().as_bytes();
    ultra_file_write_new(
        p.as_ptr() as i64,
        p.len() as i64,
        data.as_ptr() as i64,
        data.len() as i64,
        mode,
    )
}

fn existing_aliases(root: &Path, run: impl Fn(&Path) -> i64) {
    let original = root.join("source λ with spaces.ultra");
    std::fs::write(&original, b"original source bytes").unwrap();
    std::fs::set_permissions(&original, std::fs::Permissions::from_mode(0o640)).unwrap();
    let hard = root.join("hardlink");
    std::fs::hard_link(&original, &hard).unwrap();
    let link = root.join("symlink");
    symlink(&original, &link).unwrap();
    let dangling = root.join("dangling");
    let absent = root.join("absent target");
    symlink(&absent, &dangling).unwrap();
    for path in [&original, &hard, &link, &dangling] {
        assert_eq!(run(path), -2, "{path:?}");
        assert_eq!(std::fs::read(&original).unwrap(), b"original source bytes");
        assert_eq!(
            std::fs::metadata(&original).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    assert!(!absent.exists());
    assert_eq!(std::fs::read_link(&link).unwrap(), original);
    assert_eq!(std::fs::read_link(&dangling).unwrap(), absent);
}

#[test]
fn parser_roundtrip_and_invalid_requests_fail_before_effects() {
    let module = parse_module(SOURCE).unwrap();
    assert_eq!(
        module.content_hash(),
        parse_module(&format_module(&module))
            .unwrap()
            .content_hash()
    );
    check_module(module).unwrap();
    assert!(parse_module("io f ()\n return file_write_new 0 0 0 0\n").is_err());
    let bad = parse_module("io f ()\n return file_write_new 0 0 0 0 missing\n").unwrap();
    assert!(check_module(bad).is_err());
    let scratch = Scratch::new();
    let path = scratch.0.join("must stay absent");
    let p = path.as_os_str().as_bytes();
    let pp = p.as_ptr() as i64;
    let pl = p.len() as i64;
    for args in [
        [pp, -1, 1, 1, 420],
        [pp, 4096, 1, 1, 420],
        [pp, pl, 1, -1, 420],
        [pp, pl, 1, i64::MAX, 420],
        [pp, pl, 0, 1, 420],
        [pp, pl, 1, 1, 512],
        [pp, pl, 1, 1, -1],
        [i64::MAX, 2, 1, 1, 420],
        [1, 1, 1, 1, 512],
        [pp, pl, -1, 0, 420],
    ] {
        assert_eq!(
            ultra_file_write_new(args[0], args[1], args[2], args[3], args[4]),
            -1
        );
        assert!(!path.exists());
    }
    let mut nul = p.to_vec();
    nul.extend_from_slice(b"\0suffix");
    assert_eq!(
        ultra_file_write_new(nul.as_ptr() as i64, nul.len() as i64, 0, 0, 420),
        -1
    );
    assert!(!path.exists());
    assert_eq!(ultra_file_write_new(pp, pl, 0, 0, 0o600), 0);
    assert!(std::fs::read(path).unwrap().is_empty());
}

#[test]
fn host_preserves_aliases_and_concurrent_creators_have_one_winner() {
    let scratch = Scratch::new();
    existing_aliases(&scratch.0, |p| write(p, b"replacement", 0o755));
    let path = Arc::new(scratch.0.join("concurrent λ artifact"));
    let barrier = Arc::new(Barrier::new(12));
    let threads: Vec<_> = (0..12u8)
        .map(|i| {
            let path = path.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                (i, write(&path, &[i; 4096], 0o755))
            })
        })
        .collect();
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    let winners: Vec<_> = results.iter().filter(|(_, rc)| *rc == 0).collect();
    assert_eq!(winners.len(), 1, "{results:?}");
    assert!(results.iter().all(|(_, rc)| *rc == 0 || *rc == -2));
    assert_eq!(std::fs::read(&*path).unwrap(), vec![winners[0].0; 4096]);
    assert_eq!(
        std::fs::metadata(&*path).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

extern "C" fn zero(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn has(_: *mut c_void, _: usize, _: i64) -> i64 {
    0
}
extern "C" fn get(_: *mut c_void, _: usize, _: i64, _: usize) -> i64 {
    0
}
extern "C" fn call(_: *mut c_void, _: usize, _: *const i64, _: usize) -> i64 {
    0
}
#[allow(unsafe_code)]
extern "C" fn ext(_: *mut c_void, index: usize, args: *const i64, count: usize) -> i64 {
    let entries = ultra_jit::io_jit::builtin_net_ext_entries();
    assert_eq!(entries[index].0, "file_write_new");
    assert_eq!(count, 5);
    let a = unsafe { std::slice::from_raw_parts(args, count) };
    ultra_file_write_new(a[0], a[1], a[2], a[3], a[4])
}
extern "C" fn alloc(_: *mut c_void, _: usize) -> i64 {
    0
}
extern "C" fn buf(_: *mut c_void, _: u32, _: i64, _: i64, _: i64) -> i64 {
    0
}
extern "C" fn arg(_: *mut c_void, _: u32, _: i64) -> i64 {
    0
}
extern "C" fn poll(_: *mut c_void) -> i64 {
    0
}
extern "C" fn begin(_: *mut c_void, _: usize, _: *mut i64) -> *const i64 {
    std::ptr::null()
}
extern "C" fn end(_: *mut c_void) {}
const VTABLE: IoHostVtable = IoHostVtable {
    reg_get: zero,
    tbl_has: has,
    tbl_get: get,
    tbl_count: zero,
    rel_count: zero,
    step_tx: call,
    ext_call: ext,
    io_call: call,
    fn_call: call,
    buf_alloc: alloc,
    buf_op: buf,
    arg_op: arg,
    hotswap_poll: poll,
    for_tbl_begin: begin,
    for_tbl_end: end,
};

#[test]
fn effectful_jit_uses_registered_five_argument_boundary() {
    let m = parse_module("io fresh (p, pl, d, dl, mode)\n return file_write_new p pl d dl mode\n")
        .unwrap();
    let hash = m.content_hash();
    let checked = check_module(m).unwrap();
    let mut jit = UltraJit::new().unwrap();
    jit.compile_module(&checked).unwrap();
    let fresh = jit
        .get_native_effectful_io(hash, "fresh")
        .expect("native effectful JIT, not VM fallback");
    let scratch = Scratch::new();
    let path = scratch.0.join("jit λ artifact");
    let p = path.as_os_str().as_bytes();
    let a = [
        p.as_ptr() as i64,
        p.len() as i64,
        b"hello".as_ptr() as i64,
        5,
        0o755,
    ];
    assert_eq!(fresh(std::ptr::null_mut(), &VTABLE, a.as_ptr()), 0);
    assert_eq!(fresh(std::ptr::null_mut(), &VTABLE, a.as_ptr()), -2);
    assert_eq!(std::fs::read(path).unwrap(), b"hello");
}

#[allow(unsafe_code)]
fn run(program: &Path, path: &Path, kind: &str) -> i64 {
    run_with_umask(program, path, kind, 0)
}

#[allow(unsafe_code)]
fn run_with_umask(program: &Path, path: &Path, kind: &str, mask: libc::mode_t) -> i64 {
    let mut command = Command::new(program);
    command.arg(path).arg(kind);
    // Only the self-authored child changes umask; the parallel test runner is unaffected.
    unsafe {
        command.pre_exec(move || {
            libc::umask(mask);
            Ok(())
        });
    }
    let out = command.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn aot_os_exclusive_creation_permissions_failures_and_large_payloads() {
    let scratch = Scratch::new();
    let program = scratch.0.join("writer");
    // Both helpers import libc open: its two-fixed-argument declaration must coexist
    // with the new Apple variadic-mode adapter without changing the old helper.
    let source = SOURCE.replace(
        "io main ()\n",
        "io main ()\n  if (fd_open 0 0 0) != -1; exit 89; end\n",
    );
    let checked = check_module(parse_module(&source).unwrap()).unwrap();
    build_aot_executable(&checked, &[], &program).expect("compile new AOT boundary");
    existing_aliases(&scratch.0, |p| run(&program, p, "x"));
    for (kind, expected, mode, size) in [
        ("x", 0, 0o755, 7),
        ("z", 0, 0o644, 0),
        ("l", 0, 0o644, 2097152),
        ("f", -3, 0o600, 0),
        ("i", 0, 0o644, 7),
    ] {
        let path = scratch.0.join(format!("new λ {kind}"));
        assert_eq!(run(&program, &path, kind), expected);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            mode
        );
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(bytes.len(), size);
        if kind == "l" {
            assert!(bytes.iter().all(|&c| c == 90));
        }
        if size == 7 {
            assert_eq!(bytes, b"payload");
        }
    }
    let private = scratch.0.join("umask-restricted fault");
    assert_eq!(run_with_umask(&program, &private, "f", 0o777), -3);
    assert_eq!(
        std::fs::metadata(private).unwrap().permissions().mode() & 0o777,
        0
    );
    let executable = scratch.0.join("exact mode despite umask");
    assert_eq!(run_with_umask(&program, &executable, "x", 0o777), 0);
    assert_eq!(
        std::fs::metadata(executable).unwrap().permissions().mode() & 0o777,
        0o755
    );
    // The EFAULT artifact remains private and is never unlinked; a retry sees EEXIST.
    assert_eq!(run(&program, &scratch.0.join("new λ f"), "x"), -2);
    let path = Arc::new(scratch.0.join("AOT contenders"));
    let barrier = Arc::new(Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let p = path.clone();
            let b = barrier.clone();
            let exe = program.clone();
            std::thread::spawn(move || {
                b.wait();
                run(&exe, &p, "x")
            })
        })
        .collect();
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|&&r| r == 0).count(),
        1,
        "{results:?}"
    );
    assert!(results.iter().all(|&r| r == 0 || r == -2));
}
