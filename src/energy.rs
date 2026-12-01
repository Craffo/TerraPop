//! Coupled electricity and water supply for one resolved pumping duty point.

use std::{error::Error, fmt};

use crate::hydrology::{IrrigationDelivery, IrrigationRequest, IrrigationWindow, WaterError};
use crate::represents_movement;

pub(crate) const STANDARD_GRAVITY_M_S2: f64 = 9.80665;

#[derive(Clone, Debug, PartialEq)]
pub struct ElectricalBudget(f64);

impl ElectricalBudget {
    pub fn new(available_j: f64) -> Result<Self, PumpError> {
        if !nonnegative(available_j) {
            return Err(PumpError::Energy);
        }
        Ok(Self(available_j + 0.0))
    }

    pub fn remaining_j(&self) -> f64 { self.0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PumpParameters {
    /// Includes lift, pressure and hydraulic losses along the pump's route.
    pub total_dynamic_head_m: f64,
    pub wire_to_water_efficiency: f64,
    pub rated_input_power_w: f64,
    pub max_flow_l_s: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ElectricPumpWindow {
    input_j_per_litre: f64,
    efficiency: f64,
    remaining_pump_volume_litres: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PumpedIrrigation {
    pub water: IrrigationDelivery,
    pub input_energy_j: f64,
    pub hydraulic_work_j: f64,
    pub conversion_loss_j: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PumpError {
    Parameters,
    Window,
    Energy,
    Unrepresentable,
    Water(WaterError),
}

impl fmt::Display for PumpError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parameters => out.write_str("invalid head, efficiency, rated power or flow"),
            Self::Window => out.write_str("invalid run duration or allocated power"),
            Self::Energy => out.write_str("available electrical energy must be finite and nonnegative"),
            Self::Unrepresentable => out.write_str("pump volume or electrical debit cannot be represented"),
            Self::Water(error) => error.fmt(out),
        }
    }
}

impl Error for PumpError {}

impl ElectricPumpWindow {
    /// The caller resolves the operating point, installed rate and share of
    /// available electrical power. The duration is actual possible run time.
    pub fn new(params: PumpParameters, duration_seconds: f64, allocated_power_w: f64) -> Result<Self, PumpError> {
        if !positive(params.total_dynamic_head_m) || !positive(params.wire_to_water_efficiency)
            || params.wire_to_water_efficiency > 1.0 || !nonnegative(params.rated_input_power_w)
            || !nonnegative(params.max_flow_l_s)
        {
            return Err(PumpError::Parameters);
        }
        if !nonnegative(duration_seconds) || !nonnegative(allocated_power_w) {
            return Err(PumpError::Window);
        }
        // Approximate water mass by one kilogram per litre.
        let input_j_per_litre = (STANDARD_GRAVITY_M_S2 * params.total_dynamic_head_m)
            / params.wire_to_water_efficiency;
        if !positive(input_j_per_litre) {
            return Err(PumpError::Unrepresentable);
        }
        let available_flow_l_s = (allocated_power_w.min(params.rated_input_power_w) / input_j_per_litre)
            .min(params.max_flow_l_s);
        let remaining_pump_volume_litres = available_flow_l_s * duration_seconds;
        if !remaining_pump_volume_litres.is_finite() {
            return Err(PumpError::Unrepresentable);
        }
        Ok(Self { input_j_per_litre, efficiency: params.wire_to_water_efficiency, remaining_pump_volume_litres })
    }

    /// Draw both water and electricity from shared budgets. A failed operation
    /// preserves both stocks and the pump's remaining operating capacity.
    pub fn deliver(
        &mut self, source: &mut IrrigationWindow, energy: &mut ElectricalBudget, request: IrrigationRequest,
    ) -> Result<PumpedIrrigation, PumpError> {
        let withdrawal_limit = (energy.0 / self.input_j_per_litre).min(self.remaining_pump_volume_litres);
        let mut next_source = source.clone();
        let water = next_source.deliver_with_limit(request, withdrawal_limit).map_err(PumpError::Water)?;
        // The litre limit already bounds the product by available energy.
        // Clamp the reverse product for floating-point rounding at that limit.
        let input_energy_j = (water.withdrawn_litres * self.input_j_per_litre).min(energy.0);
        let next_energy = energy.0 - input_energy_j;
        let next_pump_volume = self.remaining_pump_volume_litres - water.withdrawn_litres;
        if (water.withdrawn_litres > 0.0 && input_energy_j == 0.0)
            || !represents_movement(energy.0 - next_energy, input_energy_j)
            || !represents_movement(self.remaining_pump_volume_litres - next_pump_volume, water.withdrawn_litres)
        {
            return Err(PumpError::Unrepresentable);
        }
        *source = next_source;
        energy.0 = next_energy;
        self.remaining_pump_volume_litres = next_pump_volume;
        let hydraulic_work_j = input_energy_j * self.efficiency;
        Ok(PumpedIrrigation {
            water, input_energy_j, hydraulic_work_j, conversion_loss_j: input_energy_j - hydraulic_work_j,
        })
    }
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
