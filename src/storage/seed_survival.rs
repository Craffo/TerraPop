//! Germination of an orthodox seed lot in one calibrated storage environment.

use std::{error::Error, fmt};

/// A fixed-environment Ellis–Roberts survival curve. Resolve the calibration for
/// the specific seed lot, temperature, seed moisture, and test criterion first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeedSurvivalCurve {
    initial_germination_ned: f64,
    days_per_ned: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeedSurvivalError {
    Calibration,
    ElapsedDays,
}

impl fmt::Display for SeedSurvivalError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Calibration => {
                "initial germination must be finite and days per deviate positive and finite"
            }
            Self::ElapsedDays => "elapsed storage days must be finite and nonnegative",
        })
    }
}

impl Error for SeedSurvivalError {}

impl SeedSurvivalCurve {
    /// `initial_germination_ned` is the fitted intercept on the standard normal
    /// scale, where zero is 50%. `days_per_ned` is the fitted, positive time to
    /// lose one normal equivalent deviate under the matched conditions.
    pub fn new(initial_germination_ned: f64, days_per_ned: f64) -> Result<Self, SeedSurvivalError> {
        if !initial_germination_ned.is_finite() || !days_per_ned.is_finite() || days_per_ned <= 0.0
        {
            return Err(SeedSurvivalError::Calibration);
        }
        Ok(Self {
            initial_germination_ned,
            days_per_ned,
        })
    }

    /// Return the fraction expected to meet the calibration's germination test,
    /// using total elapsed days since entry into the calibrated environment.
    /// Crop establishment requires a calibration to normal laboratory seedlings.
    /// This query has no effect on physical mass, reservations, or lot age.
    pub fn germination_after_days(self, elapsed_days: f64) -> Result<f64, SeedSurvivalError> {
        if !elapsed_days.is_finite() || elapsed_days < 0.0 {
            return Err(SeedSurvivalError::ElapsedDays);
        }
        let ned = self.initial_germination_ned - elapsed_days / self.days_per_ned;
        Ok(standard_normal_cdf(ned))
    }
}

fn standard_normal_cdf(ned: f64) -> f64 {
    if ned == 0.0 {
        return 0.5;
    }
    // Abramowitz and Stegun 26.2.17. Evaluate the smaller tail directly.
    let magnitude = ned.abs();
    let t = (1.0 + 0.231_641_9 * magnitude).recip();
    let polynomial = 0.319_381_530
        + t * (-0.356_563_782 + t * (1.781_477_937 + t * (-1.821_255_978 + t * 1.330_274_429)));
    let density = (-0.5 * magnitude * magnitude).exp() / std::f64::consts::TAU.sqrt();
    let tail = density * t * polynomial;
    if ned < 0.0 { tail } else { 1.0 - tail }
}
