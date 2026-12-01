use terrapop::canopy::{CanopyForcing, CanopyProfile, NitrogenSupply, advance_canopy};
use terrapop::soil::SoilNitrogen;

const PROFILE: CanopyProfile = CanopyProfile {
    light_extinction: std::f64::consts::LN_2,
    dry_g_per_intercepted_par_mj: 2.0,
    dry_g_per_transpired_litre: 1.0,
    demand_n_g_per_dry_g: 0.02,
    reproductive_fraction: 0.4,
};

const FORCING: CanopyForcing = CanopyForcing {
    field_area_m2: 100.0,
    incident_par_mj_per_m2: 10.0,
    green_leaf_area_index: 1.0,
    actual_transpiration_mm: 4.0,
};

#[test]
fn growth_posts_only_served_nitrogen_after_soil_losses() {
    let opening = SoilNitrogen {
        mineral_n_g: 4.0,
        other_n_g: 10.0,
    };
    let supply = NitrogenSupply {
        applied: SoilNitrogen {
            mineral_n_g: 1.0,
            other_n_g: 0.0,
        },
        requested_mineralization_n_g: 2.0,
        potential_mineral_loss_n_g: 2.0,
    };
    let growth = advance_canopy(opening, supply, FORCING, PROFILE).unwrap();
    assert!((growth.intercepted_fraction - 0.5).abs() < 1e-12);
    assert!((growth.radiation_ceiling_dry_g - 1000.0).abs() < 1e-9);
    assert_eq!(growth.transpiration_ceiling_dry_g, 400.0);
    assert_eq!(growth.nitrogen.crop_uptake_n_g, 5.0);
    assert_eq!(growth.nitrogen.unmet_crop_n_g, 3.0);
    assert_eq!(
        growth.nitrogen.closing,
        SoilNitrogen {
            mineral_n_g: 0.0,
            other_n_g: 8.0
        }
    );
    assert_eq!(growth.vegetative_dry_g, 150.0);
    assert_eq!(growth.reproductive_dry_g, 100.0);
    assert_eq!(
        opening.mineral_n_g + opening.other_n_g + supply.applied.mineral_n_g,
        growth.nitrogen.closing.other_n_g
            + growth.nitrogen.mineral_loss_n_g
            + growth.nitrogen.crop_uptake_n_g
    );
}

#[test]
fn no_transpiration_or_canopy_leaves_unused_nitrogen_in_soil() {
    let soil = SoilNitrogen {
        mineral_n_g: 10.0,
        other_n_g: 0.0,
    };
    for forcing in [
        CanopyForcing {
            actual_transpiration_mm: 0.0,
            ..FORCING
        },
        CanopyForcing {
            green_leaf_area_index: 0.0,
            ..FORCING
        },
    ] {
        let growth = advance_canopy(soil, NitrogenSupply::default(), forcing, PROFILE).unwrap();
        assert_eq!(growth.nitrogen.closing, soil);
        assert_eq!(growth.vegetative_dry_g, 0.0);
        assert_eq!(growth.reproductive_dry_g, 0.0);
    }
}

#[test]
fn radiation_can_limit_growth_when_other_resources_are_sufficient() {
    let soil = SoilNitrogen {
        mineral_n_g: 100.0,
        other_n_g: 0.0,
    };
    let forcing = CanopyForcing {
        incident_par_mj_per_m2: 3.0,
        ..FORCING
    };
    let growth = advance_canopy(soil, NitrogenSupply::default(), forcing, PROFILE).unwrap();
    assert!((growth.reproductive_dry_g + growth.vegetative_dry_g - 300.0).abs() < 1e-9);
    assert!((growth.nitrogen.crop_uptake_n_g - 6.0).abs() < 1e-9);
    assert!((growth.nitrogen.closing.mineral_n_g - 94.0).abs() < 1e-9);
    assert!(
        advance_canopy(
            soil,
            NitrogenSupply::default(),
            forcing,
            CanopyProfile {
                reproductive_fraction: 1.01,
                ..PROFILE
            }
        )
        .is_err()
    );
}
