use terrapop::demography::life_table::{LifeTableError, restricted_period_life_years};

#[test]
fn accumulates_restricted_years_from_uniform_deaths_at_each_age() {
    let result = restricted_period_life_years(65..67, &[0.25, 0.5]).unwrap();
    let [first, second] = &result.intervals[..] else {
        panic!("expected one result for each age interval");
    };
    assert_eq!((first.age, second.age), (65, 66));
    assert_eq!(
        (first.opening_survival, first.closing_survival),
        (1.0, 0.75)
    );
    assert_eq!(
        (second.opening_survival, second.closing_survival),
        (0.75, 0.375)
    );
    assert_eq!(
        (first.expected_person_years, second.expected_person_years),
        (0.875, 0.5625)
    );
    assert_eq!(result.restricted_life_years, 1.4375);
    assert_eq!(result.unresolved_tail.cutoff_age, 67);
    assert_eq!(result.unresolved_tail.survival_probability, 0.375);
}

#[test]
fn zero_and_certain_mortality_leave_distinct_tail_exposure() {
    let alive = restricted_period_life_years(0..3, &[0.0, 0.0, 0.0]).unwrap();
    assert_eq!(alive.restricted_life_years, 3.0);
    assert_eq!(alive.unresolved_tail.survival_probability, 1.0);

    let extinct = restricted_period_life_years(50..53, &[0.0, 1.0, 0.0]).unwrap();
    assert_eq!(extinct.restricted_life_years, 1.5);
    assert_eq!(extinct.intervals[2].opening_survival, 0.0);
    assert_eq!(extinct.unresolved_tail.survival_probability, 0.0);
}

#[test]
fn rejects_missing_ages_and_invalid_death_probabilities() {
    assert_eq!(
        restricted_period_life_years(5..6, &[]),
        Err(LifeTableError::AgeRange)
    );
    assert_eq!(
        restricted_period_life_years(5..5, &[]),
        Err(LifeTableError::AgeRange)
    );
    assert_eq!(
        restricted_period_life_years(1..2, &[0.0, 0.0]),
        Err(LifeTableError::AgeRange)
    );
    for invalid in [f64::NAN, f64::INFINITY, -0.5, 1.01] {
        assert_eq!(
            restricted_period_life_years(65..67, &[1.0, invalid]),
            Err(LifeTableError::Probability { age: 66 }),
        );
    }
}
