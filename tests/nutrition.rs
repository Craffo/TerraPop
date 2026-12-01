use terrapop::nutrition::{
    EdibleStock, RationError, RationInput, RationPolicy, RationSequence, Serving, ServingReceipt,
    allocate_ration,
};
use terrapop::storage::perishable::{PerishableBatch, plan_perishable_withdrawal};

const POLICY: RationPolicy = RationPolicy {
    supplement_shares: [0.125, 0.125],
    first_staple_share: 0.75,
};

fn stock(available_kg: f64, protein_kg_per_kg: f64) -> Option<EdibleStock> {
    Some(EdibleStock { available_kg, energy_kcal_per_kg: 1000.0, protein_kg_per_kg })
}

#[test]
fn supplement_caps_and_staple_fallback_preserve_mass_and_expose_protein_gap() {
    let input = RationInput {
        energy_needed_kcal: 2000.0,
        protein_needed_kg: 0.5,
        supplements: [stock(1.0, 0.25), None],
        staples: [stock(1.75, 0.125), stock(0.25, 0.25)],
    };
    let serving = allocate_ration(input, POLICY).unwrap();
    assert_eq!(serving.supplement_kg, [0.25, 0.0]);
    assert_eq!(serving.staple_kg, [1.5, 0.25]);
    assert_eq!(serving.served_energy_kcal, 2000.0);
    assert_eq!(serving.unmet_energy_kcal, 0.0);
    assert_eq!(serving.served_protein_kg, 0.3125);
    assert_eq!(serving.unmet_protein_kg, 0.1875);
    assert_eq!(input.staples[0].unwrap().available_kg, 1.75);
}

#[test]
fn missing_preferred_staple_uses_the_second_and_leaves_a_shortage() {
    let input = RationInput {
        energy_needed_kcal: 2000.0,
        protein_needed_kg: 0.5,
        supplements: [None; 2],
        staples: [None, stock(1.25, 0.25)],
    };
    let serving = allocate_ration(input, POLICY).unwrap();
    assert_eq!(serving.staple_kg, [0.0, 1.25]);
    assert_eq!(serving.unmet_energy_kcal, 750.0);
    assert_eq!(serving.unmet_protein_kg, 0.1875);
    assert_eq!(allocate_ration(input, RationPolicy { supplement_shares: [0.75; 2], ..POLICY }), Err(RationError::Policy));
}

#[test]
fn staged_debits_follow_actual_receipts_and_keep_protected_seed_out() {
    let mut ration = RationSequence::new(10.0, 1.0, RationPolicy {
        supplement_shares: [0.2, 0.0],
        first_staple_share: 0.5,
    }).unwrap();
    assert_eq!(ration.allocation().unwrap(), None);
    let receipt = |kg, protein_per_kg| ServingReceipt {
        edible_kg: kg,
        energy_kcal: kg,
        protein_kg: kg * protein_per_kg,
    };
    assert_eq!(ration.next_request().unwrap().energy_limit_kcal, 2.0);
    assert_eq!(ration.accept(Serving::FirstStaple, receipt(1.0, 0.25)), Err(RationError::Receipt));
    ration.accept(Serving::FirstSupplement, receipt(1.0, 0.25)).unwrap();
    assert_eq!(ration.accept(Serving::FirstSupplement, receipt(1.0, 0.25)), Err(RationError::Receipt));
    ration.accept(Serving::SecondSupplement, ServingReceipt::default()).unwrap();

    let bread = [
        PerishableBatch { expires_at_tick: 10, wet_kg: 1.0 },
        PerishableBatch { expires_at_tick: 11, wet_kg: 2.0 },
        PerishableBatch { expires_at_tick: 13, wet_kg: 4.0 },
    ];
    let first = ration.next_request().unwrap();
    assert_eq!(first.energy_limit_kcal, 4.5);
    let withdrawn = plan_perishable_withdrawal(&bread, 10, first.energy_limit_kcal).unwrap();
    assert_eq!(withdrawn.expired_wet_kg, 1.0);
    assert_eq!(withdrawn.withdrawn[0].wet_kg, 2.0);
    assert_eq!(withdrawn.remaining[0].expires_at_tick, 13);
    ration.accept(first.serving, receipt(withdrawn.withdrawn_wet_kg, 0.125)).unwrap();

    // The entire alternate staple stock is protected planting seed.
    let alternate = ration.next_request().unwrap();
    assert_eq!(alternate.energy_limit_kcal, 4.5);
    ration.accept(alternate.serving, ServingReceipt::default()).unwrap();
    let top_up = ration.next_request().unwrap();
    let withdrawn = plan_perishable_withdrawal(&withdrawn.remaining, 10, top_up.energy_limit_kcal).unwrap();
    assert_eq!(withdrawn.expired_wet_kg, 0.0);
    assert_eq!(withdrawn.withdrawn_wet_kg, 1.5);
    assert!(withdrawn.remaining.is_empty());
    ration.accept(top_up.serving, receipt(withdrawn.withdrawn_wet_kg, 0.125)).unwrap();
    let result = ration.allocation().unwrap().unwrap();
    assert_eq!(result.staple_kg, [6.0, 0.0]);
    assert_eq!(result.served_energy_kcal, 7.0);
    assert_eq!(result.unmet_energy_kcal, 3.0);
    assert_eq!(result.unmet_protein_kg, 0.0);
}
