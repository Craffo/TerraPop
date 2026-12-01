use terrapop::livestock::{
    AllocationPriority, FeedOffer, FeedTarget, MixedFarmRequest, plan_mixed_farm,
};
use terrapop::manure::{
    ExcretionInput, ManurePolicy, NitrogenBalance, NitrogenError, nitrogen_in_allocated_feed,
};
use terrapop::soil::{SoilNitrogen, SoilNitrogenInput, SoilNitrogenError, advance_soil_nitrogen};
use terrapop::storage::{GrainLot, GrainMass, LotDisposition};

fn close_to(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-10, "{actual} differs from {expected}");
}

#[test]
fn nitrogen_uses_allocated_feed_and_separate_composition_for_each_pool() {
    let grain = [
        GrainLot { id: 1, available_since_day: 0, disposition: LotDisposition::Food,
            mass: GrainMass::from_parts(2.0, 0.5).unwrap() },
        GrainLot { id: 2, available_since_day: 0, disposition: LotDisposition::PlantableSeed,
            mass: GrainMass::from_parts(8.0, 2.0).unwrap() },
    ];
    let feed = FeedOffer { id: 1, available_dry_kg: 0.2, target: FeedTarget {
        dry_kg_per_head_day: 0.4, me_mj_per_dry_kg: None,
    } };
    let plan = plan_mixed_farm(&grain, &[feed], MixedFarmRequest {
        as_of_day: 1, animal_count: 1, duration_days: 1.0, food_request_wet_kg: 1.25,
        grain_feed: FeedTarget { dry_kg_per_head_day: 2.0, me_mj_per_dry_kg: None },
        eligible_feed_grain_ids: &[1, 2], energy_targets: None, priority: AllocationPriority::FoodFirst,
    }).unwrap();
    assert_eq!(nitrogen_in_allocated_feed(&plan, &[(1, 20.0)], &[(1, 10.0)]), Ok(Some(22.0)));
    assert_eq!(nitrogen_in_allocated_feed(&plan, &[(1, 20.0)], &[]), Ok(None));
    assert_eq!(nitrogen_in_allocated_feed(&plan, &[(1, 20.0), (1, 20.0)], &[]), Err(NitrogenError::Composition));
}

#[test]
fn only_excreted_nitrogen_can_reach_the_field_pool() {
    let balance = NitrogenBalance::reconcile(ExcretionInput {
        intake_n_g: 22.0, fecal_n_g: 6.0, urinary_n_g: 8.0, reported_retention_n_g: Some(5.0),
    }).unwrap();
    assert_eq!(balance.apparent_retention_n_g(), 8.0);
    assert_eq!(balance.unreconciled_n_g(), Some(3.0));
    let manure = balance.recover_manure(ManurePolicy {
        fecal_collection_fraction: 0.5, urinary_collection_fraction: 0.25,
        storage_loss_fraction: 0.20, period_available_fraction: 0.25,
    }).unwrap();
    assert_eq!(manure.uncollected_n_g, 9.0);
    assert_eq!(manure.collected_n_g, 5.0);
    assert_eq!(manure.storage_loss_n_g, 1.0);
    assert_eq!(manure.field_total_n_g, 4.0);
    assert_eq!(manure.period_available_n_g, 1.0);
    assert_eq!(manure.field_other_n_g, 3.0);
    assert_eq!(manure.uncollected_n_g + manure.storage_loss_n_g + manure.period_available_n_g + manure.field_other_n_g, 14.0);

    let opening = SoilNitrogen { mineral_n_g: 2.0, other_n_g: 10.0 };
    let day = advance_soil_nitrogen(opening, SoilNitrogenInput {
        applied: SoilNitrogen { mineral_n_g: manure.period_available_n_g, other_n_g: manure.field_other_n_g },
        requested_mineralization_n_g: 2.0,
        potential_mineral_loss_n_g: 1.0,
        crop_demand_n_g: 7.0,
    }).unwrap();
    assert_eq!((day.crop_uptake_n_g, day.unmet_crop_n_g), (4.0, 3.0));
    assert_eq!(day.closing, SoilNitrogen { mineral_n_g: 0.0, other_n_g: 11.0 });
    assert_eq!(opening.mineral_n_g + opening.other_n_g + manure.field_total_n_g,
        day.closing.mineral_n_g + day.closing.other_n_g + day.mineral_loss_n_g + day.crop_uptake_n_g);
}

#[test]
fn mobilized_body_nitrogen_and_unknown_retention_remain_distinct() {
    let input = ExcretionInput {
        intake_n_g: 3.0, fecal_n_g: 4.0, urinary_n_g: 1.0, reported_retention_n_g: None,
    };
    let residual = NitrogenBalance::reconcile(input).unwrap();
    assert_eq!(residual.apparent_retention_n_g(), -2.0);
    assert_eq!(residual.unreconciled_n_g(), None);
    let reported = NitrogenBalance::reconcile(ExcretionInput { reported_retention_n_g: Some(-2.0), ..input }).unwrap();
    assert_eq!(reported.unreconciled_n_g(), Some(0.0));
    let policy = ManurePolicy {
        fecal_collection_fraction: 0.9, urinary_collection_fraction: 0.7,
        storage_loss_fraction: 0.08, period_available_fraction: 0.25,
    };
    let manure = reported.recover_manure(policy).unwrap();
    close_to(manure.uncollected_n_g + manure.storage_loss_n_g + manure.field_total_n_g, 5.0);
    assert_eq!(reported.recover_manure(ManurePolicy { urinary_collection_fraction: 1.1, ..policy }), Err(NitrogenError::Recovery));
}

#[test]
fn field_demand_cannot_take_unmineralized_nitrogen_or_credit_unrepresentable_amounts() {
    let opening = SoilNitrogen { mineral_n_g: 0.0, other_n_g: 6.0 };
    let day = advance_soil_nitrogen(opening, SoilNitrogenInput {
        crop_demand_n_g: 3.0, ..SoilNitrogenInput::default()
    }).unwrap();
    assert_eq!(day.closing, opening);
    assert_eq!(day.unmet_crop_n_g, 3.0);
    let result = advance_soil_nitrogen(opening, SoilNitrogenInput {
        applied: SoilNitrogen { mineral_n_g: 0.0, other_n_g: 1e-20 },
        ..SoilNitrogenInput::default()
    });
    assert_eq!(result, Err(SoilNitrogenError::Unrepresentable));
}

#[test]
fn a_sub_resolution_transfer_cannot_credit_more_than_the_source_debit() {
    let opening = SoilNitrogen { mineral_n_g: 0.0, other_n_g: 1.5 };
    let demand = 5.0 * 2.0_f64.powi(-54);
    let result = advance_soil_nitrogen(opening, SoilNitrogenInput {
        requested_mineralization_n_g: demand,
        crop_demand_n_g: demand,
        ..SoilNitrogenInput::default()
    });
    assert_eq!(result, Err(SoilNitrogenError::Unrepresentable));
}
