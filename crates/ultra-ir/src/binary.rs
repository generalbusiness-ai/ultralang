use crate::{ContentHash, IR_VERSION, Module, ParseError, parse_module_with_std};
use std::collections::HashSet;
use thiserror::Error;

pub const ULTRA_MAGIC: &[u8; 4] = b"ULTR";

#[derive(Debug, Error)]
pub enum BinaryError {
    #[error("invalid binary magic (expected ULTR)")]
    BadMagic,
    #[error("unsupported binary IR version {found} (expected {expected})")]
    UnsupportedVersion { found: u16, expected: u16 },
    #[error("truncated binary `.ultra` artifact")]
    Truncated,
    #[error("corrupted binary `.ultra` payload (BLAKE3 hash mismatch)")]
    HashMismatch,
    #[error("serialization error: {0}")]
    Serde(String),
    #[error("utf-8 decode error: {0}")]
    Utf8(String),
    #[error("parse error: {0}")]
    Parse(#[from] ParseError),
    #[error("io error: {0}")]
    Io(String),
    #[error("project merge error: {0}")]
    Merge(String),
}

/// Serializes a `Module` into the canonical binary `.ultra` format:
/// `[4B "ULTR"][2B version LE][32B BLAKE3 payload hash][4B len LE][payload]`.
pub fn pack_module(module: &Module) -> Result<Vec<u8>, BinaryError> {
    let payload = serde_json::to_vec(module).map_err(|e| BinaryError::Serde(e.to_string()))?;
    let hash = blake3::hash(&payload);
    let mut out = Vec::with_capacity(4 + 2 + 32 + 4 + payload.len());
    out.extend_from_slice(ULTRA_MAGIC);
    out.extend_from_slice(&IR_VERSION.to_le_bytes());
    out.extend_from_slice(hash.as_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes and integrity-checks a binary `.ultra` buffer.
pub fn unpack_module(bytes: &[u8]) -> Result<Module, BinaryError> {
    if bytes.len() < 42 {
        return Err(BinaryError::Truncated);
    }
    if &bytes[..4] != ULTRA_MAGIC {
        return Err(BinaryError::BadMagic);
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != IR_VERSION {
        return Err(BinaryError::UnsupportedVersion {
            found: version,
            expected: IR_VERSION,
        });
    }
    let expected_hash = &bytes[6..38];
    let len = u32::from_le_bytes([bytes[38], bytes[39], bytes[40], bytes[41]]) as usize;
    if bytes.len() < 42 + len {
        return Err(BinaryError::Truncated);
    }
    let payload = &bytes[42..42 + len];
    let actual_hash = blake3::hash(payload);
    if actual_hash.as_bytes() != expected_hash {
        return Err(BinaryError::HashMismatch);
    }
    serde_json::from_slice(payload).map_err(|e| BinaryError::Serde(e.to_string()))
}

/// Auto-detects binary (`ULTR` magic) vs UTF-8 text `.ultra` input (raw, before cross-file merge),
/// sharing the set of already-loaded `use std/<mod>` imports across files in a directory.
pub fn load_module_bytes_raw_with_std(
    bytes: &[u8],
    loaded_std: &mut HashSet<String>,
) -> Result<(Module, bool), BinaryError> {
    if bytes.len() >= 4 && &bytes[..4] == ULTRA_MAGIC {
        Ok((unpack_module(bytes)?, true))
    } else {
        let src = std::str::from_utf8(bytes).map_err(|e| BinaryError::Utf8(e.to_string()))?;
        Ok((parse_module_with_std(src, loaded_std)?, false))
    }
}

/// Auto-detects binary (`ULTR` magic) vs UTF-8 text `.ultra` input (raw, before cross-file merge).
pub fn load_module_bytes_raw(bytes: &[u8]) -> Result<(Module, bool), BinaryError> {
    let mut loaded_std = HashSet::new();
    load_module_bytes_raw_with_std(bytes, &mut loaded_std)
}

/// Auto-detects binary (`ULTR` magic) vs UTF-8 text `.ultra` input and finalizes cross-refs.
pub fn load_module_bytes(bytes: &[u8]) -> Result<(Module, bool), BinaryError> {
    let (mut m, is_bin) = load_module_bytes_raw(bytes)?;
    m.finalize().map_err(BinaryError::Merge)?;
    Ok((m, is_bin))
}

/// Loads either a single `.ultra` file (binary or UTF-8) or a project directory containing
/// `main.ultra` (merging all `*.ultra` files in the directory in deterministic sorted order).
pub fn load_module_path(path: &std::path::Path) -> Result<(Module, bool), BinaryError> {
    if path.is_dir() {
        let main_file = path.join("main.ultra");
        if !main_file.is_file() {
            return Err(BinaryError::Io(format!(
                "directory `{}` must contain `main.ultra`",
                path.display()
            )));
        }
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(path)
            .map_err(|e| BinaryError::Io(format!("read_dir `{}`: {e}", path.display())))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("ultra"))
            .collect();
        files.sort();
        let mut merged = Module::default();
        let mut loaded_std = HashSet::new();
        let mut all_bin = true;
        for f in files {
            let bytes = std::fs::read(&f)
                .map_err(|e| BinaryError::Io(format!("read `{}`: {e}", f.display())))?;
            let (part, is_bin) =
                load_module_bytes_raw_with_std(&bytes, &mut loaded_std).map_err(|e| {
                    BinaryError::Merge(format!(
                        "in `{}`: {e}",
                        f.file_name().unwrap_or_default().to_string_lossy()
                    ))
                })?;
            all_bin &= is_bin;
            let fname = f.file_name().unwrap_or_default().to_string_lossy();
            merged
                .merge(part)
                .map_err(|e| BinaryError::Merge(format!("in `{fname}`: {e}")))?;
        }
        merged.finalize().map_err(BinaryError::Merge)?;
        Ok((merged, all_bin))
    } else {
        let bytes = std::fs::read(path)
            .map_err(|e| BinaryError::Io(format!("read `{}`: {e}", path.display())))?;
        load_module_bytes(&bytes)
    }
}

pub fn binary_hash_tag(module: &Module) -> ContentHash {
    module.content_hash()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_module;

    #[test]
    fn pack_unpack_roundtrip_and_auto_detect() {
        let src = "fn inc (x:i64) -> i64\nadd x 1\n";
        let m = parse_module(src).unwrap();
        let bin = pack_module(&m).unwrap();
        assert_eq!(&bin[..4], b"ULTR");
        let (decoded, is_bin) = load_module_bytes(&bin).unwrap();
        assert!(is_bin);
        assert_eq!(m, decoded);
        let (decoded_txt, is_bin_txt) = load_module_bytes(src.as_bytes()).unwrap();
        assert!(!is_bin_txt);
        assert_eq!(m, decoded_txt);
    }
}
