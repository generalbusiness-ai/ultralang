//! Checked descriptor-bound payload completion shared by fresh artifact writers.
#![cfg(all(
    any(target_os = "macos", target_os = "linux"),
    target_pointer_width = "64"
))]

pub(crate) struct FdPayload {
    pub fd: i32,
    pub address: i64,
    pub len: usize,
    pub mode: libc::mode_t,
}

/// Does not acquire, reopen, close, or unlink anything. The caller owns the FD.
pub(crate) fn write_and_chmod<Ops>(
    ops: &mut Ops,
    payload: FdPayload,
    mut write: impl FnMut(&mut Ops, i32, i64, usize) -> Result<usize, i32>,
    mut chmod: impl FnMut(&mut Ops, i32, libc::mode_t) -> Result<(), i32>,
) -> bool {
    let mut offset = 0;
    while offset < payload.len {
        let count = (payload.len - offset).min(1024 * 1024);
        match write(ops, payload.fd, payload.address + offset as i64, count) {
            Ok(n) if n > 0 && n <= count => offset += n,
            Err(libc::EINTR) => continue,
            _ => return false,
        }
    }
    chmod(ops, payload.fd, payload.mode).is_ok()
}

#[allow(unsafe_code)]
pub(crate) fn write(fd: i32, address: i64, len: usize) -> Result<usize, i32> {
    let n = unsafe { libc::write(fd, address as *const libc::c_void, len) };
    if n < 0 { Err(errno()) } else { Ok(n as usize) }
}

#[allow(unsafe_code)]
pub(crate) fn chmod(fd: i32, mode: libc::mode_t) -> Result<(), i32> {
    if unsafe { libc::fchmod(fd, mode) } < 0 {
        Err(errno())
    } else {
        Ok(())
    }
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}
