//! Daily fixed-depth root-zone water accounting and shared irrigation supply.

use std::{error::Error, fmt};

use crate::represents_movement;

pub mod paddy;
pub mod regional;

pub const MODEL_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootZoneParameters {
    pub root_depth_m: f64,
    pub field_capacity_m3_m3: f64,
    pub wilting_point_m3_m3: f64,
    /// FAO-56 depletion fraction `p` for the supplied crop and ambient demand.
    pub readily_available_fraction: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterDay {
    pub rain_mm: f64,
    pub rain_runoff_mm: f64,
    /// Actual water applied and infiltrated after conveyance and other losses.
    pub net_irrigation_mm: f64,
    pub capillary_rise_mm: f64,
    /// Non-stressed daily crop evapotranspiration supplied by the caller.
    pub potential_crop_et_mm: f64,
}

/// Water supplied to the root zone during a day, independently of atmospheric demand.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterInputs {
    pub rain_mm: f64,
    pub rain_runoff_mm: f64,
    pub net_irrigation_mm: f64,
    pub capillary_rise_mm: f64,
}

impl WaterDay {
    fn inputs(self) -> WaterInputs {
        WaterInputs {
            rain_mm: self.rain_mm,
            rain_runoff_mm: self.rain_runoff_mm,
            net_irrigation_mm: self.net_irrigation_mm,
            capillary_rise_mm: self.capillary_rise_mm,
        }
    }
}

impl WaterInputs {
    fn infiltrated_mm(self) -> f64 {
        (self.rain_mm - self.rain_runoff_mm) + self.net_irrigation_mm + self.capillary_rise_mm
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterClose {
    pub deep_drainage_mm: f64,
    pub closing_depletion_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterBalance {
    pub stress_coefficient: f64,
    pub actual_crop_et_mm: f64,
    pub crop_et_shortfall_mm: f64,
    pub deep_drainage_mm: f64,
    pub closing_depletion_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootZone {
    capacity_mm: f64,
    readily_available_mm: f64,
    depletion_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootZoneSnapshot {
    pub model_version: u16,
    /// Plant-available water capacity between wilting point and field capacity.
    pub capacity_mm: f64,
    pub readily_available_mm: f64,
    pub depletion_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IrrigationWindow {
    water_remaining_litres: f64,
    release_remaining_litres: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IrrigationRequest {
    pub field_area_m2: f64,
    pub requested_net_mm: f64,
    pub delivery_efficiency: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IrrigationDelivery {
    pub withdrawn_litres: f64,
    pub applied_litres: f64,
    pub conveyance_loss_litres: f64,
    pub applied_mm: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaterError {
    Profile,
    Snapshot,
    Depletion,
    Forcing,
    ObservedEt,
    Supply,
    Delivery,
}

impl fmt::Display for WaterError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Profile => "root depth, moisture limits or depletion fraction are invalid",
            Self::Snapshot => "invalid or unsupported root-zone snapshot",
            Self::Depletion => "opening depletion must lie between field capacity and wilting point",
            Self::Forcing => "invalid daily water forcing or runoff greater than rain",
            Self::ObservedEt => "observed daily ET is invalid or exceeds water available at this boundary",
            Self::Supply => "invalid storage or release limit, or unrepresentable source debit",
            Self::Delivery => "irrigation area, depth, volume or conveyance efficiency is invalid",
        })
    }
}

impl Error for WaterError {}

impl RootZone {
    /// Initialize a fixed root depth with depletion measured from field capacity.
    /// Callers can reconstruct the model from parameters and closing depletion.
    pub fn new(params: RootZoneParameters, opening_depletion_mm: f64) -> Result<Self, WaterError> {
        let moisture_interval = params.field_capacity_m3_m3 - params.wilting_point_m3_m3;
        if !(0.0..=1.0).contains(&params.field_capacity_m3_m3)
            || !nonnegative(params.wilting_point_m3_m3)
            || moisture_interval <= 0.0
            || !positive(params.root_depth_m)
            || !(0.0..1.0).contains(&params.readily_available_fraction)
        {
            return Err(WaterError::Profile);
        }
        let capacity_mm = (moisture_interval * params.root_depth_m) * 1000.0;
        let readily_available_mm = capacity_mm * params.readily_available_fraction;
        if !positive(capacity_mm) || readily_available_mm >= capacity_mm {
            return Err(WaterError::Profile);
        }
        if !(0.0..=capacity_mm).contains(&opening_depletion_mm) {
            return Err(WaterError::Depletion);
        }
        Ok(Self { capacity_mm, readily_available_mm, depletion_mm: opening_depletion_mm + 0.0 })
    }

    pub fn depletion_mm(&self) -> f64 {
        self.depletion_mm
    }

    pub fn snapshot(self) -> RootZoneSnapshot {
        RootZoneSnapshot {
            model_version: MODEL_VERSION,
            capacity_mm: self.capacity_mm,
            readily_available_mm: self.readily_available_mm,
            depletion_mm: self.depletion_mm,
        }
    }

    /// Restore the effective water limits without recomputing the original profile.
    pub fn restore(snapshot: RootZoneSnapshot) -> Result<Self, WaterError> {
        if snapshot.model_version != MODEL_VERSION || !positive(snapshot.capacity_mm)
            || !(0.0..snapshot.capacity_mm).contains(&snapshot.readily_available_mm)
            || !(0.0..=snapshot.capacity_mm).contains(&snapshot.depletion_mm)
        {
            return Err(WaterError::Snapshot);
        }
        Ok(Self {
            capacity_mm: snapshot.capacity_mm,
            readily_available_mm: snapshot.readily_available_mm,
            depletion_mm: snapshot.depletion_mm + 0.0,
        })
    }

    /// Plant-available water above the modeled wilting point.
    pub fn available_water_mm(&self) -> f64 {
        self.capacity_mm - self.depletion_mm
    }

    /// Apply early infiltration, then ET. At day close, water above field
    /// capacity leaves as deep drainage. Uses the single-coefficient FAO-56
    /// water-stress route for fixed roots. Errors preserve the opening stock.
    pub fn advance(&mut self, day: WaterDay) -> Result<WaterBalance, WaterError> {
        if !nonnegative(day.potential_crop_et_mm) {
            return Err(WaterError::Forcing);
        }
        let (relative_to_capacity_mm, available_before_et_mm) = self.water_before_et(day.inputs())?;
        let stress_coefficient = if -relative_to_capacity_mm <= self.readily_available_mm {
            1.0
        } else {
            (available_before_et_mm / (self.capacity_mm - self.readily_available_mm)).min(1.0)
        };
        let actual_crop_et_mm = (day.potential_crop_et_mm * stress_coefficient).min(available_before_et_mm);
        let close = self.close_water(relative_to_capacity_mm - actual_crop_et_mm);
        Ok(WaterBalance {
            stress_coefficient,
            actual_crop_et_mm,
            crop_et_shortfall_mm: day.potential_crop_et_mm - actual_crop_et_mm,
            deep_drainage_mm: close.deep_drainage_mm,
            closing_depletion_mm: close.closing_depletion_mm,
        })
    }

    /// Reconcile an independently supplied daily net ET using the same ledger.
    /// A negative flux is a net atmospheric input. A flux greater than the
    /// accessible water indicates an inconsistent observation or boundary.
    pub fn reconcile_observed_et(&mut self, inputs: WaterInputs, observed_et_mm: f64) -> Result<WaterClose, WaterError> {
        let (relative_mm, available_mm) = self.water_before_et(inputs)?;
        let closing_balance_mm = relative_mm - observed_et_mm;
        if !closing_balance_mm.is_finite() || observed_et_mm > available_mm {
            return Err(WaterError::ObservedEt);
        }
        Ok(self.close_water(closing_balance_mm))
    }

    fn water_before_et(&self, inputs: WaterInputs) -> Result<(f64, f64), WaterError> {
        if ![inputs.rain_mm, inputs.rain_runoff_mm, inputs.net_irrigation_mm, inputs.capillary_rise_mm]
            .into_iter().all(nonnegative) || inputs.rain_runoff_mm > inputs.rain_mm
        {
            return Err(WaterError::Forcing);
        }
        let infiltrated_mm = inputs.infiltrated_mm();
        let available_mm = self.available_water_mm() + infiltrated_mm;
        if !available_mm.is_finite() {
            return Err(WaterError::Forcing);
        }
        Ok((infiltrated_mm - self.depletion_mm, available_mm))
    }

    fn close_water(&mut self, closing_balance_mm: f64) -> WaterClose {
        self.depletion_mm = if closing_balance_mm < 0.0 {
            (-closing_balance_mm).min(self.capacity_mm)
        } else {
            0.0
        };
        WaterClose {
            deep_drainage_mm: closing_balance_mm.max(0.0),
            closing_depletion_mm: self.depletion_mm,
        }
    }
}

impl IrrigationWindow {
    /// Create a consumable source budget. The caller resolves the period's
    /// physical release limit, including any power or labour constraint.
    pub fn new(water_litres: f64, release_limit_litres: f64) -> Result<Self, WaterError> {
        if !nonnegative(water_litres) || !nonnegative(release_limit_litres) {
            return Err(WaterError::Supply);
        }
        Ok(Self {
            water_remaining_litres: water_litres + 0.0,
            release_remaining_litres: release_limit_litres + 0.0,
        })
    }

    pub fn water_remaining_litres(&self) -> f64 {
        self.water_remaining_litres
    }

    pub fn release_remaining_litres(&self) -> f64 {
        self.release_remaining_litres
    }

    /// Serve requests in caller-selected order. One mm over one m² is one
    /// litre. Losses leave this source boundary. The caller may route them to
    /// another tracked store. Pass actual applied depth to the receiving soil.
    pub fn deliver(&mut self, request: IrrigationRequest) -> Result<IrrigationDelivery, WaterError> {
        self.deliver_with_limit(request, f64::INFINITY)
    }

    pub(crate) fn deliver_with_limit(
        &mut self, request: IrrigationRequest, withdrawal_limit_litres: f64,
    ) -> Result<IrrigationDelivery, WaterError> {
        let net_litres = request.field_area_m2 * request.requested_net_mm;
        let efficiency = request.delivery_efficiency;
        if !positive(request.field_area_m2)
            || !nonnegative(request.requested_net_mm)
            || !positive(efficiency)
            || efficiency > 1.0
            || !net_litres.is_finite()
        {
            return Err(WaterError::Delivery);
        }
        let withdrawn_litres = (net_litres / efficiency)
            .min(self.water_remaining_litres).min(self.release_remaining_litres).min(withdrawal_limit_litres);
        let water_after = self.water_remaining_litres - withdrawn_litres;
        let release_after = self.release_remaining_litres - withdrawn_litres;
        if !represents_movement(self.water_remaining_litres - water_after, withdrawn_litres)
            || !represents_movement(self.release_remaining_litres - release_after, withdrawn_litres)
        {
            return Err(WaterError::Supply);
        }
        let applied_litres = (withdrawn_litres * efficiency).min(net_litres);
        self.water_remaining_litres = water_after;
        self.release_remaining_litres = release_after;
        Ok(IrrigationDelivery {
            withdrawn_litres,
            applied_litres,
            conveyance_loss_litres: withdrawn_litres - applied_litres,
            applied_mm: (applied_litres / request.field_area_m2).min(request.requested_net_mm),
        })
    }
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
