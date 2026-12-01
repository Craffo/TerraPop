//! Fixed-population support under dated, already delivered food and utilities.

use std::{error::Error, fmt};

use crate::nutrition::RationPolicy;
use crate::nutrition::pantry::{
    PantryError, PantryFood, PantryInput, PantryStock, PantryStockPlan,
    plan_pantry_meal_allowing_roundoff,
};
use crate::represents_movement;
use crate::storage::perishable::PerishableBatch;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SupportNeeds {
    pub energy_kcal_per_person: f64,
    pub protein_kg_per_person: f64,
    pub heat_mj_per_person: f64,
    pub water_litres_per_person: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Utilities {
    /// Usable heat delivered during this day.
    pub heat_mj: f64,
    /// Potable water delivered during this day.
    pub water_litres: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoodComposition {
    pub energy_kcal_per_kg: f64,
    pub protein_kg_per_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SupportMenu {
    pub supplements: [Option<FoodComposition>; 2],
    pub staples: [Option<FoodComposition>; 2],
    pub policy: RationPolicy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoodPosition {
    FirstSupplement,
    SecondSupplement,
    FirstStaple,
    SecondStaple,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdibleProvision {
    pub position: FoodPosition,
    /// Expiry is inclusive at the close numbered from day one.
    pub batch: PerishableBatch,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProvisionDay {
    pub local_food: Vec<EdibleProvision>,
    pub imported_food: Vec<EdibleProvision>,
    pub local_utilities: Utilities,
    pub imported_utilities: Utilities,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SupportInput<'a> {
    pub needs: SupportNeeds,
    pub menu: SupportMenu,
    /// Accessible edible stocks at the boundary, with any seed and protected
    /// operating reserves already excluded.
    pub opening_reserves: &'a [EdibleProvision],
    /// Days in order, starting at day one. Upstream production and logistics
    /// have already admitted the quantities recorded here.
    pub days: &'a [ProvisionDay],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FoodBalance {
    pub received_wet_kg: f64,
    pub served_wet_kg: f64,
    pub expired_wet_kg: f64,
    pub closing_wet_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shortage {
    pub day: u64,
    /// Energy and protein use eight binary64 epsilons of their daily demand
    /// as the rounding tolerance for the ordered meal receipts.
    pub energy_kcal: f64,
    pub protein_kg: f64,
    pub heat_mj: f64,
    pub water_litres: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SupportReplay {
    pub first_shortage: Option<Shortage>,
    pub days_with_shortage: usize,
    /// Local, imported, and opening reserve, in that order. Served mass uses
    /// the represented pantry stock debit.
    pub food: [FoodBalance; 3],
    pub imported_utilities_used: Utilities,
    /// All days met the selected needs and the pantry opened and closed empty.
    /// Exactly repeating the delivered schedule would repeat its results.
    /// Upstream feasibility and renewability belong to the supplied scenario.
    pub repeatable_empty_boundary: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SupportCandidate {
    pub occupants: u32,
    pub local: SupportReplay,
    pub with_imports: SupportReplay,
    pub with_opening_reserve: SupportReplay,
    pub with_imports_and_reserve: SupportReplay,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityError {
    Input,
    Pantry(PantryError),
    Unrepresentable,
}

impl fmt::Display for CapacityError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input => {
                out.write_str("support needs and deliveries must be valid in a nonempty horizon")
            }
            Self::Pantry(error) => error.fmt(out),
            Self::Unrepresentable => {
                out.write_str("support inventory or utility flow cannot be represented")
            }
        }
    }
}

impl Error for CapacityError {}

/// Replay each supplied headcount under the same delivered capacities and
/// ration policy. A ration policy can make feasible counts nonmonotone.
pub fn assess_support(
    input: SupportInput<'_>,
    occupants: &[u32],
) -> Result<Vec<SupportCandidate>, CapacityError> {
    let SupportNeeds {
        energy_kcal_per_person,
        protein_kg_per_person,
        heat_mj_per_person,
        water_litres_per_person,
    } = input.needs;
    let per_person = [
        energy_kcal_per_person,
        protein_kg_per_person,
        heat_mj_per_person,
        water_litres_per_person,
    ];
    let [a, b] = input.menu.supplements;
    let [c, d] = input.menu.staples;
    let menu = [a, b, c, d];
    if input.days.is_empty()
        || occupants.is_empty()
        || !per_person.into_iter().all(valid)
        || per_person == [0.0; 4]
    {
        return Err(CapacityError::Input);
    }
    let is_edible =
        |item: &EdibleProvision| menu[item.position as usize].is_some() && valid(item.batch.wet_kg);
    if !input.opening_reserves.iter().all(is_edible)
        || input.days.iter().any(|day| {
            !day.local_food
                .iter()
                .chain(&day.imported_food)
                .all(is_edible)
                || ![
                    day.local_utilities.heat_mj,
                    day.local_utilities.water_litres,
                    day.imported_utilities.heat_mj,
                    day.imported_utilities.water_litres,
                ]
                .into_iter()
                .all(valid)
        })
    {
        return Err(CapacityError::Input);
    }
    occupants
        .iter()
        .map(|&occupants| {
            let demand = per_person.map(|amount| amount * f64::from(occupants));
            if !demand.into_iter().all(valid) {
                return Err(CapacityError::Unrepresentable);
            }
            Ok(SupportCandidate {
                occupants,
                local: replay(input, menu, demand, false, false)?,
                with_imports: replay(input, menu, demand, true, false)?,
                with_opening_reserve: replay(input, menu, demand, false, true)?,
                with_imports_and_reserve: replay(input, menu, demand, true, true)?,
            })
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Source {
    Local,
    Imported,
    Reserve,
}

#[derive(Clone, Copy)]
struct HeldFood {
    batch: PerishableBatch,
    source: Source,
}

fn replay(
    input: SupportInput<'_>,
    menu: [Option<FoodComposition>; 4],
    demand: [f64; 4],
    imports: bool,
    reserves: bool,
) -> Result<SupportReplay, CapacityError> {
    let [energy, protein, heat, water] = demand;
    let mut stocks: [Vec<HeldFood>; 4] = std::array::from_fn(|_| Vec::new());
    let mut result = SupportReplay {
        first_shortage: None,
        days_with_shortage: 0,
        food: [FoodBalance::default(); 3],
        imported_utilities_used: Utilities::default(),
        repeatable_empty_boundary: false,
    };
    if reserves {
        admit(
            &mut stocks,
            &mut result.food,
            input.opening_reserves,
            Source::Reserve,
        )?;
    }
    let empty_opening = stocks.iter().all(Vec::is_empty);
    for (index, provision) in input.days.iter().enumerate() {
        let day = u64::try_from(index)
            .ok()
            .and_then(|index| index.checked_add(1))
            .ok_or(CapacityError::Unrepresentable)?;
        admit(
            &mut stocks,
            &mut result.food,
            &provision.local_food,
            Source::Local,
        )?;
        if imports {
            admit(
                &mut stocks,
                &mut result.food,
                &provision.imported_food,
                Source::Imported,
            )?;
        }
        let batches: [Vec<_>; 4] =
            std::array::from_fn(|slot| stocks[slot].iter().map(|item| item.batch).collect());
        let [a, b, c, d] = std::array::from_fn(|slot| {
            menu[slot].map(|composition| PantryFood {
                stock: PantryStock::Dated(batches[slot].as_slice()),
                energy_kcal_per_kg: composition.energy_kcal_per_kg,
                protein_kg_per_kg: composition.protein_kg_per_kg,
            })
        });
        let plan = plan_pantry_meal_allowing_roundoff(
            PantryInput {
                expiry_through_tick: day,
                energy_needed_kcal: energy,
                protein_needed_kg: protein,
                supplements: [a, b],
                staples: [c, d],
            },
            input.menu.policy,
        )
        .map_err(CapacityError::Pantry)?;
        for (stock, opening_plan) in stocks
            .iter_mut()
            .zip(plan.supplements.into_iter().chain(plan.staples))
        {
            if let Some(closing) = opening_plan {
                apply_pantry(stock, closing, &mut result.food)?;
            }
        }
        let heat_gap = (heat - provision.local_utilities.heat_mj).max(0.0);
        let water_gap = (water - provision.local_utilities.water_litres).max(0.0);
        let imported = if imports {
            provision.imported_utilities
        } else {
            Utilities::default()
        };
        let heat_used = heat_gap.min(imported.heat_mj);
        let water_used = water_gap.min(imported.water_litres);
        post(&mut result.imported_utilities_used.heat_mj, heat_used)?;
        post(&mut result.imported_utilities_used.water_litres, water_used)?;
        let shortage = Shortage {
            day,
            energy_kcal: significant_gap(plan.allocation.unmet_energy_kcal, energy),
            protein_kg: significant_gap(plan.allocation.unmet_protein_kg, protein),
            heat_mj: heat_gap - heat_used,
            water_litres: water_gap - water_used,
        };
        if [
            shortage.energy_kcal,
            shortage.protein_kg,
            shortage.heat_mj,
            shortage.water_litres,
        ] != [0.0; 4]
        {
            result.days_with_shortage += 1;
            result.first_shortage.get_or_insert(shortage);
        }
    }
    for item in stocks.iter().flatten() {
        post(
            &mut result.food[item.source as usize].closing_wet_kg,
            item.batch.wet_kg,
        )?;
    }
    for flow in result.food {
        if !represents_movement(
            flow.served_wet_kg + flow.expired_wet_kg + flow.closing_wet_kg,
            flow.received_wet_kg,
        ) {
            return Err(CapacityError::Unrepresentable);
        }
    }
    result.repeatable_empty_boundary =
        empty_opening && result.first_shortage.is_none() && stocks.iter().all(Vec::is_empty);
    Ok(result)
}

fn admit(
    stocks: &mut [Vec<HeldFood>; 4],
    balances: &mut [FoodBalance; 3],
    items: &[EdibleProvision],
    source: Source,
) -> Result<(), CapacityError> {
    for item in items.iter().filter(|item| item.batch.wet_kg > 0.0) {
        let stock = &mut stocks[item.position as usize];
        let index =
            stock.partition_point(|held| held.batch.expires_at_tick <= item.batch.expires_at_tick);
        post(
            &mut balances[source as usize].received_wet_kg,
            item.batch.wet_kg,
        )?;
        stock.insert(
            index,
            HeldFood {
                batch: item.batch,
                source,
            },
        );
    }
    Ok(())
}

fn apply_pantry(
    opening: &mut Vec<HeldFood>,
    plan: PantryStockPlan,
    balances: &mut [FoodBalance; 3],
) -> Result<(), CapacityError> {
    let PantryStock::Dated(remaining) = plan.remaining else {
        return Err(CapacityError::Unrepresentable);
    };
    let removed = opening
        .len()
        .checked_sub(remaining.len())
        .ok_or(CapacityError::Unrepresentable)?;
    let expired = plan.expired.len();
    if expired > removed {
        return Err(CapacityError::Unrepresentable);
    }
    for (index, item) in opening.drain(..removed).enumerate() {
        let balance = &mut balances[item.source as usize];
        let target = if index < expired {
            &mut balance.expired_wet_kg
        } else {
            &mut balance.served_wet_kg
        };
        post(target, item.batch.wet_kg)?;
    }
    if let Some((head, closing)) = opening.first_mut().zip(remaining.first()) {
        let debit = head.batch.wet_kg - closing.wet_kg;
        post(&mut balances[head.source as usize].served_wet_kg, debit)?;
        head.batch = *closing;
    }
    Ok(())
}

fn post(balance: &mut f64, amount: f64) -> Result<(), CapacityError> {
    let next = *balance + amount;
    if !valid(amount) || !next.is_finite() || !represents_movement(next - *balance, amount) {
        return Err(CapacityError::Unrepresentable);
    }
    *balance = next;
    Ok(())
}

fn significant_gap(gap: f64, need: f64) -> f64 {
    if gap > (8.0 * f64::EPSILON) * need {
        gap
    } else {
        0.0
    }
}

fn valid(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
