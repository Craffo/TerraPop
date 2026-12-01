use terrapop::nutrition::pantry::{
    PantryError, PantryFood, PantryInput, PantryStock, plan_pantry_meal,
};
use terrapop::nutrition::{RationPolicy, Serving, ServingReceipt};
use terrapop::storage::{StorageError, perishable::PerishableBatch};

const POLICY: RationPolicy = RationPolicy {
    supplement_shares: [0.25, 0.25],
    first_staple_share: 0.5,
};

fn batch(expires_at_tick: u64, wet_kg: f64) -> PerishableBatch {
    PerishableBatch {
        expires_at_tick,
        wet_kg,
    }
}

fn bulk(total_wet_kg: f64, protected_wet_kg: f64) -> PantryFood<'static> {
    PantryFood {
        stock: PantryStock::Bulk {
            total_wet_kg,
            protected_wet_kg,
        },
        energy_kcal_per_kg: 1.0,
        protein_kg_per_kg: 0.25,
    }
}

fn dated(batches: &[PerishableBatch]) -> PantryFood<'_> {
    PantryFood {
        stock: PantryStock::Dated(batches),
        energy_kcal_per_kg: 1.0,
        protein_kg_per_kg: 0.125,
    }
}

fn pantry() -> PantryInput<'static> {
    PantryInput {
        expiry_through_tick: 10,
        energy_needed_kcal: 12.0,
        protein_needed_kg: 2.0,
        supplements: [None, None],
        staples: [None, None],
    }
}

#[test]
fn plan_expires_on_the_boundary_and_serves_against_shared_staple_and_protected_stock() {
    let pork = [batch(10, 2.0), batch(11, 1.0)];
    let bread = [batch(9, 7.0), batch(11, 2.0), batch(12, 5.0)];
    let input = PantryInput {
        supplements: [
            Some(PantryFood {
                energy_kcal_per_kg: 2.0,
                ..dated(&pork)
            }),
            Some(PantryFood {
                energy_kcal_per_kg: 2.0,
                ..bulk(6.0, 0.0)
            }),
        ],
        staples: [Some(dated(&bread)), Some(bulk(8.0, 7.0))],
        ..pantry()
    };
    let forecast = plan_pantry_meal(input, POLICY).unwrap();
    assert_eq!(forecast, plan_pantry_meal(input, POLICY).unwrap());
    assert_eq!(bread, [batch(9, 7.0), batch(11, 2.0), batch(12, 5.0)]);
    assert_eq!(
        forecast.servings.each_ref().map(|event| event.serving),
        [
            Serving::FirstSupplement,
            Serving::SecondSupplement,
            Serving::FirstStaple,
            Serving::SecondStaple,
            Serving::FirstStapleTopUp,
        ],
    );
    assert_eq!(
        forecast
            .servings
            .each_ref()
            .map(|event| event.receipt.edible_kg),
        [1.0, 1.5, 3.5, 1.0, 2.5],
    );
    assert_eq!(
        forecast
            .servings
            .each_ref()
            .map(|event| event.energy_limit_kcal),
        [3.0, 3.0, 3.5, 3.5, 2.5],
    );
    assert_eq!(
        forecast.servings[0].receipt,
        ServingReceipt {
            edible_kg: 1.0,
            energy_kcal: 2.0,
            protein_kg: 0.125
        },
    );
    assert_eq!(
        forecast.servings[2].dated_withdrawals,
        [batch(11, 2.0), batch(12, 1.5)]
    );
    assert_eq!(forecast.servings[4].dated_withdrawals, [batch(12, 2.5)]);
    let pork_closing = forecast.supplements[0].as_ref().unwrap();
    assert_eq!(pork_closing.expired, [batch(10, 2.0)]);
    assert_eq!(pork_closing.expired_wet_kg, 2.0);
    let bread_closing = forecast.staples[0].as_ref().unwrap();
    assert_eq!(bread_closing.expired, [batch(9, 7.0)]);
    assert_eq!(
        bread_closing.remaining,
        PantryStock::Dated(vec![batch(12, 1.0)])
    );
    assert_eq!(
        forecast.staples[1].as_ref().unwrap().remaining,
        PantryStock::Bulk {
            total_wet_kg: 7.0,
            protected_wet_kg: 7.0
        },
    );
    assert_eq!(forecast.allocation.served_energy_kcal, 12.0);
    assert_eq!(forecast.allocation.unmet_energy_kcal, 0.0);
    assert_eq!(forecast.allocation.served_protein_kg, 1.5);
    assert_eq!(forecast.allocation.unmet_protein_kg, 0.5);
}

#[test]
fn expiry_applies_without_service_and_fully_protected_bulk_stays_untouched() {
    let bread = [batch(10, 2.0), batch(11, 3.0)];
    let plan = plan_pantry_meal(
        PantryInput {
            supplements: [Some(dated(&bread)), None],
            staples: [None, Some(bulk(7.0, 7.0))],
            ..pantry()
        },
        RationPolicy {
            supplement_shares: [0.0, 0.0],
            first_staple_share: 1.0,
        },
    )
    .unwrap();
    let closing = plan.supplements[0].as_ref().unwrap();
    assert_eq!(closing.expired, [bread[0]]);
    assert_eq!(closing.remaining, PantryStock::Dated(vec![bread[1]]));
    assert!(
        plan.servings
            .iter()
            .all(|event| event.receipt == ServingReceipt::default())
    );
    assert_eq!(plan.allocation.unmet_energy_kcal, 12.0);
    assert_eq!(
        plan.staples[1].as_ref().unwrap().remaining,
        PantryStock::Bulk {
            total_wet_kg: 7.0,
            protected_wet_kg: 7.0
        },
    );
}

#[test]
fn invalid_even_unused_stock_rejects_the_whole_plan() {
    let unordered = [batch(12, 1.0), batch(11, 1.0)];
    let nonfinite = [batch(12, f64::INFINITY)];
    for (food, error) in [
        (
            dated(&unordered),
            PantryError::Storage(StorageError::ExpiryOrder),
        ),
        (dated(&nonfinite), PantryError::Storage(StorageError::Mass)),
        (bulk(0.5, 1.0), PantryError::Stock),
        (bulk(f64::INFINITY, 0.0), PantryError::Stock),
        (
            PantryFood {
                energy_kcal_per_kg: f64::NAN,
                ..bulk(0.5, 0.0)
            },
            PantryError::Stock,
        ),
    ] {
        assert_eq!(
            plan_pantry_meal(
                PantryInput {
                    supplements: [None, Some(food)],
                    ..pantry()
                },
                RationPolicy {
                    supplement_shares: [0.0, 0.0],
                    ..POLICY
                },
            ),
            Err(error),
        );
    }
}

#[test]
fn draining_edible_bulk_cannot_round_below_protected_mass() {
    let plan = plan_pantry_meal(
        PantryInput {
            energy_needed_kcal: 200.0,
            staples: [Some(bulk(100.0, 0.1)), None],
            ..pantry()
        },
        POLICY,
    )
    .unwrap();
    assert_eq!(plan.allocation.staple_kg, [99.9, 0.0]);
    assert_eq!(
        plan.staples[0].as_ref().unwrap().remaining,
        PantryStock::Bulk {
            total_wet_kg: 0.1,
            protected_wet_kg: 0.1,
        },
    );
}

#[test]
fn late_unrepresentable_debit_preserves_opening_and_forecast_is_repeatable() {
    let bread = [batch(10, 2.0), batch(12, 8.0)];
    let input = PantryInput {
        staples: [Some(dated(&bread)), Some(bulk(1e17, 0.0))],
        ..pantry()
    };
    assert_eq!(
        plan_pantry_meal(input, POLICY),
        Err(PantryError::Unrepresentable)
    );
    assert_eq!(bread, [batch(10, 2.0), batch(12, 8.0)]);
    let valid = PantryInput {
        staples: [Some(dated(&bread)), Some(bulk(1.0, 0.0))],
        ..input
    };
    let preview = plan_pantry_meal(valid, POLICY).unwrap();
    assert_eq!(preview, plan_pantry_meal(valid, POLICY).unwrap());
    assert_eq!(preview.servings[2].dated_withdrawals, [batch(12, 6.0)]);
    assert_eq!(preview.servings[4].dated_withdrawals, [batch(12, 2.0)]);
    assert_eq!(preview.allocation.unmet_energy_kcal, 3.0);
}
