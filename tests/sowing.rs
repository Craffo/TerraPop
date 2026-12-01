use terrapop::sowing::{SowingError, SowingInput, allocate_sowing};

fn input() -> SowingInput {
    SowingInput {
        eligible_cells: 10,
        seed_reserve_kg: 0.75,
        intake_seed_kg: 3.0,
        seed_kg_per_cell: 0.25,
        work_credit_hours: 0.75,
        worker_hours: 1.0,
        work_hours_per_cell: 0.125,
        seed_cell_tolerance: 0.00001,
    }
}

#[test]
fn respects_eligible_area_and_spends_reserved_seed_first() {
    let a = allocate_sowing(input()).unwrap();
    assert_eq!(a.sown_cells, 10);
    assert_eq!(a.reserve_debit_kg, 0.75);
    assert_eq!(a.intake_debit_kg, 1.75);
    assert_eq!(a.seed_spent_kg, 2.5);
    assert_eq!(a.labor_used_hours, 1.25);
    assert_eq!(a.work_credit_hours, 0.5);
}

#[test]
fn seed_limited_step_retains_unused_work() {
    let a = allocate_sowing(SowingInput { intake_seed_kg: 0.15, ..input() }).unwrap();
    assert_eq!(a.sown_cells, 3);
    assert_eq!(a.reserve_debit_kg, 0.75);
    assert_eq!(a.intake_debit_kg, 0.0);
    assert_eq!(a.work_credit_hours, 1.375);
}

#[test]
fn labor_limited_step_uses_whole_cells_only() {
    let a = allocate_sowing(SowingInput { work_credit_hours: 0.0, worker_hours: 0.49, ..input() }).unwrap();
    assert_eq!(a.sown_cells, 3);
    assert_eq!(a.labor_used_hours, 0.375);
    assert_eq!(a.work_credit_hours, 0.49 - 0.375);
}

#[test]
fn preserves_seed_rounding_without_rounding_up_work() {
    let stock = 0.249999;
    let base = SowingInput { seed_reserve_kg: 0.0, intake_seed_kg: stock, ..input() };
    let a = allocate_sowing(base).unwrap();
    assert_eq!(a.sown_cells, 1);
    // The intake owner clamps the requested debit to physically available seed.
    assert_eq!(a.intake_debit_kg, 0.25);
    let b = allocate_sowing(SowingInput { work_credit_hours: 0.0, worker_hours: 0.1249999, ..base }).unwrap();
    assert_eq!(b.sown_cells, 0);
    assert_eq!(b.work_credit_hours, 0.1249999);
}

#[test]
fn exhausted_area_or_empty_seed_spends_nothing() {
    for case in [SowingInput { eligible_cells: 0, ..input() },
                 SowingInput { seed_reserve_kg: 0.0, intake_seed_kg: 0.0, ..input() }] {
        let a = allocate_sowing(case).unwrap();
        assert_eq!(a.sown_cells, 0);
        assert_eq!((a.reserve_debit_kg, a.intake_debit_kg, a.seed_spent_kg, a.labor_used_hours), (0.0, 0.0, 0.0, 0.0));
        assert_eq!(a.work_credit_hours, 1.75);
    }
}

#[test]
fn rejects_invalid_requirements_or_unrepresentable_work() {
    assert_eq!(allocate_sowing(SowingInput { seed_kg_per_cell: 0.0, ..input() }), Err(SowingError::Seed));
    assert_eq!(allocate_sowing(SowingInput { work_hours_per_cell: f64::NAN, ..input() }), Err(SowingError::Work));
    assert_eq!(allocate_sowing(SowingInput { work_credit_hours: f64::MAX, worker_hours: f64::MAX, ..input() }), Err(SowingError::Work));
    assert_eq!(allocate_sowing(SowingInput { seed_cell_tolerance: 1.0, ..input() }), Err(SowingError::Seed));
}

#[test]
fn rejects_overflowed_seed_and_work_totals() {
    let extreme_seed = SowingInput {
        eligible_cells: 2,
        seed_reserve_kg: f64::MAX,
        intake_seed_kg: 0.0,
        seed_kg_per_cell: f64::MAX * 0.75,
        seed_cell_tolerance: 0.9,
        ..input()
    };
    assert_eq!(allocate_sowing(extreme_seed), Err(SowingError::Seed));

    let extreme_work = SowingInput {
        eligible_cells: 3,
        work_credit_hours: f64::MAX,
        worker_hours: 0.0,
        work_hours_per_cell: f64::MAX / 3.0,
        ..input()
    };
    assert_eq!(allocate_sowing(extreme_work), Err(SowingError::Work));
}
