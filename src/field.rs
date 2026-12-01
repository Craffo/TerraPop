//! One daily transition for an established annual crop and its local resource stocks.

use std::{error::Error, fmt};

use crate::canopy::harvest::{
    ReproductiveCut, ReproductiveHarvest, ReproductiveHarvestError, plan_reproductive_harvest,
};
use crate::canopy::stand::{
    CanopyStand, DryMassPools, StandDevelopment, StandError, StandForcing, StandSnapshot, StandStep,
};
use crate::canopy::{CanopyProfile, NitrogenSupply};
use crate::energy::{ElectricPumpWindow, ElectricalBudget, PumpError, PumpedIrrigation};
use crate::hydrology::{
    IrrigationRequest, IrrigationWindow, RootZone, RootZoneSnapshot, WaterBalance, WaterDay,
    WaterError,
};
use crate::phenology::{
    DailyMean, ThermalError, ThermalStageProgress, ThermalTimeline, ThermalTimelineSnapshot,
    ThermalTimelineStep,
};
use crate::soil::{SoilNitrogen, SoilNitrogenError, SoilNitrogenInput, advance_soil_nitrogen};

const MODEL_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrowthProfile {
    pub canopy: CanopyProfile,
    pub development: StandDevelopment,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldProfile {
    pub grain_fill_stage_id: u32,
    pub maturity_stage_id: u32,
    pub before_grain_fill: GrowthProfile,
    pub grain_fill: GrowthProfile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldPhase {
    BeforeGrainFill,
    GrainFill,
    Mature,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldDay {
    pub temperature: DailyMean,
    /// Local water inputs after any shared delivery and water competition.
    pub water: WaterDay,
    pub incident_par_mj_per_m2: f64,
    /// Explicit fraction of the day's modeled crop ET that drives growth as
    /// transpiration. The partition does not post an additional water debit.
    pub transpiration_fraction_of_crop_et: f64,
    pub nitrogen: NitrogenSupply,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldStep<'a> {
    pub day: u32,
    /// Phase at the start of the day. Thermal crossings are effective at close.
    pub phase: FieldPhase,
    pub water: WaterBalance,
    pub transpiration_mm: f64,
    pub remaining_crop_et_mm: f64,
    pub stand: StandStep,
    pub thermal: ThermalTimelineStep<'a>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldSeasonSnapshot {
    pub model_version: u16,
    pub profile: FieldProfile,
    pub stand: StandSnapshot,
    pub roots: RootZoneSnapshot,
    pub soil: SoilNitrogen,
    pub stages: ThermalTimelineSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldForecast<'a> {
    pub origin: FieldSeasonSnapshot,
    pub projection: FieldSeasonSnapshot,
    pub forcing: &'a [FieldDay],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldError {
    Snapshot,
    StageOrder,
    Forcing,
    IrrigationForcing,
    Immature,
    Pump(PumpError),
    Water(WaterError),
    Thermal(ThermalError),
    Soil(SoilNitrogenError),
    Stand(StandError),
    Harvest(ReproductiveHarvestError),
}

impl fmt::Display for FieldError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Snapshot => out.write_str("unsupported field snapshot version"),
            Self::StageOrder => {
                out.write_str("grain fill and maturity must appear in timeline order")
            }
            Self::Forcing => {
                out.write_str("invalid radiation or share of crop ET assigned to transpiration")
            }
            Self::IrrigationForcing => out.write_str(
                "pumped irrigation requires the field's area and zero preapplied irrigation",
            ),
            Self::Immature => out.write_str("harvest requires the maturity stage to have closed"),
            Self::Pump(error) => error.fmt(out),
            Self::Water(error) => error.fmt(out),
            Self::Thermal(error) => error.fmt(out),
            Self::Soil(error) => error.fmt(out),
            Self::Stand(error) => error.fmt(out),
            Self::Harvest(error) => error.fmt(out),
        }
    }
}

impl Error for FieldError {}

/// Owns the coupled field stocks. The caller owns shared irrigation, labour,
/// lot custody and command identity.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldSeason {
    profile: FieldProfile,
    stand: CanopyStand,
    roots: RootZone,
    soil: SoilNitrogen,
    stages: ThermalTimeline,
    grain_fill_stage: usize,
    maturity_stage: usize,
}

impl FieldSeason {
    /// Open with an established stand and concurrent resource balances.
    pub fn new(
        profile: FieldProfile,
        stand: CanopyStand,
        roots: RootZone,
        soil: SoilNitrogen,
        stages: ThermalTimeline,
    ) -> Result<Self, FieldError> {
        let stage_index = |id| {
            stages
                .stages()
                .iter()
                .position(|stage| stage.target.stage_id == id)
                .ok_or(FieldError::StageOrder)
        };
        let grain_fill_stage = stage_index(profile.grain_fill_stage_id)?;
        let maturity_stage = stage_index(profile.maturity_stage_id)?;
        if grain_fill_stage >= maturity_stage {
            return Err(FieldError::StageOrder);
        }
        advance_soil_nitrogen(soil, SoilNitrogenInput::default()).map_err(FieldError::Soil)?;
        let probe =
            CanopyStand::new(1.0, 0.0, DryMassPools::default()).map_err(FieldError::Stand)?;
        for growth in [profile.before_grain_fill, profile.grain_fill] {
            probe
                .advance(
                    SoilNitrogen::default(),
                    NitrogenSupply::default(),
                    StandForcing::default(),
                    growth.canopy,
                    growth.development,
                )
                .map_err(FieldError::Stand)?;
        }
        Ok(Self {
            profile,
            stand,
            roots,
            soil,
            stages,
            grain_fill_stage,
            maturity_stage,
        })
    }

    pub fn restore(snapshot: FieldSeasonSnapshot) -> Result<Self, FieldError> {
        if snapshot.model_version != MODEL_VERSION {
            return Err(FieldError::Snapshot);
        }
        Self::new(
            snapshot.profile,
            CanopyStand::restore(snapshot.stand).map_err(FieldError::Stand)?,
            RootZone::restore(snapshot.roots).map_err(FieldError::Water)?,
            snapshot.soil,
            ThermalTimeline::restore(snapshot.stages).map_err(FieldError::Thermal)?,
        )
    }

    pub fn snapshot(&self) -> FieldSeasonSnapshot {
        FieldSeasonSnapshot {
            model_version: MODEL_VERSION,
            profile: self.profile,
            stand: self.stand.snapshot(),
            roots: self.roots.snapshot(),
            soil: self.soil,
            stages: self.stages.snapshot(),
        }
    }

    pub fn stand(&self) -> CanopyStand {
        self.stand
    }

    pub fn soil(&self) -> SoilNitrogen {
        self.soil
    }

    pub fn roots(&self) -> RootZone {
        self.roots
    }

    pub fn stages(&self) -> &[ThermalStageProgress] {
        self.stages.stages()
    }

    pub fn phase(&self) -> FieldPhase {
        if self.stages()[self.maturity_stage].reached_on.is_some() {
            FieldPhase::Mature
        } else if self.stages()[self.grain_fill_stage].reached_on.is_some() {
            FieldPhase::GrainFill
        } else {
            FieldPhase::BeforeGrainFill
        }
    }

    /// Resolve water and canopy on detached values, then close the thermal clock
    /// and commit both stock changes. Invalid input preserves the whole field.
    /// After maturity, the canopy still senesces but stops accumulating dry mass.
    pub fn advance(&mut self, input: FieldDay) -> Result<FieldStep<'_>, FieldError> {
        if !(0.0..=1.0).contains(&input.transpiration_fraction_of_crop_et)
            || !input.incident_par_mj_per_m2.is_finite()
            || input.incident_par_mj_per_m2 < 0.0
        {
            return Err(FieldError::Forcing);
        }
        let phase = self.phase();
        let growth = if phase == FieldPhase::BeforeGrainFill {
            self.profile.before_grain_fill
        } else {
            self.profile.grain_fill
        };
        let mut roots = self.roots;
        let water = roots.advance(input.water).map_err(FieldError::Water)?;
        let transpiration_mm = water.actual_crop_et_mm * input.transpiration_fraction_of_crop_et;
        let stand = self
            .stand
            .advance(
                self.soil,
                input.nitrogen,
                StandForcing {
                    incident_par_mj_per_m2: if phase == FieldPhase::Mature {
                        0.0
                    } else {
                        input.incident_par_mj_per_m2
                    },
                    actual_transpiration_mm: transpiration_mm,
                },
                growth.canopy,
                growth.development,
            )
            .map_err(FieldError::Stand)?;
        let thermal = self
            .stages
            .advance(input.temperature)
            .map_err(FieldError::Thermal)?;
        self.roots = roots;
        self.stand = stand.after;
        self.soil = stand.growth.nitrogen.closing;
        Ok(FieldStep {
            day: input.temperature.day,
            phase,
            water,
            transpiration_mm,
            remaining_crop_et_mm: water.actual_crop_et_mm - transpiration_mm,
            stand,
            thermal,
        })
    }

    /// Close a field day with pumped irrigation. Provide a day with zero net
    /// irrigation and a request for this field's area. Only actual applied water
    /// reaches the soil. All stocks stay unchanged if either operation fails.
    /// Reuse the same source, energy and pump window in the host's chosen order
    /// when fields share a supply. A forecast uses separate copies of the stocks.
    pub fn advance_pumped(
        &mut self,
        mut input: FieldDay,
        pump: &mut ElectricPumpWindow,
        source: &mut IrrigationWindow,
        electricity: &mut ElectricalBudget,
        request: IrrigationRequest,
    ) -> Result<(FieldStep<'_>, PumpedIrrigation), FieldError> {
        if input.water.net_irrigation_mm != 0.0
            || request.field_area_m2 != self.stand.snapshot().field_area_m2
        {
            return Err(FieldError::IrrigationForcing);
        }
        let mut next_pump = pump.clone();
        let mut next_source = source.clone();
        let mut next_electricity = electricity.clone();
        let receipt = next_pump
            .deliver(&mut next_source, &mut next_electricity, request)
            .map_err(FieldError::Pump)?;
        input.water.net_irrigation_mm = receipt.water.applied_mm;
        let step = self.advance(input)?;
        *pump = next_pump;
        *source = next_source;
        *electricity = next_electricity;
        Ok((step, receipt))
    }

    pub fn forecast<'a>(&self, forcing: &'a [FieldDay]) -> Result<FieldForecast<'a>, FieldError> {
        let mut branch = self.clone();
        for &day in forcing {
            branch.advance(day)?;
        }
        Ok(FieldForecast {
            origin: self.snapshot(),
            projection: branch.snapshot(),
            forcing,
        })
    }

    /// Commit the standing dry-mass debit once. The result gives the caller
    /// custody of the actual cut for cleaning, recovery or storage.
    pub fn harvest(&mut self, input: ReproductiveCut) -> Result<ReproductiveHarvest, FieldError> {
        if self.phase() != FieldPhase::Mature {
            return Err(FieldError::Immature);
        }
        let harvest = plan_reproductive_harvest(self.stand, input).map_err(FieldError::Harvest)?;
        self.stand = harvest.after;
        Ok(harvest)
    }
}
