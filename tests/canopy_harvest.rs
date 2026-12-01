use terrapop::canopy::harvest::{ReproductiveCut, plan_reproductive_harvest};
use terrapop::canopy::stand::{CanopyStand, DryMassPools};

const CUT: ReproductiveCut = ReproductiveCut {
    allowed_reproductive_dry_g: 1_000.0,
    grain_fraction_of_reproductive_dry_mass: 0.8,
    collected_grain_water_fraction: 0.2,
};

#[test]
fn cut_mass_reconciles_raw_grain_and_non_grain_shoot_mass() {
    let opening = CanopyStand::new(
        100.0,
        20.0,
        DryMassPools {
            green_leaf_g: 500.0,
            other_vegetative_g: 1_200.0,
            reproductive_g: 2_000.0,
            senescent_leaf_g: 400.0,
        },
    )
    .unwrap();
    let intake = plan_reproductive_harvest(opening, CUT).unwrap();
    assert_eq!(intake.after.pools().reproductive_g, 1_000.0);
    assert_eq!(intake.after.pools().other_vegetative_g, 1_200.0);
    assert_eq!(intake.after.green_leaf_area_m2(), 20.0);
    assert_eq!(intake.non_grain_reproductive_dry_g, 200.0);
    assert_eq!(intake.collected_grain.dry_kg(), 0.8);
    assert!((intake.collected_grain.water_kg() - 0.2).abs() < 1e-12);
    assert_eq!(intake.collected_grain.wet_kg(), 1.0);
    assert_eq!(
        opening.pools().total_g(),
        intake.after.pools().total_g()
            + intake.non_grain_reproductive_dry_g
            + intake.collected_grain.dry_kg() * 1_000.0
    );
}

#[test]
fn cuts_cap_at_stock_and_zero_grain_leaves_only_other_dry_matter() {
    let opening = CanopyStand::new(
        100.0,
        0.0,
        DryMassPools {
            reproductive_g: 420.0,
            ..DryMassPools::default()
        },
    )
    .unwrap();
    let intake = plan_reproductive_harvest(
        opening,
        ReproductiveCut {
            grain_fraction_of_reproductive_dry_mass: 0.0,
            ..CUT
        },
    )
    .unwrap();
    assert_eq!(intake.after.pools().reproductive_g, 0.0);
    assert_eq!(intake.unfilled_cut_dry_g, 580.0);
    assert_eq!(intake.collected_grain.wet_kg(), 0.0);
    assert_eq!(intake.non_grain_reproductive_dry_g, 420.0);
    assert!(
        plan_reproductive_harvest(
            opening,
            ReproductiveCut {
                collected_grain_water_fraction: 1.0,
                ..CUT
            }
        )
        .is_err()
    );
}
