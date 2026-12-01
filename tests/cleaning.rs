use terrapop::food::cleaning::{
    CleaningLimits, CleaningMixture, CleaningProfile, plan_grain_cleaning,
};
use terrapop::storage::GrainMass;

const PROFILE: CleaningProfile = CleaningProfile {
    grain_retention: 0.9,
    impurity_rejection: 0.75,
};

fn input() -> CleaningMixture {
    CleaningMixture {
        grain: GrainMass::from_parts(88.0, 12.0).unwrap(),
        impurities: GrainMass::from_parts(2.0, 2.0).unwrap(),
    }
}

fn near(got: f64, expected: f64) {
    assert!((got - expected).abs() < 1e-9, "{got} != {expected}");
}

#[test]
fn screening_keeps_rejected_grain_impurities_and_unprocessed_stock_separate() {
    let opening = input();
    let result = plan_grain_cleaning(
        opening,
        PROFILE,
        CleaningLimits {
            feed_wet_kg: 52.0,
            accepted_room_wet_kg: 45.5,
            rejected_room_wet_kg: 6.5,
        },
    )
    .unwrap();
    near(result.accepted.grain.wet_kg(), 45.0);
    near(result.accepted.impurities.wet_kg(), 0.5);
    near(result.rejected.grain.wet_kg(), 5.0);
    near(result.rejected.impurities.wet_kg(), 1.5);
    near(result.unprocessed.wet_kg(), 52.0);
    assert!(result.accepted.wet_kg() <= 45.5);
    assert!(result.rejected.wet_kg() <= 6.5);
    assert!(result.processed_wet_kg <= 52.0);

    for (initial, accepted, rejected, left) in [
        (
            opening.grain,
            result.accepted.grain,
            result.rejected.grain,
            result.unprocessed.grain,
        ),
        (
            opening.impurities,
            result.accepted.impurities,
            result.rejected.impurities,
            result.unprocessed.impurities,
        ),
    ] {
        near(
            accepted.dry_kg() + rejected.dry_kg() + left.dry_kg(),
            initial.dry_kg(),
        );
        near(
            accepted.water_kg() + rejected.water_kg() + left.water_kg(),
            initial.water_kg(),
        );
    }
    near(result.accepted.grain.water_fraction().unwrap(), 0.12);
    near(result.accepted.impurities.water_fraction().unwrap(), 0.5);
}

#[test]
fn either_output_can_block_processing_without_inventing_a_sink() {
    let opening = input();
    let limits = CleaningLimits {
        feed_wet_kg: 104.0,
        accepted_room_wet_kg: 100.0,
        rejected_room_wet_kg: 0.0,
    };
    let blocked = plan_grain_cleaning(opening, PROFILE, limits).unwrap();
    assert_eq!(blocked.processed_wet_kg, 0.0);
    assert_eq!(blocked.unprocessed, opening);

    let blocked = plan_grain_cleaning(
        opening,
        PROFILE,
        CleaningLimits {
            accepted_room_wet_kg: 0.0,
            rejected_room_wet_kg: 104.0,
            ..limits
        },
    )
    .unwrap();
    assert_eq!(blocked.processed_wet_kg, 0.0);
    assert_eq!(blocked.unprocessed, opening);

    let all_through = plan_grain_cleaning(
        opening,
        CleaningProfile {
            grain_retention: 1.0,
            impurity_rejection: 0.0,
        },
        CleaningLimits {
            accepted_room_wet_kg: 104.0,
            ..limits
        },
    )
    .unwrap();
    assert_eq!(all_through.accepted, opening);
    assert_eq!(all_through.rejected.wet_kg(), 0.0);
}

#[test]
fn output_limiting_preserves_proportions_and_retry_matches_remaining_feed() {
    let opening = input();
    let first = plan_grain_cleaning(
        opening,
        PROFILE,
        CleaningLimits {
            feed_wet_kg: 104.0,
            accepted_room_wet_kg: 22.75,
            rejected_room_wet_kg: 20.0,
        },
    )
    .unwrap();
    near(first.processed_wet_kg, 26.0);
    near(first.unprocessed.grain.wet_kg(), 75.0);
    near(first.unprocessed.impurities.wet_kg(), 3.0);
    let limits = CleaningLimits {
        feed_wet_kg: 104.0,
        accepted_room_wet_kg: 100.0,
        rejected_room_wet_kg: 20.0,
    };
    let second = plan_grain_cleaning(first.unprocessed, PROFILE, limits).unwrap();
    let full = plan_grain_cleaning(opening, PROFILE, limits).unwrap();
    near(
        first.accepted.wet_kg() + second.accepted.wet_kg(),
        full.accepted.wet_kg(),
    );
    near(
        first.rejected.wet_kg() + second.rejected.wet_kg(),
        full.rejected.wet_kg(),
    );
    assert_eq!(second.unprocessed.wet_kg(), 0.0);
    assert!(
        plan_grain_cleaning(
            opening,
            PROFILE,
            CleaningLimits {
                accepted_room_wet_kg: f64::NAN,
                ..limits
            }
        )
        .is_err()
    );
}

#[test]
fn sub_resolution_rejection_cannot_disappear_into_accepted_stock() {
    let input = CleaningMixture {
        grain: GrainMass::from_parts(1e12, 0.0).unwrap(),
        ..CleaningMixture::default()
    };
    let profile = CleaningProfile {
        grain_retention: 1.0_f64.next_down(),
        impurity_rejection: 0.0,
    };
    let limits = CleaningLimits {
        feed_wet_kg: 1e12,
        accepted_room_wet_kg: 1e12,
        rejected_room_wet_kg: 1.0,
    };
    assert!(matches!(
        plan_grain_cleaning(input, profile, limits),
        Err(terrapop::food::cleaning::CleaningError::Unrepresentable)
    ));
}

#[test]
fn cleaning_can_retain_only_one_representable_step_below_full_feed() {
    let opening = CleaningMixture {
        grain: GrainMass::from_parts(100.0, 0.0).unwrap(),
        ..CleaningMixture::default()
    };
    let cap = 100.0_f64.next_down();
    let result = plan_grain_cleaning(
        opening,
        CleaningProfile {
            grain_retention: 1.0,
            impurity_rejection: 0.0,
        },
        CleaningLimits {
            feed_wet_kg: cap,
            accepted_room_wet_kg: cap,
            rejected_room_wet_kg: 0.0,
        },
    )
    .unwrap();
    assert_eq!(result.processed_wet_kg, cap);
    assert_eq!(result.accepted.wet_kg(), cap);
    assert_eq!(result.unprocessed.wet_kg(), 100.0 - cap);
}
