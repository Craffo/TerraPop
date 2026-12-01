//! Resolved wet-mass allocations for grain milling and bread baking.

use std::{error::Error, fmt};

pub mod cleaning;

/// Stocks, work limits and unreserved output room in kg. Yields are mass ratios.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MillingInput {
    pub grain_kg: f64,
    pub work_grain_kg: f64,
    pub meal_room_kg: f64,
    pub bran_room_kg: f64,
    pub meal_per_grain: f64,
    pub dust_fraction: f64,
    pub wholemeal: bool,
}

/// Requested grain and its partition after available stock is applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MillingAllocation {
    pub grain_request_kg: f64,
    pub grain_used_kg: f64,
    pub meal_kg: f64,
    pub bran_kg: f64,
    pub residue_kg: f64,
}

/// Resolved stocks, work limit, unreserved bread room and recipe mass ratios.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakingInput {
    pub flour_kg: f64,
    pub wholemeal_kg: f64,
    pub fuel_kg: f64,
    pub bread_room_kg: f64,
    pub work_meal_kg: f64,
    pub bread_per_meal: f64,
    pub fuel_per_bread: f64,
    pub water_per_meal: f64,
}

/// Meal withdrawal follows flour first, then wholemeal. Fuel is a separate energy input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakingAllocation {
    pub meal_request_kg: f64,
    pub flour_used_kg: f64,
    pub wholemeal_used_kg: f64,
    pub bread_kg: f64,
    pub water_kg: f64,
    pub fuel_request_kg: f64,
    pub fuel_used_kg: f64,
    pub residue_kg: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoodTransformationError {
    StockOrWork,
    Recipe,
    Batch,
}

impl fmt::Display for FoodTransformationError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::StockOrWork => "stocks, work limits and output space must be finite and nonnegative",
            Self::Recipe => "recipe ratios must be finite and physically consistent",
            Self::Batch => "batch exceeds representable mass",
        })
    }
}

impl Error for FoodTransformationError {}

/// Allocate meal and any storable bran. Dust and unstored bran remain in residues.
pub fn allocate_milling(i: MillingInput) -> Result<MillingAllocation, FoodTransformationError> {
    stocks([i.grain_kg, i.work_grain_kg, i.meal_room_kg, i.bran_room_kg])?;
    if !(0.0..=1.0).contains(&i.dust_fraction)
        || !positive(i.meal_per_grain)
        || i.meal_per_grain > 1.0 - i.dust_fraction
    {
        return Err(FoodTransformationError::Recipe);
    }

    let grain_request_kg = i.work_grain_kg.min(i.meal_room_kg / i.meal_per_grain);
    let grain_used_kg = grain_request_kg.min(i.grain_kg).max(0.0);
    let meal_kg = grain_used_kg * i.meal_per_grain;
    let bran_kg = if i.wholemeal {
        0.0
    } else {
        (grain_used_kg * (1.0 - i.dust_fraction) - meal_kg).min(i.bran_room_kg)
    };
    let residue_kg = (grain_used_kg - meal_kg - bran_kg).max(0.0);
    Ok(MillingAllocation { grain_request_kg, grain_used_kg, meal_kg, bran_kg, residue_kg })
}

/// Allocate bread, water input, oven fuel and wet residue for the same batch.
pub fn allocate_baking(i: BakingInput) -> Result<BakingAllocation, FoodTransformationError> {
    stocks([i.flour_kg, i.wholemeal_kg, i.fuel_kg, i.bread_room_kg, i.work_meal_kg])?;
    let fuel_per_meal = i.fuel_per_bread * i.bread_per_meal;
    let wet_per_meal = 1.0 + i.water_per_meal;
    if !positive(i.bread_per_meal)
        || !positive(i.fuel_per_bread)
        || !positive(fuel_per_meal)
        || !i.water_per_meal.is_finite()
        || i.water_per_meal < 0.0
        || i.bread_per_meal > wet_per_meal
    {
        return Err(FoodTransformationError::Recipe);
    }

    let meal_request_kg = i.work_meal_kg.min((i.bread_room_kg / i.bread_per_meal).min(i.fuel_kg / fuel_per_meal));
    let flour_used_kg = meal_request_kg.min(i.flour_kg).max(0.0);
    let wholemeal_used_kg = (meal_request_kg - flour_used_kg).min(i.wholemeal_kg).max(0.0);
    let meal_kg = flour_used_kg + wholemeal_used_kg;
    let bread_kg = meal_kg * i.bread_per_meal;
    let water_kg = meal_kg * i.water_per_meal;
    let fuel_request_kg = bread_kg * i.fuel_per_bread;
    let fuel_used_kg = fuel_request_kg.min(i.fuel_kg).max(0.0);
    let residue_kg = (meal_kg + water_kg) - bread_kg;
    if [bread_kg, water_kg, fuel_request_kg, residue_kg].iter().any(|value| !value.is_finite()) {
        return Err(FoodTransformationError::Batch);
    }
    Ok(BakingAllocation {
        meal_request_kg, flour_used_kg, wholemeal_used_kg, bread_kg, water_kg,
        fuel_request_kg, fuel_used_kg, residue_kg,
    })
}

fn stocks<const N: usize>(values: [f64; N]) -> Result<(), FoodTransformationError> {
    if values.iter().all(|value| value.is_finite() && *value >= 0.0) {
        Ok(())
    } else {
        Err(FoodTransformationError::StockOrWork)
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
