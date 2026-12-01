//! Daily aboveground dry-mass bounds for a supplied green annual canopy.

use std::{error::Error, fmt};

use crate::soil::{
    SoilNitrogen, SoilNitrogenBalance, SoilNitrogenError, SoilNitrogenInput, advance_soil_nitrogen,
};

pub mod harvest;
pub mod stand;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanopyProfile {
    pub light_extinction: f64,
    /// Supply an unstressed conversion on the same intercepted PAR basis.
    pub dry_g_per_intercepted_par_mj: f64,
    /// Absolute productivity for the supplied transpiration regime.
    pub dry_g_per_transpired_litre: f64,
    /// Nitrogen needed per gram of new aboveground dry biomass.
    pub demand_n_g_per_dry_g: f64,
    /// Stage-specific share of this gain allocated to reproductive organs.
    pub reproductive_fraction: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanopyForcing {
    pub field_area_m2: f64,
    pub incident_par_mj_per_m2: f64,
    pub green_leaf_area_index: f64,
    /// Water actually transpired, excluding evaporation from soil and pond.
    pub actual_transpiration_mm: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NitrogenSupply {
    pub applied: SoilNitrogen,
    pub requested_mineralization_n_g: f64,
    pub potential_mineral_loss_n_g: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanopyGrowth {
    pub intercepted_fraction: f64,
    pub radiation_ceiling_dry_g: f64,
    pub transpiration_ceiling_dry_g: f64,
    pub vegetative_dry_g: f64,
    /// New dry mass in reproductive organs. Harvestability is separate.
    pub reproductive_dry_g: f64,
    pub nitrogen: SoilNitrogenBalance,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CanopyError {
    Profile,
    Forcing,
    Unrepresentable,
    Soil(SoilNitrogenError),
}

impl fmt::Display for CanopyError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile => out.write_str("invalid canopy conversion or allocation profile"),
            Self::Forcing => out.write_str("canopy forcing needs a positive area and nonnegative radiation, LAI and transpiration"),
            Self::Unrepresentable => out.write_str("canopy mass or nutrient demand cannot be represented"),
            Self::Soil(error) => error.fmt(out),
        }
    }
}

impl Error for CanopyError {}

/// Interception in a homogeneous canopy with an effective coefficient.
/// The area index and extinction coefficient are both unitless.
pub fn canopy_interception_fraction(
    leaf_area_index: f64,
    light_extinction: f64,
) -> Result<f64, CanopyError> {
    if !light_extinction.is_finite() || light_extinction <= 0.0 {
        return Err(CanopyError::Profile);
    }
    if !leaf_area_index.is_finite() || leaf_area_index < 0.0 {
        return Err(CanopyError::Forcing);
    }
    Ok(-(-light_extinction * leaf_area_index).exp_m1())
}

/// Compute intercepted PAR from effective extinction and green LAI. Treat
/// radiation and available transpiration as independent upper bounds. Request N
/// for the smaller bound, and cap growth by nitrogen actually received. This
/// is a constraint model, with the caller supplying canopy and stage dynamics.
/// Apply the returned changes to plant and soil together.
pub fn advance_canopy(
    soil: SoilNitrogen,
    supply: NitrogenSupply,
    forcing: CanopyForcing,
    profile: CanopyProfile,
) -> Result<CanopyGrowth, CanopyError> {
    let positive = |value: f64| value.is_finite() && value > 0.0;
    if ![
        profile.dry_g_per_intercepted_par_mj,
        profile.dry_g_per_transpired_litre,
    ]
    .into_iter()
    .all(positive)
        || !(0.0 < profile.demand_n_g_per_dry_g && profile.demand_n_g_per_dry_g <= 1.0)
        || !(0.0..=1.0).contains(&profile.reproductive_fraction)
    {
        return Err(CanopyError::Profile);
    }
    if !positive(forcing.field_area_m2)
        || ![
            forcing.incident_par_mj_per_m2,
            forcing.actual_transpiration_mm,
        ]
        .into_iter()
        .all(|value| value.is_finite() && value >= 0.0)
    {
        return Err(CanopyError::Forcing);
    }

    let intercepted_fraction =
        canopy_interception_fraction(forcing.green_leaf_area_index, profile.light_extinction)?;
    let radiation_ceiling_dry_g = (forcing.incident_par_mj_per_m2 * intercepted_fraction)
        * profile.dry_g_per_intercepted_par_mj
        * forcing.field_area_m2;
    let transpiration_ceiling_dry_g = forcing.actual_transpiration_mm
        * profile.dry_g_per_transpired_litre
        * forcing.field_area_m2;
    let growth_ceiling = radiation_ceiling_dry_g.min(transpiration_ceiling_dry_g);
    let crop_demand_n_g = growth_ceiling * profile.demand_n_g_per_dry_g;
    if !radiation_ceiling_dry_g.is_finite()
        || !transpiration_ceiling_dry_g.is_finite()
        || (growth_ceiling > 0.0 && crop_demand_n_g == 0.0)
    {
        return Err(CanopyError::Unrepresentable);
    }

    let nitrogen = advance_soil_nitrogen(
        soil,
        SoilNitrogenInput {
            applied: supply.applied,
            requested_mineralization_n_g: supply.requested_mineralization_n_g,
            potential_mineral_loss_n_g: supply.potential_mineral_loss_n_g,
            crop_demand_n_g,
        },
    )
    .map_err(CanopyError::Soil)?;
    let achieved_dry_g = if nitrogen.crop_uptake_n_g == crop_demand_n_g {
        growth_ceiling
    } else {
        nitrogen.crop_uptake_n_g / profile.demand_n_g_per_dry_g
    };
    let reproductive_dry_g = achieved_dry_g * profile.reproductive_fraction;
    Ok(CanopyGrowth {
        intercepted_fraction,
        radiation_ceiling_dry_g,
        transpiration_ceiling_dry_g,
        vegetative_dry_g: achieved_dry_g - reproductive_dry_g,
        reproductive_dry_g,
        nitrogen,
    })
}
