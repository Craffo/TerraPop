//! Synthetic two-season accounting witness with a matched seed crisis branch.

use terrapop::food::{BakingInput, MillingInput, allocate_baking, allocate_milling};
use terrapop::household::{HouseholdInput, HouseholdPolicy, Nutrients, decide_household};
use terrapop::labour::{CrewWindow, WorkOrder, WorkReceipt};
use terrapop::nutrition::{EdibleStock, RationInput, RationPolicy, allocate_ration};
use terrapop::reaping::{ReapingInput, allocate_reaping};
use terrapop::sowing::{SowingInput, allocate_sowing};
use terrapop::{HarvestAllocation, HarvestInput, allocate_harvest};

const FIELD_CELLS: u32 = 4;
const SEED_KG_PER_CELL: f64 = 1.0;
const RESERVE_TARGET_KG: f64 = FIELD_CELLS as f64 * SEED_KG_PER_CELL;
const RAW_CAPACITY_KG: f64 = 8.0;
const FIELD_WORK: u32 = 1;

fn field_order(cells: u32) -> WorkOrder {
    WorkOrder {
        capability: FIELD_WORK,
        window_open: true,
        max_worker_hours: 4.0,
        remaining_productive_hours: f64::from(cells),
    }
}

#[derive(Clone, Copy)]
struct Settlement {
    seed_kg: f64,
    raw_food_kg: f64,
    meal_stock_kg: f64,
    people: u32,
    supplied_days: u32,
    shortage_days: u32,
}

impl Settlement {
    fn inventory_kg(self) -> f64 {
        self.seed_kg + self.raw_food_kg + self.meal_stock_kg
    }
}

struct Season {
    settlement: Settlement,
    planted_cells: u32,
    seed_used_kg: f64,
    harvested_kg: f64,
    harvest: HarvestAllocation,
    process_residue_kg: f64,
    oven_water_kg: f64,
    oven_fuel_kg: f64,
    consumed_kg: f64,
    last_food_coverage: f64,
}

fn season(mut stock: Settlement, seed_viable: bool, closing_days: u32, reaping_downtime: f64) -> Season {
    let opening_kg = stock.inventory_kg();
    let plantable_seed_kg = if seed_viable { stock.seed_kg } else { 0.0 };
    // This small synthetic farm assigns two adults for two hours on each date.
    let mut sowing_crew = CrewWindow::new(2.0, 1.0, 2.0, &[FIELD_WORK]).unwrap();
    let sowing = sowing_crew.reserve(field_order(FIELD_CELLS)).unwrap();
    let planting = allocate_sowing(SowingInput {
        eligible_cells: FIELD_CELLS,
        seed_reserve_kg: plantable_seed_kg,
        intake_seed_kg: 0.0,
        seed_kg_per_cell: SEED_KG_PER_CELL,
        work_credit_hours: 0.0,
        worker_hours: sowing.assigned_worker_hours(),
        work_hours_per_cell: 1.0,
        seed_cell_tolerance: 0.0,
    })
    .expect("valid synthetic sowing fixture");
    sowing.settle(WorkReceipt {
        productive_worker_hours: planting.labor_used_hours,
        ..WorkReceipt::default()
    }).unwrap();
    stock.seed_kg -= planting.reserve_debit_kg;

    // This witness supplies a yield per planted cell as a scenario assumption.
    let mut reaping_crew = CrewWindow::new(2.0, 1.0, 2.0, &[FIELD_WORK]).unwrap();
    let reaping_assignment = reaping_crew.reserve(field_order(planting.sown_cells)).unwrap();
    let interrupted = reaping_downtime.min(reaping_assignment.assigned_worker_hours());
    let reaping = allocate_reaping(ReapingInput {
        ready_cells: planting.sown_cells,
        cleaned_kg_per_cell: 6.0,
        work_hours_per_cell: 1.0,
        work_credit_hours: 0.0,
        worker_hours: reaping_assignment.assigned_worker_hours() - interrupted,
    })
    .expect("valid synthetic reaping fixture");
    reaping_assignment.settle(WorkReceipt {
        productive_worker_hours: reaping.labor_used_hours,
        interrupted_worker_hours: interrupted,
        ..WorkReceipt::default()
    }).unwrap();
    let harvested_kg = reaping.cleaned_kg;
    let harvest = allocate_harvest(HarvestInput {
        cleaned_kg: harvested_kg,
        loss_fraction: 0.25,
        seed_needed_kg: (RESERVE_TARGET_KG - stock.seed_kg).max(0.0),
        food_room_kg: RAW_CAPACITY_KG - stock.raw_food_kg,
    })
    .expect("valid synthetic harvest fixture");
    stock.seed_kg += harvest.reserved_seed_kg;
    stock.raw_food_kg += harvest.stored_food_kg;

    let mut consumed_kg = 0.0;
    let mut process_residue_kg = 0.0;
    let mut oven_water_kg = 0.0;
    let mut oven_fuel_kg = 0.0;
    let mut last_food_coverage = 0.0;
    for _ in 0..closing_days {
        // The fixture supplies recipe and work limits, plus outside oven fuel and water.
        let milled = allocate_milling(MillingInput {
            grain_kg: stock.raw_food_kg,
            work_grain_kg: 4.0,
            meal_room_kg: 3.0,
            bran_room_kg: 0.0,
            meal_per_grain: 0.75,
            dust_fraction: 0.0,
            wholemeal: true,
        }).expect("valid synthetic milling fixture");
        let baked = allocate_baking(BakingInput {
            flour_kg: 0.0,
            wholemeal_kg: milled.meal_kg,
            fuel_kg: 0.75,
            bread_room_kg: 3.0,
            work_meal_kg: 3.0,
            bread_per_meal: 1.0,
            fuel_per_bread: 0.25,
            water_per_meal: 0.5,
        }).expect("valid synthetic baking fixture");
        assert_eq!(baked.wholemeal_used_kg, milled.meal_kg);
        stock.raw_food_kg -= milled.grain_used_kg;
        stock.meal_stock_kg += baked.bread_kg;
        process_residue_kg += milled.residue_kg + baked.residue_kg;
        oven_water_kg += baked.water_kg;
        oven_fuel_kg += baked.fuel_used_kg;

        let people = f64::from(stock.people);
        let needs = Nutrients {
            energy_kcal: people * 1000.0,
            protein_kg: people * 0.125,
            heat_mj: people * 10.0,
        };
        let ration = allocate_ration(
            RationInput {
                energy_needed_kcal: needs.energy_kcal,
                protein_needed_kg: needs.protein_kg,
                supplements: [None; 2],
                staples: [Some(EdibleStock {
                    available_kg: stock.meal_stock_kg,
                    energy_kcal_per_kg: 1000.0,
                    protein_kg_per_kg: 0.125,
                }), None],
            },
            RationPolicy { supplement_shares: [0.0; 2], first_staple_share: 1.0 },
        ).expect("valid synthetic ration fixture");
        stock.meal_stock_kg -= ration.staple_kg[0];
        consumed_kg += ration.staple_kg[0];
        let decision = decide_household(
            HouseholdInput {
                needs,
                served: Nutrients {
                    energy_kcal: ration.served_energy_kcal,
                    protein_kg: ration.served_protein_kg,
                    heat_mj: needs.heat_mj,
                },
                occupants: stock.people,
                housing_capacity: 2,
                supplied_days: stock.supplied_days,
                shortage_days: stock.shortage_days,
            },
            HouseholdPolicy {
                demand_epsilon: 0.0,
                coverage_floor: 1.0,
                migration_interval_days: 1,
            },
        )
        .expect("valid synthetic household close");
        stock.supplied_days = decision.supplied_days;
        stock.shortage_days = decision.shortage_days;
        stock.people = stock.people.checked_add_signed(decision.migration).unwrap();
        last_food_coverage = decision.food_coverage;
    }

    assert_eq!(
        opening_kg + harvested_kg + oven_water_kg,
        stock.inventory_kg()
            + planting.reserve_debit_kg
            + harvest.handling_loss_kg
            + harvest.overflow_kg
            + process_residue_kg
            + consumed_kg,
        "as-stored mass ledger for this exact binary64 fixture",
    );
    Season {
        settlement: stock,
        planted_cells: planting.sown_cells,
        seed_used_kg: planting.reserve_debit_kg,
        harvested_kg,
        harvest,
        process_residue_kg,
        oven_water_kg,
        oven_fuel_kg,
        consumed_kg,
        last_food_coverage,
    }
}

fn scenario() -> [Season; 4] {
    let first = season(
        Settlement {
            seed_kg: RESERVE_TARGET_KG,
            raw_food_kg: 0.0,
            meal_stock_kg: 0.0,
            people: 2,
            supplied_days: 0,
            shortage_days: 0,
        },
        true,
        1,
        0.0,
    );
    let viable = season(first.settlement, true, 3, 0.0);
    let seed_crisis = season(first.settlement, false, 3, 0.0);
    let reaping_interrupted = season(first.settlement, true, 3, 3.0);
    [first, viable, seed_crisis, reaping_interrupted]
}

fn main() {
    println!(concat!(
        "case,planted_cells,seed_debit_kg,cleaned_harvest_kg,handling_loss_kg,",
        "overflow_kg,process_residue_kg,eaten_kg,closing_seed_kg,closing_raw_kg,",
        "closing_meal_kg,final_coverage,final_population,oven_water_kg,oven_fuel_kg",
    ));
    for (label, run) in ["season_1", "season_2_viable", "season_2_seed_crisis", "season_2_reaping_interrupted"]
        .into_iter()
        .zip(scenario())
    {
        let close = run.settlement;
        println!(
            "{label},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            run.planted_cells,
            run.seed_used_kg,
            run.harvested_kg,
            run.harvest.handling_loss_kg,
            run.harvest.overflow_kg,
            run.process_residue_kg,
            run.consumed_kg,
            close.seed_kg,
            close.raw_food_kg,
            close.meal_stock_kg,
            run.last_food_coverage,
            close.people,
            run.oven_water_kg,
            run.oven_fuel_kg,
        );
    }
}

#[test]
fn retained_seed_supports_the_next_harvest_and_food_stock_cannot_replace_it() {
    let [first, viable, crisis, _] = scenario();
    assert_eq!(first.settlement.seed_kg, 4.0);
    assert_eq!(first.settlement.raw_food_kg, 4.0);
    assert_eq!(first.settlement.meal_stock_kg, 1.0);
    assert_eq!((viable.seed_used_kg, crisis.seed_used_kg), (4.0, 0.0));
    assert_eq!((viable.harvested_kg, crisis.harvested_kg), (24.0, 0.0));
    assert_eq!((viable.consumed_kg, crisis.consumed_kg), (6.0, 4.0));
    assert_eq!((viable.last_food_coverage, crisis.last_food_coverage), (1.0, 0.0));
    assert_eq!((viable.settlement.people, crisis.settlement.people), (2, 1));
    assert_eq!((viable.oven_water_kg, crisis.oven_water_kg), (3.0, 1.5));
    assert_eq!((viable.oven_fuel_kg, crisis.oven_fuel_kg), (1.5, 0.75));
}

#[test]
fn lost_harvest_hours_leave_planted_cells_unharvested() {
    let [_, viable, _, interrupted] = scenario();
    assert_eq!(interrupted.planted_cells, viable.planted_cells);
    assert_eq!(interrupted.seed_used_kg, viable.seed_used_kg);
    assert_eq!((interrupted.harvested_kg, viable.harvested_kg), (6.0, 24.0));
    assert_eq!(interrupted.settlement.seed_kg, 4.0);
    assert!(interrupted.last_food_coverage < viable.last_food_coverage);
}
