//! Direct C FFI loader (`dlopen`/`dlsym`) for `extern`/`ext` declarations in `io` blocks.

#[cfg(unix)]
use std::collections::HashMap;
#[cfg(unix)]
use std::ffi::CString;
use std::ffi::c_void;
use ultra_ir::{ExtFnDef, FfiTy};

pub struct FfiRegistry {
    #[cfg(unix)]
    libs: HashMap<String, *mut c_void>,
    #[cfg(unix)]
    syms: HashMap<(String, String), *mut c_void>,
}

impl Default for FfiRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FfiRegistry {
    pub fn new() -> Self {
        Self {
            #[cfg(unix)]
            libs: HashMap::new(),
            #[cfg(unix)]
            syms: HashMap::new(),
        }
    }

    #[cfg(unix)]
    pub fn resolve(&mut self, ext: &ExtFnDef) -> Result<*mut c_void, String> {
        let key = (ext.lib.clone(), ext.symbol.clone());
        if let Some(&ptr) = self.syms.get(&key) {
            return Ok(ptr);
        }

        let is_libc_alias = ext.lib.is_empty()
            || ext.lib == "libc"
            || ext.lib.contains("libSystem")
            || ext.lib.contains("libc.so");
        let handle = if let Some(&h) = self.libs.get(&ext.lib) {
            h
        } else {
            #[allow(unsafe_code)]
            let h = if cfg!(not(target_os = "macos")) && is_libc_alias {
                unsafe { libc::dlopen(std::ptr::null(), libc::RTLD_NOW | libc::RTLD_LOCAL) }
            } else {
                let c_path =
                    CString::new(ext.lib.as_str()).map_err(|e| format!("invalid lib path: {e}"))?;
                unsafe { libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }
            };
            if h.is_null() {
                return Err(format!("dlopen(`{}`) failed: {}", ext.lib, last_dlerror()));
            }
            self.libs.insert(ext.lib.clone(), h);
            h
        };

        let c_sym =
            CString::new(ext.symbol.as_str()).map_err(|e| format!("invalid symbol name: {e}"))?;
        #[allow(unsafe_code)]
        let mut ptr = unsafe { libc::dlsym(handle, c_sym.as_ptr()) };
        if ptr.is_null() && cfg!(not(target_os = "macos")) && is_libc_alias {
            #[allow(unsafe_code)]
            {
                ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c_sym.as_ptr()) };
            }
        }
        if ptr.is_null() {
            return Err(format!(
                "dlsym(`{}` in `{}`) failed: {}",
                ext.symbol,
                ext.lib,
                last_dlerror()
            ));
        }
        self.syms.insert(key, ptr);
        Ok(ptr)
    }

    #[cfg(not(unix))]
    pub fn resolve(&mut self, ext: &ExtFnDef) -> Result<*mut c_void, String> {
        Err(format!(
            "dynamic C FFI (`{}` in `{}`) is only supported on Unix platforms",
            ext.symbol, ext.lib
        ))
    }

    /// Invokes a resolved C ABI symbol with 0..=6 register arguments (ARM64/x86_64 C ABI).
    pub fn call(&mut self, ext: &ExtFnDef, raw_args: &[u64]) -> Result<i64, String> {
        if raw_args.len() != ext.params.len() {
            return Err(format!(
                "extern `{}` expects {} args, got {}",
                ext.alias,
                ext.params.len(),
                raw_args.len()
            ));
        }
        let ptr = self.resolve(ext)?;
        #[allow(unsafe_code)]
        unsafe {
            Self::call_resolved(ptr, ext.ret, raw_args)
        }
    }

    /// Invokes an already-resolved C ABI function pointer with 0..=6 register arguments.
    ///
    /// # Safety
    /// `ptr` must be a valid C ABI function pointer matching `ret_ty` and `raw_args.len()`.
    #[inline]
    #[allow(unsafe_code)]
    pub(crate) unsafe fn call_resolved(
        ptr: *mut c_void,
        ret_ty: FfiTy,
        raw_args: &[u64],
    ) -> Result<i64, String> {
        let is_void = ret_ty == FfiTy::Void;

        // SAFETY: Symbol resolved from declared C shared library; non-variadic C ABI passes
        // up to 6 integer/pointer arguments in GP registers on ARM64 and x86_64 SysV.
        #[allow(unsafe_code)]
        let ret: u64 = unsafe {
            if is_void {
                match raw_args {
                    [] => {
                        let f: extern "C" fn() = std::mem::transmute(ptr);
                        f();
                    }
                    [a0] => {
                        let f: extern "C" fn(u64) = std::mem::transmute(ptr);
                        f(*a0);
                    }
                    [a0, a1] => {
                        let f: extern "C" fn(u64, u64) = std::mem::transmute(ptr);
                        f(*a0, *a1);
                    }
                    [a0, a1, a2] => {
                        let f: extern "C" fn(u64, u64, u64) = std::mem::transmute(ptr);
                        f(*a0, *a1, *a2);
                    }
                    [a0, a1, a2, a3] => {
                        let f: extern "C" fn(u64, u64, u64, u64) = std::mem::transmute(ptr);
                        f(*a0, *a1, *a2, *a3);
                    }
                    [a0, a1, a2, a3, a4] => {
                        let f: extern "C" fn(u64, u64, u64, u64, u64) = std::mem::transmute(ptr);
                        f(*a0, *a1, *a2, *a3, *a4);
                    }
                    [a0, a1, a2, a3, a4, a5] => {
                        let f: extern "C" fn(u64, u64, u64, u64, u64, u64) =
                            std::mem::transmute(ptr);
                        f(*a0, *a1, *a2, *a3, *a4, *a5);
                    }
                    _ => return Err("FFI calls support at most 6 arguments".into()),
                }
                0
            } else {
                match raw_args {
                    [] => {
                        let f: extern "C" fn() -> u64 = std::mem::transmute(ptr);
                        f()
                    }
                    [a0] => {
                        let f: extern "C" fn(u64) -> u64 = std::mem::transmute(ptr);
                        f(*a0)
                    }
                    [a0, a1] => {
                        let f: extern "C" fn(u64, u64) -> u64 = std::mem::transmute(ptr);
                        f(*a0, *a1)
                    }
                    [a0, a1, a2] => {
                        let f: extern "C" fn(u64, u64, u64) -> u64 = std::mem::transmute(ptr);
                        f(*a0, *a1, *a2)
                    }
                    [a0, a1, a2, a3] => {
                        let f: extern "C" fn(u64, u64, u64, u64) -> u64 = std::mem::transmute(ptr);
                        f(*a0, *a1, *a2, *a3)
                    }
                    [a0, a1, a2, a3, a4] => {
                        let f: extern "C" fn(u64, u64, u64, u64, u64) -> u64 =
                            std::mem::transmute(ptr);
                        f(*a0, *a1, *a2, *a3, *a4)
                    }
                    [a0, a1, a2, a3, a4, a5] => {
                        let f: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
                            std::mem::transmute(ptr);
                        f(*a0, *a1, *a2, *a3, *a4, *a5)
                    }
                    _ => return Err("FFI calls support at most 6 arguments".into()),
                }
            }
        };

        Ok(match ret_ty {
            FfiTy::I32 => (ret as i32) as i64,
            FfiTy::U32 => (ret as u32) as i64,
            FfiTy::U8 => (ret as u8) as i64,
            FfiTy::I64 | FfiTy::Ptr | FfiTy::CStr => ret as i64,
            FfiTy::Void => 0,
        })
    }
}

#[cfg(unix)]
fn last_dlerror() -> String {
    #[allow(unsafe_code)]
    unsafe {
        let err = libc::dlerror();
        if err.is_null() {
            "unknown error".into()
        } else {
            std::ffi::CStr::from_ptr(err).to_string_lossy().into_owned()
        }
    }
}
