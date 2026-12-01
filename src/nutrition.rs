//! Food allocation with a resolved pantry and an explicit household ration policy.

use std::{error::Error, fmt};

pub mod pantry;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdibleStock {
    /// Available edible wet mass after access, reservations and expiration.
    pub available_kg: f64,
    pub energy_kcal_per_kg: f64,
    pub protein_kg_per_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RationInput {
    pub energy_needed_kcal: f64,
    pub protein_needed_kg: f64,
    /// Each role has a separate accessible stock.
    pub supplements: [Option<EdibleStock>; 2],
    pub staples: [Option<EdibleStock>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RationPolicy {
    /// Caps on each supplement as a share of the original energy requirement.
    pub supplement_shares: [f64; 2],
    /// Initial share of the residual energy assigned to the first staple.
    pub first_staple_share: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RationAllocation {
    pub supplement_kg: [f64; 2],
    pub staple_kg: [f64; 2],
    pub served_energy_kcal: f64,
    pub served_protein_kg: f64,
    pub unmet_energy_kcal: f64,
    pub unmet_protein_kg: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Serving {
    FirstSupplement,
    SecondSupplement,
    FirstStaple,
    SecondStaple,
    FirstStapleTopUp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServingRequest {
    pub serving: Serving,
    pub energy_limit_kcal: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ServingReceipt {
    pub edible_kg: f64,
    pub energy_kcal: f64,
    pub protein_kg: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct RationSequence {
    policy: RationPolicy,
    energy_needed_kcal: f64,
    protein_needed_kg: f64,
    receipts: [ServingReceipt; 5],
    next: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RationError {
    NeedsOrStock,
    Policy,
    Unrepresentable,
    Receipt,
}

impl fmt::Display for RationError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::NeedsOrStock => "invalid needs, accessible food stock or edible composition",
            Self::Policy => "invalid ration shares",
            Self::Unrepresentable => "ration totals cannot be represented",
            Self::Receipt => "invalid or out-of-order serving receipt",
        })
    }
}

impl Error for RationError {}

impl RationSequence {
    pub fn new(
        energy_needed_kcal: f64,
        protein_needed_kg: f64,
        policy: RationPolicy,
    ) -> Result<Self, RationError> {
        if !nonnegative(energy_needed_kcal) || !nonnegative(protein_needed_kg) {
            return Err(RationError::NeedsOrStock);
        }
        let [first, second] = policy.supplement_shares;
        if !(0.0..=1.0).contains(&first)
            || !(0.0..=1.0).contains(&second)
            || first + second > 1.0
            || !(0.0..=1.0).contains(&policy.first_staple_share)
        {
            return Err(RationError::Policy);
        }
        Ok(Self {
            policy,
            energy_needed_kcal,
            protein_needed_kg,
            receipts: [ServingReceipt::default(); 5],
            next: 0,
        })
    }

    /// Ask for the next serving. Later requests use actual earlier receipts.
    pub fn next_request(&self) -> Option<ServingRequest> {
        let [first, second, staple, alternate, _] = self.receipts;
        let residual = (self.energy_needed_kcal - first.energy_kcal - second.energy_kcal).max(0.0);
        let (serving, energy_limit_kcal) = match self.next {
            0 => (Serving::FirstSupplement, self.energy_needed_kcal * self.policy.supplement_shares[0]),
            1 => (Serving::SecondSupplement, self.energy_needed_kcal * self.policy.supplement_shares[1]),
            2 => (Serving::FirstStaple, residual * self.policy.first_staple_share),
            3 => (Serving::SecondStaple, residual - staple.energy_kcal),
            4 => (Serving::FirstStapleTopUp, residual - staple.energy_kcal - alternate.energy_kcal),
            _ => return None,
        };
        Some(ServingRequest { serving, energy_limit_kcal: energy_limit_kcal.max(0.0) })
    }

    /// Return the actual edible mass and nutrients withdrawn by the host.
    /// Invalid or repeated receipts leave the sequence unchanged.
    pub fn accept(&mut self, serving: Serving, receipt: ServingReceipt) -> Result<(), RationError> {
        let request = self.next_request().ok_or(RationError::Receipt)?;
        let limit = request.energy_limit_kcal;
        // The host converts the energy request to kg and multiplies back.
        let tolerance = (8.0 * f64::EPSILON) * limit;
        if serving != request.serving
            || !nonnegative(receipt.edible_kg)
            || !nonnegative(receipt.energy_kcal)
            || !nonnegative(receipt.protein_kg)
            || receipt.protein_kg > receipt.edible_kg
            || (receipt.edible_kg == 0.0 && receipt.energy_kcal != 0.0)
            || receipt.energy_kcal - limit > tolerance
        {
            return Err(RationError::Receipt);
        }
        self.receipts[self.next] = receipt;
        self.next += 1;
        Ok(())
    }

    pub fn allocation(&self) -> Result<Option<RationAllocation>, RationError> {
        if self.next < self.receipts.len() {
            return Ok(None);
        }
        let [first, second, staple, alternate, top_up] = self.receipts;
        let served_energy = self.receipts.iter().map(|receipt| receipt.energy_kcal).sum::<f64>();
        let protein = self.receipts.iter().map(|receipt| receipt.protein_kg).sum::<f64>();
        let staple_kg = staple.edible_kg + top_up.edible_kg;
        if !served_energy.is_finite() || !protein.is_finite() || !staple_kg.is_finite() {
            return Err(RationError::Unrepresentable);
        }
        Ok(Some(RationAllocation {
            supplement_kg: [first.edible_kg, second.edible_kg],
            staple_kg: [staple_kg, alternate.edible_kg],
            served_energy_kcal: served_energy,
            served_protein_kg: protein,
            unmet_energy_kcal: (self.energy_needed_kcal - served_energy).max(0.0),
            unmet_protein_kg: (self.protein_needed_kg - protein).max(0.0),
        }))
    }
}

/// Serve two capped supplements, then split the remaining energy target between
/// staples. The first staple can cover a shortfall after the second is served.
/// Report protein adequacy independently. This operation proposes debits and
/// does not alter stock, choose recipes or optimize a diet.
pub fn allocate_ration(input: RationInput, policy: RationPolicy) -> Result<RationAllocation, RationError> {
    if input.supplements.into_iter().chain(input.staples).flatten().any(|food| {
            !nonnegative(food.available_kg)
                || !food.energy_kcal_per_kg.is_finite()
                || food.energy_kcal_per_kg <= 0.0
                || !(0.0..=1.0).contains(&food.protein_kg_per_kg)
        })
    {
        return Err(RationError::NeedsOrStock);
    }
    let mut sequence = RationSequence::new(input.energy_needed_kcal, input.protein_needed_kg, policy)?;
    let [mut supplement_a, mut supplement_b] = input.supplements;
    let [mut staple_a, mut staple_b] = input.staples;
    while let Some(request) = sequence.next_request() {
        let stock = match request.serving {
            Serving::FirstSupplement => &mut supplement_a,
            Serving::SecondSupplement => &mut supplement_b,
            Serving::FirstStaple | Serving::FirstStapleTopUp => &mut staple_a,
            Serving::SecondStaple => &mut staple_b,
        };
        let mut receipt = ServingReceipt::default();
        if let Some(stock) = stock {
            let kg = stock.available_kg.min(request.energy_limit_kcal / stock.energy_kcal_per_kg);
            let remaining = stock.available_kg - kg;
            if kg > 0.0 && remaining == stock.available_kg {
                return Err(RationError::Unrepresentable);
            }
            stock.available_kg = remaining;
            receipt = ServingReceipt {
                edible_kg: kg,
                energy_kcal: kg * stock.energy_kcal_per_kg,
                protein_kg: kg * stock.protein_kg_per_kg,
            };
        }
        sequence.accept(request.serving, receipt)?;
    }
    Ok(sequence.allocation()?.expect("all serving requests were answered"))
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
