use terrapop::{HarvestAllocation, HarvestError, HarvestInput, allocate_harvest};

fn request(cleaned_kg: f64, loss_fraction: f64, seed_needed_kg: f64, food_room_kg: f64) -> HarvestInput {
    HarvestInput { cleaned_kg, loss_fraction, seed_needed_kg, food_room_kg }
}

#[test]
fn seed_precedes_food_and_excess_is_counted() {
    let allocation = allocate_harvest(request(96.0, 0.125, 12.0, 64.0)).unwrap();
    assert_eq!(
        allocation,
        HarvestAllocation {
            handling_loss_kg: 12.0,
            reserved_seed_kg: 12.0,
            stored_food_kg: 64.0,
            overflow_kg: 8.0,
        },
    );
}

#[test]
fn zero_cleaned_mass_and_total_loss() {
    assert_eq!(
        allocate_harvest(request(0.0, 0.625, 8.0, 16.0)).unwrap(),
        HarvestAllocation::default(),
    );
    let total_loss = allocate_harvest(request(16.0, 1.0, 40.0, 10.0)).unwrap();
    assert_eq!(total_loss.handling_loss_kg, 16.0);
    assert_eq!(total_loss.reserved_seed_kg, 0.0);
    assert_eq!(total_loss.stored_food_kg, 0.0);
    assert_eq!(total_loss.overflow_kg, 0.0);
}

#[test]
fn seed_shortfall_can_consume_all_usable_mass() {
    let allocation = allocate_harvest(request(16.0, 0.25, 30.0, 100.0)).unwrap();
    assert_eq!(allocation.reserved_seed_kg, 12.0);
    assert_eq!(allocation.stored_food_kg, 0.0);
    assert_eq!(allocation.overflow_kg, 0.0);
}

#[test]
fn full_storage_and_exact_storage_boundary() {
    let full = allocate_harvest(request(20.0, 0.0, 4.0, 0.0)).unwrap();
    let exact = allocate_harvest(request(20.0, 0.0, 4.0, 16.0)).unwrap();
    assert_eq!((full.stored_food_kg, full.overflow_kg), (0.0, 16.0));
    assert_eq!((exact.stored_food_kg, exact.overflow_kg), (16.0, 0.0));
}

#[test]
fn conserves_mass_across_scale_and_capacity() {
    for cleaned in [0.0, 0.003, 13.1, 9600.5, 1e120, f64::MAX] {
        for loss in [0.0, 0.125, 0.43, 0.994, 1.0] {
            for seed in [0.0, cleaned * 0.2, cleaned] {
                for room in [0.0, cleaned * 0.4, cleaned] {
                    let a = allocate_harvest(request(cleaned, loss, seed, room)).unwrap();
                    let outputs = [a.handling_loss_kg, a.reserved_seed_kg, a.stored_food_kg, a.overflow_kg];
                    assert!(outputs.into_iter().all(|mass| mass.is_finite() && mass >= 0.0));
                    assert!(a.reserved_seed_kg <= seed);
                    assert!(a.stored_food_kg <= room);
                    if cleaned == 0.0 {
                        assert_eq!(outputs, [0.0; 4]);
                    } else {
                        // Compare normalized shares, even when adding kg directly risks overflow.
                        let balance = outputs.into_iter().map(|mass| mass / cleaned).sum::<f64>();
                        assert!((balance - 1.0).abs() <= 4.0 * f64::EPSILON);
                    }
                }
            }
        }
    }
}

#[test]
fn rejects_invalid_inputs_by_field() {
    for bad in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(allocate_harvest(request(bad, 0.0, 3.0, 4.0)), Err(HarvestError::CleanedMass));
        assert_eq!(allocate_harvest(request(12.0, bad, 3.0, 4.0)), Err(HarvestError::LossFraction));
        assert_eq!(allocate_harvest(request(12.0, 0.1, bad, 4.0)), Err(HarvestError::SeedNeed));
        assert_eq!(allocate_harvest(request(12.0, 0.1, 3.0, bad)), Err(HarvestError::FoodRoom));
    }
    assert_eq!(
        allocate_harvest(request(12.0, 1.001, 3.0, 4.0)),
        Err(HarvestError::LossFraction),
    );
}
