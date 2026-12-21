//! Cooperative, process-local temporary artifact capabilities (RFD0017).
//! No caller pathname is accepted by disposal; no hostile-mutator isolation claim.

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[allow(unsafe_code)]
mod darwin {
    use std::cell::UnsafeCell;

    core::arch::global_asm!(
        include_str!("../../../lib/compiler/native_temp_artifact_macos_arm64.S"),
        options(raw)
    );

    #[repr(C)]
    struct StateCell {
        lock: u64,
        arena: u64,
        creator_pid: u64,
        finish: extern "C" fn(i64, i64, i64, i64) -> i64,
    }
    struct SharedState(UnsafeCell<StateCell>);
    // Only the assembly's owner-PID-before-lock and acquire/release protocol
    // accesses the mutable words. Rust never forms references to arena records.
    unsafe impl Sync for SharedState {}
    static STATE: SharedState = SharedState(UnsafeCell::new(StateCell {
        lock: 0,
        arena: 0,
        creator_pid: 0,
        finish: finish_payload,
    }));

    extern "C" fn finish_payload(fd: i64, data: i64, len: i64, mode: i64) -> i64 {
        let complete = crate::artifact_io::write_and_chmod(
            &mut (),
            crate::artifact_io::FdPayload {
                fd: fd as i32,
                address: data,
                len: len as usize,
                mode: mode as libc::mode_t,
            },
            |_, fd, address, len| crate::artifact_io::write(fd, address, len),
            |_, fd, mode| crate::artifact_io::chmod(fd, mode),
        );
        if complete { 0 } else { -3 }
    }

    unsafe extern "C" {
        fn ultra_temp_artifact_core(
            a: i64,
            b: i64,
            c: i64,
            d: i64,
            cell: *mut StateCell,
            op: i64,
        ) -> i64;
        static ultra_temp_artifact_core_end: u8;
    }

    pub(super) fn call(op: i64, args: [i64; 4]) -> i64 {
        unsafe { ultra_temp_artifact_core(args[0], args[1], args[2], args[3], STATE.0.get(), op) }
    }

    pub(crate) fn code() -> &'static [u8] {
        let start = ultra_temp_artifact_core as *const u8;
        unsafe {
            let len = (&raw const ultra_temp_artifact_core_end) as usize - start as usize;
            std::slice::from_raw_parts(start, len)
        }
    }

    #[cfg(test)]
    pub(super) fn descriptors(cap: i64) -> [i64; 3] {
        // Tests call this only without concurrent capability operations.
        unsafe {
            let arena = (*STATE.0.get()).arena as *const u8;
            let record = arena.add(((cap as usize & 255) - 1) * 8192);
            [16, 24, 32].map(|offset| record.add(offset).cast::<i64>().read())
        }
    }

    #[cfg(test)]
    pub(super) fn simulate_uncertain_writer_close(cap: i64) {
        // State-propagation fault injection, NOT a live kernel close/EINTR test.
        unsafe {
            let arena = (*STATE.0.get()).arena as *mut u8;
            let record = arena.add(((cap as usize & 255) - 1) * 8192);
            assert_eq!(record.add(32).cast::<i64>().read(), -1);
            record.add(8).cast::<u64>().write(3);
            record.add(104).cast::<u64>().write(1);
        }
    }

    #[cfg(test)]
    pub(super) fn set_final_generation_for_free_slot(cap: i64) {
        unsafe {
            let arena = (*STATE.0.get()).arena as *mut u8;
            let record = arena.add(((cap as usize & 255) - 1) * 8192);
            assert_eq!(record.add(8).cast::<u64>().read(), 0);
            record.cast::<u64>().write(u32::MAX as u64 - 1);
        }
    }

    #[cfg(test)]
    mod frame_probe {
        use super::*;

        core::arch::global_asm!(
            include_str!("../tests/fixtures/temp_artifact_frame_probe_macos_arm64.S"),
            options(raw)
        );

        #[repr(C)]
        #[derive(Default, Debug)]
        struct Observation {
            caller_fp: u64,
            caller_lr: u64,
            expected_core_fp: u64,
            core_fp: u64,
            saved_fp: u64,
            saved_lr: u64,
            callback_sp: u64,
            restored_fp: u64,
            restored_sp: u64,
        }

        // Same private cell layout, but an assembly callback address rather than
        // a Rust-safe function pointer: it needs the serialized probe context.
        #[repr(C)]
        struct ProbeCell {
            lock: u64,
            arena: u64,
            creator_pid: u64,
            finish: usize,
        }

        unsafe extern "C" {
            fn ultra_temp_artifact_frame_call(
                args: *const i64,
                cell: *mut ProbeCell,
                op: i64,
                observed: *mut Observation,
            ) -> i64;
            fn ultra_temp_artifact_frame_finish(fd: i64, data: i64, len: i64, mode: i64) -> i64;
        }

        #[unsafe(no_mangle)]
        extern "C" fn ultra_temp_artifact_frame_payload(
            fd: i64,
            data: i64,
            len: i64,
            mode: i64,
        ) -> i64 {
            finish_payload(fd, data, len, mode)
        }

        #[test]
        fn temp_artifact_host_finish_callback_has_exact_darwin_frame_chain() {
            static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _serial = SERIAL.lock().unwrap();
            for payload in [b"".as_slice(), b"frame-chain-payload".as_slice()] {
                let mut cell = ProbeCell {
                    lock: 0,
                    arena: 0,
                    creator_pid: 0,
                    finish: ultra_temp_artifact_frame_finish as *const () as usize,
                };
                let cell_ptr = (&raw mut cell).cast::<StateCell>();
                let parent = b"/private/tmp";
                let mut path = [0xa5u8; 4096];
                let cap = unsafe {
                    ultra_temp_artifact_core(
                        parent.as_ptr() as i64,
                        parent.len() as i64,
                        path.as_mut_ptr() as i64,
                        path.len() as i64,
                        cell_ptr,
                        0,
                    )
                };
                assert!(cap > 0, "new returned {cap}");
                let mut seen = Observation::default();
                let data = if payload.is_empty() {
                    0
                } else {
                    payload.as_ptr() as i64
                };
                let args = [cap, data, payload.len() as i64, 0];
                let sealed = unsafe {
                    ultra_temp_artifact_frame_call(args.as_ptr(), &raw mut cell, 1, &raw mut seen)
                };
                // Release the real capability and isolated test arena before
                // assertions, including when the ABI regression is reproduced.
                let disposed = unsafe { ultra_temp_artifact_core(cap, 0, 0, 0, cell_ptr, 2) };
                let unmapped = unsafe { libc::munmap(cell.arena as *mut libc::c_void, 0x80000) };
                assert_eq!((sealed, disposed, unmapped), (0, 0, 0));
                assert_ne!(seen.caller_fp, 0);
                assert_ne!(seen.caller_lr, 0);
                assert_eq!(
                    seen.saved_fp, seen.caller_fp,
                    "[core_fp] != caller_fp: {seen:?}"
                );
                assert_eq!(
                    seen.saved_lr, seen.caller_lr,
                    "[core_fp+8] != caller_lr: {seen:?}"
                );
                assert_eq!(seen.core_fp, seen.expected_core_fp, "{seen:?}");
                assert_eq!(seen.callback_sp & 15, 0, "callback SP alignment: {seen:?}");
                assert_eq!(seen.core_fp & 15, 0, "frame alignment: {seen:?}");
                assert_eq!(seen.restored_fp, seen.caller_fp, "{seen:?}");
                assert_eq!(seen.restored_sp, seen.expected_core_fp + 16, "{seen:?}");
            }
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) use darwin::code;

fn call(op: i64, args: [i64; 4]) -> i64 {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        darwin::call(op, args)
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = (op, args);
        -4
    }
}

/// Positive cap or -1/-2/-3; unsupported -4 before effects. `out` is caller-owned.
/// Success: path has first NUL at N<=4095, N+1<=capacity<=4096. Its exact length
/// for proc_execv is mem_find_u8(out, capacity, 0), EXCLUDING that NUL.
pub extern "C" fn ultra_temp_artifact_new(parent: i64, len: i64, out: i64, capacity: i64) -> i64 {
    call(0, [parent, len, out, capacity])
}

/// Complete writes + fchmod0700 + fstat identity capture + writer close => 0.
/// Sealed retains only close-on-exec directory FDs, never a writable artifact FD.
pub extern "C" fn ultra_temp_artifact_seal(cap: i64, data: i64, len: i64) -> i64 {
    call(1, [cap, data, len, 0])
}

/// Policy0 removes known owned entries, policy1 leaves entries and closes only.
/// 0=removed,1=released without removal,-1=invalid,-3=uncertainty,-4=unsupported.
/// An invalid policy consumes nothing. Accepted-policy attempts invalidate cap.
pub extern "C" fn ultra_temp_artifact_dispose(cap: i64, policy: i64) -> i64 {
    call(2, [cap, policy, 0, 0])
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[allow(unsafe_code)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn new() -> (i64, PathBuf) {
        let mut out = [0xa5u8; 4096];
        let parent = b"/private/tmp";
        let cap = ultra_temp_artifact_new(
            parent.as_ptr() as i64,
            parent.len() as i64,
            out.as_mut_ptr() as i64,
            out.len() as i64,
        );
        assert!(cap > 0, "creation returned {cap}");
        let n = out.iter().position(|&b| b == 0).unwrap();
        assert!(n < 4096);
        (cap, PathBuf::from(std::str::from_utf8(&out[..n]).unwrap()))
    }

    #[test]
    fn temp_artifact_state_generation_and_close_before_sealed() {
        let (cap, path) = new();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & !0o600 & 0o777,
            0
        );
        assert_eq!(ultra_temp_artifact_dispose(cap, 2), -1);
        assert_eq!(ultra_temp_artifact_seal(cap, b"abc".as_ptr() as i64, 3), 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let fds = darwin::descriptors(cap);
        assert!(fds[0] >= 0 && fds[1] >= 0);
        assert_eq!(fds[2], -1, "Sealed must not retain any closeable writer FD");
        assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), -1);
        assert_eq!(ultra_temp_artifact_dispose(cap, 0), 0);
        assert!(!path.exists() && !path.parent().unwrap().exists());
        assert_eq!(ultra_temp_artifact_dispose(cap, 0), -1);
        let (next, path) = new();
        assert_ne!(cap, next);
        assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), -1);
        assert_eq!(ultra_temp_artifact_dispose(next, 0), 0);
        assert!(!path.exists());
    }

    #[test]
    fn temp_artifact_leave_entries_and_observed_replacement() {
        let (cap, path) = new();
        assert_eq!(
            ultra_temp_artifact_seal(cap, b"owned".as_ptr() as i64, 5),
            0
        );
        let parked = path.with_file_name("parked-owned");
        std::fs::rename(&path, &parked).unwrap();
        std::fs::write(&path, b"foreign sentinel").unwrap();
        assert_eq!(ultra_temp_artifact_dispose(cap, 0), -3);
        assert_eq!(std::fs::read(&path).unwrap(), b"foreign sentinel");
        assert_eq!(std::fs::read(&parked).unwrap(), b"owned");
        // Self-authored private fixture cleanup, not runtime arbitrary-path authority.
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&parked).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        let (cap, path) = new();
        assert_eq!(ultra_temp_artifact_dispose(cap, 1), 1);
        assert!(path.exists());
        assert_eq!(ultra_temp_artifact_dispose(cap, 0), -1);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn temp_artifact_generation_never_wraps_and_wrong_kind_has_no_authority() {
        let (old, _) = new();
        assert_eq!(ultra_temp_artifact_dispose(old, 0), 0);
        darwin::set_final_generation_for_free_slot(old);
        let (last, _) = new();
        assert_eq!((last as u64 >> 8) & u32::MAX as u64, u32::MAX as u64);
        assert_eq!(ultra_temp_artifact_dispose(last ^ (1i64 << 48), 0), -1);
        assert_eq!(ultra_temp_artifact_dispose(last, 0), 0);
        let (next, _) = new();
        assert_ne!(
            next & 255,
            last & 255,
            "exhausted generation slot must retire"
        );
        assert_eq!(ultra_temp_artifact_dispose(last, 0), -1);
        assert_eq!(ultra_temp_artifact_dispose(next, 0), 0);
    }

    #[test]
    fn temp_artifact_cloexec_and_inherited_cap_rejection() {
        let (cap, path) = new();
        assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), 0);
        let fds = darwin::descriptors(cap);
        for fd in &fds[..2] {
            assert_eq!(
                unsafe { libc::fcntl(*fd as i32, libc::F_GETFD) } & libc::FD_CLOEXEC,
                libc::FD_CLOEXEC
            );
        }
        assert_eq!(fds[2], -1);
        // Isolated child owns no runtime cleanup authority; no allocations/locks
        // or reporting in its post-fork path, and wait targets this exact child.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            let result = ultra_temp_artifact_dispose(cap, 1);
            unsafe { libc::_exit(if result == -1 { 0 } else { 1 }) }
        }
        let mut status = 0;
        let waited = unsafe { libc::waitpid(pid, &mut status, 0) };
        let cleanup = ultra_temp_artifact_dispose(cap, 0);
        assert_eq!(cleanup, 0);
        assert_eq!(waited, pid);
        assert!(libc::WIFEXITED(status));
        assert_eq!(libc::WEXITSTATUS(status), 0);
        assert!(!path.exists());
    }

    #[test]
    fn temp_artifact_close_uncertainty_cannot_be_upgraded_by_disposal() {
        for policy in [0, 1] {
            let (cap, path) = new();
            assert_eq!(ultra_temp_artifact_seal(cap, 0, 0), 0);
            darwin::simulate_uncertain_writer_close(cap);
            let fds = darwin::descriptors(cap);
            assert_eq!(ultra_temp_artifact_dispose(cap, policy), -3);
            assert_eq!(ultra_temp_artifact_dispose(cap, policy), -1);
            for fd in &fds[..2] {
                assert_eq!(unsafe { libc::fcntl(*fd as i32, libc::F_GETFD) }, -1);
            }
            if policy == 0 {
                assert!(!path.exists());
            } else {
                assert!(path.exists());
                std::fs::remove_file(&path).unwrap();
                std::fs::remove_dir(path.parent().unwrap()).unwrap();
            }
        }
    }

    #[test]
    fn temp_artifact_core_table_identity() {
        let source = include_str!("../../../lib/compiler/native_temp_artifact.ultra");
        let table = source
            .split_once("const _TEMP_ARTIFACT_WORDS = [")
            .unwrap()
            .1
            .split_once(']')
            .unwrap()
            .0;
        let bytes: Vec<u8> = table
            .split(',')
            .filter_map(|word| {
                let word = word.trim();
                (!word.is_empty()).then(|| word.parse::<u32>().unwrap().to_le_bytes())
            })
            .flatten()
            .collect();
        assert_eq!(code(), bytes);
    }
}
