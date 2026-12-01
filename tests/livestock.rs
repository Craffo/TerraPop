use terrapop::livestock::{
    AllocationPriority, EnergyTargets, FeedOffer, FeedTarget, MixedFarmError, MixedFarmRequest,
    plan_mixed_farm,
};
use terrapop::storage::{GrainLot, GrainMass, LotDisposition};

fn stock(id: u64, disposition: LotDisposition, dry: f64, water: f64) -> GrainLot {
    GrainLot { id, available_since_day: 0, disposition, mass: GrainMass::from_parts(dry, water).unwrap() }
}

fn request(priority: AllocationPriority) -> MixedFarmRequest<'static> {
    MixedFarmRequest {
        as_of_day: 1,
        animal_count: 1,
        duration_days: 1.0,
        food_request_wet_kg: 4.0,
        grain_feed: FeedTarget { dry_kg_per_head_day: 6.0, me_mj_per_dry_kg: Some(9.0) },
        eligible_feed_grain_ids: &[1, 2],
        energy_targets: Some(EnergyTargets { maintenance_mj_per_head_day: 20.0, production_mj_per_head_day: 50.0 }),
        priority,
    }
}

#[test]
fn grain_feed_uses_only_the_explicitly_eligible_food_lots() {
    let lots = [stock(1, LotDisposition::Food, 8.0, 2.0), stock(3, LotDisposition::Food, 2.0, 0.5)];
    let policy = MixedFarmRequest {
        eligible_feed_grain_ids: &[3],
        ..request(AllocationPriority::FeedFirst)
    };
    let plan = plan_mixed_farm(&lots, &[], policy).unwrap();
    assert_eq!(plan.grain_feed[0].lot_id, 3);
    assert_eq!(plan.grain_feed_unmet_dry_kg, 4.0);
    assert_eq!(plan.food.movements[0].lot_id, 1);
    assert_eq!(plan.food.unmet_wet_kg, 0.0);
}

fn close_to(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-10, "{actual} differs from {expected}");
}

#[test]
fn food_and_feed_compete_for_one_stock_without_access_to_seed() {
    let lots = [stock(1, LotDisposition::Food, 8.0, 2.0), stock(2, LotDisposition::PlantableSeed, 80.0, 20.0)];
    let other = [FeedOffer { id: 9, available_dry_kg: 1.0, target: FeedTarget {
        dry_kg_per_head_day: 2.0, me_mj_per_dry_kg: Some(3.0),
    } }];
    let food_first = plan_mixed_farm(&lots, &other, request(AllocationPriority::FoodFirst)).unwrap();
    assert_eq!(food_first.food.unmet_wet_kg, 0.0);
    close_to(food_first.grain_feed[0].withdrawal.withdrawn.dry_kg(), 4.8);
    close_to(food_first.grain_feed_unmet_dry_kg, 1.2);
    assert_eq!(food_first.alternative_feed[0].dry_kg_taken, 1.0);
    assert_eq!(food_first.alternative_feed[0].unmet_dry_kg, 1.0);
    let energy = food_first.energy.unwrap();
    close_to(energy.maintenance_supplied_mj, 20.0);
    close_to(energy.production_supplied_mj, 26.2);
    assert_eq!(food_first.remaining_grain[1], lots[1]);

    let feed_first = plan_mixed_farm(&lots, &other, request(AllocationPriority::FeedFirst)).unwrap();
    assert_eq!(feed_first.grain_feed_unmet_dry_kg, 0.0);
    close_to(feed_first.food.unmet_wet_kg, 1.5);
    let people = feed_first.food.movements[0].withdrawal.withdrawn;
    let feed = feed_first.grain_feed[0].withdrawal.withdrawn;
    close_to(people.dry_kg() + feed.dry_kg(), 8.0);
    close_to(people.water_kg() + feed.water_kg(), 2.0);
    assert_eq!(feed_first.remaining_grain[1], lots[1]);
    assert_eq!(lots[0].mass.wet_kg(), 10.0);
}

#[test]
fn bounded_finishing_ration_preserves_unknown_energy_and_never_substitutes_for_missing_grass() {
    let offers = [
        FeedOffer { id: 1, available_dry_kg: 3.0, target: FeedTarget { dry_kg_per_head_day: 2.92, me_mj_per_dry_kg: None } },
        FeedOffer { id: 2, available_dry_kg: 0.3, target: FeedTarget { dry_kg_per_head_day: 0.49, me_mj_per_dry_kg: None } },
    ];
    let ration = MixedFarmRequest { food_request_wet_kg: 0.0, grain_feed: FeedTarget::default(), ..request(AllocationPriority::FoodFirst) };
    let plan = plan_mixed_farm(&[], &offers, ration).unwrap();
    close_to(plan.alternative_feed[0].dry_kg_taken, 2.92);
    close_to(plan.alternative_feed[1].unmet_dry_kg, 0.19);
    assert!(plan.grain_feed.is_empty());
    assert_eq!(plan.feed_energy_mj, None);
    assert_eq!(plan.energy, None);
    assert!(matches!(plan_mixed_farm(&[], &[offers[0], offers[0]], ration), Err(MixedFarmError::DuplicateFeed(1))));
}

#[test]
fn failed_or_zero_animal_demand_never_spends_future_or_protected_lots() {
    let mut future = stock(1, LotDisposition::Food, 8.0, 2.0);
    future.available_since_day = 3;
    let lots = [future, stock(2, LotDisposition::UnassessedSeed, 8.0, 2.0)];
    let empty = MixedFarmRequest { animal_count: 0, ..request(AllocationPriority::FoodFirst) };
    let plan = plan_mixed_farm(&lots, &[], empty).unwrap();
    assert_eq!(plan.remaining_grain, lots);
    assert_eq!(plan.feed_energy_mj, Some(0.0));
    assert_eq!(plan.food.unmet_wet_kg, 4.0);
    let invalid = MixedFarmRequest { duration_days: f64::NAN, ..empty };
    assert!(matches!(plan_mixed_farm(&lots, &[], invalid), Err(MixedFarmError::Input)));
}

#[test]
fn sub_resolution_demand_is_unmet_until_the_stock_can_be_debited() {
    let lots = [stock(1, LotDisposition::Food, 8.0, 2.0)];
    let tiny = FeedTarget { dry_kg_per_head_day: 1e-20, me_mj_per_dry_kg: Some(9.0) };
    let offers = [FeedOffer { id: 3, available_dry_kg: 8.0, target: tiny }];
    let policy = MixedFarmRequest {
        grain_feed: tiny, food_request_wet_kg: 0.0, ..request(AllocationPriority::FoodFirst)
    };
    let plan = plan_mixed_farm(&lots, &offers, policy).unwrap();
    assert_eq!(plan.remaining_grain, lots);
    assert!(plan.grain_feed.is_empty());
    assert_eq!(plan.grain_feed_unmet_dry_kg, 1e-20);
    assert_eq!(plan.alternative_feed[0].dry_kg_taken, 0.0);
    assert_eq!(plan.alternative_feed[0].unmet_dry_kg, 1e-20);
    assert_eq!(plan.feed_energy_mj, Some(0.0));
}
