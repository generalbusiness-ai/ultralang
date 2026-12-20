use crate::{FnDef, IR_VERSION, Module, ProtocolDef, StateSchema, TxDef};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Immutable BLAKE3 content hash identifying pure functions, transitions, and modules.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    pub fn hash_bytes(tag: &str, bytes: &[u8]) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&IR_VERSION.to_le_bytes());
        hasher.update(tag.as_bytes());
        hasher.update(&[0]);
        hasher.update(bytes);
        Self(*hasher.finalize().as_bytes())
    }

    pub fn short_hex(&self) -> String {
        let mut out = String::with_capacity(8);
        for b in &self.0[..4] {
            use fmt::Write;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }

    pub fn full_hex(&self) -> String {
        let mut out = String::with_capacity(64);
        for b in &self.0 {
            use fmt::Write;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "hash:{}", self.short_hex())
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "hash:{}", self.short_hex())
    }
}

impl FnDef {
    /// Content hash over structural signature and instructions (independent of label/name).
    pub fn content_hash(&self) -> ContentHash {
        let canonical = format!("{:?}|{:?}|{:?}", self.params, self.ret, self.ops);
        ContentHash::hash_bytes("fn", canonical.as_bytes())
    }
}

impl StateSchema {
    pub fn content_hash(&self) -> ContentHash {
        let canonical = format!(
            "{:?}|{:?}|{:?}|{:?}",
            self.regs, self.tables, self.rels, self.queues
        );
        ContentHash::hash_bytes("state", canonical.as_bytes())
    }
}

impl TxDef {
    pub fn content_hash(&self) -> ContentHash {
        let canonical = format!("{:?}|{:?}", self.params, self.ops);
        ContentHash::hash_bytes("tx", canonical.as_bytes())
    }
}

impl ProtocolDef {
    pub fn content_hash(&self) -> ContentHash {
        ContentHash::hash_bytes("protocol", &self.schema_hash.to_le_bytes())
    }
}

impl Module {
    pub fn content_hash(&self) -> ContentHash {
        let mut canonical = String::new();
        if let Some(state) = &self.state {
            canonical.push_str(&state.content_hash().full_hex());
        }
        for c in &self.consts {
            canonical.push('|');
            canonical.push_str("const:");
            canonical.push_str(&c.name);
            canonical.push('=');
            canonical.push_str(&format!("{:?}", c.values));
        }
        for p in &self.protocols {
            canonical.push('|');
            canonical.push_str("proto:");
            canonical.push_str(&p.name);
            canonical.push('=');
            canonical.push_str(&format!("{:016x}", p.schema_hash));
        }
        for f in &self.fns {
            canonical.push('|');
            canonical.push_str(&f.name);
            canonical.push(':');
            canonical.push_str(&f.content_hash().full_hex());
        }
        for tx in &self.txs {
            canonical.push('|');
            canonical.push_str(&tx.name);
            canonical.push(':');
            canonical.push_str(&tx.content_hash().full_hex());
        }
        for inv in &self.invs {
            canonical.push('|');
            canonical.push_str(&format!("{:?}", inv.kind));
        }
        for ext in &self.externs {
            canonical.push('|');
            canonical.push_str(&format!("{ext:?}"));
        }
        for io in &self.ios {
            canonical.push('|');
            canonical.push_str(&format!("{io:?}"));
        }
        for t in &self.tests {
            canonical.push('|');
            canonical.push_str("test:");
            canonical.push_str(&format!("{t:?}"));
        }
        ContentHash::hash_bytes("module", canonical.as_bytes())
    }
}
