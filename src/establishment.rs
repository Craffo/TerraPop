//! Expected crop establishment from a committed sowing and resolved seedbed days.

use std::{error::Error, fmt};

use crate::phenology::{DailyMean, ThermalClock, ThermalError, ThermalParameters, ThermalSnapshot};

const MODEL_VERSION: u16 = 1;
const MAX_EXACT_COUNT: u64 = 1 << f64::MANTISSA_DIGITS;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SownSeed {
    Counted(u64),
    /// Both masses use the same as-sown moisture and cleaning basis.
    MassEstimate {
        sown_kg: f64,
        thousand_seed_mass_g: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeedStandInput {
    pub sown_seed: SownSeed,
    pub field_area_m2: f64,
    /// Normal seedlings as a fraction of seeds in a representative lab test.
    pub normal_germination_fraction: f64,
    /// Expected field establishment conditional on normal laboratory germination.
    pub field_establishment_fraction: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planting {
    pub stand_input: SeedStandInput,
    /// Soil temperature and water access must represent this depth.
    pub placement_depth_m: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeedlingEstimate {
    pub sown_count: f64,
    pub lab_normal_count: f64,
    pub expected_plants: f64,
    pub expected_plants_per_m2: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeedbedDay {
    pub day: u32,
    pub soil_mean_celsius_at_placement: f64,
    /// Resolved from a measurement or an explicit seedbed policy.
    pub water_allows_germination: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EstablishmentStatus {
    Waiting,
    Emerged { day: u32, stand: SeedlingEstimate },
    ZeroStand { day: u32 },
    WindowMissed { day: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EstablishmentStep {
    pub credited_celsius_days: f64,
    pub status: EstablishmentStatus,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EstablishmentSnapshot {
    pub model_version: u16,
    pub planting: Planting,
    pub latest_emergence_day: u32,
    pub clock: ThermalSnapshot,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EstablishmentError {
    Planting,
    Window,
    Snapshot,
    Closed,
    Thermal(ThermalError),
}

impl fmt::Display for EstablishmentError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Planting => out.write_str(
                "invalid sown seed quantity, mass basis, field or establishment fractions",
            ),
            Self::Window => out.write_str("invalid first eligible day or last emergence day"),
            Self::Snapshot => out.write_str("invalid or unsupported establishment snapshot"),
            Self::Closed => out.write_str("establishment has already closed"),
            Self::Thermal(error) => error.fmt(out),
        }
    }
}

impl Error for EstablishmentError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Establishment {
    planting: Planting,
    estimate: SeedlingEstimate,
    latest_emergence_day: u32,
    clock: ThermalClock,
}

impl Establishment {
    /// A caller starts this model after committing the physical sowing. Seed
    /// counts and germination describe expected plants over the planted area.
    /// The caller sets both the first credited day and an inclusive deadline.
    pub fn new(
        planting: Planting,
        thermal: ThermalParameters,
        first_eligible_day: u32,
        latest_emergence_day: u32,
    ) -> Result<Self, EstablishmentError> {
        let clock =
            ThermalClock::new(thermal, first_eligible_day).map_err(EstablishmentError::Thermal)?;
        Self::restore(EstablishmentSnapshot {
            model_version: MODEL_VERSION,
            planting,
            latest_emergence_day,
            clock: clock.snapshot(),
        })
    }

    pub fn restore(snapshot: EstablishmentSnapshot) -> Result<Self, EstablishmentError> {
        if snapshot.model_version != MODEL_VERSION {
            return Err(EstablishmentError::Snapshot);
        }
        let end = snapshot.latest_emergence_day;
        if end == u32::MAX || end < snapshot.clock.first_day {
            return Err(EstablishmentError::Window);
        }
        if !nonnegative(snapshot.planting.placement_depth_m) {
            return Err(EstablishmentError::Planting);
        }
        let clock = ThermalClock::restore(snapshot.clock).map_err(EstablishmentError::Thermal)?;
        if snapshot.clock.next_day > end + 1
            || snapshot
                .clock
                .reached_on
                .is_some_and(|day| day + 1 != snapshot.clock.next_day)
        {
            return Err(EstablishmentError::Snapshot);
        }
        Ok(Self {
            planting: snapshot.planting,
            estimate: estimate_seedlings(snapshot.planting.stand_input)?,
            latest_emergence_day: end,
            clock,
        })
    }

    pub fn snapshot(self) -> EstablishmentSnapshot {
        EstablishmentSnapshot {
            model_version: MODEL_VERSION,
            planting: self.planting,
            latest_emergence_day: self.latest_emergence_day,
            clock: self.clock.snapshot(),
        }
    }

    pub fn status(&self) -> EstablishmentStatus {
        let clock = self.clock.snapshot();
        if let Some(day) = clock.reached_on {
            if self.estimate.expected_plants > 0.0 {
                EstablishmentStatus::Emerged {
                    day,
                    stand: self.estimate,
                }
            } else {
                EstablishmentStatus::ZeroStand { day }
            }
        } else if clock.next_day > self.latest_emergence_day {
            EstablishmentStatus::WindowMissed {
                day: self.latest_emergence_day,
            }
        } else {
            EstablishmentStatus::Waiting
        }
    }

    /// Credit heat only on days with available seedbed water. Dry days still
    /// consume the calendar window. A crossing on the final day takes effect.
    /// This is a declared gate rather than a fitted germination-rate response.
    pub fn advance(
        &mut self,
        seedbed: SeedbedDay,
    ) -> Result<EstablishmentStep, EstablishmentError> {
        if self.status() != EstablishmentStatus::Waiting {
            return Err(EstablishmentError::Closed);
        }
        if !seedbed.soil_mean_celsius_at_placement.is_finite() {
            return Err(EstablishmentError::Thermal(ThermalError::Temperature));
        }
        let forcing = if seedbed.water_allows_germination {
            seedbed.soil_mean_celsius_at_placement
        } else {
            self.clock.snapshot().parameters.base_celsius
        };
        let step = self
            .clock
            .advance(DailyMean {
                day: seedbed.day,
                mean_celsius: forcing,
            })
            .map_err(EstablishmentError::Thermal)?;
        Ok(EstablishmentStep {
            credited_celsius_days: step.credited_celsius_days,
            status: self.status(),
        })
    }
}

/// Estimate the stand conditional on reaching emergence. This does not
/// estimate the timing or infer seedbed conditions from a germination test.
pub fn estimate_seedlings(
    planting: SeedStandInput,
) -> Result<SeedlingEstimate, EstablishmentError> {
    if !planting.field_area_m2.is_finite()
        || planting.field_area_m2 <= 0.0
        || !(0.0..=1.0).contains(&planting.normal_germination_fraction)
        || !(0.0..=1.0).contains(&planting.field_establishment_fraction)
    {
        return Err(EstablishmentError::Planting);
    }
    let sown_count = match planting.sown_seed {
        SownSeed::Counted(count) if count <= MAX_EXACT_COUNT => count as f64,
        SownSeed::MassEstimate {
            sown_kg,
            thousand_seed_mass_g,
        } if nonnegative(sown_kg)
            && thousand_seed_mass_g.is_finite()
            && thousand_seed_mass_g > 0.0 =>
        {
            let count = (sown_kg / thousand_seed_mass_g) * 1_000_000.0;
            if sown_kg > 0.0 && count == 0.0 {
                return Err(EstablishmentError::Planting);
            }
            count
        }
        _ => return Err(EstablishmentError::Planting),
    };
    let lab_normal_count = sown_count * planting.normal_germination_fraction;
    let expected_plants = lab_normal_count * planting.field_establishment_fraction;
    let expected_plants_per_m2 = expected_plants / planting.field_area_m2;
    if !sown_count.is_finite()
        || sown_count > MAX_EXACT_COUNT as f64
        || !expected_plants_per_m2.is_finite()
    {
        return Err(EstablishmentError::Planting);
    }
    Ok(SeedlingEstimate {
        sown_count,
        lab_normal_count,
        expected_plants,
        expected_plants_per_m2,
    })
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
