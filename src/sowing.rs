//! Seed and work allocation for one sowing step.

/// Resolved limits for a single step. Seed stocks are in kg and work is in hours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SowingInput {
    pub eligible_cells: u32,
    pub seed_reserve_kg: f64,
    pub intake_seed_kg: f64,
    pub seed_kg_per_cell: f64,
    pub work_credit_hours: f64,
    pub worker_hours: f64,
    pub work_hours_per_cell: f64,
    /// Tolerance in fractional cells for the seed limit. The work limit truncates.
    pub seed_cell_tolerance: f64,
}

/// Requested debits and work credit after the step. The caller owns stock and its debits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SowingAllocation {
    pub sown_cells: u32,
    pub reserve_debit_kg: f64,
    pub intake_debit_kg: f64,
    pub seed_spent_kg: f64,
    pub labor_used_hours: f64,
    pub work_credit_hours: f64,
}

/// Input category that cannot be represented by this allocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SowingError {
    Seed,
    Work,
}

/// Limit sowing by whole eligible cells, available seed and accrued work.
/// Spend reserve first. The caller clamps the requested intake debit to physical stock.
pub fn allocate_sowing(input: SowingInput) -> Result<SowingAllocation, SowingError> {
    let seed = input.seed_reserve_kg + input.intake_seed_kg;
    if !nonnegative(input.seed_reserve_kg)
        || !nonnegative(input.intake_seed_kg)
        || !seed.is_finite()
        || !positive(input.seed_kg_per_cell)
        || !(0.0..1.0).contains(&input.seed_cell_tolerance)
    {
        return Err(SowingError::Seed);
    }
    let credit = input.work_credit_hours + input.worker_hours;
    if !nonnegative(input.work_credit_hours)
        || !nonnegative(input.worker_hours)
        || !credit.is_finite()
        || !positive(input.work_hours_per_cell)
    {
        return Err(SowingError::Work);
    }

    let affordable = (seed / input.seed_kg_per_cell + input.seed_cell_tolerance) as u32;
    let workable = (credit / input.work_hours_per_cell) as u32;
    let sown_cells = input.eligible_cells.min(affordable.min(workable));
    if sown_cells == 0 {
        return Ok(SowingAllocation {
            work_credit_hours: credit,
            ..SowingAllocation::default()
        });
    }

    let seed_spent_kg = f64::from(sown_cells) * input.seed_kg_per_cell;
    if !seed_spent_kg.is_finite() {
        return Err(SowingError::Seed);
    }
    let labor_used_hours = f64::from(sown_cells) * input.work_hours_per_cell;
    if !labor_used_hours.is_finite() {
        return Err(SowingError::Work);
    }
    let reserve_debit_kg = seed_spent_kg.min(input.seed_reserve_kg);
    Ok(SowingAllocation {
        sown_cells,
        reserve_debit_kg,
        intake_debit_kg: seed_spent_kg - reserve_debit_kg,
        seed_spent_kg,
        labor_used_hours,
        work_credit_hours: (credit - labor_used_hours).max(0.0),
    })
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
