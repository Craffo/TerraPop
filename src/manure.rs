//! Nitrogen accounting for allocated feed, measured excreta and manure recovery.

use std::{collections::BTreeMap, error::Error, fmt};

use crate::livestock::MixedFarmPlan;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExcretionInput {
    /// Nitrogen actually ingested over the declared group and period.
    pub intake_n_g: f64,
    pub fecal_n_g: f64,
    pub urinary_n_g: f64,
    /// A separately reported value with caller-supplied provenance. It can
    /// be negative when body nitrogen is mobilized.
    pub reported_retention_n_g: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NitrogenBalance {
    input: ExcretionInput,
    excreted_n_g: f64,
    apparent_retention_n_g: f64,
    unreconciled_n_g: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManurePolicy {
    pub fecal_collection_fraction: f64,
    pub urinary_collection_fraction: f64,
    pub storage_loss_fraction: f64,
    /// Plant-available share on the receiving field over a declared period.
    pub period_available_fraction: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManureRecovery {
    pub uncollected_n_g: f64,
    pub collected_n_g: f64,
    pub storage_loss_n_g: f64,
    pub field_total_n_g: f64,
    pub period_available_n_g: f64,
    pub field_other_n_g: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NitrogenError {
    Composition,
    IntakeOrExcretion,
    Recovery,
}

impl fmt::Display for NitrogenError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Composition => "duplicate or invalid nitrogen composition in grams per dry kilogram",
            Self::IntakeOrExcretion => "invalid nitrogen quantity or unrepresentable balance",
            Self::Recovery => "manure collection, loss and availability fractions must be in [0, 1]",
        })
    }
}

impl Error for NitrogenError {}

/// Sum nitrogen offered by the planned ration using grams of nitrogen per
/// dry kilogram. Grain lot IDs and other feed pool IDs have separate maps.
/// Missing composition for an allocated positive quantity returns `None`.
/// Use this as intake only when the offered feed was actually consumed.
pub fn nitrogen_in_allocated_feed(
    plan: &MixedFarmPlan, grain_n_g_per_dry_kg: &[(u64, f64)], other_feed_n_g_per_dry_kg: &[(u64, f64)],
) -> Result<Option<f64>, NitrogenError> {
    let grain = composition_by_id(grain_n_g_per_dry_kg)?;
    let alternatives = composition_by_id(other_feed_n_g_per_dry_kg)?;
    let grain_quantities = plan.grain_feed.iter().map(|lot| {
        (lot.withdrawal.withdrawn.dry_kg(), grain.get(&lot.lot_id))
    });
    let alternative_quantities = plan.alternative_feed.iter().map(|feed| {
        (feed.dry_kg_taken, alternatives.get(&feed.pool_id))
    });
    let mut known = true;
    let mut total = 0.0;
    for (dry_kg, composition) in grain_quantities.chain(alternative_quantities) {
        if !nonnegative(dry_kg) {
            return Err(NitrogenError::IntakeOrExcretion);
        }
        if let Some(&density) = composition {
            total += dry_kg * density;
        } else if dry_kg > 0.0 {
            known = false;
        }
    }
    if !total.is_finite() {
        return Err(NitrogenError::IntakeOrExcretion);
    }
    Ok(known.then_some(total))
}

impl NitrogenBalance {
    /// Reconcile one animal group over one period. The apparent retention
    /// residual can include unmeasured flows and rounding. Separate reported
    /// retention exposes a discrepancy rather than crediting it to manure.
    pub fn reconcile(input: ExcretionInput) -> Result<Self, NitrogenError> {
        if ![input.intake_n_g, input.fecal_n_g, input.urinary_n_g].into_iter().all(nonnegative) {
            return Err(NitrogenError::IntakeOrExcretion);
        }
        let excreted_n_g = input.fecal_n_g + input.urinary_n_g;
        let apparent_retention_n_g = input.intake_n_g - excreted_n_g;
        let unreconciled_n_g = input.reported_retention_n_g.map(|reported| apparent_retention_n_g - reported);
        if !apparent_retention_n_g.is_finite() || unreconciled_n_g.is_some_and(|residual| !residual.is_finite()) {
            return Err(NitrogenError::IntakeOrExcretion);
        }
        Ok(Self { input, excreted_n_g, apparent_retention_n_g, unreconciled_n_g })
    }

    pub fn apparent_retention_n_g(&self) -> f64 {
        self.apparent_retention_n_g
    }

    pub fn unreconciled_n_g(&self) -> Option<f64> {
        self.unreconciled_n_g
    }

    /// Partition measured excretion only. The caller supplies and applies a
    /// site-specific policy once. Field availability is separate from uptake.
    pub fn recover_manure(&self, policy: ManurePolicy) -> Result<ManureRecovery, NitrogenError> {
        if ![
            policy.fecal_collection_fraction, policy.urinary_collection_fraction,
            policy.storage_loss_fraction, policy.period_available_fraction,
        ].into_iter().all(|fraction| (0.0..=1.0).contains(&fraction)) {
            return Err(NitrogenError::Recovery);
        }
        let collected_n_g = self.input.fecal_n_g * policy.fecal_collection_fraction
            + self.input.urinary_n_g * policy.urinary_collection_fraction;
        let storage_loss_n_g = collected_n_g * policy.storage_loss_fraction;
        let field_total_n_g = collected_n_g - storage_loss_n_g;
        let period_available_n_g = field_total_n_g * policy.period_available_fraction;
        Ok(ManureRecovery {
            uncollected_n_g: self.excreted_n_g - collected_n_g,
            collected_n_g, storage_loss_n_g, field_total_n_g, period_available_n_g,
            field_other_n_g: field_total_n_g - period_available_n_g,
        })
    }
}

fn composition_by_id(entries: &[(u64, f64)]) -> Result<BTreeMap<u64, f64>, NitrogenError> {
    let mut result = BTreeMap::new();
    for &(id, density) in entries {
        if !(0.0..=1000.0).contains(&density) || result.insert(id, density).is_some() {
            return Err(NitrogenError::Composition);
        }
    }
    Ok(result)
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
