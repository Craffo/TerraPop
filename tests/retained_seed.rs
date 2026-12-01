use terrapop::storage::retained_seed::{
    RetainedSeedError, RetainedSeedLot, plan_retained_seed_debit,
};

const HOST_TOLERANCE_KG: f64 = 0.00001;

fn lot(gross_kg: f64, eligible_kg: f64) -> RetainedSeedLot {
    RetainedSeedLot {
        gross_kg,
        eligible_kg,
    }
}

#[test]
fn debits_oldest_eligible_lots_without_using_protected_seed() {
    let opening = [lot(8.0, 3.0), lot(5.0, 0.0), lot(4.0, 2.0), lot(2.0, 1.0)];
    let plan = plan_retained_seed_debit(&opening, 4.0, HOST_TOLERANCE_KG).unwrap();

    assert_eq!(
        plan.remaining_lots,
        [lot(5.0, 0.0), opening[1], lot(3.0, 1.0), opening[3]]
    );
    assert_eq!(plan.applied_kg, 4.0);
    assert_eq!(plan.residual_kg, 0.0);
    assert_eq!(plan.gross_debit_kg, 4.0);
    assert_eq!(plan.eligible_debit_kg, 4.0);
}

#[test]
fn exposes_a_tolerated_shortfall_without_debiting_protected_seed() {
    let opening = [lot(1.0, 0.25)];
    let requested = 0.250005;
    let plan = plan_retained_seed_debit(&opening, requested, HOST_TOLERANCE_KG).unwrap();
    assert_eq!(plan.remaining_lots, [lot(0.75, 0.0)]);
    assert_eq!(plan.applied_kg, 0.25);
    assert_eq!(plan.residual_kg, requested - 0.25);
    assert_eq!(plan.gross_debit_kg, 0.25);
    assert_eq!(plan.eligible_debit_kg, 0.25);

    let limit = 0.25 + HOST_TOLERANCE_KG;
    let exact_legacy_limit = plan_retained_seed_debit(&opening, limit, HOST_TOLERANCE_KG).unwrap();
    assert_eq!(exact_legacy_limit.residual_kg, limit - 0.25);

    assert_eq!(
        plan_retained_seed_debit(&opening, 0.25002, HOST_TOLERANCE_KG),
        Err(RetainedSeedError::Insufficient),
    );
}

#[test]
fn reports_the_rounded_balance_changes_separately_from_the_nominal_debit() {
    let opening = [lot(10.0, 0.3)];
    let plan = plan_retained_seed_debit(&opening, 0.1, HOST_TOLERANCE_KG).unwrap();
    let closing = plan.remaining_lots[0];
    assert_eq!(closing.gross_kg.to_bits(), (10.0_f64 - 0.1).to_bits());
    assert_eq!(closing.eligible_kg.to_bits(), (0.3_f64 - 0.1).to_bits());
    assert_eq!(plan.applied_kg, 0.1);
    assert_eq!(plan.residual_kg, 0.0);
    assert_eq!(plan.gross_debit_kg, opening[0].gross_kg - closing.gross_kg);
    assert_eq!(
        plan.eligible_debit_kg,
        opening[0].eligible_kg - closing.eligible_kg
    );
    assert_eq!(
        plan_retained_seed_debit(&opening, 0.1, 0.0),
        Err(RetainedSeedError::Unrepresentable),
    );
}

#[test]
fn rejects_a_debit_that_cannot_move_either_balance() {
    for opening in [[lot(8.0, 2.0)], [lot(8.0, 1e-20)]] {
        assert_eq!(
            plan_retained_seed_debit(&opening, 1e-20, HOST_TOLERANCE_KG),
            Err(RetainedSeedError::Unrepresentable),
        );
    }
    assert_eq!(
        plan_retained_seed_debit(&[lot(1e-20, 1e-20), lot(8.0, 8.0)], 8.0, HOST_TOLERANCE_KG),
        Err(RetainedSeedError::Unrepresentable),
    );
}

#[test]
fn keeps_zero_debits_and_empty_reserves_explicit() {
    let opening = [lot(2.0, 0.0)];
    let unchanged = plan_retained_seed_debit(&opening, 0.0, 0.0).unwrap();
    assert_eq!(unchanged.remaining_lots, opening);
    assert_eq!(unchanged.applied_kg, 0.0);
    assert_eq!(unchanged.residual_kg, 0.0);

    let empty = plan_retained_seed_debit(&[], 0.125, 0.125).unwrap();
    assert!(empty.remaining_lots.is_empty());
    assert_eq!(empty.applied_kg, 0.0);
    assert_eq!(empty.residual_kg, 0.125);
}

#[test]
fn validates_all_inputs_before_planning() {
    let opening = [lot(4.0, 2.0)];
    for (request, tolerance) in [
        (f64::NAN, 0.0),
        (0.0, f64::INFINITY),
        (-1.0, 0.0),
        (0.0, -1.0),
    ] {
        assert_eq!(
            plan_retained_seed_debit(&opening, request, tolerance),
            Err(RetainedSeedError::Input),
        );
    }
    for invalid in [
        lot(2.0, 3.0),
        lot(f64::INFINITY, 0.0),
        lot(2.0, f64::NAN),
        lot(2.0, -1.0),
    ] {
        assert_eq!(
            plan_retained_seed_debit(&[opening[0], invalid], 0.0, 0.0),
            Err(RetainedSeedError::InvalidLot(1)),
        );
    }
    assert_eq!(
        plan_retained_seed_debit(&[lot(f64::MAX, 1.0); 2], 0.0, 0.0),
        Err(RetainedSeedError::Unrepresentable),
    );
}
