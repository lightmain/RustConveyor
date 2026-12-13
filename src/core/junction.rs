//! A junction occupies exactly one cell; only interior boundaries are split.
use crate::Error;
pub fn validate_cell(length: u32, at: f64) -> Result<u32, Error> {
    if !at.is_finite() || at.fract() != 0.0 || at < 0.0 || at >= length as f64 {
        return Err(Error::InvalidCut);
    }
    Ok(at as u32)
}
