//! Competing human food and livestock feed withdrawals from finite farm stocks.

use std::{collections::{BTreeMap, BTreeSet}, error::Error, fmt};

use crate::storage::{
    GrainLot, LotMovement, StorageError, WithdrawalPlan, WithdrawalPurpose,
    plan_dry_food_withdrawal, plan_grain_withdrawal,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AllocationPriority {
    FoodFirst,
    FeedFirst,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FeedTarget {
    pub dry_kg_per_head_day: f64,
    /// Declared metabolizable energy. An absent value remains unknown.
    pub me_mj_per_dry_kg: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeedOffer {
    /// Identifies one eligible feed pool separate from the shared grain stock.
    pub id: u64,
    pub available_dry_kg: f64,
    pub target: FeedTarget,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnergyTargets {
    pub maintenance_mj_per_head_day: f64,
    pub production_mj_per_head_day: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixedFarmRequest<'a> {
    pub as_of_day: u32,
    pub animal_count: u32,
    pub duration_days: f64,
    pub food_request_wet_kg: f64,
    pub grain_feed: FeedTarget,
    /// Only these food-grade lots can supply this animal ration.
    pub eligible_feed_grain_ids: &'a [u64],
    pub energy_targets: Option<EnergyTargets>,
    pub priority: AllocationPriority,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeedWithdrawal {
    pub pool_id: u64,
    pub dry_kg_taken: f64,
    pub dry_kg_remaining: f64,
    pub unmet_dry_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnergyAllocation {
    pub maintenance_supplied_mj: f64,
    pub maintenance_unmet_mj: f64,
    pub production_supplied_mj: f64,
    pub production_unmet_mj: f64,
    pub unused_mj: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MixedFarmPlan {
    pub food: WithdrawalPlan,
    pub grain_feed: Vec<LotMovement>,
    pub grain_feed_unmet_dry_kg: f64,
    pub remaining_grain: Vec<GrainLot>,
    pub alternative_feed: Vec<FeedWithdrawal>,
    pub feed_energy_mj: Option<f64>,
    pub energy: Option<EnergyAllocation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MixedFarmError {
    Input,
    DuplicateFeed(u64),
    Storage(StorageError),
}

impl fmt::Display for MixedFarmError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input => out.write_str("feed, time and energy inputs must be finite and nonnegative"),
            Self::DuplicateFeed(id) => write!(out, "duplicate eligible feed pool {id}"),
            Self::Storage(error) => error.fmt(out),
        }
    }
}

impl Error for MixedFarmError {}

impl From<StorageError> for MixedFarmError {
    fn from(error: StorageError) -> Self {
        Self::Storage(error)
    }
}

/// Plan both consumers from one opening stock. Each feed target is selected
/// by the caller for the animal group and feeding stage. Alternative feeds do
/// not substitute for each other. Food and grain feed exclude every seed lot.
/// Apply the resulting balances once to the state used to build the plan.
pub fn plan_mixed_farm(
    grain: &[GrainLot], other_feed: &[FeedOffer], request: MixedFarmRequest<'_>,
) -> Result<MixedFarmPlan, MixedFarmError> {
    if !nonnegative(request.duration_days) || !nonnegative(request.food_request_wet_kg) {
        return Err(MixedFarmError::Input);
    }
    let head_days = scaled(request.duration_days, f64::from(request.animal_count))?;
    let grain_demand = feed_demand(request.grain_feed, head_days)?;
    let energy_demands = request.energy_targets.map(|daily| {
        Ok::<_, MixedFarmError>((
            scaled(daily.maintenance_mj_per_head_day, head_days)?,
            scaled(daily.production_mj_per_head_day, head_days)?,
        ))
    }).transpose()?;

    let mut feed_energy_mj = Some(0.0);
    let mut feed_pool_ids = BTreeSet::new();
    let mut alternative_feed = Vec::with_capacity(other_feed.len());
    for offer in other_feed {
        if !feed_pool_ids.insert(offer.id) {
            return Err(MixedFarmError::DuplicateFeed(offer.id));
        }
        if !nonnegative(offer.available_dry_kg) {
            return Err(MixedFarmError::Input);
        }
        let requested = feed_demand(offer.target, head_days)?;
        let proposed = requested.min(offer.available_dry_kg);
        let remaining = offer.available_dry_kg - proposed;
        let taken = if remaining < offer.available_dry_kg { proposed } else { 0.0 };
        add_energy(&mut feed_energy_mj, taken, offer.target.me_mj_per_dry_kg)?;
        alternative_feed.push(FeedWithdrawal {
            pool_id: offer.id, dry_kg_taken: taken,
            dry_kg_remaining: remaining, unmet_dry_kg: requested - taken,
        });
    }

    let lot_indices: BTreeMap<_, _> = grain.iter().enumerate().map(|(index, lot)| (lot.id, index)).collect();
    let apply = |grain: &mut [GrainLot], movements: &[LotMovement]| {
        for movement in movements {
            grain[lot_indices[&movement.lot_id]].mass = movement.withdrawal.remaining;
        }
    };
    let take_food = |grain: &mut [GrainLot]| -> Result<_, StorageError> {
        let plan = plan_grain_withdrawal(grain, WithdrawalPurpose::Food, request.as_of_day, request.food_request_wet_kg)?;
        apply(grain, &plan.movements);
        Ok(plan)
    };
    let eligible_ids = request.eligible_feed_grain_ids.iter().copied().collect();
    let take_grain_feed = |grain: &mut [GrainLot]| -> Result<_, StorageError> {
        let plan = plan_dry_food_withdrawal(grain, request.as_of_day, grain_demand, &eligible_ids)?;
        apply(grain, &plan.0);
        Ok(plan)
    };
    let mut remaining_grain = grain.to_vec();
    let (food, (grain_feed, grain_feed_unmet_dry_kg)) = match request.priority {
        AllocationPriority::FoodFirst => {
            let food = take_food(&mut remaining_grain)?;
            (food, take_grain_feed(&mut remaining_grain)?)
        }
        AllocationPriority::FeedFirst => {
            let feed = take_grain_feed(&mut remaining_grain)?;
            (take_food(&mut remaining_grain)?, feed)
        }
    };
    for movement in &grain_feed {
        add_energy(&mut feed_energy_mj, movement.withdrawal.withdrawn.dry_kg(), request.grain_feed.me_mj_per_dry_kg)?;
    }
    let energy = feed_energy_mj.zip(energy_demands).map(|(available, (maintenance, production))| {
        let maintenance_supplied_mj = available.min(maintenance);
        let remaining = available - maintenance_supplied_mj;
        let production_supplied_mj = remaining.min(production);
        EnergyAllocation {
            maintenance_supplied_mj, maintenance_unmet_mj: maintenance - maintenance_supplied_mj,
            production_supplied_mj, production_unmet_mj: production - production_supplied_mj,
            unused_mj: remaining - production_supplied_mj,
        }
    });
    Ok(MixedFarmPlan { food, grain_feed, grain_feed_unmet_dry_kg, remaining_grain, alternative_feed, feed_energy_mj, energy })
}

fn feed_demand(target: FeedTarget, head_days: f64) -> Result<f64, MixedFarmError> {
    if target.me_mj_per_dry_kg.is_some_and(|density| !nonnegative(density)) {
        return Err(MixedFarmError::Input);
    }
    scaled(target.dry_kg_per_head_day, head_days)
}

fn add_energy(total: &mut Option<f64>, dry_kg: f64, density: Option<f64>) -> Result<(), MixedFarmError> {
    if dry_kg == 0.0 {
        return Ok(());
    }
    if let Some(density) = density {
        let supplied = scaled(density, dry_kg)?;
        if let Some(total) = total {
            *total += supplied;
            if !total.is_finite() {
                return Err(MixedFarmError::Input);
            }
        }
    } else {
        *total = None;
    }
    Ok(())
}

fn scaled(rate: f64, factor: f64) -> Result<f64, MixedFarmError> {
    let value = rate * factor;
    if nonnegative(rate) && nonnegative(value) { Ok(value) } else { Err(MixedFarmError::Input) }
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
