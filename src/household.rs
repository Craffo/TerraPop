//! Household coverage from resolved supplies and a caller-defined migration policy.

use std::{error::Error, fmt};

/// Amounts needed or served at a single household closing boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Nutrients {
    pub energy_kcal: f64,
    pub protein_kg: f64,
    pub heat_mj: f64,
}

/// Resolved supply and population state before the day's transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HouseholdInput {
    pub needs: Nutrients,
    pub served: Nutrients,
    pub occupants: u32,
    pub housing_capacity: u32,
    pub supplied_days: u32,
    pub shortage_days: u32,
}

/// Numerical tolerance and scenario rules. A host supplies all values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HouseholdPolicy {
    /// Denominators at or below this tolerance count as no demand.
    pub demand_epsilon: f64,
    /// Both food and heat must reach this fraction to count as supplied.
    pub coverage_floor: f64,
    /// Review migration at each multiple of this many consecutive days.
    pub migration_interval_days: u32,
}

/// A stateless proposal. Apply at most once to the supplied closing boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HouseholdDecision {
    pub food_coverage: f64,
    pub heat_coverage: f64,
    pub supplied: bool,
    pub supplied_days: u32,
    pub shortage_days: u32,
    /// One arrival, one departure, or no population change.
    pub migration: i32,
    pub shortage_started: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HouseholdError {
    Needs,
    Served,
    Policy,
    CounterOverflow,
}

impl fmt::Display for HouseholdError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Needs => "household needs must be finite and nonnegative",
            Self::Served => "served quantities must be finite and nonnegative",
            Self::Policy => "household policy thresholds or migration interval are invalid",
            Self::CounterOverflow => "household day counter cannot advance",
        })
    }
}

impl Error for HouseholdError {}

/// Evaluate coverage and propose the daily migration and consecutive-day counters.
///
/// Food coverage uses the lower of energy and protein. Coverage caps at one.
/// An empty settlement retains its counters and never proposes migration.
pub fn decide_household(
    input: HouseholdInput,
    policy: HouseholdPolicy,
) -> Result<HouseholdDecision, HouseholdError> {
    if !valid_quantities(input.needs) {
        return Err(HouseholdError::Needs);
    }
    if !valid_quantities(input.served) {
        return Err(HouseholdError::Served);
    }
    if !policy.demand_epsilon.is_finite()
        || policy.demand_epsilon < 0.0
        || !(0.0..=1.0).contains(&policy.coverage_floor)
        || policy.migration_interval_days == 0
    {
        return Err(HouseholdError::Policy);
    }

    let ratio = |served, need| {
        if need <= policy.demand_epsilon {
            1.0
        } else {
            served / need
        }
    };
    let food_coverage = ratio(input.served.energy_kcal, input.needs.energy_kcal)
        .min(ratio(input.served.protein_kg, input.needs.protein_kg))
        .min(1.0);
    let heat_coverage = ratio(input.served.heat_mj, input.needs.heat_mj).min(1.0);
    let supplied = food_coverage >= policy.coverage_floor && heat_coverage >= policy.coverage_floor;
    let mut result = HouseholdDecision {
        food_coverage,
        heat_coverage,
        supplied,
        supplied_days: input.supplied_days,
        shortage_days: input.shortage_days,
        migration: 0,
        shortage_started: false,
    };

    if input.occupants == 0 {
        return Ok(result);
    }
    let next_day = |days: u32| days.checked_add(1).ok_or(HouseholdError::CounterOverflow);
    let interval = policy.migration_interval_days;
    if supplied {
        result.supplied_days = next_day(input.supplied_days)?;
        result.shortage_days = 0;
        if result.supplied_days % interval == 0 && input.occupants < input.housing_capacity {
            result.migration = 1;
        }
    } else {
        result.supplied_days = 0;
        result.shortage_days = next_day(input.shortage_days)?;
        result.shortage_started = result.shortage_days == 1;
        if result.shortage_days % interval == 0 {
            result.migration = -1;
        }
    }
    Ok(result)
}

fn valid_quantities(value: Nutrients) -> bool {
    [value.energy_kcal, value.protein_kg, value.heat_mj]
        .into_iter()
        .all(|quantity| quantity.is_finite() && quantity >= 0.0)
}
