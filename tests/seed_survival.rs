use terrapop::storage::seed_survival::{SeedSurvivalCurve, SeedSurvivalError};

#[test]
fn one_storage_condition_reaches_the_published_model_midpoint() {
    let curve = SeedSurvivalCurve::new(2.0, 30.0).unwrap();
    for (days, expected) in [
        (0.0, 0.977_249_868),
        (30.0, 0.841_344_746),
        (90.0, 0.158_655_254),
    ] {
        assert!((curve.germination_after_days(days).unwrap() - expected).abs() < 7.6e-8);
    }
    assert_eq!(curve.germination_after_days(60.0).unwrap(), 0.5);
}

#[test]
fn curve_already_below_half_does_not_recover_in_storage() {
    let curve = SeedSurvivalCurve::new(-1.0, 80.0).unwrap();
    let mut previous = curve.germination_after_days(0.0).unwrap();
    for day in 1..=4_000 {
        let current = curve.germination_after_days(f64::from(day)).unwrap();
        assert!((0.0..=previous).contains(&current));
        previous = current;
    }
    assert!(curve.germination_after_days(640.0).unwrap() > 0.0);
    assert_eq!(previous, 0.0);
}

#[test]
fn invalid_calibration_and_days_are_rejected() {
    assert_eq!(
        SeedSurvivalCurve::new(f64::NAN, 1.0),
        Err(SeedSurvivalError::Calibration)
    );
    for invalid in [0.0, -1.0, f64::INFINITY, f64::NAN] {
        assert_eq!(
            SeedSurvivalCurve::new(2.0, invalid),
            Err(SeedSurvivalError::Calibration)
        );
    }
    let curve = SeedSurvivalCurve::new(2.0, f64::MIN_POSITIVE).unwrap();
    for invalid in [-1.0, f64::INFINITY, f64::NAN] {
        assert_eq!(
            curve.germination_after_days(invalid),
            Err(SeedSurvivalError::ElapsedDays)
        );
    }
    assert_eq!(curve.germination_after_days(f64::MAX).unwrap(), 0.0);
}
