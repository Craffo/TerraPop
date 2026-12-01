//! Conditional food support from four synthetic daily closes.

use std::error::Error;

use terrapop::capacity::{
    EdibleProvision, FoodComposition, FoodPosition, ProvisionDay, SupportCandidate, SupportInput,
    SupportMenu, SupportNeeds, SupportReplay, Utilities, assess_support,
};
use terrapop::food::{BakingInput, MillingInput, allocate_baking, allocate_milling};
use terrapop::freight::{CargoLot, Custody, FreightLedger, TransportCapacity};
use terrapop::nutrition::RationPolicy;
use terrapop::storage::perishable::PerishableBatch;
use terrapop::{HarvestInput, allocate_harvest};

const SUPPLIER: u64 = 1;
const TOWN: u64 = 2;
const SHIPMENT_GRAMS: u64 = 2_000;
const COUNTS: [u32; 4] = [1, 2, 3, 4];

fn bread(wet_kg: f64, expires_at_tick: u64) -> EdibleProvision {
    EdibleProvision {
        position: FoodPosition::FirstStaple,
        batch: PerishableBatch {
            expires_at_tick,
            wet_kg,
        },
    }
}

fn bake(meal_kg: f64, fuel_kg: f64) -> Result<f64, Box<dyn Error>> {
    let output = allocate_baking(BakingInput {
        flour_kg: meal_kg,
        wholemeal_kg: 0.0,
        fuel_kg,
        bread_room_kg: meal_kg,
        work_meal_kg: meal_kg,
        bread_per_meal: 1.0,
        fuel_per_bread: 0.25,
        water_per_meal: 0.5,
    })?;
    assert_eq!(
        output.flour_used_kg + output.water_kg,
        output.bread_kg + output.residue_kg
    );
    Ok(output.bread_kg)
}

fn opening_reserve() -> Result<EdibleProvision, Box<dyn Error>> {
    let prior_harvest = allocate_harvest(HarvestInput {
        cleaned_kg: 7.0,
        loss_fraction: 0.0,
        seed_needed_kg: 2.0,
        food_room_kg: 5.0,
    })?;
    assert_eq!(prior_harvest.reserved_seed_kg, 2.0);
    let meal = allocate_milling(MillingInput {
        grain_kg: prior_harvest.stored_food_kg,
        work_grain_kg: 5.0,
        meal_room_kg: 4.0,
        bran_room_kg: 1.0,
        meal_per_grain: 0.8,
        dust_fraction: 0.0,
        wholemeal: false,
    })?;
    Ok(bread(bake(meal.meal_kg, 1.0)?, 5))
}

fn provisions(first_shipment_delayed: bool) -> Result<Vec<ProvisionDay>, Box<dyn Error>> {
    let departures = [
        (1, 1, if first_shipment_delayed { 2 } else { 1 }),
        (2, 3, 1),
    ];
    let lots = departures.map(|(id, departure, _)| CargoLot {
        id,
        grams: SHIPMENT_GRAMS,
        expires_at_tick: Some(departure + 3),
        custody: Custody::Depot(SUPPLIER),
    });
    let mut freight = FreightLedger::new(&[(SUPPLIER, 4_000), (TOWN, 2_000)], &lots)?;
    let mut arrivals = Vec::new();
    let mut days = Vec::new();
    for tick in 1..=4 {
        let expired = freight.advance_to(tick)?;
        assert!(expired.is_empty());
        let mut carrier = TransportCapacity::new(SHIPMENT_GRAMS);
        for &(id, departure, travel) in &departures {
            if departure == tick {
                let ticket = freight.reserve(id, TOWN)?;
                freight.dispatch(ticket, travel, &mut carrier)?;
                arrivals.push((tick + travel, ticket));
            }
        }
        let mut imported_food = Vec::new();
        for &(_, ticket) in arrivals.iter().filter(|(due, _)| *due == tick) {
            let delivered_grams = freight.arrive(ticket, 0)?;
            let cargo = freight.take_lot(ticket.lot_id, TOWN)?;
            assert_eq!(cargo.grams, delivered_grams);
            imported_food.push(bread(
                delivered_grams as f64 / 1_000.0,
                cargo.expires_at_tick.ok_or("bread needs a deadline")?,
            ));
        }
        let local_food = if tick % 2 == 1 {
            vec![bread(bake(2.0, 0.5)?, tick + 2)]
        } else {
            Vec::new()
        };
        days.push(ProvisionDay {
            local_food,
            imported_food,
            local_utilities: Utilities {
                heat_mj: 20.0,
                water_litres: 12.0,
            },
            imported_utilities: Utilities {
                heat_mj: 0.0,
                water_litres: 0.0,
            },
        });
    }
    assert!(lots.iter().all(|lot| freight.lot(lot.id).is_none()));
    Ok(days)
}

fn assess(first_shipment_delayed: bool) -> Result<Vec<SupportCandidate>, Box<dyn Error>> {
    let days = provisions(first_shipment_delayed)?;
    Ok(assess_support(
        SupportInput {
            needs: SupportNeeds {
                energy_kcal_per_person: 2_500.0,
                protein_kg_per_person: 0.05,
                heat_mj_per_person: 5.0,
                water_litres_per_person: 3.0,
            },
            menu: SupportMenu {
                supplements: [None, None],
                staples: [
                    Some(FoodComposition {
                        energy_kcal_per_kg: 2_500.0,
                        protein_kg_per_kg: 0.075,
                    }),
                    None,
                ],
                policy: RationPolicy {
                    supplement_shares: [0.0, 0.0],
                    first_staple_share: 1.0,
                },
            },
            opening_reserves: &[opening_reserve()?],
            days: &days,
        },
        &COUNTS,
    )?)
}

fn largest_supported(candidates: &[SupportCandidate]) -> [Option<u32>; 4] {
    let largest = |select: fn(&SupportCandidate) -> &SupportReplay| {
        candidates
            .iter()
            .filter(|candidate| select(candidate).first_shortage.is_none())
            .map(|candidate| candidate.occupants)
            .max()
    };
    [
        largest(|candidate| &candidate.local),
        largest(|candidate| &candidate.with_imports),
        largest(|candidate| &candidate.with_opening_reserve),
        largest(|candidate| &candidate.with_imports_and_reserve),
    ]
}

fn main() -> Result<(), Box<dyn Error>> {
    let result = assess(false)?;
    for (scope, maximum) in [
        "local",
        "with finite imports",
        "with opening food reserve",
        "with both",
    ]
    .into_iter()
    .zip(largest_supported(&result))
    {
        let maximum = maximum.ok_or("no tested household met demand")?;
        println!("{scope} | largest supported household among 1–4 tested: {maximum}");
    }
    let recurring = result
        .iter()
        .filter(|candidate| {
            candidate.local.first_shortage.is_none() && candidate.local.repeatable_empty_boundary
        })
        .map(|candidate| candidate.occupants)
        .max()
        .ok_or("no tested household can repeat the local cycle")?;
    println!(
        "local four-day food cycle returns an empty pantry for {recurring} resident | requires the same flour, oven fuel, water, work and household utilities each cycle"
    );
    println!("supplier starts with two lots and has no replenishment in this scenario");
    let delayed = assess(true)?;
    let shortage = delayed[1]
        .with_imports
        .first_shortage
        .as_ref()
        .ok_or("missing delayed-import shortage")?;
    println!(
        "first shipment delayed one day | two residents using imports first fall short on day {}",
        shortage.day
    );
    Ok(())
}

#[test]
fn finite_arrivals_and_food_reserve_change_support_and_shortage_day() {
    let uninterrupted = assess(false).unwrap();
    assert_eq!(
        largest_supported(&uninterrupted),
        [Some(1), Some(2), Some(2), Some(3)]
    );
    let served_by_origin =
        |replay: &SupportReplay| replay.food.each_ref().map(|balance| balance.served_wet_kg);
    assert!(uninterrupted[0].local.repeatable_empty_boundary);
    assert_eq!(served_by_origin(&uninterrupted[0].local), [4.0, 0.0, 0.0]);
    assert_eq!(
        served_by_origin(&uninterrupted[1].with_imports),
        [4.0, 4.0, 0.0]
    );
    assert_eq!(
        served_by_origin(&uninterrupted[1].with_opening_reserve),
        [4.0, 0.0, 4.0]
    );
    assert_eq!(
        served_by_origin(&uninterrupted[2].with_imports_and_reserve),
        [4.0; 3]
    );
    assert_eq!(
        uninterrupted[3]
            .with_imports_and_reserve
            .first_shortage
            .as_ref()
            .unwrap()
            .day,
        3
    );
    let delayed = assess(true).unwrap();
    assert_eq!(
        delayed[1].with_imports.first_shortage.as_ref().unwrap().day,
        2
    );
}
