use std::collections::BTreeMap;

use terrapop::hydrology::regional::{FieldRootZone, RegionalRootZones, RegionalWaterError};
use terrapop::hydrology::{RootZone, RootZoneParameters, WaterDay, WaterError};

fn field(id: u64, zone: u64, area_m2: u64, depletion: f64) -> FieldRootZone {
    let root_zone = RootZone::new(
        RootZoneParameters {
            root_depth_m: 0.5,
            field_capacity_m3_m3: 0.375,
            wilting_point_m3_m3: 0.125,
            readily_available_fraction: 0.5,
        },
        depletion,
    )
    .unwrap();
    FieldRootZone {
        field_id: id,
        forcing_zone: zone,
        area_m2,
        root_zone,
    }
}

fn close(left: f64, right: f64) {
    assert!(
        (left - right).abs() <= 1e-10 * left.abs().max(right.abs()).max(1.0),
        "{left} != {right}"
    );
}

#[test]
fn repeated_background_transitions_keep_the_detailed_trajectory() {
    let mut detailed = vec![
        field(1, 0, 40, 4.0),
        field(2, 0, 66, 4.0),
        field(3, 0, 20, 125.0),
        field(4, 1, 53, 4.0),
        field(5, 1, 17, 4.0),
    ];
    let mut background = RegionalRootZones::from_fields(detailed.iter().rev().copied()).unwrap();

    for day in 1..=240 {
        let rain = if day % 8 == 0 { 14.0 } else { 0.0 };
        let demand = if day <= 60 || day > 180 { 3.5 } else { 8.0 };
        let forcing = BTreeMap::from([
            (
                0,
                WaterDay {
                    rain_mm: rain,
                    potential_crop_et_mm: demand,
                    ..WaterDay::default()
                },
            ),
            (
                1,
                WaterDay {
                    rain_mm: rain * 2.0,
                    potential_crop_et_mm: demand,
                    ..WaterDay::default()
                },
            ),
        ]);
        let mut detail_et = 0.0;
        let mut detail_drainage = 0.0;
        for field in &mut detailed {
            let result = field
                .root_zone
                .advance(forcing[&field.forcing_zone])
                .unwrap();
            detail_et += result.actual_crop_et_mm * field.area_m2 as f64;
            detail_drainage += result.deep_drainage_mm * field.area_m2 as f64;
        }
        let result = background.advance(&forcing).unwrap();
        assert!(result.evaluated_groups <= if day <= 90 { 3 } else { 4 });
        assert_eq!(result.area_m2, 196);
        close(result.actual_et_litres, detail_et);
        close(result.drainage_litres, detail_drainage);
        close(
            result.opening_litres + result.infiltrated_litres,
            result.closing_litres + result.actual_et_litres + result.drainage_litres,
        );

        if day % 30 == 0 {
            let mut refined = background.into_fields();
            assert_eq!(refined, detailed);
            if day == 90 {
                refined[1].forcing_zone = 1;
                detailed[1].forcing_zone = 1;
            }
            background = RegionalRootZones::from_fields(refined).unwrap();
        }
    }
}

#[test]
fn separate_depletion_classes_retain_drainage_that_a_mean_loses() {
    let wet = field(1, 0, 100, 0.0);
    let dry = field(2, 0, 100, 125.0);
    let mut background = RegionalRootZones::from_fields([wet, dry]).unwrap();
    let forcing = WaterDay {
        rain_mm: 30.0,
        ..WaterDay::default()
    };
    let regional = background.advance(&BTreeMap::from([(0, forcing)])).unwrap();
    assert_eq!(regional.evaluated_groups, 2);
    assert_eq!(regional.drainage_litres, 3000.0);
    let mut naive_mean = field(1, 0, 200, 62.5).root_zone;
    assert_eq!(naive_mean.advance(forcing).unwrap().deep_drainage_mm, 0.0);
    assert_eq!(background.into_fields()[1].root_zone.depletion_mm(), 95.0);
}

#[test]
fn rejected_forcing_prevents_all_groups_from_posting() {
    let initial = [field(1, 0, 40, 40.0), field(2, 1, 50, 23.0)];
    assert!(matches!(
        RegionalRootZones::from_fields([initial[0]; 2]),
        Err(RegionalWaterError::InvalidFields)
    ));
    let mut background = RegionalRootZones::from_fields(initial).unwrap();
    let good = WaterDay {
        potential_crop_et_mm: 3.0,
        ..WaterDay::default()
    };
    let mut forcing = BTreeMap::from([(0, good)]);
    assert_eq!(
        background.advance(&forcing),
        Err(RegionalWaterError::MissingForcing(1))
    );
    forcing.insert(
        1,
        WaterDay {
            rain_runoff_mm: 1.0,
            ..good
        },
    );
    assert_eq!(
        background.advance(&forcing),
        Err(RegionalWaterError::Model {
            zone: 1,
            error: WaterError::Forcing
        })
    );
    forcing.insert(
        1,
        WaterDay {
            rain_mm: f64::MAX,
            ..good
        },
    );
    assert_eq!(
        background.advance(&forcing),
        Err(RegionalWaterError::UnrepresentableVolume)
    );
    assert_eq!(background.into_fields(), initial);
}
