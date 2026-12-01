//! Ordered surface water accounting for a bunded paddy.

use std::{error::Error, fmt};

use crate::represents_movement;

const MODEL_VERSION: u16 = 1;

/// Depth equivalents in mm over the same field area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaddyEvent {
    Rain(f64),
    /// Water actually delivered to the field, after conveyance losses.
    Irrigation(f64),
    RunOn(f64),
    /// Evaporation drawn from ponded water only.
    SurfaceEvaporation(f64),
    LateralSeepage(f64),
    /// Water crossing the soil surface into a separate subsurface balance.
    SoilIntake(f64),
    /// Ordered outlet release, or an observed surface outlet flow for replay.
    OutletDischarge(f64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PondWithdrawal {
    pub served_mm: f64,
    pub unserved_mm: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaddyBalance {
    pub opening_mm: f64,
    pub closing_mm: f64,
    pub rain_mm: f64,
    pub irrigation_mm: f64,
    pub run_on_mm: f64,
    pub spill_mm: f64,
    pub evaporation: PondWithdrawal,
    pub seepage: PondWithdrawal,
    pub soil_transfer: PondWithdrawal,
    pub drainage: PondWithdrawal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaddySnapshot {
    pub model_version: u16,
    pub crest_mm: f64,
    pub ponded_depth_mm: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaddyError {
    InvalidState,
    Flux,
    Unrepresentable,
}

impl fmt::Display for PaddyError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InvalidState => {
                "ponded depth must lie between the field bed and the finite crest"
            }
            Self::Flux => "paddy flux must be finite and nonnegative",
            Self::Unrepresentable => "ponded movement or accumulated receipt cannot be represented",
        })
    }
}

impl Error for PaddyError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paddy {
    crest_mm: f64,
    ponded_depth_mm: f64,
}

impl Paddy {
    pub fn new(crest_mm: f64, ponded_depth_mm: f64) -> Result<Self, PaddyError> {
        if !crest_mm.is_finite() || !(0.0..=crest_mm).contains(&ponded_depth_mm) {
            return Err(PaddyError::InvalidState);
        }
        Ok(Self {
            crest_mm: crest_mm + 0.0,
            ponded_depth_mm: ponded_depth_mm + 0.0,
        })
    }

    pub fn ponded_depth_mm(&self) -> f64 {
        self.ponded_depth_mm
    }

    pub fn snapshot(&self) -> PaddySnapshot {
        PaddySnapshot {
            model_version: MODEL_VERSION,
            crest_mm: self.crest_mm,
            ponded_depth_mm: self.ponded_depth_mm,
        }
    }

    pub fn restore(snapshot: PaddySnapshot) -> Result<Self, PaddyError> {
        if snapshot.model_version != MODEL_VERSION {
            return Err(PaddyError::InvalidState);
        }
        Self::new(snapshot.crest_mm, snapshot.ponded_depth_mm)
    }

    /// Apply fluxes in supplied order. Inputs above the crest spill immediately.
    /// Withdrawals stop at the bed and report any unserved pond demand. Stage
    /// external water deliveries and soil transfers with the same commit.
    /// A failed batch leaves the pond untouched.
    pub fn advance(&mut self, events: &[PaddyEvent]) -> Result<PaddyBalance, PaddyError> {
        let mut receipt = PaddyBalance {
            opening_mm: self.ponded_depth_mm,
            closing_mm: self.ponded_depth_mm,
            ..PaddyBalance::default()
        };
        for &event in events {
            let depth = &mut receipt.closing_mm;
            let overflow = &mut receipt.spill_mm;
            match event {
                PaddyEvent::Rain(mm) => self.enter(depth, overflow, &mut receipt.rain_mm, mm)?,
                PaddyEvent::Irrigation(mm) => {
                    self.enter(depth, overflow, &mut receipt.irrigation_mm, mm)?
                }
                PaddyEvent::RunOn(mm) => self.enter(depth, overflow, &mut receipt.run_on_mm, mm)?,
                PaddyEvent::SurfaceEvaporation(mm) => {
                    withdraw(depth, &mut receipt.evaporation, mm)?
                }
                PaddyEvent::LateralSeepage(mm) => withdraw(depth, &mut receipt.seepage, mm)?,
                PaddyEvent::SoilIntake(mm) => withdraw(depth, &mut receipt.soil_transfer, mm)?,
                PaddyEvent::OutletDischarge(mm) => withdraw(depth, &mut receipt.drainage, mm)?,
            }
        }
        self.ponded_depth_mm = receipt.closing_mm;
        Ok(receipt)
    }

    fn enter(
        &self,
        depth: &mut f64,
        spill: &mut f64,
        source: &mut f64,
        mm: f64,
    ) -> Result<(), PaddyError> {
        check_flux(mm)?;
        let retained = mm.min(self.crest_mm - *depth);
        let next = (*depth + retained).min(self.crest_mm);
        if !represents_movement(next - *depth, retained) {
            return Err(PaddyError::Unrepresentable);
        }
        post(source, mm)?;
        post(spill, mm - retained)?;
        *depth = next;
        Ok(())
    }
}

fn withdraw(depth: &mut f64, sink: &mut PondWithdrawal, requested: f64) -> Result<(), PaddyError> {
    check_flux(requested)?;
    let served = requested.min(*depth);
    let next = *depth - served;
    if !represents_movement(*depth - next, served) {
        return Err(PaddyError::Unrepresentable);
    }
    post(&mut sink.served_mm, served)?;
    post(&mut sink.unserved_mm, requested - served)?;
    *depth = next;
    Ok(())
}

fn check_flux(mm: f64) -> Result<(), PaddyError> {
    if !mm.is_finite() || mm < 0.0 {
        return Err(PaddyError::Flux);
    }
    Ok(())
}

fn post(total: &mut f64, mm: f64) -> Result<(), PaddyError> {
    let next = *total + mm;
    if !next.is_finite() || !represents_movement(next - *total, mm) {
        return Err(PaddyError::Unrepresentable);
    }
    *total = next;
    Ok(())
}
