//! Water and dry-matter accounting for a homogeneous grain lot.

use std::{collections::BTreeSet, error::Error, fmt};

pub mod perishable;
pub mod retained_seed;
pub mod seed_survival;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GrainMass {
    dry_kg: f64,
    water_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoistureChange {
    pub mass: GrainMass,
    /// Water added, or negative water removed, in kg.
    pub water_delta_kg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainWithdrawal {
    pub withdrawn: GrainMass,
    pub remaining: GrainMass,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LotDisposition {
    Food,
    /// An assessed, physically separated planting lot.
    PlantableSeed,
    UnassessedSeed,
    IneligibleSeed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WithdrawalPurpose {
    Food,
    Planting,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainLot {
    pub id: u64,
    pub available_since_day: u32,
    pub disposition: LotDisposition,
    pub mass: GrainMass,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LotMovement {
    pub lot_id: u64,
    pub withdrawal: GrainWithdrawal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WithdrawalPlan {
    pub movements: Vec<LotMovement>,
    pub unmet_wet_kg: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageError {
    Mass,
    Moisture,
    DuplicateLot(u64),
    ExpiryOrder,
}

impl fmt::Display for StorageError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mass => out.write_str("grain masses must be finite and nonnegative with dry matter in a nonempty lot"),
            Self::Moisture => out.write_str("wet-basis water fraction must be in [0, 1)"),
            Self::DuplicateLot(id) => write!(out, "duplicate grain lot ID {id}"),
            Self::ExpiryOrder => out.write_str("food cohorts must be ordered by expiration tick"),
        }
    }
}

impl Error for StorageError {}

impl GrainMass {
    pub fn from_parts(dry_kg: f64, water_kg: f64) -> Result<Self, StorageError> {
        let wet_kg = dry_kg + water_kg;
        if !valid_mass(dry_kg)
            || !valid_mass(water_kg)
            || !wet_kg.is_finite()
            || (water_kg > 0.0 && wet_kg <= water_kg)
        {
            return Err(StorageError::Mass);
        }
        Ok(Self { dry_kg, water_kg })
    }

    pub fn from_wet_kg(wet_kg: f64, water_fraction: f64) -> Result<Self, StorageError> {
        if !valid_mass(wet_kg) {
            return Err(StorageError::Mass);
        }
        if !(0.0..1.0).contains(&water_fraction) {
            return Err(StorageError::Moisture);
        }
        let water_kg = wet_kg * water_fraction;
        Self::from_parts(wet_kg - water_kg, water_kg)
    }

    pub fn dry_kg(self) -> f64 {
        self.dry_kg
    }

    pub fn water_kg(self) -> f64 {
        self.water_kg
    }

    pub fn wet_kg(self) -> f64 {
        self.dry_kg + self.water_kg
    }

    pub fn water_fraction(self) -> Option<f64> {
        let wet_kg = self.wet_kg();
        (wet_kg > 0.0).then(|| self.water_kg / wet_kg)
    }

    /// Reconcile a declared moisture target by transferring water only.
    /// The caller determines whether and when that target can be achieved.
    pub fn with_moisture(self, water_fraction: f64) -> Result<MoistureChange, StorageError> {
        if !(0.0..1.0).contains(&water_fraction) {
            return Err(StorageError::Moisture);
        }
        let water_kg = if self.water_fraction() == Some(water_fraction) {
            self.water_kg
        } else {
            (self.dry_kg * water_fraction) / (1.0 - water_fraction)
        };
        Ok(MoistureChange {
            mass: Self::from_parts(self.dry_kg, water_kg)?,
            water_delta_kg: water_kg - self.water_kg,
        })
    }

    /// Withdraw wet mass, capped by the available lot, at its existing composition.
    pub fn withdraw(self, requested_wet_kg: f64) -> Result<GrainWithdrawal, StorageError> {
        self.withdraw_from_basis(requested_wet_kg, self.wet_kg())
    }

    fn withdraw_from_basis(self, requested_kg: f64, available_kg: f64) -> Result<GrainWithdrawal, StorageError> {
        if !valid_mass(requested_kg) {
            return Err(StorageError::Mass);
        }
        let withdrawn = if requested_kg >= available_kg {
            self
        } else {
            let share = requested_kg / available_kg;
            Self::from_parts(self.dry_kg * share, self.water_kg * share)?
        };
        let remaining = Self::from_parts(
            self.dry_kg - withdrawn.dry_kg,
            self.water_kg - withdrawn.water_kg,
        )?;
        Ok(GrainWithdrawal { withdrawn, remaining })
    }
}

/// Plan one withdrawal from lots in the caller's ownership and access scope.
/// Select by availability day, then stable ID. A caller applies the plan once
/// to the same lot state; planning itself changes no inventory.
pub fn plan_grain_withdrawal(
    lots: &[GrainLot],
    purpose: WithdrawalPurpose,
    as_of_day: u32,
    requested_wet_kg: f64,
) -> Result<WithdrawalPlan, StorageError> {
    let disposition = match purpose {
        WithdrawalPurpose::Food => LotDisposition::Food,
        WithdrawalPurpose::Planting => LotDisposition::PlantableSeed,
    };
    let (movements, unmet_wet_kg) = plan_on_basis(
        lots, disposition, as_of_day, requested_wet_kg, GrainMass::wet_kg, |_| true,
    )?;
    Ok(WithdrawalPlan { movements, unmet_wet_kg })
}

pub(crate) fn plan_dry_food_withdrawal(
    lots: &[GrainLot], as_of_day: u32, requested_dry_kg: f64, eligible_ids: &BTreeSet<u64>,
) -> Result<(Vec<LotMovement>, f64), StorageError> {
    plan_on_basis(lots, LotDisposition::Food, as_of_day, requested_dry_kg, GrainMass::dry_kg,
        |lot| eligible_ids.contains(&lot.id),
    )
}

fn plan_on_basis(
    lots: &[GrainLot], disposition: LotDisposition, as_of_day: u32,
    requested_kg: f64, measure: fn(GrainMass) -> f64, accepts: impl Fn(&GrainLot) -> bool,
) -> Result<(Vec<LotMovement>, f64), StorageError> {
    if !valid_mass(requested_kg) {
        return Err(StorageError::Mass);
    }
    let mut ids = BTreeSet::new();
    let mut eligible = Vec::new();
    for lot in lots {
        if !ids.insert(lot.id) {
            return Err(StorageError::DuplicateLot(lot.id));
        }
        if lot.available_since_day <= as_of_day
            && lot.disposition == disposition
            && lot.mass.wet_kg() > 0.0
            && accepts(lot)
        {
            eligible.push(lot);
        }
    }
    eligible.sort_unstable_by_key(|lot| (lot.available_since_day, lot.id));

    let mut movements = Vec::new();
    let mut unmet_kg = requested_kg;
    for lot in eligible {
        if unmet_kg == 0.0 {
            break;
        }
        let withdrawal = lot.mass.withdraw_from_basis(unmet_kg, measure(lot.mass))?;
        let withdrawn = measure(withdrawal.withdrawn);
        if withdrawn > 0.0 && measure(withdrawal.remaining) < measure(lot.mass) {
            unmet_kg = (unmet_kg - withdrawn).max(0.0);
            movements.push(LotMovement { lot_id: lot.id, withdrawal });
        }
    }
    Ok((movements, unmet_kg))
}

fn valid_mass(kg: f64) -> bool {
    kg.is_finite() && kg >= 0.0
}
