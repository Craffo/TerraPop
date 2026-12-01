use terrapop::household::{
    HouseholdInput, HouseholdPolicy, Nutrients, decide_household,
};

fn supplied() -> HouseholdInput {
    let needs = Nutrients { energy_kcal: 125.0, protein_kg: 0.25, heat_mj: 16.0 };
    HouseholdInput { needs, served: needs, occupants: 6, housing_capacity: 8,
        supplied_days: 5, shortage_days: 0 }
}

fn policy() -> HouseholdPolicy {
    HouseholdPolicy { demand_epsilon: 1e-6, coverage_floor: 0.95, migration_interval_days: 6 }
}

#[test]
fn supplies_can_admit_one_resident_only_with_capacity() {
    let input = supplied();
    let result = decide_household(input, policy()).unwrap();
    assert!(result.supplied);
    assert_eq!((result.supplied_days, result.shortage_days, result.migration), (6, 0, 1));
    let full = HouseholdInput { housing_capacity: input.occupants, ..input };
    assert_eq!(decide_household(full, policy()).unwrap().migration, 0);
}

#[test]
fn protein_and_heat_each_block_full_supply() {
    let mut input = supplied();
    input.served.protein_kg *= 0.5;
    let low_protein = decide_household(input, policy()).unwrap();
    assert_eq!((low_protein.food_coverage, low_protein.heat_coverage), (0.5, 1.0));
    assert!(!low_protein.supplied);
    assert!(low_protein.shortage_started);
    input.served = input.needs;
    input.served.heat_mj *= 0.5;
    let low_heat = decide_household(input, policy()).unwrap();
    assert_eq!((low_heat.food_coverage, low_heat.heat_coverage), (1.0, 0.5));
    assert!(!low_heat.supplied);
}

#[test]
fn shortage_and_recovery_reset_streaks_and_change_residents_once() {
    let mut input = supplied();
    input.supplied_days = 0;
    input.shortage_days = 5;
    input.served.energy_kcal *= 0.5;
    let shortage = decide_household(input, policy()).unwrap();
    assert_eq!((shortage.supplied_days, shortage.shortage_days, shortage.migration), (0, 6, -1));
    input.occupants -= 1;
    input.shortage_days = shortage.shortage_days;
    input.served = input.needs;
    let recovery = decide_household(input, policy()).unwrap();
    assert_eq!((recovery.supplied_days, recovery.shortage_days, recovery.migration), (1, 0, 0));
}

#[test]
fn empty_population_does_not_change_streaks_or_migrate() {
    let input = HouseholdInput {
        occupants: 0, shortage_days: 5, needs: Nutrients::default(), served: Nutrients::default(),
        ..supplied()
    };
    let result = decide_household(input, policy()).unwrap();
    assert_eq!((result.food_coverage, result.heat_coverage), (1.0, 1.0));
    assert_eq!((result.supplied_days, result.shortage_days, result.migration), (5, 5, 0));
    assert!(!result.shortage_started);
}

#[test]
fn threshold_includes_equality_and_excess_service_caps_coverage() {
    let mut input = supplied();
    input.served.energy_kcal = input.needs.energy_kcal * 0.95;
    input.served.heat_mj *= 2.0;
    assert!(decide_household(input, policy()).unwrap().supplied);
    assert_eq!(decide_household(input, policy()).unwrap().heat_coverage, 1.0);
    input.served.energy_kcal -= 0.01;
    assert!(!decide_household(input, policy()).unwrap().supplied);
}

#[test]
fn invalid_units_policy_and_counter_overflow_are_errors() {
    let mut input = supplied();
    input.needs.protein_kg = f64::NAN;
    assert!(decide_household(input, policy()).is_err());
    let invalid = HouseholdPolicy { migration_interval_days: 0, ..policy() };
    assert!(decide_household(supplied(), invalid).is_err());
    let full_counter = HouseholdInput { supplied_days: u32::MAX, ..supplied() };
    assert!(decide_household(full_counter, policy()).is_err());
}
