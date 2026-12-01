//! A bounded field-level nitrogen ledger for observed or scenario-supplied flows.

use std::{error::Error, fmt};

use crate::represents_movement;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SoilNitrogen {
    pub mineral_n_g: f64,
    /// Nitrogen unavailable to crop uptake until an explicit transfer.
    pub other_n_g: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SoilNitrogenInput {
    pub applied: SoilNitrogen,
    /// Resolved by the caller for this field and period, bounded by `other_n_g`.
    pub requested_mineralization_n_g: f64,
    pub potential_mineral_loss_n_g: f64,
    pub crop_demand_n_g: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoilNitrogenBalance {
    pub closing: SoilNitrogen,
    pub mineralized_n_g: f64,
    pub mineral_loss_n_g: f64,
    pub crop_uptake_n_g: f64,
    pub unmet_crop_n_g: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SoilNitrogenError {
    Input,
    Unrepresentable,
}

impl fmt::Display for SoilNitrogenError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Input => "soil nitrogen stocks and requests must be finite and nonnegative",
            Self::Unrepresentable => "a nitrogen movement cannot be represented in the field stock",
        })
    }
}

impl Error for SoilNitrogenError {}

/// Apply delivered amendments, resolve mineralization, then post mineral loss
/// before plant uptake. The caller supplies the actual field inputs and time
/// basis. Apply the result once. Uptake reports nitrogen, rather than yield.
/// A stock movement must resolve to within one part per million of the
/// requested debit or credit at the scale of that stock.
pub fn advance_soil_nitrogen(
    opening: SoilNitrogen, step: SoilNitrogenInput,
) -> Result<SoilNitrogenBalance, SoilNitrogenError> {
    if ![
        opening.mineral_n_g, opening.other_n_g, step.applied.mineral_n_g,
        step.applied.other_n_g, step.requested_mineralization_n_g,
        step.potential_mineral_loss_n_g, step.crop_demand_n_g,
    ].into_iter().all(|quantity| quantity.is_finite() && quantity >= 0.0) {
        return Err(SoilNitrogenError::Input);
    }
    let mut mineral = add(opening.mineral_n_g, step.applied.mineral_n_g)?;
    let mut other = add(opening.other_n_g, step.applied.other_n_g)?;
    let mineralized_n_g = take(&mut other, step.requested_mineralization_n_g)?;
    mineral = add(mineral, mineralized_n_g)?;
    let mineral_loss_n_g = take(&mut mineral, step.potential_mineral_loss_n_g)?;
    let crop_uptake_n_g = take(&mut mineral, step.crop_demand_n_g)?;
    Ok(SoilNitrogenBalance {
        closing: SoilNitrogen { mineral_n_g: mineral, other_n_g: other },
        mineralized_n_g, mineral_loss_n_g, crop_uptake_n_g,
        unmet_crop_n_g: step.crop_demand_n_g - crop_uptake_n_g,
    })
}

fn add(stock: f64, amount: f64) -> Result<f64, SoilNitrogenError> {
    let after = stock + amount;
    if !after.is_finite() || !represents_movement(after - stock, amount) {
        return Err(SoilNitrogenError::Unrepresentable);
    }
    Ok(after)
}

fn take(stock: &mut f64, requested: f64) -> Result<f64, SoilNitrogenError> {
    let taken = requested.min(*stock);
    let after = *stock - taken;
    if !represents_movement(*stock - after, taken) {
        return Err(SoilNitrogenError::Unrepresentable);
    }
    *stock = after;
    Ok(taken)
}
