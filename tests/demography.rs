use terrapop::demography::{
    AgeMigration, AgePopulation, AnnualRates, MODEL_VERSION, PopulationError, advance_population_year,
    SexPopulation, SexSpecificRates, advance_population_by_sex_year,
    advance_population_by_sex_year_with_exposure, births_from_exposure,
    AnnualExposure, advance_population_by_sex_year_with_inputs,
    exchange_population_at_close,
};

fn population(age_counts: Vec<f64>) -> AgePopulation {
    AgePopulation { model_version: MODEL_VERSION, year: 12, age_counts }
}

#[test]
fn exchanges_same_year_cohorts_without_changing_combined_population() {
    let mut left = population(vec![1.0, 3.0, 5.0]);
    let mut right = population(vec![0.5, 2.0, 8.0]);
    let movements = [
        AgeMigration { arrivals: 0.25, departures: 0.5 },
        AgeMigration { arrivals: 2.0, departures: 3.0 },
        AgeMigration::default(),
    ];
    exchange_population_at_close(&mut left, &mut right, &movements).unwrap();
    assert_eq!(left, population(vec![0.75, 2.0, 5.0]));
    assert_eq!(right, population(vec![0.75, 3.0, 8.0]));
}

#[test]
fn rejects_overdraw_against_pre_exchange_counts_and_keeps_both_states() {
    let mut left = population(vec![1.0, 3.0]);
    let mut right = population(vec![0.5, 2.0]);
    let movements = [
        AgeMigration { arrivals: 0.0, departures: 1.0 },
        AgeMigration { arrivals: 3.0, departures: 2.0 },
    ];
    assert_eq!(
        exchange_population_at_close(&mut left, &mut right, &movements),
        Err(PopulationError::TooFewResidents { age: 1 }),
    );
    assert_eq!(left, population(vec![1.0, 3.0]));
    assert_eq!(right, population(vec![0.5, 2.0]));
}

#[test]
fn rejects_different_closes_and_unrepresentable_receiver_totals() {
    let mut left = population(vec![f64::MAX]);
    let mut right = population(vec![f64::MAX]);
    let movements = [AgeMigration { arrivals: 0.0, departures: f64::MAX }];
    right.year += 1;
    assert_eq!(
        exchange_population_at_close(&mut left, &mut right, &movements),
        Err(PopulationError::Strata),
    );
    right.year -= 1;
    assert_eq!(
        exchange_population_at_close(&mut left, &mut right, &movements),
        Err(PopulationError::Unrepresentable),
    );
    assert_eq!(left, population(vec![f64::MAX]));
    assert_eq!(right, population(vec![f64::MAX]));
}

#[test]
fn sex_specific_births_use_female_exposure_and_split_before_migration() {
    let mut female = vec![0.0; 26];
    female[24] = 8.0;
    let mut male = vec![0.0; 26];
    male[24] = 4.0;
    let before = SexPopulation { female: population(female), male: population(male) };
    let mut female_rates = [AnnualRates::default(); 26];
    female_rates[24] = AnnualRates { death_probability: 0.25, births_per_person_year: 0.5 };
    let mut male_rates = [0.0; 26];
    male_rates[24] = 0.5;
    let mut female_migration = [AgeMigration::default(); 26];
    female_migration[0].arrivals = 0.25;
    let mut male_migration = [AgeMigration::default(); 26];
    male_migration[0].departures = 0.5;
    let rates = SexSpecificRates {
        female: &female_rates,
        male_death_probabilities: &male_rates,
        female_birth_share: 0.5,
    };
    let after = advance_population_by_sex_year(&before, rates, &female_migration, &male_migration).unwrap();
    assert_eq!((after.female.births, after.male.births), (1.75, 1.75));
    assert_eq!((after.female.after.age_counts[0], after.male.after.age_counts[0]), (2.0, 1.25));
    assert_eq!((after.female.after.age_counts[25], after.male.after.age_counts[25]), (6.0, 2.0));
    let population: f64 = after.female.after.age_counts.iter().chain(&after.male.after.age_counts).sum();
    assert_eq!(population, 12.0 + 3.5 - 4.0 + 0.25 - 0.5);
    let invalid = SexSpecificRates { female_birth_share: f64::NAN, ..rates };
    assert_eq!(
        advance_population_by_sex_year(&before, invalid, &female_migration, &male_migration),
        Err(PopulationError::Strata),
    );

    let mut woman_years = [0.0; 26];
    woman_years[24] = 6.0;
    let with_exposure = advance_population_by_sex_year_with_exposure(
        &before, rates, &woman_years, &female_migration, &male_migration,
    ).unwrap();
    assert_eq!((with_exposure.female.births, with_exposure.male.births), (1.5, 1.5));
    assert_eq!(with_exposure.female.deaths_by_opening_age, after.female.deaths_by_opening_age);
    assert_eq!(
        advance_population_by_sex_year_with_exposure(&before, rates, &[], &female_migration, &male_migration),
        Err(PopulationError::AgeShape),
    );

    let exposure = AnnualExposure {
        woman_years_by_age: None,
        female_newborn_death_probability: 0.25,
        male_newborn_death_probability: 0.5,
    };
    let adjusted = advance_population_by_sex_year_with_inputs(
        &before, rates, exposure, &female_migration, &male_migration,
    ).unwrap();
    assert_eq!((adjusted.female.births, adjusted.male.births), (1.75, 1.75));
    assert_eq!((adjusted.female.newborn_deaths, adjusted.male.newborn_deaths), (0.4375, 0.875));
    assert_eq!((adjusted.female.after.age_counts[0], adjusted.male.after.age_counts[0]), (1.5625, 0.375));
    let total: f64 = adjusted.female.after.age_counts.iter().chain(&adjusted.male.after.age_counts).sum();
    assert_eq!(total, population - adjusted.female.newborn_deaths - adjusted.male.newborn_deaths);
}

#[test]
fn fertility_reconstruction_preserves_age_bins_and_needs_no_mortality_tail() {
    let births = births_from_exposure(15, &[50.0, 100.0], &[0.0, 0.125]).unwrap();
    assert_eq!(births.births_by_age, [0.0, 12.5]);
    assert_eq!(births.total_births, 12.5);
    assert_eq!(
        births_from_exposure(15, &[50.0, f64::NAN], &[0.0, 0.125]),
        Err(PopulationError::InvalidValue { age: 16 }),
    );
}

#[test]
fn reconciles_annual_births_deaths_ageing_and_migration() {
    let mut ages = vec![0.0; 66];
    ages[0] = 10.0;
    ages[24] = 20.0;
    ages[65] = 5.0;
    let state = population(ages);
    let mut rules = [AnnualRates::default(); 66];
    rules[0].death_probability = 0.1;
    rules[24] = AnnualRates { death_probability: 0.1, births_per_person_year: 0.2 };
    rules[65].death_probability = 0.2;
    let mut migration = [AgeMigration::default(); 66];
    migration[1] = AgeMigration { arrivals: 2.0, departures: 1.0 };
    migration[65].departures = 3.0;
    let changed = advance_population_year(&state, &rules, &migration).unwrap();
    assert_eq!(changed.after.year, 13);
    assert!((changed.births - 3.8).abs() < 1e-12);
    assert_eq!(changed.after.age_counts[0], changed.births);
    assert_eq!(changed.after.age_counts[1], 10.0);
    assert_eq!(changed.after.age_counts[25], 18.0);
    assert_eq!(changed.after.age_counts[65], 1.0);
    let deaths: f64 = changed.deaths_by_opening_age.iter().sum();
    let expected = 35.0 + changed.births - deaths + changed.arrivals - changed.departures;
    assert!((changed.after.age_counts.iter().sum::<f64>() - expected).abs() < 1e-12);
    assert_eq!(advance_population_year(&state, &rules, &migration).unwrap(), changed);
    assert_eq!(state.age_counts.iter().sum::<f64>(), 35.0);
}

#[test]
fn opens_the_terminal_age_bin_and_excludes_same_close_arrivals_from_departures() {
    let before = population(vec![2.0, 3.0, 4.0]);
    let mut rates = [AnnualRates::default(); 3];
    rates[0].death_probability = 1.0;
    let no_transfers = [AgeMigration::default(); 3];
    let change = advance_population_year(&before, &rates, &no_transfers).unwrap();
    assert_eq!(change.after.age_counts, [0.0, 0.0, 7.0]);
    assert_eq!(change.deaths_by_opening_age, [2.0, 0.0, 0.0]);
    let mut transfers = no_transfers;
    transfers[1] = AgeMigration { arrivals: 1.0, departures: 1.0 };
    assert_eq!(
        advance_population_year(&before, &rates, &transfers),
        Err(PopulationError::TooFewResidents { age: 1 }),
    );
}

#[test]
fn rejects_unknown_versions_invalid_probabilities_and_mismatched_bins() {
    let before = population(vec![2.0]);
    let rates = [AnnualRates { death_probability: 1.1, births_per_person_year: 0.0 }];
    let migration = [AgeMigration::default()];
    assert_eq!(advance_population_year(&before, &rates, &[]), Err(PopulationError::AgeShape));
    assert_eq!(advance_population_year(&before, &rates, &migration), Err(PopulationError::InvalidValue { age: 0 }));
    let future = AgePopulation { model_version: 99, ..before };
    assert_eq!(advance_population_year(&future, &rates, &migration), Err(PopulationError::Version));
}
