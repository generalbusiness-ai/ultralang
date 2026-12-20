//! Direct argv-vector launch. See RFD0015; the assembly core is shared verbatim
//! with Cranelift AOT and the generated self-hosted ARM64 emitter.

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod darwin {
    use super::super::{VECS_ARENA, VECS_HANDLE_TAG, decode_handle};

    core::arch::global_asm!(
        include_str!("../../../lib/compiler/native_execv_macos_arm64.S"),
        options(raw)
    );

    #[repr(C)]
    struct NativeVectorHeader {
        data: *const u8,
        len: usize,
        cap: usize,
    }

    unsafe extern "C" {
        fn ultra_execv_core(
            path: i64,
            len: i64,
            args: *const NativeVectorHeader,
            env: *const *const u8,
        ) -> i64;
        static ultra_execv_core_end: u8;
        fn _NSGetEnviron() -> *const *const *const u8;
    }

    pub(crate) fn code() -> &'static [u8] {
        let start = ultra_execv_core as *const u8;
        // Both labels delimit one relocation-free assembly function.
        unsafe {
            let len = (&raw const ultra_execv_core_end) as usize - start as usize;
            std::slice::from_raw_parts(start, len)
        }
    }

    pub(super) fn launch(path: i64, len: i64, args: i64) -> i64 {
        let Some(index) = decode_handle(args, VECS_HANDLE_TAG) else {
            return -(libc::EINVAL as i64);
        };
        let snapshot = VECS_ARENA.with(|arena| {
            let arena = arena.borrow();
            let values = arena
                .get(index)
                .and_then(Option::as_ref)
                .ok_or(-(libc::EINVAL as i64))?;
            if values.len() > 8192 {
                return Err(-(libc::E2BIG as i64));
            }
            Ok(values.clone())
        });
        let snapshot = match snapshot {
            Ok(snapshot) => snapshot,
            Err(errno) => return errno,
        };
        let vector = NativeVectorHeader {
            data: snapshot.as_ptr().cast(),
            len: snapshot.len(),
            cap: snapshot.len(),
        };
        // The public raw path span must be readable. Live runtime handles are
        // checked above; core snapshots all strings before any spawn. As with
        // std::process, concurrent unsafe environment mutation is unsupported.
        unsafe { ultra_execv_core(path, len, &vector, *_NSGetEnviron()) }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) use darwin::code;

/// `args` contains flat pointer/length pairs, excluding argv[0]; path is prepended.
/// No PATH lookup, shell, tokenization, capture or parent descriptor changes.
/// Nonnegative: exit 0..255 or 128+signal. Negative: errno. Unsupported hosts
/// return the reserved unsupported result -95 before inspecting pointers or effects.
#[allow(unsafe_code)]
pub extern "C" fn ultra_proc_execv(path: i64, len: i64, args: i64) -> i64 {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        darwin::launch(path, len, args)
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = (path, len, args);
        -95
    }
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod tests {
    use super::super::{ultra_vec_new, ultra_vec_push};
    use super::ultra_proc_execv;

    fn launch(path: &[u8], arguments: &[&[u8]]) -> i64 {
        let args = ultra_vec_new(arguments.len() as i64);
        for arg in arguments {
            ultra_vec_push(args, arg.as_ptr() as i64);
            ultra_vec_push(args, arg.len() as i64);
        }
        ultra_proc_execv(path.as_ptr() as i64, path.len() as i64, args)
    }

    core::arch::global_asm!(
        include_str!("../tests/fixtures/proc_execv_abi_macos_arm64.S"),
        options(raw)
    );
    unsafe extern "C" {
        fn ultra_execv_abi_probe(path: i64, len: i64) -> i64;
    }

    #[test]
    fn execv_preserves_callee_saved_registers_and_stack_alignment() {
        let path = b"/usr/bin/true";
        assert_eq!(
            unsafe { ultra_execv_abi_probe(path.as_ptr() as i64, path.len() as i64) },
            0
        );
    }

    #[test]
    fn execv_core_matches_selfhost_instruction_table() {
        let source = include_str!("../../../lib/compiler/native_execv.ultra");
        let assembly = include_bytes!("../../../lib/compiler/native_execv_macos_arm64.S");
        let hash = assembly.iter().fold(0xcbf29ce484222325u64, |hash, &byte| {
            (hash ^ byte as u64).wrapping_mul(0x100000001b3)
        });
        assert!(source.contains(&format!(
            "Source FNV1a64 (drift check, not authentication): {hash:016x}"
        )));
        let table = source
            .split_once("const _EXECV_WORDS = [")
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
        assert_eq!(super::code(), bytes);
    }

    #[test]
    fn execv_distinguishes_exec_failure_from_child_status() {
        assert_eq!(launch(b"/usr/bin/true", &[]), 0);
        assert_eq!(launch(b"/usr/bin/false", &[]), 1);
        assert_eq!(
            launch(b"/ultra-nonexistent-execv-fixture", &[]),
            -(libc::ENOENT as i64)
        );
        assert_eq!(launch(b"/dev/null", &[]), -(libc::EACCES as i64));
        assert_eq!(
            launch(b"/usr/bin/true\0ignored", &[]),
            -(libc::EINVAL as i64)
        );
        assert_eq!(launch(b"/usr/bin/true", &[b"a\0b"]), -(libc::EINVAL as i64));
        assert_eq!(ultra_proc_execv(0, 0, 1), -(libc::EINVAL as i64));
    }
}
