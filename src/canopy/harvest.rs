//! Separate raw grain from a granted cut of the reproductive dry-mass pool.

use std::{error::Error, fmt};

use crate::represents_movement;
use crate::storage::{GrainMass, StorageError};

use super::stand::{CanopyStand, StandError};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReproductiveCut {
    /// Granted by the caller's maturity, work and collection policy.
    pub allowed_reproductive_dry_g: f64,
    /// Composition of the cut material on its dry-mass basis.
    pub grain_fraction_of_reproductive_dry_mass: f64,
    /// Water already in collected grain as a fraction of its wet mass.
    pub collected_grain_water_fraction: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReproductiveHarvest {
    pub after: CanopyStand,
    pub cut_reproductive_dry_g: f64,
    pub unfilled_cut_dry_g: f64,
    /// Raw grain before cleaning, storage or seed selection.
    pub collected_grain: GrainMass,
    pub non_grain_reproductive_dry_g: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReproductiveHarvestError {
    Input,
    Unrepresentable,
    Stand(StandError),
    Grain(StorageError),
}

impl fmt::Display for ReproductiveHarvestError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input => {
                out.write_str("invalid cut allowance, grain fraction or wet-basis moisture")
            }
            Self::Unrepresentable => {
                out.write_str("harvest dry mass movement cannot be represented")
            }
            Self::Stand(error) => error.fmt(out),
            Self::Grain(error) => error.fmt(out),
        }
    }
}

impl Error for ReproductiveHarvestError {}

/// A detached cut and separation receipt. Grain water comes from the supplied
/// harvest boundary because the standing canopy ledger tracks dry mass only.
/// Commit the standing debit and harvested material together exactly once.
pub fn plan_reproductive_harvest(
    stand: CanopyStand,
    input: ReproductiveCut,
) -> Result<ReproductiveHarvest, ReproductiveHarvestError> {
    let allowed = input.allowed_reproductive_dry_g;
    let fraction = input.grain_fraction_of_reproductive_dry_mass;
    if !allowed.is_finite()
        || allowed < 0.0
        || !(0.0..=1.0).contains(&fraction)
        || !(0.0..1.0).contains(&input.collected_grain_water_fraction)
    {
        return Err(ReproductiveHarvestError::Input);
    }
    let mut snapshot = stand.snapshot();
    let before = snapshot.pools.reproductive_g;
    let cut = allowed.min(before);
    snapshot.pools.reproductive_g = before - cut;
    let grain_dry_g = cut * fraction;
    let grain_dry_kg = grain_dry_g / 1_000.0;
    let other_dry_g = cut - grain_dry_g;
    if !represents_movement(before - snapshot.pools.reproductive_g, cut)
        || !represents_movement(grain_dry_kg * 1_000.0, grain_dry_g)
        || (cut > 0.0
            && ((fraction > 0.0 && grain_dry_g == 0.0) || (fraction < 1.0 && other_dry_g == 0.0)))
    {
        return Err(ReproductiveHarvestError::Unrepresentable);
    }
    let collected_grain = GrainMass::from_parts(grain_dry_kg, 0.0)
        .and_then(|grain| grain.with_moisture(input.collected_grain_water_fraction))
        .map_err(ReproductiveHarvestError::Grain)?
        .mass;
    let after = CanopyStand::restore(snapshot).map_err(ReproductiveHarvestError::Stand)?;
    Ok(ReproductiveHarvest {
        after,
        cut_reproductive_dry_g: cut,
        unfilled_cut_dry_g: allowed - cut,
        collected_grain,
        non_grain_reproductive_dry_g: other_dry_g,
    })
}
