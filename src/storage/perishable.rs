//! Expiry and movement of food cohorts with caller-supplied shelf lives.

use super::{StorageError, valid_mass};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerishableBatch {
    pub expires_at_tick: u64,
    pub wet_kg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PerishableWithdrawal {
    pub expired_wet_kg: f64,
    pub withdrawn_wet_kg: f64,
    pub unmet_wet_kg: f64,
    pub withdrawn: Vec<PerishableBatch>,
    pub remaining: Vec<PerishableBatch>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartialBatch {
    pub withdrawn_wet_kg: f64,
    pub remaining_wet_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerishablePrefix {
    pub expired: usize,
    /// Fully withdrawn batches after the expired prefix.
    pub depleted: usize,
    /// A partial withdrawal, if any, at index `expired + depleted`.
    pub partial: Option<PartialBatch>,
    pub expired_wet_kg: f64,
    pub withdrawn_wet_kg: f64,
    pub unmet_wet_kg: f64,
}

/// Plan expiry and earliest-deadline withdrawal without copying any batches.
/// The first partially withdrawn batch ends the take. The owner applies the
/// result to the original ordered batches and retains their deadlines.
pub fn plan_perishable_prefix(
    batches: &[PerishableBatch],
    now_tick: u64,
    requested_wet_kg: f64,
) -> Result<PerishablePrefix, StorageError> {
    plan_perishable_prefix_with_roundoff(batches, now_tick, requested_wet_kg, 0.0)
}

pub(crate) fn plan_perishable_prefix_with_roundoff(
    batches: &[PerishableBatch],
    now_tick: u64,
    requested_wet_kg: f64,
    roundoff_wet_kg: f64,
) -> Result<PerishablePrefix, StorageError> {
    if !valid_mass(requested_wet_kg)
        || batches.iter().any(|batch| !valid_mass(batch.wet_kg))
        || !batches.iter().map(|batch| batch.wet_kg).sum::<f64>().is_finite()
    {
        return Err(StorageError::Mass);
    }
    if batches.windows(2).any(|pair| pair[0].expires_at_tick > pair[1].expires_at_tick) {
        return Err(StorageError::ExpiryOrder);
    }

    let cutoff = batches.partition_point(|batch| batch.expires_at_tick <= now_tick);
    let (expired, available) = batches.split_at(cutoff);
    let mut depleted = 0;
    let mut partial = None;
    let mut withdrawn_wet_kg = 0.0;
    for batch in available {
        if withdrawn_wet_kg >= requested_wet_kg {
            break;
        }
        let residual = requested_wet_kg - withdrawn_wet_kg;
        // The rounded remainder stays unserved, with no fictitious stock debit.
        if withdrawn_wet_kg > 0.0 && residual <= roundoff_wet_kg {
            break;
        }
        let (debit, left) = debit_batch(batch.wet_kg, residual)?;
        withdrawn_wet_kg += debit;
        if left > 0.0 {
            partial = Some(PartialBatch { withdrawn_wet_kg: debit, remaining_wet_kg: left });
            break;
        }
        depleted += 1;
    }
    Ok(PerishablePrefix {
        expired: cutoff,
        depleted,
        partial,
        expired_wet_kg: expired.iter().fold(0.0, |total, batch| total + batch.wet_kg),
        withdrawn_wet_kg,
        unmet_wet_kg: (requested_wet_kg - withdrawn_wet_kg).max(0.0),
    })
}

/// Materialize withdrawn and remaining cohorts. This owned form preserves its
/// original treatment of any residual demand after a rounded partial debit.
/// A zero withdrawal still processes expiry at or before `now_tick`.
pub fn plan_perishable_withdrawal(
    batches: &[PerishableBatch],
    now_tick: u64,
    requested_wet_kg: f64,
) -> Result<PerishableWithdrawal, StorageError> {
    let plan = plan_perishable_prefix(batches, now_tick, requested_wet_kg)?;
    let partial_index = plan.expired + plan.depleted;
    let mut withdrawn: Vec<_> = batches[plan.expired..partial_index].iter().copied()
        .filter(|batch| batch.wet_kg > 0.0).collect();
    let mut remaining = Vec::new();
    let mut rest = &batches[partial_index..];
    let mut withdrawn_kg = plan.withdrawn_wet_kg;
    if let Some(partial) = plan.partial {
        let batch = rest[0];
        withdrawn.push(PerishableBatch { wet_kg: partial.withdrawn_wet_kg, ..batch });
        remaining.push(PerishableBatch { wet_kg: partial.remaining_wet_kg, ..batch });
        rest = &rest[1..];
    }
    for &batch in rest {
        let request = (requested_wet_kg - withdrawn_kg).max(0.0);
        let (debit, left) = debit_batch(batch.wet_kg, request)?;
        if debit > 0.0 {
            withdrawn_kg += debit;
            withdrawn.push(PerishableBatch { wet_kg: debit, ..batch });
        }
        if left > 0.0 {
            remaining.push(PerishableBatch { wet_kg: left, ..batch });
        }
    }
    Ok(PerishableWithdrawal {
        expired_wet_kg: plan.expired_wet_kg,
        withdrawn_wet_kg: withdrawn_kg,
        unmet_wet_kg: (requested_wet_kg - withdrawn_kg).max(0.0),
        withdrawn,
        remaining,
    })
}

fn debit_batch(available: f64, requested: f64) -> Result<(f64, f64), StorageError> {
    let debit = available.min(requested);
    let left = available - debit;
    if debit > 0.0 && left == available {
        return Err(StorageError::Mass);
    }
    Ok((debit, left))
}
