use terrapop::reaping::{ReapingAllocation, ReapingError, ReapingInput, allocate_reaping};

const INPUT: ReapingInput = ReapingInput {
    ready_cells: 7,
    cleaned_kg_per_cell: 2.25,
    work_hours_per_cell: 0.25,
    work_credit_hours: 0.125,
    worker_hours: 0.75,
};

#[test]
fn limits_whole_cells_and_carries_unused_work() {
    assert_eq!(
        allocate_reaping(INPUT).unwrap(),
        ReapingAllocation {
            reaped_cells: 3,
            cleaned_kg: 6.75,
            labor_used_hours: 0.75,
            work_credit_hours: 0.125,
        },
    );
    let capped = allocate_reaping(ReapingInput {
        ready_cells: 2,
        ..INPUT
    })
    .unwrap();
    assert_eq!(capped.reaped_cells, 2);
    assert_eq!(capped.work_credit_hours, 0.375);
}

#[test]
fn a_fraction_just_below_one_cell_only_banks_work() {
    let work = INPUT.work_hours_per_cell.next_down();
    let result = allocate_reaping(ReapingInput {
        worker_hours: work,
        work_credit_hours: 0.0,
        ..INPUT
    })
    .unwrap();
    assert_eq!(result.reaped_cells, 0);
    assert_eq!(result.cleaned_kg, 0.0);
    assert_eq!(result.work_credit_hours, work);
}

#[test]
fn rejects_invalid_inputs_and_unrepresentable_batches() {
    assert_eq!(
        allocate_reaping(ReapingInput { worker_hours: -0.5, ..INPUT }),
        Err(ReapingError::Work),
    );
    assert_eq!(
        allocate_reaping(ReapingInput { cleaned_kg_per_cell: f64::MAX, ..INPUT }),
        Err(ReapingError::Mass),
    );
}
