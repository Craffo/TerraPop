//! Restricted period life years from annual conditional death probabilities.

use std::{error::Error, fmt, ops::Range};

/// A one-year age interval. Survival is relative to the starting age of the table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LifeInterval {
    pub age: u32,
    pub opening_survival: f64,
    pub closing_survival: f64,
    pub expected_person_years: f64,
}

/// Probability still alive at the cutoff. Subsequent life years are unresolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnresolvedLifeTail {
    pub cutoff_age: u32,
    pub survival_probability: f64,
}

/// Includes only the supplied age intervals and uses a starting cohort of one.
#[derive(Clone, Debug, PartialEq)]
pub struct RestrictedPeriodLifeYears {
    pub intervals: Vec<LifeInterval>,
    pub restricted_life_years: f64,
    pub unresolved_tail: UnresolvedLifeTail,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LifeTableError {
    AgeRange,
    Probability { age: u32 },
}

impl fmt::Display for LifeTableError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AgeRange => {
                out.write_str("supply one probability per year in a nonempty age range")
            }
            Self::Probability { age } => {
                write!(out, "death probability at age {age} must be in [0, 1]")
            }
        }
    }
}

impl Error for LifeTableError {}

/// Compute life years from the starting age up to the exclusive cutoff.
///
/// Each input is the probability of dying before the next birthday given
/// survival to the corresponding age. Survival starts at one at `ages.start`.
/// Uniform deaths within an interval give the mean of its opening and closing
/// survival as the expected years lived there. This includes age zero when
/// requested. The calculation does not extrapolate mortality after `ages.end`
/// or predict rates for any other calendar period.
pub fn restricted_period_life_years(
    ages: Range<u32>,
    death_probabilities: &[f64],
) -> Result<RestrictedPeriodLifeYears, LifeTableError> {
    if ages.is_empty()
        || usize::try_from(ages.end - ages.start).ok() != Some(death_probabilities.len())
    {
        return Err(LifeTableError::AgeRange);
    }
    let cutoff_age = ages.end;
    let mut intervals = Vec::with_capacity(death_probabilities.len());
    let mut opening_survival = 1.0;
    let mut restricted_life_years = 0.0;
    for (age, &probability) in ages.zip(death_probabilities) {
        if !(0.0..=1.0).contains(&probability) {
            return Err(LifeTableError::Probability { age });
        }
        let closing_survival = opening_survival * (1.0 - probability);
        let expected_person_years = (opening_survival + closing_survival) * 0.5;
        intervals.push(LifeInterval {
            age,
            opening_survival,
            closing_survival,
            expected_person_years,
        });
        opening_survival = closing_survival;
        restricted_life_years += expected_person_years;
    }
    Ok(RestrictedPeriodLifeYears {
        intervals,
        restricted_life_years,
        unresolved_tail: UnresolvedLifeTail {
            cutoff_age,
            survival_probability: opening_survival,
        },
    })
}
