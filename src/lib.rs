//! Deterministic simulation primitives.
//!
//! Harvest allocation closes the mass balance of a single cleaned batch using
//! a caller-supplied loss fraction, seed deficit, and storage capacity.

pub mod canopy;
pub mod capacity;
pub mod demography;
pub mod energy;
pub mod establishment;
pub mod field;
pub mod food;
pub mod freight;
pub mod household;
pub mod hydrology;
pub mod labour;
pub mod livestock;
pub mod manure;
pub mod nutrition;
pub mod phenology;
pub mod reaping;
pub mod scheduler;
pub mod soil;
pub mod sowing;
pub mod storage;
pub mod trade;
pub mod watermill;
pub mod weather;

use std::{error::Error, fmt};

/// Inputs to split a cleaned batch, measured in kilograms except for the loss fraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HarvestInput {
    /// Cleaned mass entering this allocation.
    pub cleaned_kg: f64,
    /// Fraction of cleaned mass lost before seed is reserved, from 0 to 1.
    pub loss_fraction: f64,
    /// Unfilled seed requirement for this allocation.
    pub seed_needed_kg: f64,
    /// Remaining capacity available for the food portion.
    pub food_room_kg: f64,
}

/// The four destinations of the cleaned batch, in kilograms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HarvestAllocation {
    /// Handling loss before reserving seed.
    pub handling_loss_kg: f64,
    /// Available mass reserved toward the seed requirement.
    pub reserved_seed_kg: f64,
    /// Food mass accepted within the supplied capacity.
    pub stored_food_kg: f64,
    /// Edible mass for which there is no capacity.
    pub overflow_kg: f64,
}

/// The first invalid input in declaration order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HarvestError {
    CleanedMass,
    LossFraction,
    SeedNeed,
    FoodRoom,
}

impl fmt::Display for HarvestError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::CleanedMass => "cleaned mass must be finite and nonnegative",
            Self::LossFraction => "loss fraction must be in [0, 1]",
            Self::SeedNeed => "seed need must be finite and nonnegative",
            Self::FoodRoom => "food room must be finite and nonnegative",
        })
    }
}

impl Error for HarvestError {}

/// Allocate cleaned mass in order: handling loss, seed, food, overflow.
///
/// Mass inputs must be finite and nonnegative and the loss fraction must be in
/// `[0, 1]`. The result conserves mass to floating-point rounding. The caller
/// decides how to account for overflow and when to apply the returned allocation.
pub fn allocate_harvest(input: HarvestInput) -> Result<HarvestAllocation, HarvestError> {
    let cleaned = nonnegative_mass(input.cleaned_kg, HarvestError::CleanedMass)?;
    if !(0.0..=1.0).contains(&input.loss_fraction) {
        return Err(HarvestError::LossFraction);
    }
    let seed_needed = nonnegative_mass(input.seed_needed_kg, HarvestError::SeedNeed)?;
    let food_room = nonnegative_mass(input.food_room_kg, HarvestError::FoodRoom)?;

    let handling_loss = cleaned * input.loss_fraction;
    let available = cleaned - handling_loss;
    let reserved_seed = available.min(seed_needed);
    let food = available - reserved_seed;
    let stored_food = food.min(food_room);

    Ok(HarvestAllocation {
        handling_loss_kg: handling_loss,
        reserved_seed_kg: reserved_seed,
        stored_food_kg: stored_food,
        overflow_kg: food - stored_food,
    })
}

fn nonnegative_mass(value: f64, error: HarvestError) -> Result<f64, HarvestError> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(error)
    }
}

/// Bound the relative discrepancy between a posted balance and its receipt.
fn represents_movement(represented: f64, requested: f64) -> bool {
    (represented - requested).abs() <= 1e-6 * requested
}
