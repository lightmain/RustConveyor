//! Fixed-point integer distances in caller-configured units.
//! Eliminates floating-point drift and guarantees exact discrete alignment.
use crate::Error;
use std::cmp::Ordering;

/// Default fixed-point resolution: 3,840,000 units per logical meter
/// (`= 60 * 64,000 = 2^11 * 3 * 5^4`). Exactly represents 30/60/120/240 Hz
/// ticks, binary sub-cells down to 1/2048, and decimals down to 0.0001 m.
pub const DEFAULT_UNITS_PER_METER: u64 = 3_840_000;

/// Maximum coordinate magnitude representable with headroom for signed sums.
pub const MAX_UNITS: u64 = (i64::MAX / 8) as u64;

/// Fixed-point signed integer distance/position/time in caller-configured units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Distance(pub(crate) i64);

impl Distance {
    pub(crate) const ZERO: Self = Self(0);

    pub(crate) const fn from_units(units: i64) -> Self {
        Self(units)
    }

    pub(crate) fn from_u64(units: u64) -> Result<Self, Error> {
        if units > MAX_UNITS {
            return Err(Error::InvalidConfig);
        }
        Ok(Self(units as i64))
    }

    pub(crate) const fn units(self) -> i64 {
        self.0
    }

    pub(crate) fn to_u64(self) -> Result<u64, Error> {
        if self.0 < 0 {
            return Err(Error::Numerical);
        }
        Ok(self.0 as u64)
    }

    pub(crate) fn add(&mut self, change: i64) {
        self.0 = self
            .0
            .checked_add(change)
            .expect("fixed-point distance overflow");
    }

    pub(crate) fn combine(self, other: Self) -> Self {
        Self(
            self.0
                .checked_add(other.0)
                .expect("fixed-point distance overflow"),
        )
    }

    pub(crate) fn checked_combine(self, other: Self) -> Result<Self, Error> {
        let sum = self.0.checked_add(other.0).ok_or(Error::Numerical)?;
        if sum.unsigned_abs() > MAX_UNITS {
            return Err(Error::InvalidConfig);
        }
        Ok(Self(sum))
    }

    pub(crate) fn minus(self, other: Self) -> Self {
        Self(
            self.0
                .checked_sub(other.0)
                .expect("fixed-point distance overflow"),
        )
    }

    pub(crate) fn scaled(count: usize, minimum: Self) -> Self {
        let product = (count as i128) * (minimum.0 as i128);
        Self(i64::try_from(product).expect("fixed-point scaled distance overflow"))
    }

    pub(crate) fn excess(self, minimum: Self) -> i64 {
        self.0
            .checked_sub(minimum.0)
            .expect("fixed-point excess overflow")
    }

    pub(crate) fn cmp(self, other: Self) -> Ordering {
        self.0.cmp(&other.0)
    }

    pub(crate) fn min(self, other: Self) -> Self {
        Self(self.0.min(other.0))
    }

    pub(crate) fn max(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }

    /// Safe conservative rounding for distances/advances: `floor((self * num) / den)`.
    /// Never overshoots, preserving strict spacing invariants across speed boundaries.
    #[allow(dead_code)]
    pub(crate) fn mul_div_floor(self, num: i64, den: i64) -> Result<Self, Error> {
        if den <= 0 {
            return Err(Error::Numerical);
        }
        let product = (self.0 as i128) * (num as i128);
        let quotient = product.div_euclid(den as i128);
        let value = i64::try_from(quotient).map_err(|_| Error::Numerical)?;
        Ok(Self(value))
    }

    /// Safe conservative rounding for earliest unlock times: `ceil((self * num) / den)`.
    /// Never unlocks early, preserving strict spacing invariants across speed boundaries.
    #[allow(dead_code)]
    pub(crate) fn mul_div_ceil(self, num: i64, den: i64) -> Result<Self, Error> {
        if den <= 0 {
            return Err(Error::Numerical);
        }
        let d = den as i128;
        let product = (self.0 as i128) * (num as i128);
        let q = product.div_euclid(d);
        let r = product.rem_euclid(d);
        let quotient = if r > 0 { q + 1 } else { q };
        let value = i64::try_from(quotient).map_err(|_| Error::Numerical)?;
        Ok(Self(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conservative_rounding_floor_and_ceil_contract() {
        assert_eq!(Distance(7).mul_div_floor(1, 3).unwrap(), Distance(2));
        assert_eq!(Distance(7).mul_div_ceil(1, 3).unwrap(), Distance(3));
        assert_eq!(Distance(6).mul_div_floor(1, 3).unwrap(), Distance(2));
        assert_eq!(Distance(6).mul_div_ceil(1, 3).unwrap(), Distance(2));
        assert_eq!(Distance(-7).mul_div_floor(1, 3).unwrap(), Distance(-3));
        assert_eq!(Distance(-7).mul_div_ceil(1, 3).unwrap(), Distance(-2));
        assert_eq!(Distance(-6).mul_div_floor(1, 3).unwrap(), Distance(-2));
        assert_eq!(Distance(-6).mul_div_ceil(1, 3).unwrap(), Distance(-2));
        assert_eq!(Distance(7).mul_div_floor(1, 0), Err(Error::Numerical));
        assert_eq!(Distance(7).mul_div_ceil(1, -1), Err(Error::Numerical));
        // Large intermediate product handled via i128 without overflow.
        let big = Distance(i64::MAX / 16);
        assert_eq!(
            big.mul_div_floor(45, 30).unwrap(),
            Distance((big.0 as i128 * 3 / 2) as i64)
        );
    }

    #[test]
    fn fixed_point_distance_size_is_eight_bytes() {
        assert_eq!(std::mem::size_of::<Distance>(), 8);
    }
}
