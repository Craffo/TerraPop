use terrapop::storage::{
    GrainLot, GrainMass, LotDisposition, StorageError, WithdrawalPurpose, plan_grain_withdrawal,
};

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-10, "{actual} differs from {expected}");
}

#[test]
fn recalculating_moisture_only_transfers_water() {
    let standard = GrainMass::from_wet_kg(5.72, 0.14).unwrap();
    close(standard.dry_kg(), 4.9192);
    close(standard.water_kg(), 0.8008);
    let change = standard.with_moisture(0.12).unwrap();
    assert_eq!(change.mass.dry_kg(), standard.dry_kg());
    close(change.mass.wet_kg(), 5.59);
    close(change.water_delta_kg, -0.13);
    close(change.mass.with_moisture(0.14).unwrap().water_delta_kg, 0.13);
    assert_eq!(standard.with_moisture(standard.water_fraction().unwrap()).unwrap().mass, standard);
}

#[test]
fn withdrawals_conserve_dry_mass_and_water_separately() {
    let lot = GrainMass::from_parts(7.5, 2.5).unwrap();
    let movement = lot.withdraw(2.0).unwrap();
    close(movement.withdrawn.wet_kg(), 2.0);
    close(movement.withdrawn.dry_kg() + movement.remaining.dry_kg(), lot.dry_kg());
    close(movement.withdrawn.water_kg() + movement.remaining.water_kg(), lot.water_kg());
    let final_movement = movement.remaining.withdraw(20.0).unwrap();
    assert_eq!(final_movement.withdrawn, movement.remaining);
    assert_eq!(final_movement.remaining, GrainMass::default());
    assert_eq!(final_movement.remaining.water_fraction(), None);
}

#[test]
fn rejects_unknown_or_unrepresentable_water_and_mass() {
    let empty = GrainMass::default();
    assert_eq!(empty.with_moisture(0.4).unwrap().mass, empty);
    assert_eq!(GrainMass::from_wet_kg(4.0, 1.0), Err(StorageError::Moisture));
    assert_eq!(GrainMass::from_parts(0.0, 2.0), Err(StorageError::Mass));
    assert_eq!(GrainMass::from_parts(f64::MAX, f64::MAX), Err(StorageError::Mass));
    assert_eq!(GrainMass::from_parts(f64::MIN_POSITIVE, 2.0), Err(StorageError::Mass));
    assert_eq!(empty.withdraw(f64::NAN), Err(StorageError::Mass));
}

fn lot(id: u64, day: u32, disposition: LotDisposition, kg: f64) -> GrainLot {
    GrainLot {
        id,
        available_since_day: day,
        disposition,
        mass: GrainMass::from_wet_kg(kg, 0.125).unwrap(),
    }
}

#[test]
fn selects_eligible_lots_in_stable_order_and_preserves_partial_composition() {
    use LotDisposition::*;
    let lots = [
        lot(9, 2, PlantableSeed, 3.0),
        lot(7, 2, PlantableSeed, 2.0),
        lot(8, 1, PlantableSeed, 1.0),
        lot(2, 0, Food, 20.0),
        lot(3, 0, UnassessedSeed, 100.0),
        lot(4, 0, IneligibleSeed, 100.0),
        lot(1, 4, PlantableSeed, 100.0),
    ];
    let plan = plan_grain_withdrawal(&lots, WithdrawalPurpose::Planting, 3, 3.5).unwrap();
    let moved_ids: Vec<_> = plan.movements.iter().map(|movement| movement.lot_id).collect();
    assert_eq!(moved_ids, [8, 7, 9]);
    assert_eq!(plan.unmet_wet_kg, 0.0);
    let partial = plan.movements.last().unwrap().withdrawal;
    close(partial.withdrawn.wet_kg(), 0.5);
    close(partial.remaining.wet_kg(), 2.5);
    close(partial.remaining.water_fraction().unwrap(), 0.125);
    close(partial.remaining.dry_kg() + partial.withdrawn.dry_kg(), lots[0].mass.dry_kg());
    close(partial.remaining.water_kg() + partial.withdrawn.water_kg(), lots[0].mass.water_kg());

    let mut reversed = lots;
    reversed.reverse();
    assert_eq!(plan_grain_withdrawal(&reversed, WithdrawalPurpose::Planting, 3, 3.5).unwrap(), plan);
}

#[test]
fn a_shortage_does_not_consume_food_or_unassessed_seed() {
    use LotDisposition::*;
    let lots = [lot(1, 1, Food, 10.0), lot(2, 1, UnassessedSeed, 10.0)];
    let planting = plan_grain_withdrawal(&lots, WithdrawalPurpose::Planting, 1, 3.0).unwrap();
    assert!(planting.movements.is_empty());
    assert_eq!(planting.unmet_wet_kg, 3.0);
    let food = plan_grain_withdrawal(&lots, WithdrawalPurpose::Food, 1, 12.0).unwrap();
    assert_eq!(food.movements.len(), 1);
    assert_eq!(food.movements[0].lot_id, 1);
    assert_eq!(food.unmet_wet_kg, 2.0);
    assert_eq!(
        plan_grain_withdrawal(&[lots[0], lots[0]], WithdrawalPurpose::Food, 1, 1.0),
        Err(StorageError::DuplicateLot(1)),
    );
}
