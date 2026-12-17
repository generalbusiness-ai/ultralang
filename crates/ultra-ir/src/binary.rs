use crate::{ContentHash, IR_VERSION, Module, ParseError, parse_module};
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

/// Auto-detects binary (`ULTR` magic) vs UTF-8 text `.ultra` input.
pub fn load_module_bytes(bytes: &[u8]) -> Result<(Module, bool), BinaryError> {
    if bytes.len() >= 4 && &bytes[..4] == ULTRA_MAGIC {
        Ok((unpack_module(bytes)?, true))
    } else {
        let src = std::str::from_utf8(bytes).map_err(|e| BinaryError::Utf8(e.to_string()))?;
        Ok((parse_module(src)?, false))
    }
}

pub fn binary_hash_tag(module: &Module) -> ContentHash {
    module.content_hash()
}

#[cfg(test)]
mod tests {
    use super::*;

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
