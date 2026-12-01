//! Deterministic annual expected counts by age in completed years.

use std::{error::Error, fmt};

pub mod life_table;

pub const MODEL_VERSION: u16 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct AgePopulation {
    pub model_version: u16,
    pub year: u32,
    /// The last age bin is open-ended.
    pub age_counts: Vec<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnnualRates {
    pub death_probability: f64,
    pub births_per_person_year: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AgeMigration {
    pub arrivals: f64,
    pub departures: f64,
}

impl AgeMigration {
    fn balance(self, resident: f64, age: usize) -> Result<f64, PopulationError> {
        if !nonnegative(self.arrivals) || !nonnegative(self.departures) {
            return Err(PopulationError::InvalidValue { age });
        }
        if self.departures > resident {
            return Err(PopulationError::TooFewResidents { age });
        }
        Ok((resident - self.departures) + self.arrivals)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PopulationChange {
    pub after: AgePopulation,
    pub deaths_by_opening_age: Vec<f64>,
    pub births: f64,
    /// Deaths among this year's births before the annual close.
    pub newborn_deaths: f64,
    pub arrivals: f64,
    pub departures: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SexPopulation {
    pub female: AgePopulation,
    pub male: AgePopulation,
}

#[derive(Clone, Copy, Debug)]
pub struct SexSpecificRates<'a> {
    /// Fertility rates in the female series count all births per woman-year.
    pub female: &'a [AnnualRates],
    pub male_death_probabilities: &'a [f64],
    pub female_birth_share: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AnnualExposure<'a> {
    pub woman_years_by_age: Option<&'a [f64]>,
    /// Conditional probabilities from birth to this close, supplied separately
    /// from the mortality of residents already present in opening age zero.
    pub female_newborn_death_probability: f64,
    pub male_newborn_death_probability: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SexPopulationChange {
    pub female: PopulationChange,
    pub male: PopulationChange,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FertilityEstimate {
    pub births_by_age: Vec<f64>,
    pub total_births: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PopulationError {
    Version,
    AgeShape,
    Strata,
    InvalidValue { age: usize },
    TooFewResidents { age: usize },
    Unrepresentable,
}

impl fmt::Display for PopulationError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version => out.write_str("unsupported age-cohort model version"),
            Self::AgeShape => out.write_str("population, rates and migration need the same nonempty age bins"),
            Self::Strata => out.write_str("incompatible demographic strata or invalid birth share"),
            Self::InvalidValue { age } => write!(out, "invalid population, rate or migration in age bin {age}"),
            Self::TooFewResidents { age } => write!(out, "departures exceed residents in age bin {age}"),
            Self::Unrepresentable => out.write_str("population totals or year cannot be represented"),
        }
    }
}

impl Error for PopulationError {}

/// Move cohorts between two regions at the same annual close. Each movement
/// is stated from the left region's perspective and posted symmetrically.
/// Departures are bounded by residents before the exchange. Both stocks stay
/// unchanged on error. Use distinct stocks for each region and demographic stratum.
pub fn exchange_population_at_close(
    left: &mut AgePopulation,
    right: &mut AgePopulation,
    left_migration: &[AgeMigration],
) -> Result<(), PopulationError> {
    if left.model_version != MODEL_VERSION || right.model_version != MODEL_VERSION {
        return Err(PopulationError::Version);
    }
    if left.year != right.year {
        return Err(PopulationError::Strata);
    }
    let ages = left.age_counts.len();
    if ages == 0 || right.age_counts.len() != ages || left_migration.len() != ages {
        return Err(PopulationError::AgeShape);
    }

    let mut left_total = 0.0;
    let mut right_total = 0.0;
    for (age, ((&left_count, &right_count), &movement)) in left.age_counts.iter()
        .zip(&right.age_counts).zip(left_migration).enumerate()
    {
        if !nonnegative(left_count) || !nonnegative(right_count) {
            return Err(PopulationError::InvalidValue { age });
        }
        left_total += movement.balance(left_count, age)?;
        let opposite = AgeMigration { arrivals: movement.departures, departures: movement.arrivals };
        right_total += opposite.balance(right_count, age)?;
    }
    if !left_total.is_finite() || !right_total.is_finite() {
        return Err(PopulationError::Unrepresentable);
    }

    for ((left_count, right_count), movement) in left.age_counts.iter_mut()
        .zip(&mut right.age_counts).zip(left_migration)
    {
        *left_count = (*left_count - movement.departures) + movement.arrivals;
        *right_count = (*right_count - movement.arrivals) + movement.departures;
    }
    Ok(())
}

/// Apply source-age mortality, then age surviving residents. Estimate birth
/// exposure as the mean of opening and surviving counts for that age.
/// Births join bin zero at the same close. Migration uses closing-age bins,
/// with departures posted before arrivals, so arrivals are unavailable for
/// a departure in the same step. Newborns may leave in bin zero.
pub fn advance_population_year(
    before: &AgePopulation,
    rates: &[AnnualRates],
    migration: &[AgeMigration],
) -> Result<PopulationChange, PopulationError> {
    finish_year(surviving_population(before, rates, migration.len(), None)?, migration)
}

/// Apply sex-specific mortality with births computed from female exposure only.
/// Split those births between infant bins before closing-age migration.
pub fn advance_population_by_sex_year(
    before: &SexPopulation,
    rates: SexSpecificRates<'_>,
    female_migration: &[AgeMigration],
    male_migration: &[AgeMigration],
) -> Result<SexPopulationChange, PopulationError> {
    advance_population_by_sex_year_with_inputs(
        before, rates, AnnualExposure::default(), female_migration, male_migration,
    )
}

/// Use supplied woman-years in the same age bins as female fertility rates.
/// This supports an observed-period reconstruction and declared scenario inputs.
pub fn advance_population_by_sex_year_with_exposure(
    before: &SexPopulation,
    rates: SexSpecificRates<'_>,
    female_exposure: &[f64],
    female_migration: &[AgeMigration],
    male_migration: &[AgeMigration],
) -> Result<SexPopulationChange, PopulationError> {
    advance_population_by_sex_year_with_inputs(
        before,
        rates,
        AnnualExposure { woman_years_by_age: Some(female_exposure), ..AnnualExposure::default() },
        female_migration,
        male_migration,
    )
}

/// Apply fertility rates per woman-year to exposures in matching, contiguous
/// age bins. This calculation needs neither mortality nor migration estimates.
pub fn births_from_exposure(
    first_age: usize,
    woman_years: &[f64],
    births_per_woman_year: &[f64],
) -> Result<FertilityEstimate, PopulationError> {
    if woman_years.is_empty() || woman_years.len() != births_per_woman_year.len() {
        return Err(PopulationError::AgeShape);
    }
    first_age.checked_add(woman_years.len() - 1).ok_or(PopulationError::Unrepresentable)?;
    let mut births_by_age = Vec::with_capacity(woman_years.len());
    for (index, (&exposure, &rate)) in woman_years.iter().zip(births_per_woman_year).enumerate() {
        if !nonnegative(exposure) || !nonnegative(rate) {
            return Err(PopulationError::InvalidValue { age: first_age + index });
        }
        births_by_age.push(exposure * rate);
    }
    let total_births = births_by_age.iter().sum::<f64>();
    if !total_births.is_finite() {
        return Err(PopulationError::Unrepresentable);
    }
    Ok(FertilityEstimate { births_by_age, total_births })
}

/// Apply optional supplied exposure and birth-to-close risks before migration.
/// The default inputs retain the original birth-at-close convention.
pub fn advance_population_by_sex_year_with_inputs(
    before: &SexPopulation,
    rates: SexSpecificRates<'_>,
    exposure: AnnualExposure<'_>,
    female_migration: &[AgeMigration],
    male_migration: &[AgeMigration],
) -> Result<SexPopulationChange, PopulationError> {
    if before.female.year != before.male.year
        || before.female.age_counts.len() != before.male.age_counts.len()
        || !(0.0..=1.0).contains(&rates.female_birth_share)
    {
        return Err(PopulationError::Strata);
    }
    if rates.male_death_probabilities.len() != before.male.age_counts.len() {
        return Err(PopulationError::AgeShape);
    }
    if !(0.0..=1.0).contains(&exposure.female_newborn_death_probability)
        || !(0.0..=1.0).contains(&exposure.male_newborn_death_probability)
    {
        return Err(PopulationError::InvalidValue { age: 0 });
    }
    let male_rates: Vec<_> = rates.male_death_probabilities.iter()
        .map(|&death_probability| AnnualRates { death_probability, births_per_person_year: 0.0 })
        .collect();
    let mut female = surviving_population(
        &before.female, rates.female, female_migration.len(), exposure.woman_years_by_age,
    )?;
    let mut male = surviving_population(&before.male, &male_rates, male_migration.len(), None)?;
    let all_births = female.births;
    female.births = all_births * rates.female_birth_share;
    male.births = all_births - female.births;
    female.newborn_deaths = female.births * exposure.female_newborn_death_probability;
    male.newborn_deaths = male.births * exposure.male_newborn_death_probability;
    let female = finish_year(female, female_migration)?;
    let male = finish_year(male, male_migration)?;
    Ok(SexPopulationChange { female, male })
}

fn surviving_population(
    before: &AgePopulation,
    rates: &[AnnualRates],
    migration_bins: usize,
    declared_exposure: Option<&[f64]>,
) -> Result<PopulationChange, PopulationError> {
    if before.model_version != MODEL_VERSION {
        return Err(PopulationError::Version);
    }
    let ages = before.age_counts.len();
    if ages == 0 || rates.len() != ages || migration_bins != ages
        || declared_exposure.is_some_and(|exposure| exposure.len() != ages)
    {
        return Err(PopulationError::AgeShape);
    }
    let year = before.year.checked_add(1).ok_or(PopulationError::Unrepresentable)?;
    let mut age_counts = vec![0.0; ages];
    let mut deaths_by_opening_age = Vec::with_capacity(ages);
    let mut births = 0.0;
    for (age, (&opening, &rate)) in before.age_counts.iter().zip(rates).enumerate() {
        if !nonnegative(opening)
            || !(0.0..=1.0).contains(&rate.death_probability)
            || !nonnegative(rate.births_per_person_year)
        {
            return Err(PopulationError::InvalidValue { age });
        }
        let deaths = opening * rate.death_probability;
        let survivors = opening - deaths;
        deaths_by_opening_age.push(deaths);
        age_counts[(age + 1).min(ages - 1)] += survivors;
        let person_years = declared_exposure.map_or_else(
            || opening * 0.5 + survivors * 0.5,
            |exposure| exposure[age],
        );
        if !nonnegative(person_years) {
            return Err(PopulationError::InvalidValue { age });
        }
        births += person_years * rate.births_per_person_year;
    }
    if !births.is_finite() || !before.age_counts.iter().sum::<f64>().is_finite() {
        return Err(PopulationError::Unrepresentable);
    }
    Ok(PopulationChange {
        after: AgePopulation { model_version: MODEL_VERSION, year, age_counts },
        deaths_by_opening_age,
        births,
        newborn_deaths: 0.0,
        arrivals: 0.0,
        departures: 0.0,
    })
}

fn finish_year(
    mut result: PopulationChange,
    migration: &[AgeMigration],
) -> Result<PopulationChange, PopulationError> {
    let counts = &mut result.after.age_counts;
    counts[0] += result.births - result.newborn_deaths;
    for (age, (resident, transfer)) in counts.iter_mut().zip(migration).enumerate() {
        *resident = transfer.balance(*resident, age)?;
        result.arrivals += transfer.arrivals;
        result.departures += transfer.departures;
    }
    if [result.arrivals, result.departures, counts.iter().sum::<f64>()]
        .iter()
        .any(|value| !value.is_finite())
    {
        return Err(PopulationError::Unrepresentable);
    }

    Ok(result)
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
