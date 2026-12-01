//! Water-to-shaft power and flow-limited grain milling.

use std::{error::Error, fmt};

use crate::energy::STANDARD_GRAVITY_M_S2;
use crate::food::{FoodTransformationError, MillingAllocation, MillingInput, allocate_milling};
use crate::represents_movement;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WatermillProfile {
    pub design_flow_m3_s: f64,
    pub head_m: f64,
    pub wheel_efficiency: f64,
    pub drive_efficiency: f64,
    pub idle_kw: f64,
    pub specific_kwh_per_kg: f64,
    pub feed_limit_kg_h: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WatermillRate {
    pub flow_m3_s: f64,
    pub hydraulic_kw: f64,
    pub shaft_kw: f64,
    pub grain_kg_h: f64,
}

/// Flow allocation for parallel operations during one declared interval.
/// An active machine holds its rate allocation for the interval. Route its
/// returned water separately when creating a downstream flow budget.
#[derive(Clone, Debug, PartialEq)]
pub struct ReachWindow {
    remaining_flow_m3_s: f64,
    bypass_flow_m3_s: f64,
    duration_hours: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WatermillRun {
    pub production: MillingAllocation,
    pub active_hours: f64,
    pub allocated_flow_m3_s: f64,
    pub returned_water_m3: f64,
    /// Reserved water that did not pass through the wheel while it was idle.
    pub unused_allocated_water_m3: f64,
    pub hydraulic_work_kwh: f64,
    pub conversion_loss_kwh: f64,
    pub idle_work_kwh: f64,
    pub milling_work_kwh: f64,
    pub unused_shaft_work_kwh: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WatermillError {
    Profile,
    Reach,
    StaffedTime,
    Unrepresentable,
    Milling(FoodTransformationError),
}

impl fmt::Display for WatermillError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile => out.write_str("invalid design flow, head, efficiency or milling limit"),
            Self::Reach => out.write_str("reach flow, bypass and duration must be finite and nonnegative"),
            Self::StaffedTime => out.write_str("staffed milling time must fit inside the flow interval"),
            Self::Unrepresentable => out.write_str("water, mechanical work or milling rate cannot be represented"),
            Self::Milling(error) => error.fmt(out),
        }
    }
}

impl Error for WatermillError {}

/// Resolve the mill's fixed duty point. Apply wheel and transmission losses
/// before subtracting idle demand and checking the grain feed limit.
pub fn watermill_rate(profile: WatermillProfile, reach_flow_m3_s: f64, bypass_flow_m3_s: f64) -> Result<WatermillRate, WatermillError> {
    rate_at_available_flow(profile, usable_flow(reach_flow_m3_s, bypass_flow_m3_s)?)
}

impl ReachWindow {
    pub fn new(reach_flow_m3_s: f64, bypass_flow_m3_s: f64, duration_hours: f64) -> Result<Self, WatermillError> {
        if !nonnegative(duration_hours) {
            return Err(WatermillError::Reach);
        }
        Ok(Self {
            remaining_flow_m3_s: usable_flow(reach_flow_m3_s, bypass_flow_m3_s)?,
            bypass_flow_m3_s: reach_flow_m3_s.min(bypass_flow_m3_s),
            duration_hours,
        })
    }

    pub fn remaining_flow_m3_s(&self) -> f64 { self.remaining_flow_m3_s }

    pub fn bypass_flow_m3_s(&self) -> f64 { self.bypass_flow_m3_s }

    /// Constrain an existing mass allocation by the available mill rate.
    /// A blocked or empty operation never starts the wheel. The caller applies
    /// the returned milling allocation once to its original grain and outputs.
    pub fn mill(&mut self, profile: WatermillProfile, staffed_hours: f64, input: MillingInput) -> Result<WatermillRun, WatermillError> {
        if !(0.0..=self.duration_hours).contains(&staffed_hours) {
            return Err(WatermillError::StaffedTime);
        }
        if !nonnegative(input.work_grain_kg) {
            return Err(WatermillError::Milling(FoodTransformationError::StockOrWork));
        }
        let rate = rate_at_available_flow(profile, self.remaining_flow_m3_s)?;
        let work_limit = rate.grain_kg_h * staffed_hours;
        if !work_limit.is_finite() {
            return Err(WatermillError::Unrepresentable);
        }
        let production = allocate_milling(MillingInput {
            work_grain_kg: work_limit.min(input.work_grain_kg), ..input
        }).map_err(WatermillError::Milling)?;
        let powered = production.grain_used_kg > 0.0;
        let active_hours = if powered { (production.grain_used_kg / rate.grain_kg_h).min(staffed_hours) } else { 0.0 };
        let allocated_flow_m3_s = if powered { rate.flow_m3_s } else { 0.0 };
        let remaining_flow = self.remaining_flow_m3_s - allocated_flow_m3_s;
        let returned_water_m3 = (allocated_flow_m3_s * active_hours) * 3600.0;
        let unused_allocated_water_m3 = (allocated_flow_m3_s * self.duration_hours) * 3600.0 - returned_water_m3;
        let hydraulic_work_kwh = rate.hydraulic_kw * active_hours;
        let shaft_work_kwh = rate.shaft_kw * active_hours;
        let idle_work_kwh = profile.idle_kw * active_hours;
        let milling_work_kwh = production.grain_used_kg * profile.specific_kwh_per_kg;
        let shaft_for_milling = (rate.shaft_kw - profile.idle_kw).max(0.0) * active_hours;
        if ![returned_water_m3, unused_allocated_water_m3, hydraulic_work_kwh, milling_work_kwh].into_iter().all(nonnegative)
            || (powered && (returned_water_m3 == 0.0 || milling_work_kwh == 0.0))
            || (milling_work_kwh > shaft_for_milling && !represents_movement(shaft_for_milling, milling_work_kwh))
            || !represents_movement(self.remaining_flow_m3_s - remaining_flow, allocated_flow_m3_s)
        {
            return Err(WatermillError::Unrepresentable);
        }
        self.remaining_flow_m3_s = remaining_flow;
        Ok(WatermillRun {
            production, active_hours, allocated_flow_m3_s, returned_water_m3,
            unused_allocated_water_m3, hydraulic_work_kwh,
            conversion_loss_kwh: hydraulic_work_kwh - shaft_work_kwh,
            idle_work_kwh, milling_work_kwh,
            unused_shaft_work_kwh: (shaft_for_milling - milling_work_kwh).max(0.0),
        })
    }
}

fn usable_flow(reach: f64, bypass: f64) -> Result<f64, WatermillError> {
    if !nonnegative(reach) || !nonnegative(bypass) {
        return Err(WatermillError::Reach);
    }
    Ok((reach - bypass).max(0.0))
}

fn rate_at_available_flow(profile: WatermillProfile, available: f64) -> Result<WatermillRate, WatermillError> {
    if ![profile.design_flow_m3_s, profile.head_m, profile.idle_kw, profile.feed_limit_kg_h]
        .into_iter().all(nonnegative)
        || !(0.0..=1.0).contains(&profile.wheel_efficiency)
        || !(0.0..=1.0).contains(&profile.drive_efficiency)
        || !nonnegative(profile.specific_kwh_per_kg) || profile.specific_kwh_per_kg == 0.0
    {
        return Err(WatermillError::Profile);
    }
    let flow_m3_s = profile.design_flow_m3_s.min(available);
    // At 1000 kg/m³, conversion from watts to kW cancels the density factor.
    let hydraulic_kw = (STANDARD_GRAVITY_M_S2 * flow_m3_s) * profile.head_m;
    let shaft_kw = (hydraulic_kw * profile.wheel_efficiency) * profile.drive_efficiency;
    let grain_kg_h = profile.feed_limit_kg_h.min((shaft_kw - profile.idle_kw).max(0.0) / profile.specific_kwh_per_kg);
    if !hydraulic_kw.is_finite() {
        return Err(WatermillError::Unrepresentable);
    }
    Ok(WatermillRate { flow_m3_s, hydraulic_kw, shaft_kw, grain_kg_h })
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
