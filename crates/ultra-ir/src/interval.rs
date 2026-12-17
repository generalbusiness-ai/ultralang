use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::{Add, Mul, Neg, Sub};

/// Closed integer interval `[lo, hi]` with `lo <= hi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Interval {
    lo: i64,
    hi: i64,
}

impl Interval {
    pub const FULL: Self = Self {
        lo: i64::MIN,
        hi: i64::MAX,
    };
    pub const BOOL: Self = Self { lo: 0, hi: 1 };
    pub const BYTE: Self = Self { lo: 0, hi: 255 };

    /// Constructs a validated closed interval `[lo, hi]`.
    pub fn new(lo: i64, hi: i64) -> Option<Self> {
        if lo <= hi {
            Some(Self { lo, hi })
        } else {
            None
        }
    }

    pub const fn exact(v: i64) -> Self {
        Self { lo: v, hi: v }
    }

    pub const fn lo(self) -> i64 {
        self.lo
    }

    pub const fn hi(self) -> i64 {
        self.hi
    }

    pub const fn contains(self, v: i64) -> bool {
        v >= self.lo && v <= self.hi
    }

    pub const fn contains_zero(self) -> bool {
        self.lo <= 0 && self.hi >= 0
    }

    pub const fn is_subset_of(self, other: Self) -> bool {
        self.lo >= other.lo && self.hi <= other.hi
    }

    pub const fn union(self, other: Self) -> Self {
        Self {
            lo: if self.lo < other.lo {
                self.lo
            } else {
                other.lo
            },
            hi: if self.hi > other.hi {
                self.hi
            } else {
                other.hi
            },
        }
    }

    pub fn checked_add_iv(self, other: Self) -> Self {
        Self {
            lo: self.lo.saturating_add(other.lo),
            hi: self.hi.saturating_add(other.hi),
        }
    }

    pub fn checked_sub_iv(self, other: Self) -> Self {
        Self {
            lo: self.lo.saturating_sub(other.hi),
            hi: self.hi.saturating_sub(other.lo),
        }
    }

    pub fn checked_mul_iv(self, other: Self) -> Self {
        let corners = [
            (self.lo as i128) * (other.lo as i128),
            (self.lo as i128) * (other.hi as i128),
            (self.hi as i128) * (other.lo as i128),
            (self.hi as i128) * (other.hi as i128),
        ];
        let lo = corners
            .into_iter()
            .min()
            .unwrap_or(0)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let hi = corners
            .into_iter()
            .max()
            .unwrap_or(0)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        Self { lo, hi }
    }

    /// Sound interval division; returns `None` if `other` may be zero.
    pub fn checked_div(self, other: Self) -> Option<Self> {
        if other.contains_zero() {
            return None;
        }
        let corners = [
            (self.lo as i128) / (other.lo as i128),
            (self.lo as i128) / (other.hi as i128),
            (self.hi as i128) / (other.lo as i128),
            (self.hi as i128) / (other.hi as i128),
        ];
        let lo = corners
            .into_iter()
            .min()
            .unwrap_or(0)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let hi = corners
            .into_iter()
            .max()
            .unwrap_or(0)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        Some(Self { lo, hi })
    }

    /// Safe division returning 0 when divisor is 0.
    pub fn divz(self, other: Self) -> Self {
        if let Some(iv) = self.checked_div(other) {
            iv
        } else {
            let max_abs = (self.lo as i128)
                .abs()
                .max((self.hi as i128).abs())
                .min(i64::MAX as i128) as i64;
            Self {
                lo: -max_abs,
                hi: max_abs,
            }
        }
    }

    pub fn checked_rem(self, other: Self) -> Option<Self> {
        if other.contains_zero() {
            return None;
        }
        let max_d = (other.lo as i128)
            .abs()
            .max((other.hi as i128).abs())
            .saturating_sub(1)
            .min(i64::MAX as i128) as i64;
        let lo = if self.lo < 0 { -max_d } else { 0 };
        let hi = if self.hi > 0 { max_d } else { 0 };
        Some(Self { lo, hi })
    }

    pub fn modulo(self, other: Self) -> Option<Self> {
        if other.lo <= 0 {
            return None;
        }
        Some(Self {
            lo: 0,
            hi: other.hi.saturating_sub(1),
        })
    }

    pub fn negate(self) -> Self {
        Self {
            lo: self.hi.saturating_neg(),
            hi: self.lo.saturating_neg(),
        }
    }

    pub fn abs(self) -> Self {
        if self.lo >= 0 {
            self
        } else if self.hi <= 0 {
            self.negate()
        } else {
            Self {
                lo: 0,
                hi: self.lo.saturating_neg().max(self.hi),
            }
        }
    }

    pub fn min(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.min(other.hi),
        }
    }

    pub fn max(self, other: Self) -> Self {
        Self {
            lo: self.lo.max(other.lo),
            hi: self.hi.max(other.hi),
        }
    }

    pub fn bit_and(self, other: Self) -> Self {
        if self.lo >= 0 && other.lo >= 0 {
            Self {
                lo: 0,
                hi: self.hi.min(other.hi),
            }
        } else {
            Self::FULL
        }
    }

    pub fn bit_or(self, other: Self) -> Self {
        if self.lo >= 0 && other.lo >= 0 {
            let max_v = self.hi | other.hi;
            let hi = if max_v == 0 {
                0
            } else {
                (1i64.checked_shl(64 - max_v.leading_zeros()).unwrap_or(i64::MAX)).saturating_sub(1)
            };
            Self {
                lo: self.lo.max(other.lo),
                hi: hi.max(self.hi).max(other.hi),
            }
        } else {
            Self::FULL
        }
    }

    pub fn bit_xor(self, other: Self) -> Self {
        if self == Self::BOOL && other == Self::BOOL {
            Self::BOOL
        } else if self.lo >= 0 && other.lo >= 0 {
            let max_v = self.hi.max(other.hi);
            let hi = if max_v == 0 {
                0
            } else {
                (1i64.checked_shl(64 - max_v.leading_zeros()).unwrap_or(i64::MAX)).saturating_sub(1)
            };
            Self { lo: 0, hi }
        } else {
            Self::FULL
        }
    }

    pub fn logical_not(self) -> Self {
        Self::BOOL
    }

    pub fn scale_count(self, max_count: i64) -> Self {
        let count = Self {
            lo: 0,
            hi: max_count.max(0),
        };
        self * count
    }
}

impl Add for Interval {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        self.checked_add_iv(rhs)
    }
}

impl Sub for Interval {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        self.checked_sub_iv(rhs)
    }
}

impl Mul for Interval {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        self.checked_mul_iv(rhs)
    }
}

impl Neg for Interval {
    type Output = Self;
    fn neg(self) -> Self {
        self.negate()
    }
}

impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == Self::FULL {
            write!(f, "i64")
        } else {
            write!(f, "{}..{}", self.lo, self.hi)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_arithmetic_catches_div_by_zero() {
        let a = Interval::new(0, 10).unwrap();
        let b = Interval::new(-1, 1).unwrap();
        assert!(a.checked_div(b).is_none());

        let pos = Interval::new(1, 5).unwrap();
        assert_eq!(a.checked_div(pos), Interval::new(0, 10));
    }

    #[test]
    fn interval_sub_and_bool_ops() {
        let sum = Interval::new(0, 9).unwrap();
        let cell = Interval::BOOL;
        assert_eq!(sum - cell, Interval::new(-1, 9).unwrap());
        assert_eq!(Interval::BOOL.bit_and(Interval::BOOL), Interval::BOOL);
        assert_eq!(Interval::BOOL.bit_or(Interval::BOOL), Interval::BOOL);
    }
}
