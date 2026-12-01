use terrapop::capacity::{
    EdibleProvision, FoodComposition, FoodPosition, ProvisionDay, SupportInput, SupportMenu,
    SupportNeeds, Utilities, assess_support,
};
use terrapop::nutrition::RationPolicy;
use terrapop::storage::perishable::PerishableBatch;

fn food(position: FoodPosition, wet_kg: f64, expires_at_tick: u64) -> EdibleProvision {
    EdibleProvision {
        position,
        batch: PerishableBatch {
            expires_at_tick,
            wet_kg,
        },
    }
}

fn menu(protein_kg_per_kg: f64) -> SupportMenu {
    SupportMenu {
        supplements: [None, None],
        staples: [
            Some(FoodComposition {
                energy_kcal_per_kg: 100.0,
                protein_kg_per_kg,
            }),
            None,
        ],
        policy: RationPolicy {
            supplement_shares: [0.0, 0.0],
            first_staple_share: 0.8,
        },
    }
}

#[test]
fn enumerates_pantry_policies_even_when_a_lower_count_fails() {
    let mut menu = menu(0.0);
    menu.staples[1] = Some(FoodComposition {
        energy_kcal_per_kg: 100.0,
        protein_kg_per_kg: 0.2,
    });
    let days = [ProvisionDay {
        local_food: vec![
            food(FoodPosition::FirstStaple, 0.8, 2),
            food(FoodPosition::SecondStaple, 1.2, 2),
        ],
        ..ProvisionDay::default()
    }];
    let result = assess_support(
        SupportInput {
            needs: SupportNeeds {
                energy_kcal_per_person: 100.0,
                protein_kg_per_person: 0.05,
                ..SupportNeeds::default()
            },
            menu,
            opening_reserves: &[],
            days: &days,
        },
        &[1, 2, 3],
    )
    .unwrap();
    let shortage = result[0].local.first_shortage.unwrap();
    assert_eq!(shortage.day, 1);
    assert!((shortage.protein_kg - 0.01).abs() < 1e-12);
    assert_eq!(shortage.energy_kcal, 0.0);
    assert!(result[1].local.first_shortage.is_none());
    assert!(result[1].local.repeatable_empty_boundary);
    assert!(result[2].local.first_shortage.is_some());
}

#[test]
fn equal_deadlines_preserve_origin_across_shared_staple_top_up_and_expiry() {
    let days = [
        ProvisionDay {
            local_food: vec![food(FoodPosition::FirstStaple, 1.0, 3)],
            imported_food: vec![food(FoodPosition::FirstStaple, 2.0, 3)],
            ..ProvisionDay::default()
        },
        ProvisionDay::default(),
        ProvisionDay::default(),
    ];
    let result = assess_support(
        SupportInput {
            needs: SupportNeeds {
                energy_kcal_per_person: 100.0,
                ..SupportNeeds::default()
            },
            menu: menu(0.1),
            opening_reserves: &[food(FoodPosition::FirstStaple, 0.5, 3)],
            days: &days,
        },
        &[1],
    )
    .unwrap();
    let replay = &result[0].with_imports_and_reserve;
    assert_eq!(replay.first_shortage.unwrap().day, 3);
    assert_eq!(replay.food[0].served_wet_kg, 1.0);
    assert_eq!(replay.food[1].served_wet_kg, 0.5);
    assert_eq!(replay.food[1].expired_wet_kg, 1.5);
    assert_eq!(replay.food[2].served_wet_kg, 0.5);
    assert!(replay.food.iter().all(|flow| flow.closing_wet_kg == 0.0));
}

#[test]
fn imported_utilities_and_carried_edible_reserve_have_distinct_gates() {
    let days = [ProvisionDay {
        local_utilities: Utilities {
            heat_mj: 2.0,
            water_litres: 5.0,
        },
        imported_utilities: Utilities {
            heat_mj: 3.0,
            water_litres: 0.0,
        },
        ..ProvisionDay::default()
    }];
    let result = assess_support(
        SupportInput {
            needs: SupportNeeds {
                energy_kcal_per_person: 100.0,
                heat_mj_per_person: 4.0,
                water_litres_per_person: 3.0,
                ..SupportNeeds::default()
            },
            menu: menu(0.1),
            opening_reserves: &[food(FoodPosition::FirstStaple, 1.0, 2)],
            days: &days,
        },
        &[1],
    )
    .unwrap();
    assert_eq!(
        result[0]
            .with_opening_reserve
            .first_shortage
            .unwrap()
            .heat_mj,
        2.0
    );
    assert_eq!(
        result[0].with_imports.first_shortage.unwrap().energy_kcal,
        100.0
    );
    let both = &result[0].with_imports_and_reserve;
    assert!(both.first_shortage.is_none());
    assert!(
        both.imported_utilities_used.heat_mj == 2.0
            && both.imported_utilities_used.water_litres == 0.0
    );
    assert!(!both.repeatable_empty_boundary);
}

#[test]
fn a_represented_utility_shortage_cannot_close_a_repeatable_period() {
    let supplied = 10.0_f64.next_down();
    let days = [ProvisionDay {
        local_utilities: Utilities {
            heat_mj: supplied,
            water_litres: 0.0,
        },
        ..ProvisionDay::default()
    }];
    let result = assess_support(
        SupportInput {
            needs: SupportNeeds {
                heat_mj_per_person: 10.0,
                ..SupportNeeds::default()
            },
            menu: menu(0.1),
            opening_reserves: &[],
            days: &days,
        },
        &[1],
    )
    .unwrap();
    assert_eq!(
        result[0].local.first_shortage.unwrap().heat_mj,
        10.0 - supplied
    );
    assert!(!result[0].local.repeatable_empty_boundary);
}
