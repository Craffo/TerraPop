use terrapop::food::{BakingInput, MillingInput, allocate_baking, allocate_milling};

fn wheat() -> MillingInput {
    MillingInput {
        grain_kg: 16.0,
        work_grain_kg: 8.0,
        meal_room_kg: 4.0,
        bran_room_kg: 0.5,
        meal_per_grain: 0.5,
        dust_fraction: 0.125,
        wholemeal: false,
    }
}

fn oven() -> BakingInput {
    BakingInput {
        flour_kg: 2.0,
        wholemeal_kg: 8.0,
        fuel_kg: 3.0,
        bread_room_kg: 12.0,
        work_meal_kg: 12.0,
        bread_per_meal: 1.5,
        fuel_per_bread: 0.5,
        water_per_meal: 0.75,
    }
}

#[test]
fn milling_respects_grain_room_and_bran_overflow() {
    let a = allocate_milling(wheat()).unwrap();
    assert_eq!(a.grain_request_kg, 8.0);
    assert_eq!(a.grain_used_kg, 8.0);
    assert_eq!(a.meal_kg, 4.0);
    assert_eq!(a.bran_kg, 0.5);
    assert_eq!(a.residue_kg, 3.5);
    assert_eq!(a.grain_used_kg, a.meal_kg + a.bran_kg + a.residue_kg);
    let b = allocate_milling(MillingInput { grain_kg: 2.0, ..wheat() }).unwrap();
    assert_eq!(b.grain_used_kg, 2.0);
    assert_eq!(b.meal_kg, 1.0);
}

#[test]
fn wholemeal_uses_its_own_yield_and_creates_no_separate_bran() {
    let a = allocate_milling(MillingInput { meal_room_kg: 10.0, meal_per_grain: 0.875, wholemeal: true, ..wheat() }).unwrap();
    assert_eq!((a.grain_used_kg, a.meal_kg, a.bran_kg, a.residue_kg), (8.0, 7.0, 0.0, 1.0));
}

#[test]
fn work_or_output_saturation_stops_operation() {
    for input in [MillingInput { work_grain_kg: 0.0, ..wheat() }, MillingInput { meal_room_kg: 0.0, ..wheat() }] {
        let a = allocate_milling(input).unwrap();
        assert_eq!((a.grain_used_kg, a.meal_kg, a.bran_kg, a.residue_kg), (0.0, 0.0, 0.0, 0.0));
    }
    for input in [BakingInput { work_meal_kg: 0.0, ..oven() }, BakingInput { bread_room_kg: 0.0, ..oven() },
                  BakingInput { fuel_kg: 0.0, ..oven() }] {
        let a = allocate_baking(input).unwrap();
        assert_eq!((a.flour_used_kg, a.wholemeal_used_kg, a.bread_kg, a.fuel_used_kg, a.water_kg, a.residue_kg),
                   (0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
    }
}

#[test]
fn limited_fuel_preserves_flour_first_and_wet_mass() {
    let a = allocate_baking(oven()).unwrap();
    assert_eq!(a.meal_request_kg, 4.0);
    assert_eq!((a.flour_used_kg, a.wholemeal_used_kg), (2.0, 2.0));
    assert_eq!((a.bread_kg, a.fuel_request_kg, a.fuel_used_kg, a.water_kg, a.residue_kg), (6.0, 3.0, 3.0, 3.0, 1.0));
    assert_eq!(a.flour_used_kg + a.wholemeal_used_kg + a.water_kg, a.bread_kg + a.residue_kg);
    let b = allocate_baking(BakingInput { bread_room_kg: 1.5, ..oven() }).unwrap();
    assert_eq!((b.flour_used_kg, b.wholemeal_used_kg, b.bread_kg), (1.0, 0.0, 1.5));
}

#[test]
fn rejects_inconsistent_rates_and_nonfinite_work() {
    assert!(allocate_milling(MillingInput { meal_per_grain: 1.0, ..wheat() }).is_err());
    assert!(allocate_milling(MillingInput { work_grain_kg: f64::NAN, ..wheat() }).is_err());
    assert!(allocate_baking(BakingInput { fuel_per_bread: 0.0, ..oven() }).is_err());
    assert!(allocate_baking(BakingInput { bread_per_meal: 3.0, ..oven() }).is_err());
}

#[test]
fn zero_loss_boundary_preserves_signed_rounding_residual() {
    let a = allocate_baking(BakingInput {
        flour_kg: 0.1,
        wholemeal_kg: 0.0,
        bread_per_meal: 1.6,
        water_per_meal: 0.6,
        ..oven()
    }).unwrap();
    // The host groups wet mass before subtracting bread. A zero-loss ratio
    // can leave a signed floating-point residual without a physical gain.
    assert_eq!(a.residue_kg.to_bits(), (-2.7755575615628914e-17_f64).to_bits());
}
