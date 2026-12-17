//! Canonical flat SSA intermediate representation for ultralang.

/// Format version embedded into content hashes.
pub const IR_VERSION: u16 = 0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ir_version_is_zero_pre_1_0() {
        assert_eq!(IR_VERSION, 0);
    }
}
