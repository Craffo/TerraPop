//! Aboveground mass and leaf-area continuity around the daily canopy calculation.

use std::{error::Error, fmt};

use crate::represents_movement;
use crate::soil::SoilNitrogen;

use super::{
    CanopyError, CanopyForcing, CanopyGrowth, CanopyProfile, NitrogenSupply, advance_canopy,
};

const MODEL_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DryMassPools {
    pub green_leaf_g: f64,
    pub other_vegetative_g: f64,
    pub reproductive_g: f64,
    /// Retained dry matter. Litter transfer is a separate transaction.
    pub senescent_leaf_g: f64,
}

impl DryMassPools {
    pub fn total_g(self) -> f64 {
        self.green_leaf_g + self.other_vegetative_g + self.reproductive_g + self.senescent_leaf_g
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StandForcing {
    pub incident_par_mj_per_m2: f64,
    pub actual_transpiration_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StandDevelopment {
    /// Applied only to newly grown green leaves.
    pub specific_leaf_area_m2_per_dry_g: f64,
    pub fraction_of_vegetative_gain_to_leaf: f64,
    /// Daily share of both opening green leaf mass and green area lost.
    pub fraction_of_opening_green_leaf_senescing: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StandSnapshot {
    pub model_version: u16,
    pub field_area_m2: f64,
    pub green_leaf_area_m2: f64,
    pub pools: DryMassPools,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StandStep {
    pub after: CanopyStand,
    pub green_lai_for_growth: f64,
    pub senesced_leaf_g: f64,
    pub new_green_leaf_g: f64,
    pub growth: CanopyGrowth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StandError {
    InvalidState,
    Development,
    Unrepresentable,
    Canopy(CanopyError),
}

impl fmt::Display for StandError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidState => out.write_str("stand needs a supported version, a positive field area and valid leaf area and mass"),
            Self::Development => out.write_str("invalid leaf conversion or development fraction"),
            Self::Unrepresentable => out.write_str("stand mass or area change cannot be represented"),
            Self::Canopy(error) => error.fmt(out),
        }
    }
}

impl Error for StandError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanopyStand(StandSnapshot);

impl CanopyStand {
    pub fn new(
        field_area_m2: f64,
        green_leaf_area_m2: f64,
        pools: DryMassPools,
    ) -> Result<Self, StandError> {
        Self::restore(StandSnapshot {
            model_version: MODEL_VERSION,
            field_area_m2,
            green_leaf_area_m2,
            pools,
        })
    }

    pub fn restore(snapshot: StandSnapshot) -> Result<Self, StandError> {
        let pools = snapshot.pools;
        if snapshot.model_version != MODEL_VERSION
            || !positive(snapshot.field_area_m2)
            || (snapshot.green_leaf_area_m2 == 0.0) != (pools.green_leaf_g == 0.0)
            || ![
                snapshot.green_leaf_area_m2,
                pools.green_leaf_g,
                pools.other_vegetative_g,
                pools.reproductive_g,
                pools.senescent_leaf_g,
                pools.total_g(),
            ]
            .into_iter()
            .all(|value| value.is_finite() && value >= 0.0)
        {
            return Err(StandError::InvalidState);
        }
        Ok(Self(snapshot))
    }

    pub fn snapshot(self) -> StandSnapshot {
        self.0
    }

    pub fn pools(self) -> DryMassPools {
        self.0.pools
    }

    pub fn green_leaf_area_m2(self) -> f64 {
        self.0.green_leaf_area_m2
    }

    /// Build a detached proposal to advance plant and nitrogen stocks together.
    /// Apply senescence before interception. Treat opening leaves as a mixed
    /// pool. New green area from today's growth contributes on the next step.
    pub fn advance(
        &self,
        soil: SoilNitrogen,
        supply: NitrogenSupply,
        forcing: StandForcing,
        profile: CanopyProfile,
        development: StandDevelopment,
    ) -> Result<StandStep, StandError> {
        let senescence = development.fraction_of_opening_green_leaf_senescing;
        let leaf_fraction = development.fraction_of_vegetative_gain_to_leaf;
        if !positive(development.specific_leaf_area_m2_per_dry_g)
            || !(0.0..=1.0).contains(&senescence)
            || !(0.0..=1.0).contains(&leaf_fraction)
        {
            return Err(StandError::Development);
        }

        let opening = self.0;
        let pools = opening.pools;
        let senesced_leaf_g = pools.green_leaf_g * senescence;
        let area_lost = opening.green_leaf_area_m2 * senescence;
        let green_g = post(pools.green_leaf_g, -senesced_leaf_g)?;
        let green_area_m2 = post(opening.green_leaf_area_m2, -area_lost)?;
        let green_lai_for_growth = green_area_m2 / opening.field_area_m2;
        let growth = advance_canopy(
            soil,
            supply,
            CanopyForcing {
                field_area_m2: opening.field_area_m2,
                incident_par_mj_per_m2: forcing.incident_par_mj_per_m2,
                green_leaf_area_index: green_lai_for_growth,
                actual_transpiration_mm: forcing.actual_transpiration_mm,
            },
            profile,
        )
        .map_err(StandError::Canopy)?;

        let new_green_leaf_g = growth.vegetative_dry_g * leaf_fraction;
        let new_leaf_area_m2 = new_green_leaf_g * development.specific_leaf_area_m2_per_dry_g;
        if new_green_leaf_g > 0.0 && new_leaf_area_m2 == 0.0 {
            return Err(StandError::Unrepresentable);
        }
        let after = Self::new(
            opening.field_area_m2,
            post(green_area_m2, new_leaf_area_m2)?,
            DryMassPools {
                green_leaf_g: post(green_g, new_green_leaf_g)?,
                other_vegetative_g: post(
                    pools.other_vegetative_g,
                    growth.vegetative_dry_g - new_green_leaf_g,
                )?,
                reproductive_g: post(pools.reproductive_g, growth.reproductive_dry_g)?,
                senescent_leaf_g: post(pools.senescent_leaf_g, senesced_leaf_g)?,
            },
        )?;
        Ok(StandStep {
            after,
            green_lai_for_growth,
            senesced_leaf_g,
            new_green_leaf_g,
            growth,
        })
    }
}

fn post(before: f64, movement: f64) -> Result<f64, StandError> {
    let after = before + movement;
    if !after.is_finite()
        || after < 0.0
        || !represents_movement((after - before).abs(), movement.abs())
    {
        return Err(StandError::Unrepresentable);
    }
    Ok(after)
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
