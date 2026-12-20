use crate::{FnDef, Op, ProtocolDef, TxDef, TxOp};
use thiserror::Error;

/// Surgical 1-line graph edit targeting an instruction index inside a `fn` or `tx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchKind<T> {
    Insert { index: usize, op: T },
    Replace { index: usize, op: T },
    Delete { index: usize },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PatchError {
    #[error("instruction index {index} out of bounds for length {len}")]
    OutOfBounds { index: usize, len: usize },
}

impl FnDef {
    pub fn apply_patch(&mut self, patch: PatchKind<Op>) -> Result<(), PatchError> {
        apply_vec_patch(&mut self.ops, patch)
    }
}

impl TxDef {
    pub fn apply_patch(&mut self, patch: PatchKind<TxOp>) -> Result<(), PatchError> {
        apply_vec_patch(&mut self.ops, patch)
    }
}

fn apply_vec_patch<T>(ops: &mut Vec<T>, patch: PatchKind<T>) -> Result<(), PatchError> {
    match patch {
        PatchKind::Insert { index, op } => {
            if index > ops.len() {
                return Err(PatchError::OutOfBounds {
                    index,
                    len: ops.len(),
                });
            }
            ops.insert(index, op);
        }
        PatchKind::Replace { index, op } => {
            if index >= ops.len() {
                return Err(PatchError::OutOfBounds {
                    index,
                    len: ops.len(),
                });
            }
            ops[index] = op;
        }
        PatchKind::Delete { index } => {
            if index >= ops.len() {
                return Err(PatchError::OutOfBounds {
                    index,
                    len: ops.len(),
                });
            }
            ops.remove(index);
        }
    }
    Ok(())
}

/// Checks wire-level live hot-swap compatibility for a single `protocol` definition.
///
/// Allowed:
/// - Identical protocol definition.
/// - Additive new variants appended strictly at the end (preserving existing tags `0..old.len()-1`).
///
/// Rejected:
/// - Removing any existing variant.
/// - Renaming or reordering any existing variant.
/// - Changing the field arity or field type of any existing variant.
/// - Changing an existing variant's reply signature (`-> ret_type` added, removed, or changed).
pub fn check_protocol_compatible(old: &ProtocolDef, new: &ProtocolDef) -> Result<(), String> {
    if old.name != new.name {
        return Err(format!(
            "protocol name mismatch: `{}` vs `{}`",
            old.name, new.name
        ));
    }
    if new.variants.len() < old.variants.len() {
        let removed: Vec<&str> = old.variants[new.variants.len()..]
            .iter()
            .map(|v| v.name.as_str())
            .collect();
        return Err(format!(
            "incompatible protocol `{}` hot-swap: cannot remove variant(s): {}",
            old.name,
            removed.join(", ")
        ));
    }
    for (idx, (ov, nv)) in old.variants.iter().zip(new.variants.iter()).enumerate() {
        if ov.name != nv.name {
            return Err(format!(
                "incompatible protocol `{}` hot-swap: variant #{idx} changed name from `{}` to `{}` (reordering/renaming breaks live actor tags)",
                old.name, ov.name, nv.name
            ));
        }
        if ov.tag != nv.tag {
            return Err(format!(
                "incompatible protocol `{}` hot-swap: variant `{}` changed tag from {} to {}",
                old.name, ov.name, ov.tag, nv.tag
            ));
        }
        if ov.fields.len() != nv.fields.len() {
            return Err(format!(
                "incompatible protocol `{}.{}` hot-swap: field arity changed from {} to {}",
                old.name,
                ov.name,
                ov.fields.len(),
                nv.fields.len()
            ));
        }
        for (of, nf) in ov.fields.iter().zip(nv.fields.iter()) {
            if of.ty != nf.ty {
                return Err(format!(
                    "incompatible protocol `{}.{}` hot-swap: field `{}` changed type from `{}` to `{}`",
                    old.name, ov.name, of.name, of.ty, nf.ty
                ));
            }
        }
        if ov.ret_ty != nv.ret_ty {
            return Err(format!(
                "incompatible protocol `{}.{}` hot-swap: reply signature changed from `{}` to `{}`",
                old.name,
                ov.name,
                ov.ret_ty
                    .as_ref()
                    .map_or_else(|| "none (send)".to_string(), |t| format!("-> {t}")),
                nv.ret_ty
                    .as_ref()
                    .map_or_else(|| "none (send)".to_string(), |t| format!("-> {t}"))
            ));
        }
    }
    Ok(())
}

/// Checks full-module live hot-swap compatibility across all declared `protocol` schemas:
/// - Every protocol present in `old` MUST still exist in `new` and satisfy [`check_protocol_compatible`].
/// - Brand-new protocols in `new` are allowed additively.
pub fn check_protocols_compatible(old: &[ProtocolDef], new: &[ProtocolDef]) -> Result<(), String> {
    for old_p in old {
        let Some(new_p) = new.iter().find(|p| p.name == old_p.name) else {
            return Err(format!(
                "incompatible protocol hot-swap: cannot remove active protocol `{}`",
                old_p.name
            ));
        };
        check_protocol_compatible(old_p, new_p)?;
    }
    Ok(())
}

