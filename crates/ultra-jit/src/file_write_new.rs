//! Fresh-only file publication. Never unlink or reopen a pathname after acquiring its FD.

pub const COMPLETE: i64 = 0;
pub const OPEN_ERROR: i64 = -1;
pub const EXISTS: i64 = -2;
pub const INCOMPLETE: i64 = -3;
pub const UNSUPPORTED: i64 = -4;
pub const MAX_PATH_BYTES: i64 = 4095;

#[cfg(all(
    any(target_os = "macos", target_os = "linux"),
    target_pointer_width = "64"
))]
mod unix {
    use std::ffi::CString;

    use super::{COMPLETE, EXISTS, INCOMPLETE, MAX_PATH_BYTES, OPEN_ERROR};

    /// Raw payload addresses are passed to write(2), never dereferenced in Rust.
    struct Request {
        path: CString,
        data: i64,
        len: usize,
        mode: libc::mode_t,
    }

    trait FileOps {
        fn create(&mut self, path: &std::ffi::CStr) -> Result<i32, i32>;
        fn write(&mut self, fd: i32, data: i64, len: usize) -> Result<usize, i32>;
        fn chmod(&mut self, fd: i32, mode: libc::mode_t) -> Result<(), i32>;
        fn close(&mut self, fd: i32) -> Result<(), i32>;
    }

    struct Syscalls;

    fn errno() -> i32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }

    #[allow(unsafe_code)]
    impl FileOps for Syscalls {
        fn create(&mut self, path: &std::ffi::CStr) -> Result<i32, i32> {
            let flags =
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW;
            // The Rust compiler supplies the real platform variadic open ABI.
            let fd = unsafe { libc::open(path.as_ptr(), flags, 0o600 as libc::c_uint) };
            if fd < 0 { Err(errno()) } else { Ok(fd) }
        }

        fn write(&mut self, fd: i32, data: i64, len: usize) -> Result<usize, i32> {
            let written = unsafe { libc::write(fd, data as *const libc::c_void, len) };
            if written < 0 {
                Err(errno())
            } else {
                Ok(written as usize)
            }
        }

        fn chmod(&mut self, fd: i32, mode: libc::mode_t) -> Result<(), i32> {
            if unsafe { libc::fchmod(fd, mode) } < 0 {
                Err(errno())
            } else {
                Ok(())
            }
        }

        fn close(&mut self, fd: i32) -> Result<(), i32> {
            if unsafe { libc::close(fd) } < 0 {
                Err(errno())
            } else {
                Ok(())
            }
        }
    }

    fn finish(ops: &mut impl FileOps, fd: i32, request: &Request) -> bool {
        let mut offset = 0;
        while offset < request.len {
            let count = (request.len - offset).min(1024 * 1024);
            match ops.write(fd, request.data + offset as i64, count) {
                Ok(n) if n > 0 && n <= count => offset += n,
                Err(libc::EINTR) => continue,
                _ => return false,
            }
        }
        ops.chmod(fd, request.mode).is_ok()
    }

    fn publish(ops: &mut impl FileOps, request: &Request) -> i64 {
        let fd = loop {
            match ops.create(&request.path) {
                Ok(fd) => break fd,
                Err(libc::EINTR) => continue,
                Err(libc::EEXIST) => return EXISTS,
                Err(_) => return OPEN_ERROR,
            }
        };
        let complete = finish(ops, fd, request);
        // close may already release the FD on EINTR. Retrying risks closing a reused FD.
        let closed = ops.close(fd).is_ok();
        if complete && closed {
            COMPLETE
        } else {
            INCOMPLETE
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn write_new(pp: i64, pl: i64, dp: i64, dl: i64, mode: i64) -> i64 {
        // Reject all lengths/modes before reading memory or making filesystem calls.
        if pp <= 0
            || !(1..=MAX_PATH_BYTES).contains(&pl)
            || dl < 0
            || dp < 0
            || mode & !0o777 != 0
            || (dl > 0 && dp == 0)
            || pp.checked_add(pl).is_none()
            || dp.checked_add(dl).is_none()
        {
            return OPEN_ERROR;
        }
        let path = unsafe { std::slice::from_raw_parts(pp as *const u8, pl as usize) };
        let Ok(path) = CString::new(path) else {
            return OPEN_ERROR;
        };
        let request = Request {
            path,
            data: dp,
            len: dl as usize,
            mode: mode as libc::mode_t,
        };
        publish(&mut Syscalls, &request)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::collections::VecDeque;

        struct Faults {
            writes: VecDeque<Result<usize, i32>>,
            chmod_error: bool,
            close_error: bool,
            calls: Vec<&'static str>,
        }

        impl FileOps for Faults {
            fn create(&mut self, _: &std::ffi::CStr) -> Result<i32, i32> {
                self.calls.push("create");
                Ok(7)
            }
            fn write(&mut self, fd: i32, _: i64, _: usize) -> Result<usize, i32> {
                assert_eq!(fd, 7);
                self.calls.push("write");
                self.writes.pop_front().unwrap()
            }
            fn chmod(&mut self, fd: i32, mode: libc::mode_t) -> Result<(), i32> {
                assert_eq!((fd, mode), (7, 0o755));
                self.calls.push("chmod");
                if self.chmod_error {
                    Err(libc::EPERM)
                } else {
                    Ok(())
                }
            }
            fn close(&mut self, fd: i32) -> Result<(), i32> {
                assert_eq!(fd, 7);
                self.calls.push("close");
                if self.close_error {
                    Err(libc::EINTR)
                } else {
                    Ok(())
                }
            }
        }

        fn request() -> Request {
            Request {
                path: CString::new("unused-test-path").unwrap(),
                data: 1,
                len: 5,
                mode: 0o755,
            }
        }

        #[test]
        fn retries_interrupted_and_partial_writes_before_fd_chmod_and_close() {
            let mut ops = Faults {
                writes: [Err(libc::EINTR), Ok(2), Ok(3)].into(),
                chmod_error: false,
                close_error: false,
                calls: vec![],
            };
            assert_eq!(publish(&mut ops, &request()), COMPLETE);
            assert_eq!(
                ops.calls,
                ["create", "write", "write", "write", "chmod", "close"]
            );
        }

        #[test]
        fn failures_close_once_and_never_chmod_incomplete_payloads() {
            for writes in [[Ok(0), Ok(0)], [Ok(2), Err(libc::ENOSPC)], [Ok(6), Ok(0)]] {
                let mut ops = Faults {
                    writes: writes.into(),
                    chmod_error: false,
                    close_error: true,
                    calls: vec![],
                };
                assert_eq!(publish(&mut ops, &request()), INCOMPLETE);
                assert_eq!(ops.calls.last(), Some(&"close"));
                assert_eq!(ops.calls.iter().filter(|&&c| c == "close").count(), 1);
                assert!(!ops.calls.contains(&"chmod"));
            }
        }

        #[test]
        fn renamed_fd_is_written_and_chmodded_without_touching_replacement_path() {
            use std::os::unix::fs::PermissionsExt;
            struct Swap {
                system: Syscalls,
                path: std::path::PathBuf,
                parked: std::path::PathBuf,
                fail_write: bool,
            }
            impl FileOps for Swap {
                fn create(&mut self, path: &std::ffi::CStr) -> Result<i32, i32> {
                    self.system.create(path)
                }
                fn write(&mut self, fd: i32, data: i64, len: usize) -> Result<usize, i32> {
                    std::fs::rename(&self.path, &self.parked).unwrap();
                    std::fs::write(&self.path, b"replacement sentinel").unwrap();
                    std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))
                        .unwrap();
                    if self.fail_write {
                        Err(libc::EIO)
                    } else {
                        self.system.write(fd, data, len)
                    }
                }
                fn chmod(&mut self, fd: i32, mode: libc::mode_t) -> Result<(), i32> {
                    self.system.chmod(fd, mode)
                }
                fn close(&mut self, fd: i32) -> Result<(), i32> {
                    self.system.close(fd)
                }
            }
            for fail_write in [false, true] {
                let nonce = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                let root = std::env::temp_dir()
                    .join(format!("ultra-fd-ownership-{}-{nonce}", std::process::id()));
                std::fs::create_dir(&root).unwrap();
                let path = root.join("artifact");
                let parked = root.join("original inode");
                let req = Request {
                    path: CString::new(path.as_os_str().as_encoded_bytes()).unwrap(),
                    data: b"hello".as_ptr() as i64,
                    len: 5,
                    mode: 0o755,
                };
                let mut ops = Swap {
                    system: Syscalls,
                    path: path.clone(),
                    parked: parked.clone(),
                    fail_write,
                };
                assert_eq!(
                    publish(&mut ops, &req),
                    if fail_write { INCOMPLETE } else { COMPLETE }
                );
                assert_eq!(std::fs::read(&path).unwrap(), b"replacement sentinel");
                assert_eq!(
                    std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
                let mode = std::fs::metadata(&parked).unwrap().permissions().mode() & 0o777;
                if fail_write {
                    assert!(std::fs::read(&parked).unwrap().is_empty());
                    assert_eq!(mode & !0o600, 0);
                } else {
                    assert_eq!(std::fs::read(&parked).unwrap(), b"hello");
                    assert_eq!(mode, 0o755);
                }
                std::fs::remove_dir_all(root).unwrap();
            }
        }

        #[test]
        fn chmod_or_close_error_is_incomplete_not_success() {
            for (chmod_error, close_error) in [(true, false), (false, true)] {
                let mut ops = Faults {
                    writes: [Ok(5)].into(),
                    chmod_error,
                    close_error,
                    calls: vec![],
                };
                assert_eq!(publish(&mut ops, &request()), INCOMPLETE);
                assert_eq!(ops.calls, ["create", "write", "chmod", "close"]);
            }
        }
    }
}

/// 0 complete; -1 invalid/open error; -2 exists; -3 post-open failure; -4 unsupported.
/// Failures never unlink a pathname. Existing destinations are never opened for writing.
pub extern "C" fn ultra_file_write_new(pp: i64, pl: i64, dp: i64, dl: i64, mode: i64) -> i64 {
    #[cfg(all(
        any(target_os = "macos", target_os = "linux"),
        target_pointer_width = "64"
    ))]
    {
        unix::write_new(pp, pl, dp, dl, mode)
    }
    #[cfg(not(all(
        any(target_os = "macos", target_os = "linux"),
        target_pointer_width = "64"
    )))]
    {
        let _ = (pp, pl, dp, dl, mode);
        UNSUPPORTED
    }
}
