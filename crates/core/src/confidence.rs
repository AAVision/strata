use serde::{Deserialize, Serialize};

use crate::CoreError;

/// A confidence score in `[0, 1]`.
///
/// This is a calibrated heuristic, **not a probability**, unless the docs for a
/// given claim kind say it has been calibrated (`docs/evidence-model.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Confidence(f64);

/// Coarse band shown to users before the numeric score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Band {
    High,
    Medium,
    Low,
}

impl Confidence {
    /// Certainty used for directly observed facts ("this value was read").
    pub const OBSERVED: Confidence = Confidence(1.0);

    pub fn new(value: f64) -> Result<Self, CoreError> {
        if value.is_finite() && (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(CoreError::InvalidConfidence(value))
        }
    }

    /// Clamp any finite value into `[0, 1]`; NaN becomes 0.
    pub fn clamped(value: f64) -> Self {
        if value.is_nan() {
            Self(0.0)
        } else {
            Self(value.clamp(0.0, 1.0))
        }
    }

    pub fn value(self) -> f64 {
        self.0
    }

    pub fn band(self) -> Band {
        if self.0 >= 0.8 {
            Band::High
        } else if self.0 >= 0.5 {
            Band::Medium
        } else {
            Band::Low
        }
    }
}

impl TryFrom<f64> for Confidence {
    type Error = CoreError;
    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Confidence> for f64 {
    fn from(c: Confidence) -> f64 {
        c.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_out_of_range_and_nan() {
        assert!(Confidence::new(-0.01).is_err());
        assert!(Confidence::new(1.01).is_err());
        assert!(Confidence::new(f64::NAN).is_err());
        assert!(Confidence::new(f64::INFINITY).is_err());
    }

    #[test]
    fn bands() {
        assert_eq!(Confidence::clamped(0.8).band(), Band::High);
        assert_eq!(Confidence::clamped(0.79).band(), Band::Medium);
        assert_eq!(Confidence::clamped(0.5).band(), Band::Medium);
        assert_eq!(Confidence::clamped(0.49).band(), Band::Low);
        assert_eq!(Confidence::clamped(f64::NAN).value(), 0.0);
        assert_eq!(Confidence::clamped(7.0).value(), 1.0);
    }

    #[test]
    fn serde_rejects_invalid() {
        assert!(serde_json::from_str::<Confidence>("1.5").is_err());
        let c: Confidence = serde_json::from_str("0.25").expect("valid");
        assert_eq!(c.value(), 0.25);
    }
}
