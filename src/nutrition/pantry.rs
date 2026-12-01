//! Detached expiry and food debits for the established household ration order.

use std::{error::Error, fmt};

use crate::{
    represents_movement,
    storage::{
        StorageError,
        perishable::{PerishableBatch, plan_perishable_prefix, plan_perishable_prefix_with_roundoff},
    },
};

use super::{
    RationAllocation, RationError, RationPolicy, RationSequence, Serving, ServingReceipt,
    nonnegative,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PantryStock<B> {
    /// Cohorts in nondecreasing expiry order. Equal deadlines retain input order.
    Dated(B),
    Bulk {
        total_wet_kg: f64,
        /// A subset of the total excluded from every serving.
        protected_wet_kg: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PantryFood<'a> {
    pub stock: PantryStock<&'a [PerishableBatch]>,
    pub energy_kcal_per_kg: f64,
    pub protein_kg_per_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PantryInput<'a> {
    /// Expire all dated stock with deadlines at or before this tick.
    pub expiry_through_tick: u64,
    pub energy_needed_kcal: f64,
    pub protein_needed_kg: f64,
    /// Each populated role represents a distinct host stock.
    pub supplements: [Option<PantryFood<'a>>; 2],
    /// The first stock is shared by the first staple serving and its top-up.
    pub staples: [Option<PantryFood<'a>>; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct PantryServing {
    pub serving: Serving,
    /// The sequence's request before any stock limit for this serving.
    pub energy_limit_kcal: f64,
    /// The stock ledger's edible debit and its corresponding nutrients.
    pub receipt: ServingReceipt,
    /// Empty for a bulk serving or for a serving that withdrew no food.
    pub dated_withdrawals: Vec<PerishableBatch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PantryStockPlan {
    pub expired: Vec<PerishableBatch>,
    pub expired_wet_kg: f64,
    /// Dated stock keeps the surviving ordered suffix, with at most its first
    /// batch partially consumed. A caller can retain identities by suffix index.
    pub remaining: PantryStock<Vec<PerishableBatch>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PantryMealPlan {
    pub servings: [PantryServing; 5],
    pub allocation: RationAllocation,
    pub supplements: [Option<PantryStockPlan>; 2],
    pub staples: [Option<PantryStockPlan>; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PantryError {
    Stock,
    Storage(StorageError),
    Ration(RationError),
    Unrepresentable,
}

impl fmt::Display for PantryError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stock => out.write_str("invalid pantry stock, protected mass or composition"),
            Self::Storage(error) => error.fmt(out),
            Self::Ration(error) => error.fmt(out),
            Self::Unrepresentable => out.write_str("pantry debit cannot be represented in stock"),
        }
    }
}

impl Error for PantryError {}

/// Validate the opening pantry and plan one meal, including expiry for unused
/// ingredients. Apply the result once against the same opening stocks.
pub fn plan_pantry_meal(
    input: PantryInput<'_>,
    policy: RationPolicy,
) -> Result<PantryMealPlan, PantryError> {
    plan_meal(input, policy, 0.0)
}

pub(crate) fn plan_pantry_meal_allowing_roundoff(
    input: PantryInput<'_>,
    policy: RationPolicy,
) -> Result<PantryMealPlan, PantryError> {
    plan_meal(input, policy, 8.0 * f64::EPSILON)
}

fn plan_meal(
    input: PantryInput<'_>,
    policy: RationPolicy,
    roundoff_fraction: f64,
) -> Result<PantryMealPlan, PantryError> {
    let mut sequence =
        RationSequence::new(input.energy_needed_kcal, input.protein_needed_kg, policy)
            .map_err(PantryError::Ration)?;
    let tick = input.expiry_through_tick;
    let prepare = |food: Option<PantryFood<'_>>| {
        food.map(|ingredient| Position::open(ingredient, tick))
            .transpose()
    };
    let [first_supplement, second_supplement] = input.supplements.map(prepare);
    let [first_staple, second_staple] = input.staples.map(prepare);
    let mut slots = [
        first_supplement?,
        second_supplement?,
        first_staple?,
        second_staple?,
    ];
    let mut next = || {
        let request = sequence.next_request().expect("five ordered servings");
        let slot = match request.serving {
            Serving::FirstSupplement => &mut slots[0],
            Serving::SecondSupplement => &mut slots[1],
            Serving::FirstStaple | Serving::FirstStapleTopUp => &mut slots[2],
            Serving::SecondStaple => &mut slots[3],
        };
        let (receipt, dated_withdrawals) = match slot {
            Some(position) => position.serve(request.energy_limit_kcal, tick, roundoff_fraction)?,
            None => (ServingReceipt::default(), Vec::new()),
        };
        sequence
            .accept(request.serving, receipt)
            .map_err(PantryError::Ration)?;
        Ok(PantryServing {
            serving: request.serving,
            energy_limit_kcal: request.energy_limit_kcal,
            receipt,
            dated_withdrawals,
        })
    };
    let servings = [next()?, next()?, next()?, next()?, next()?];
    let allocation = sequence
        .allocation()
        .map_err(PantryError::Ration)?
        .expect("all serving requests were answered");
    let [
        first_supplement,
        second_supplement,
        first_staple,
        second_staple,
    ] = slots.map(|slot| slot.map(|position| position.stock));
    Ok(PantryMealPlan {
        servings,
        allocation,
        supplements: [first_supplement, second_supplement],
        staples: [first_staple, second_staple],
    })
}

struct Position {
    stock: PantryStockPlan,
    energy_kcal_per_kg: f64,
    protein_kg_per_kg: f64,
}

impl Position {
    fn open(food: PantryFood<'_>, tick: u64) -> Result<Self, PantryError> {
        if !food.energy_kcal_per_kg.is_finite()
            || food.energy_kcal_per_kg <= 0.0
            || !(0.0..=1.0).contains(&food.protein_kg_per_kg)
        {
            return Err(PantryError::Stock);
        }
        let stock = match food.stock {
            PantryStock::Dated(batches) => {
                let expiry =
                    plan_perishable_prefix(batches, tick, 0.0).map_err(PantryError::Storage)?;
                let (expired, remaining) = batches.split_at(expiry.expired);
                PantryStockPlan {
                    expired: expired.to_vec(),
                    expired_wet_kg: expiry.expired_wet_kg,
                    remaining: PantryStock::Dated(remaining.to_vec()),
                }
            }
            PantryStock::Bulk {
                total_wet_kg,
                protected_wet_kg,
            } => {
                if !nonnegative(total_wet_kg)
                    || !nonnegative(protected_wet_kg)
                    || protected_wet_kg > total_wet_kg
                {
                    return Err(PantryError::Stock);
                }
                PantryStockPlan {
                    expired: Vec::new(),
                    expired_wet_kg: 0.0,
                    remaining: PantryStock::Bulk {
                        total_wet_kg,
                        protected_wet_kg,
                    },
                }
            }
        };
        Ok(Self {
            stock,
            energy_kcal_per_kg: food.energy_kcal_per_kg,
            protein_kg_per_kg: food.protein_kg_per_kg,
        })
    }

    fn serve(
        &mut self,
        energy_limit_kcal: f64,
        tick: u64,
        roundoff_fraction: f64,
    ) -> Result<(ServingReceipt, Vec<PerishableBatch>), PantryError> {
        let request = energy_limit_kcal / self.energy_kcal_per_kg;
        if request == 0.0 {
            return Ok((ServingReceipt::default(), Vec::new()));
        }
        let (edible_kg, dated_withdrawals) = match &mut self.stock.remaining {
            PantryStock::Dated(batches) => take_dated(batches, tick, request, roundoff_fraction)?,
            PantryStock::Bulk {
                total_wet_kg,
                protected_wet_kg,
            } => {
                let edible_kg = request.min(*total_wet_kg - *protected_wet_kg);
                // Subtraction at the full edible amount may round below the protected stock.
                let remaining = (*total_wet_kg - edible_kg).max(*protected_wet_kg);
                if !represents_movement(*total_wet_kg - remaining, edible_kg) {
                    return Err(PantryError::Unrepresentable);
                }
                *total_wet_kg = remaining;
                (edible_kg, Vec::new())
            }
        };
        Ok((
            ServingReceipt {
                edible_kg,
                energy_kcal: edible_kg * self.energy_kcal_per_kg,
                protein_kg: edible_kg * self.protein_kg_per_kg,
            },
            dated_withdrawals,
        ))
    }
}

fn take_dated(
    batches: &mut Vec<PerishableBatch>,
    tick: u64,
    request: f64,
    roundoff_fraction: f64,
) -> Result<(f64, Vec<PerishableBatch>), PantryError> {
    // Demand may exceed any representable wet mass for a very low energy density.
    let request = request.min(f64::MAX);
    let plan = plan_perishable_prefix_with_roundoff(batches, tick, request, roundoff_fraction * request)
        .map_err(PantryError::Storage)?;
    debug_assert_eq!(plan.expired, 0, "expiry was applied before serving");
    let partial = if let Some(partial) = plan.partial {
        let batch = &mut batches[plan.depleted];
        if !represents_movement(
            batch.wet_kg - partial.remaining_wet_kg,
            partial.withdrawn_wet_kg,
        ) {
            return Err(PantryError::Unrepresentable);
        }
        let withdrawal = PerishableBatch {
            wet_kg: partial.withdrawn_wet_kg,
            ..*batch
        };
        batch.wet_kg = partial.remaining_wet_kg;
        Some(withdrawal)
    } else {
        None
    };
    let withdrawn = batches
        .drain(..plan.depleted)
        .filter(|batch| batch.wet_kg > 0.0)
        .chain(partial)
        .collect();
    Ok((plan.withdrawn_wet_kg, withdrawn))
}
