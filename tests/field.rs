use terrapop::canopy::harvest::ReproductiveCut;
use terrapop::canopy::stand::{CanopyStand, DryMassPools, StandDevelopment};
use terrapop::canopy::{CanopyProfile, NitrogenSupply};
use terrapop::energy::{ElectricPumpWindow, ElectricalBudget, PumpParameters};
use terrapop::field::{FieldDay, FieldError, FieldPhase, FieldProfile, FieldSeason, GrowthProfile};
use terrapop::hydrology::{
    IrrigationRequest, IrrigationWindow, RootZone, RootZoneParameters, WaterDay,
};
use terrapop::phenology::{DailyMean, ThermalTarget, ThermalTimeline};
use terrapop::soil::SoilNitrogen;

fn field() -> FieldSeason {
    let vegetative = GrowthProfile {
        canopy: CanopyProfile {
            light_extinction: 1.0,
            dry_g_per_intercepted_par_mj: 2.0,
            dry_g_per_transpired_litre: 2.0,
            demand_n_g_per_dry_g: 0.02,
            reproductive_fraction: 0.0,
        },
        development: StandDevelopment {
            specific_leaf_area_m2_per_dry_g: 0.1,
            fraction_of_vegetative_gain_to_leaf: 0.5,
            fraction_of_opening_green_leaf_senescing: 0.0,
        },
    };
    FieldSeason::new(
        FieldProfile {
            grain_fill_stage_id: 65,
            maturity_stage_id: 90,
            before_grain_fill: vegetative,
            grain_fill: GrowthProfile {
                canopy: CanopyProfile {
                    reproductive_fraction: 0.5,
                    ..vegetative.canopy
                },
                development: StandDevelopment {
                    fraction_of_opening_green_leaf_senescing: 0.1,
                    ..vegetative.development
                },
            },
        },
        CanopyStand::new(
            10.0,
            10.0,
            DryMassPools {
                green_leaf_g: 100.0,
                ..DryMassPools::default()
            },
        )
        .unwrap(),
        RootZone::new(
            RootZoneParameters {
                root_depth_m: 1.0,
                field_capacity_m3_m3: 0.3,
                wilting_point_m3_m3: 0.1,
                readily_available_fraction: 0.5,
            },
            10.0,
        )
        .unwrap(),
        SoilNitrogen {
            mineral_n_g: 10.0,
            other_n_g: 0.0,
        },
        ThermalTimeline::new(
            5.0,
            None,
            1,
            &[
                ThermalTarget {
                    stage_id: 65,
                    cumulative_celsius_days: 5.0,
                },
                ThermalTarget {
                    stage_id: 90,
                    cumulative_celsius_days: 10.0,
                },
            ],
        )
        .unwrap(),
    )
    .unwrap()
}

fn forcing(day: u32) -> FieldDay {
    FieldDay {
        temperature: DailyMean {
            day,
            mean_celsius: 10.0,
        },
        water: WaterDay {
            potential_crop_et_mm: 4.0,
            ..WaterDay::default()
        },
        incident_par_mj_per_m2: 20.0,
        transpiration_fraction_of_crop_et: 0.25,
        nitrogen: NitrogenSupply::default(),
    }
}

#[test]
fn opening_phase_and_one_water_debit_control_plant_and_soil_gain() {
    let mut field = field();
    let first = field.advance(forcing(1)).unwrap();
    assert_eq!(first.phase, FieldPhase::BeforeGrainFill);
    assert_eq!(first.thermal.crossings[0].target.stage_id, 65);
    assert_eq!(first.water.actual_crop_et_mm, 4.0);
    assert_eq!(first.water.closing_depletion_mm, 14.0);
    assert_eq!(first.transpiration_mm, 1.0);
    assert_eq!(first.remaining_crop_et_mm, 3.0);
    assert_eq!(first.stand.growth.vegetative_dry_g, 20.0);
    assert_eq!(first.stand.growth.reproductive_dry_g, 0.0);
    assert!((first.stand.growth.nitrogen.crop_uptake_n_g - 0.4).abs() < 1e-12);
    assert_eq!(field.stand().pools().total_g(), 120.0);
    assert!((field.soil().mineral_n_g - 9.6).abs() < 1e-12);

    let second = field.advance(forcing(2)).unwrap();
    assert_eq!(second.phase, FieldPhase::GrainFill);
    assert_eq!(second.stand.growth.reproductive_dry_g, 10.0);
    let third = field.advance(forcing(3)).unwrap();
    assert_eq!(third.phase, FieldPhase::Mature);
    assert_eq!(third.stand.growth.vegetative_dry_g, 0.0);
    assert_eq!(third.stand.growth.reproductive_dry_g, 0.0);
    assert!(third.stand.senesced_leaf_g > 0.0);
    assert_eq!(third.water.actual_crop_et_mm, 4.0);
    assert_eq!(field.stand().pools().total_g(), 140.0);
}

#[test]
fn failed_work_leaves_all_stocks_and_calendar_unchanged() {
    let mut field = field();
    let opening = field.snapshot();
    let mut invalid = forcing(1);
    invalid.temperature.mean_celsius = f64::NAN;
    invalid.nitrogen.applied.mineral_n_g = 3.0;
    assert!(field.advance(invalid).is_err());
    assert_eq!(field.snapshot(), opening);
    assert!(field.advance(forcing(2)).is_err());
    assert_eq!(field.snapshot(), opening);
    let mut invalid = forcing(1);
    invalid.transpiration_fraction_of_crop_et = 1.01;
    assert!(field.advance(invalid).is_err());
    assert_eq!(field.snapshot(), opening);
    let mut invalid = forcing(1);
    invalid.incident_par_mj_per_m2 = -1.0;
    assert!(field.advance(invalid).is_err());
    assert_eq!(field.snapshot(), opening);
}

#[test]
fn pumped_day_commits_only_applied_water_and_keeps_shared_stocks_on_rejection() {
    let mut first = field();
    let mut second = field();
    let mut supply = IrrigationWindow::new(40.0, 40.0).unwrap();
    let mut electricity = ElectricalBudget::new(50_000.0).unwrap();
    let mut pump = ElectricPumpWindow::new(
        PumpParameters {
            total_dynamic_head_m: 10.0,
            wire_to_water_efficiency: 0.5,
            rated_input_power_w: 3_000.0,
            max_flow_l_s: 10.0,
        },
        60.0,
        3_000.0,
    )
    .unwrap();
    let request = IrrigationRequest {
        field_area_m2: 10.0,
        requested_net_mm: 13.0,
        delivery_efficiency: 0.5,
    };
    let opening = (
        first.snapshot(),
        supply.clone(),
        electricity.clone(),
        pump.clone(),
    );
    assert!(matches!(
        first.advance_pumped(
            forcing(2),
            &mut pump,
            &mut supply,
            &mut electricity,
            request
        ),
        Err(FieldError::Thermal(_))
    ));
    let mut presupplied = forcing(1);
    presupplied.water.net_irrigation_mm = 1.0;
    assert!(matches!(
        first.advance_pumped(
            presupplied,
            &mut pump,
            &mut supply,
            &mut electricity,
            request
        ),
        Err(FieldError::IrrigationForcing)
    ));
    let wrong_area = IrrigationRequest {
        field_area_m2: 20.0,
        ..request
    };
    assert!(matches!(
        first.advance_pumped(
            forcing(1),
            &mut pump,
            &mut supply,
            &mut electricity,
            wrong_area
        ),
        Err(FieldError::IrrigationForcing)
    ));
    assert_eq!(
        opening,
        (
            first.snapshot(),
            supply.clone(),
            electricity.clone(),
            pump.clone()
        )
    );

    let (step, delivered) = first
        .advance_pumped(
            forcing(1),
            &mut pump,
            &mut supply,
            &mut electricity,
            request,
        )
        .unwrap();
    assert_eq!(step.water.closing_depletion_mm, 12.0);
    assert_eq!(delivered.water.applied_mm, 2.0);
    assert_eq!(delivered.water.withdrawn_litres, 40.0);
    assert_eq!(delivered.water.conveyance_loss_litres, 20.0);
    assert!((50_000.0 - electricity.remaining_j() - delivered.input_energy_j).abs() < 1e-8);

    let mut ordinary = field();
    let mut received = forcing(1);
    received.water.net_irrigation_mm = delivered.water.applied_mm;
    ordinary.advance(received).unwrap();
    assert_eq!(first.snapshot(), ordinary.snapshot());

    let (step, denied) = second
        .advance_pumped(
            forcing(1),
            &mut pump,
            &mut supply,
            &mut electricity,
            request,
        )
        .unwrap();
    assert_eq!(step.water.closing_depletion_mm, 14.0);
    assert_eq!(denied.water.applied_litres, 0.0);
    assert_eq!(denied.input_energy_j, 0.0);
    assert_eq!(supply.water_remaining_litres(), 0.0);
}

#[test]
fn full_checkpoint_forecast_and_work_limited_harvest_balance() {
    let mut live = field();
    let cut = ReproductiveCut {
        allowed_reproductive_dry_g: 100.0,
        grain_fraction_of_reproductive_dry_mass: 0.8,
        collected_grain_water_fraction: 0.2,
    };
    let opening = live.snapshot();
    assert!(live.harvest(cut).is_err());
    assert_eq!(live.snapshot(), opening);
    live.advance(forcing(1)).unwrap();
    let checkpoint = live.snapshot();
    let weather = [forcing(2), forcing(3)];
    let forecast = live.forecast(&weather).unwrap();
    assert_eq!(live.snapshot(), checkpoint);
    assert_eq!(forecast.origin, checkpoint);
    let mut broken = checkpoint.clone();
    broken.roots.model_version += 1;
    assert!(FieldSeason::restore(broken).is_err());
    let mut resumed = FieldSeason::restore(checkpoint).unwrap();
    for forcing in weather {
        resumed.advance(forcing).unwrap();
    }
    assert_eq!(resumed.snapshot(), forecast.projection);
    let receipt = resumed.harvest(cut).unwrap();
    assert_eq!(receipt.cut_reproductive_dry_g, 10.0);
    assert_eq!(receipt.non_grain_reproductive_dry_g, 2.0);
    assert_eq!(resumed.stand(), receipt.after);
    assert_eq!(resumed.harvest(cut).unwrap().cut_reproductive_dry_g, 0.0);
}

#[test]
fn a_continuing_field_cannot_restore_an_impossible_late_first_crossing() {
    let mut snapshot = field().snapshot();
    let mut thermal = ThermalTimeline::new(
        0.0,
        Some(10.0),
        1,
        &[
            ThermalTarget {
                stage_id: 65,
                cumulative_celsius_days: 5.0,
            },
            ThermalTarget {
                stage_id: 90,
                cumulative_celsius_days: 15.0,
            },
        ],
    )
    .unwrap();
    for day in 1..=2 {
        thermal
            .advance(DailyMean {
                day,
                mean_celsius: 10.0,
            })
            .unwrap();
    }
    snapshot.stages = thermal.snapshot();
    assert!(FieldSeason::restore(snapshot.clone()).is_ok());
    snapshot.stages.stages[0].reached_on = Some(2);
    assert!(FieldSeason::restore(snapshot).is_err());
}
