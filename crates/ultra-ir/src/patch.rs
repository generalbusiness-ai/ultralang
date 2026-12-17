use crate::{FnDef, Op, TxDef, TxOp};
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
