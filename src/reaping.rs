//! Work-limited reaping of cells already eligible for harvest.

use std::{error::Error, fmt};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReapingInput {
    /// Currently harvestable cells that have not been reaped.
    pub ready_cells: u32,
    /// Cleaned mass per reaped cell, in kg on a common as-stored basis.
    pub cleaned_kg_per_cell: f64,
    /// Reaping and threshing work per cell, in hours.
    pub work_hours_per_cell: f64,
    /// Hours left over from earlier work steps.
    pub work_credit_hours: f64,
    /// Hours newly supplied at this step.
    pub worker_hours: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReapingAllocation {
    pub reaped_cells: u32,
    pub cleaned_kg: f64,
    pub labor_used_hours: f64,
    pub work_credit_hours: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReapingError {
    Mass,
    Work,
}

impl fmt::Display for ReapingError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Mass => "reaping mass must be finite and nonnegative",
            Self::Work => "reaping work must be finite with a positive requirement per cell",
        })
    }
}

impl Error for ReapingError {}

/// Allocate whole cells using accumulated work, with no fractional-cell tolerance.
/// The caller resolves the calendar, readiness and cleaned yield. Use the resulting
/// batch as the input to [`crate::allocate_harvest`] before making any stock changes.
pub fn allocate_reaping(input: ReapingInput) -> Result<ReapingAllocation, ReapingError> {
    if !input.cleaned_kg_per_cell.is_finite() || input.cleaned_kg_per_cell < 0.0 {
        return Err(ReapingError::Mass);
    }
    let credit = input.work_credit_hours + input.worker_hours;
    if !credit.is_finite()
        || input.work_credit_hours < 0.0
        || input.worker_hours < 0.0
        || !input.work_hours_per_cell.is_finite()
        || input.work_hours_per_cell <= 0.0
    {
        return Err(ReapingError::Work);
    }

    let reaped_cells = input.ready_cells.min((credit / input.work_hours_per_cell) as u32);
    let labor_used_hours = f64::from(reaped_cells) * input.work_hours_per_cell;
    if !labor_used_hours.is_finite() {
        return Err(ReapingError::Work);
    }
    let cleaned_kg = f64::from(reaped_cells) * input.cleaned_kg_per_cell;
    if !cleaned_kg.is_finite() {
        return Err(ReapingError::Mass);
    }
    Ok(ReapingAllocation {
        reaped_cells,
        cleaned_kg,
        labor_used_hours,
        work_credit_hours: (credit - labor_used_hours).max(0.0),
    })
}
