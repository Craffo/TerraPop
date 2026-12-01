use terrapop::canopy::stand::{
    CanopyStand, DryMassPools, StandDevelopment, StandForcing, StandSnapshot,
};
use terrapop::canopy::{CanopyProfile, NitrogenSupply};
use terrapop::soil::SoilNitrogen;

const PROFILE: CanopyProfile = CanopyProfile {
    light_extinction: std::f64::consts::LN_2,
    dry_g_per_intercepted_par_mj: 2.0,
    dry_g_per_transpired_litre: 2.0,
    demand_n_g_per_dry_g: 0.02,
    reproductive_fraction: 0.25,
};

const DEVELOPMENT: StandDevelopment = StandDevelopment {
    specific_leaf_area_m2_per_dry_g: 0.1,
    fraction_of_vegetative_gain_to_leaf: 0.5,
    fraction_of_opening_green_leaf_senescing: 0.0,
};

#[test]
fn newly_grown_green_leaf_intercepts_more_light_on_the_next_day() {
    let opening = CanopyStand::new(
        100.0,
        100.0,
        DryMassPools {
            green_leaf_g: 1_000.0,
            ..DryMassPools::default()
        },
    )
    .unwrap();
    let soil = SoilNitrogen {
        mineral_n_g: 100.0,
        other_n_g: 0.0,
    };
    let weather = StandForcing {
        incident_par_mj_per_m2: 10.0,
        actual_transpiration_mm: 12.0,
    };
    let first = opening
        .advance(
            soil,
            NitrogenSupply::default(),
            weather,
            PROFILE,
            DEVELOPMENT,
        )
        .unwrap();
    assert_eq!(first.green_lai_for_growth, 1.0);
    let pools = first.after.pools();
    assert!((pools.green_leaf_g - 1_375.0).abs() < 1e-8);
    assert!((pools.other_vegetative_g - 375.0).abs() < 1e-8);
    assert!((pools.reproductive_g - 250.0).abs() < 1e-8);
    assert!((first.growth.nitrogen.crop_uptake_n_g - 20.0).abs() < 1e-8);
    assert!((first.after.green_leaf_area_m2() - 137.5).abs() < 1e-8);
    assert_eq!(opening.pools().green_leaf_g, 1_000.0);

    let restored = CanopyStand::restore(first.after.snapshot()).unwrap();
    let second = restored
        .advance(
            first.growth.nitrogen.closing,
            NitrogenSupply::default(),
            weather,
            PROFILE,
            DEVELOPMENT,
        )
        .unwrap();
    assert!(second.growth.intercepted_fraction > first.growth.intercepted_fraction);
    assert!(second.growth.radiation_ceiling_dry_g > first.growth.radiation_ceiling_dry_g);
}

#[test]
fn senescing_leaf_moves_to_retained_dead_mass_even_without_growth() {
    let pools = DryMassPools {
        green_leaf_g: 400.0,
        other_vegetative_g: 240.0,
        reproductive_g: 250.0,
        senescent_leaf_g: 10.0,
    };
    let stand = CanopyStand::new(50.0, 12.0, pools).unwrap();
    let soil = SoilNitrogen {
        mineral_n_g: 100.0,
        other_n_g: 0.0,
    };
    let step = stand
        .advance(
            soil,
            NitrogenSupply::default(),
            StandForcing::default(),
            PROFILE,
            StandDevelopment {
                fraction_of_opening_green_leaf_senescing: 0.25,
                ..DEVELOPMENT
            },
        )
        .unwrap();
    assert_eq!(step.senesced_leaf_g, 100.0);
    assert_eq!(
        step.after.pools(),
        DryMassPools {
            green_leaf_g: 300.0,
            senescent_leaf_g: 110.0,
            ..pools
        }
    );
    assert_eq!(step.after.pools().total_g(), pools.total_g());
    assert_eq!(step.after.green_leaf_area_m2(), 9.0);
    assert_eq!(step.green_lai_for_growth, 0.18);
    assert_eq!(step.growth.nitrogen.closing, soil);
    assert_eq!(stand.pools(), pools);
    let invalid = StandSnapshot {
        model_version: 99,
        ..stand.snapshot()
    };
    assert!(CanopyStand::restore(invalid).is_err());
}
