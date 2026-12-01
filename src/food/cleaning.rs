//! Separate a homogeneous grain feed into accepted material, rejects and waiting stock.

use std::{error::Error, fmt};

use crate::represents_movement;
use crate::storage::{GrainMass, GrainWithdrawal, StorageError};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CleaningMixture {
    pub grain: GrainMass,
    /// Other solids and their associated water, tracked separately from grain.
    pub impurities: GrainMass,
}

impl CleaningMixture {
    pub fn wet_kg(self) -> f64 {
        self.grain.wet_kg() + self.impurities.wet_kg()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CleaningProfile {
    /// Fraction of screened grain retained in the accepted stream.
    pub grain_retention: f64,
    /// Fraction of screened impurities moved to the reject stream.
    pub impurity_rejection: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CleaningLimits {
    /// Actual feed capacity after external time, labour and power allocation.
    pub feed_wet_kg: f64,
    pub accepted_room_wet_kg: f64,
    pub rejected_room_wet_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CleaningPlan {
    pub processed_wet_kg: f64,
    /// May still contain impurities. Admission to a later process is separate.
    pub accepted: CleaningMixture,
    pub rejected: CleaningMixture,
    pub unprocessed: CleaningMixture,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CleaningError {
    Profile,
    Capacity,
    Unrepresentable,
    Material(StorageError),
}

impl fmt::Display for CleaningError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile => out.write_str("cleaning fractions must be in [0, 1]"),
            Self::Capacity => out.write_str("cleaning capacities must be finite and nonnegative"),
            Self::Unrepresentable => out
                .write_str("cleaning movement cannot be represented within the stated capacities"),
            Self::Material(error) => error.fmt(out),
        }
    }
}

impl Error for CleaningError {}

/// Screen one homogeneous portion of a mixed feed. Both output streams
/// consume wet-mass room. Preserve dry mass and water in each component and
/// apply no drying or quality upgrade. Commit all three destinations together.
pub fn plan_grain_cleaning(
    mixture: CleaningMixture,
    profile: CleaningProfile,
    limits: CleaningLimits,
) -> Result<CleaningPlan, CleaningError> {
    if !(0.0..=1.0).contains(&profile.grain_retention)
        || !(0.0..=1.0).contains(&profile.impurity_rejection)
    {
        return Err(CleaningError::Profile);
    }
    if ![
        limits.feed_wet_kg,
        limits.accepted_room_wet_kg,
        limits.rejected_room_wet_kg,
    ]
    .into_iter()
    .all(|value| value.is_finite() && value >= 0.0)
    {
        return Err(CleaningError::Capacity);
    }
    let feed = mixture.wet_kg();
    if !feed.is_finite() {
        return Err(CleaningError::Unrepresentable);
    }
    let grain = mixture.grain.wet_kg();
    let impurities = mixture.impurities.wet_kg();
    let accepted_full =
        grain * profile.grain_retention + impurities * (1.0 - profile.impurity_rejection);
    let rejected_full =
        grain * (1.0 - profile.grain_retention) + impurities * profile.impurity_rejection;
    let mut share = portion(feed, limits.feed_wet_kg)
        .min(portion(accepted_full, limits.accepted_room_wet_kg))
        .min(portion(rejected_full, limits.rejected_room_wet_kg));

    // A computed boundary can round above the actual wet-mass capacity.
    // Step down a few representable feed fractions to fit the physical limit.
    for _ in 0..8 {
        let grain_feed = debit_fraction(mixture.grain, share)?;
        let impurity_feed = debit_fraction(mixture.impurities, share)?;
        let grain_split = separate_fraction(grain_feed.withdrawn, profile.grain_retention)?;
        let impurity_split =
            separate_fraction(impurity_feed.withdrawn, profile.impurity_rejection)?;
        let accepted = CleaningMixture {
            grain: grain_split.withdrawn,
            impurities: impurity_split.remaining,
        };
        let rejected = CleaningMixture {
            grain: grain_split.remaining,
            impurities: impurity_split.withdrawn,
        };
        let processed_wet_kg = grain_feed.withdrawn.wet_kg() + impurity_feed.withdrawn.wet_kg();
        if processed_wet_kg <= limits.feed_wet_kg
            && accepted.wet_kg() <= limits.accepted_room_wet_kg
            && rejected.wet_kg() <= limits.rejected_room_wet_kg
        {
            return Ok(CleaningPlan {
                processed_wet_kg,
                accepted,
                rejected,
                unprocessed: CleaningMixture {
                    grain: grain_feed.remaining,
                    impurities: impurity_feed.remaining,
                },
            });
        }
        share = share.next_down();
    }
    Err(CleaningError::Unrepresentable)
}

fn portion(required_wet_kg: f64, available_wet_kg: f64) -> f64 {
    if required_wet_kg > available_wet_kg {
        available_wet_kg / required_wet_kg
    } else {
        1.0
    }
}

fn separate_fraction(mass: GrainMass, fraction: f64) -> Result<GrainWithdrawal, CleaningError> {
    if fraction <= 0.5 {
        return debit_fraction(mass, fraction);
    }
    // Withdraw the smaller stream directly so a small positive rejected
    // fraction cannot disappear into the much larger accepted amount.
    let remaining = debit_fraction(mass, 1.0 - fraction)?;
    Ok(GrainWithdrawal {
        withdrawn: remaining.remaining,
        remaining: remaining.withdrawn,
    })
}

fn debit_fraction(mass: GrainMass, fraction: f64) -> Result<GrainWithdrawal, CleaningError> {
    let requested = mass.wet_kg() * fraction;
    let allocation = mass.withdraw(requested).map_err(CleaningError::Material)?;
    if (mass.wet_kg() > 0.0 && fraction > 0.0 && requested == 0.0)
        || !represents_movement(
            mass.dry_kg() - allocation.remaining.dry_kg(),
            allocation.withdrawn.dry_kg(),
        )
        || !represents_movement(
            mass.water_kg() - allocation.remaining.water_kg(),
            allocation.withdrawn.water_kg(),
        )
    {
        return Err(CleaningError::Unrepresentable);
    }
    Ok(allocation)
}
