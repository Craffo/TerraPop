//! Oldest-first planting debits from protected, dated seed custody.

use std::{error::Error, fmt};

use super::valid_mass;

/// A retained lot on one mass basis. The caller retains its identity and dates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RetainedSeedLot {
    pub gross_kg: f64,
    pub eligible_kg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RetainedSeedDebit {
    /// Closing lot quantities in the original order, including empty lots.
    pub remaining_lots: Vec<RetainedSeedLot>,
    /// Nominal planting debit, equal to requested mass minus the residual.
    pub applied_kg: f64,
    /// Unserved part of the planting request, even within the tolerance.
    pub residual_kg: f64,
    /// Sum of the represented differences between opening and closing gross mass.
    pub gross_debit_kg: f64,
    /// Sum of the represented differences between opening and closing eligible mass.
    pub eligible_debit_kg: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetainedSeedError {
    Input,
    InvalidLot(usize),
    Insufficient,
    Unrepresentable,
}

impl fmt::Display for RetainedSeedError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input => out.write_str("seed debit and tolerance must be finite and nonnegative"),
            Self::InvalidLot(index) => write!(out, "invalid gross or eligible seed at lot {index}"),
            Self::Insufficient => out.write_str("seed debit exceeds eligible mass and tolerance"),
            Self::Unrepresentable => {
                out.write_str("seed stock or debit cannot be represented within tolerance")
            }
        }
    }
}

impl Error for RetainedSeedError {}

/// Plan a planting debit from lots already ordered oldest first.
/// A request may be as large as the ordered eligible total plus the tolerance.
/// The returned residual is the result of the ordered subtractions.
/// A positive per-lot debit must move both balances and the request remainder.
/// Rounding discrepancies above the absolute tolerance are rejected. The caller
/// reconciles the reported balances before committing this plan once.
pub fn plan_retained_seed_debit(
    lots: &[RetainedSeedLot],
    requested_kg: f64,
    tolerance_kg: f64,
) -> Result<RetainedSeedDebit, RetainedSeedError> {
    if !valid_mass(requested_kg) || !valid_mass(tolerance_kg) {
        return Err(RetainedSeedError::Input);
    }
    let mut total_gross = 0.0;
    let mut total_eligible = 0.0;
    for (index, lot) in lots.iter().enumerate() {
        if !valid_mass(lot.gross_kg)
            || !valid_mass(lot.eligible_kg)
            || lot.eligible_kg > lot.gross_kg
        {
            return Err(RetainedSeedError::InvalidLot(index));
        }
        total_gross += lot.gross_kg;
        total_eligible += lot.eligible_kg;
    }
    if !total_gross.is_finite() || !total_eligible.is_finite() {
        return Err(RetainedSeedError::Unrepresentable);
    }
    if requested_kg > total_eligible + tolerance_kg {
        return Err(RetainedSeedError::Insufficient);
    }

    let mut remaining_lots = lots.to_vec();
    let mut residual_kg = requested_kg;
    let mut gross_debit_kg = 0.0;
    let mut eligible_debit_kg = 0.0;
    let mut rounding_kg = 0.0;
    for lot in &mut remaining_lots {
        if residual_kg <= 0.0 {
            break;
        }
        let debit = residual_kg.min(lot.eligible_kg);
        let eligible_after = lot.eligible_kg - debit;
        let gross_after = lot.gross_kg - debit;
        let residual_after = residual_kg - debit;

        let actual_eligible = lot.eligible_kg - eligible_after;
        let actual_gross = lot.gross_kg - gross_after;
        let actual_request = residual_kg - residual_after;
        if debit > 0.0 && (actual_eligible == 0.0 || actual_gross == 0.0 || actual_request == 0.0) {
            return Err(RetainedSeedError::Unrepresentable);
        }
        // Bound cumulative discrepancies, including drift in protected mass.
        rounding_kg += (actual_eligible - debit)
            .abs()
            .max((actual_gross - debit).abs())
            .max((actual_request - debit).abs())
            .max((actual_gross - actual_eligible).abs());
        lot.eligible_kg = eligible_after;
        lot.gross_kg = gross_after;
        residual_kg = residual_after;
        gross_debit_kg += actual_gross;
        eligible_debit_kg += actual_eligible;
    }

    let applied_kg = requested_kg - residual_kg;
    if rounding_kg > tolerance_kg
        || (gross_debit_kg - applied_kg).abs() > tolerance_kg
        || (eligible_debit_kg - applied_kg).abs() > tolerance_kg
    {
        return Err(RetainedSeedError::Unrepresentable);
    }
    Ok(RetainedSeedDebit {
        remaining_lots,
        applied_kg,
        residual_kg,
        gross_debit_kg,
        eligible_debit_kg,
    })
}
