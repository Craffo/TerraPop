//! Synthetic canopy, water and household checks, including one retained seed cycle.

use std::{error::Error, ops::RangeInclusive};

use terrapop::canopy::harvest::{ReproductiveCut, ReproductiveHarvest};
use terrapop::canopy::stand::{CanopyStand, DryMassPools, StandDevelopment};
use terrapop::canopy::{CanopyProfile, NitrogenSupply};
use terrapop::energy::{ElectricPumpWindow, ElectricalBudget, PumpParameters, PumpedIrrigation};
use terrapop::establishment::{
    Establishment, EstablishmentStatus, Planting, SeedStandInput, SeedbedDay, SownSeed,
};
use terrapop::field::{FieldDay, FieldPhase, FieldProfile, FieldSeason, GrowthProfile};
use terrapop::food::cleaning::{
    CleaningLimits, CleaningMixture, CleaningPlan, CleaningProfile, plan_grain_cleaning,
};
use terrapop::food::{BakingInput, MillingInput, allocate_baking, allocate_milling};
use terrapop::household::{HouseholdInput, HouseholdPolicy, Nutrients, decide_household};
use terrapop::hydrology::{
    IrrigationRequest, IrrigationWindow, RootZone, RootZoneParameters, WaterDay,
};
use terrapop::nutrition::RationPolicy;
use terrapop::nutrition::pantry::{PantryFood, PantryInput, PantryStock, plan_pantry_meal};
use terrapop::phenology::{DailyMean, ThermalParameters, ThermalTarget, ThermalTimeline};
use terrapop::soil::SoilNitrogen;
use terrapop::sowing::{SowingInput, allocate_sowing};
use terrapop::storage::perishable::{PerishableBatch, plan_perishable_prefix};
use terrapop::storage::seed_survival::SeedSurvivalCurve;
use terrapop::storage::{
    GrainLot, GrainMass, LotDisposition, WithdrawalPurpose, plan_grain_withdrawal,
};
use terrapop::{HarvestAllocation, HarvestInput, allocate_harvest};

const GRAIN_FILL_STAGE: u32 = 1;
const MATURITY_STAGE: u32 = 2;
const OPENING_WATER_LITRES: f64 = 250_000.0;
const OPENING_ELECTRICITY_J: f64 = 25_000_000.0;
const PUMP_POWER_W: f64 = 200.0;

#[derive(Clone, Debug, PartialEq)]
struct FarmIrrigation {
    water: IrrigationWindow,
    electricity: ElectricalBudget,
    applied_litres: f64,
    conveyance_loss_litres: f64,
    hydraulic_work_j: f64,
    conversion_loss_j: f64,
}

impl FarmIrrigation {
    fn new() -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            water: IrrigationWindow::new(OPENING_WATER_LITRES, OPENING_WATER_LITRES)?,
            electricity: ElectricalBudget::new(OPENING_ELECTRICITY_J)?,
            applied_litres: 0.0,
            conveyance_loss_litres: 0.0,
            hydraulic_work_j: 0.0,
            conversion_loss_j: 0.0,
        })
    }

    fn record(&mut self, receipt: PumpedIrrigation) {
        self.applied_litres += receipt.water.applied_litres;
        self.conveyance_loss_litres += receipt.water.conveyance_loss_litres;
        self.hydraulic_work_j += receipt.hydraulic_work_j;
        self.conversion_loss_j += receipt.conversion_loss_j;
        let water_debit = OPENING_WATER_LITRES - self.water.water_remaining_litres();
        let energy_debit = OPENING_ELECTRICITY_J - self.electricity.remaining_j();
        assert!((water_debit - self.applied_litres - self.conveyance_loss_litres).abs() < 1e-6);
        assert!((energy_debit - self.hydraulic_work_j - self.conversion_loss_j).abs() < 1e-6);
    }
}

fn open_field(stand: CanopyStand, first_day: u32) -> Result<FieldSeason, Box<dyn Error>> {
    let vegetative_canopy = CanopyProfile {
        light_extinction: 0.55,
        dry_g_per_intercepted_par_mj: 2.2,
        dry_g_per_transpired_litre: 2.8,
        demand_n_g_per_dry_g: 0.025,
        reproductive_fraction: 0.0,
    };
    let profile = FieldProfile {
        grain_fill_stage_id: GRAIN_FILL_STAGE,
        maturity_stage_id: MATURITY_STAGE,
        before_grain_fill: GrowthProfile {
            canopy: vegetative_canopy,
            development: StandDevelopment {
                specific_leaf_area_m2_per_dry_g: 0.03,
                fraction_of_vegetative_gain_to_leaf: 0.65,
                fraction_of_opening_green_leaf_senescing: 0.0,
            },
        },
        grain_fill: GrowthProfile {
            canopy: CanopyProfile {
                reproductive_fraction: 0.7,
                ..vegetative_canopy
            },
            development: StandDevelopment {
                specific_leaf_area_m2_per_dry_g: 0.021,
                fraction_of_vegetative_gain_to_leaf: 0.15,
                fraction_of_opening_green_leaf_senescing: 0.05,
            },
        },
    };
    let roots = RootZone::new(
        RootZoneParameters {
            root_depth_m: 0.32,
            field_capacity_m3_m3: 0.3,
            wilting_point_m3_m3: 0.1,
            readily_available_fraction: 0.5,
        },
        19.0,
    )?;
    let soil = SoilNitrogen {
        mineral_n_g: 10_000.0,
        other_n_g: 0.0,
    };
    let stages = ThermalTimeline::new(
        5.0,
        None,
        first_day,
        &[
            ThermalTarget {
                stage_id: GRAIN_FILL_STAGE,
                cumulative_celsius_days: 100.0,
            },
            ThermalTarget {
                stage_id: MATURITY_STAGE,
                cumulative_celsius_days: 230.0,
            },
        ],
    )?;
    Ok(FieldSeason::new(profile, stand, roots, soil, stages)?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let opening = open_field(
        CanopyStand::new(
            1000.0,
            100.0,
            DryMassPools {
                green_leaf_g: 4000.0,
                other_vegetative_g: 1000.0,
                ..DryMassPools::default()
            },
        )?,
        1,
    )?;
    let mut irrigation = FarmIrrigation::new()?;
    let midseason = simulate(opening, 1..=8, &mut irrigation, PUMP_POWER_W)?;
    let checkpoint = (midseason.snapshot(), irrigation.clone());
    let mut wet_supply = irrigation.clone();
    let mut dry_supply = irrigation.clone();
    let wet = simulate(midseason.clone(), 9..=24, &mut wet_supply, PUMP_POWER_W)?;
    let dry = simulate(midseason.clone(), 9..=24, &mut dry_supply, 0.0)?;
    assert_eq!((midseason.snapshot(), irrigation), checkpoint);
    assert_eq!(dry_supply, checkpoint.1);

    let restored = FieldSeason::restore(checkpoint.0)?;
    let mut restored_supply = checkpoint.1;
    assert_eq!(
        simulate(restored, 9..=24, &mut restored_supply, PUMP_POWER_W)?.snapshot(),
        wet.snapshot()
    );
    assert_eq!(restored_supply, wet_supply);
    assert!(dry.stand().pools().reproductive_g < wet.stand().pools().reproductive_g);
    assert!(dry.stand().green_leaf_area_m2() < wet.stand().green_leaf_area_m2());
    assert!(wet.stand().pools().senescent_leaf_g > 0.0);
    for (name, mut field) in [("irrigated", wet), ("interrupted", dry)] {
        let stages = field.stages();
        let stand = field.stand();
        let pools = stand.pools();
        println!(
            "{name}: stage_days={:?}/{:?}, final_lai={:.3}, reproductive_dry_kg={:.3}, senescent_leaf_kg={:.3}",
            stages[0].reached_on,
            stages[1].reached_on,
            stand.green_leaf_area_m2() / 1000.0,
            pools.reproductive_g / 1000.0,
            pools.senescent_leaf_g / 1000.0
        );
        let harvest = cut_grain(&mut field)?;
        println!(
            "{name}: raw_grain_wet_kg={:.3}, raw_grain_water_kg={:.3}, non_grain_dry_kg={:.3}, reproductive_uncut_dry_kg={:.3}",
            harvest.collected_grain.wet_kg(),
            harvest.collected_grain.water_kg(),
            harvest.non_grain_reproductive_dry_g / 1_000.0,
            harvest.after.pools().reproductive_g / 1_000.0,
        );
        process_grain(name, harvest)?;
    }
    retained_seasons()
}

fn cut_grain(field: &mut FieldSeason) -> Result<ReproductiveHarvest, Box<dyn Error>> {
    // The scenario grants a 40 kg dry cut and declares raw grain composition.
    let opening_reproductive_g = field.stand().pools().reproductive_g;
    let harvest = field.harvest(ReproductiveCut {
        allowed_reproductive_dry_g: 40_000.0,
        grain_fraction_of_reproductive_dry_mass: 0.75,
        collected_grain_water_fraction: 0.14,
    })?;
    assert_eq!(field.stand(), harvest.after);
    assert!(
        (opening_reproductive_g
            - harvest.after.pools().reproductive_g
            - harvest.collected_grain.dry_kg() * 1_000.0
            - harvest.non_grain_reproductive_dry_g)
            .abs()
            < 1e-8
    );
    Ok(harvest)
}

fn clean_and_allocate(
    harvest: ReproductiveHarvest,
    seed_needed_kg: f64,
    food_room_kg: f64,
) -> Result<(CleaningPlan, HarvestAllocation), Box<dyn Error>> {
    // The scenario carries a declared share of dry chaff with the raw grain.
    // The rest of the non-grain material is already outside the cleaning feed.
    let feed = CleaningMixture {
        grain: harvest.collected_grain,
        impurities: GrainMass::from_parts(
            harvest.non_grain_reproductive_dry_g * 0.05 / 1_000.0,
            0.0,
        )?,
    };
    let cleaning = plan_grain_cleaning(
        feed,
        CleaningProfile {
            grain_retention: 0.97,
            impurity_rejection: 1.0,
        },
        CleaningLimits {
            feed_wet_kg: 34.0,
            accepted_room_wet_kg: 32.0,
            rejected_room_wet_kg: 3.0,
        },
    )?;
    let streams = [cleaning.accepted, cleaning.rejected, cleaning.unprocessed];
    let wet_kg: f64 = streams.iter().map(|stream| stream.wet_kg()).sum();
    let water_kg: f64 = streams
        .iter()
        .map(|stream| stream.grain.water_kg() + stream.impurities.water_kg())
        .sum();
    assert!((feed.wet_kg() - wet_kg).abs() < 1e-8);
    assert!((feed.grain.water_kg() + feed.impurities.water_kg() - water_kg).abs() < 1e-8);
    assert_eq!(cleaning.accepted.impurities.wet_kg(), 0.0);
    let cleaned_kg = cleaning.accepted.grain.wet_kg();
    let allocation = allocate_harvest(HarvestInput {
        cleaned_kg,
        loss_fraction: 0.0,
        seed_needed_kg,
        food_room_kg,
    })?;
    assert!(
        (cleaned_kg
            - allocation.reserved_seed_kg
            - allocation.stored_food_kg
            - allocation.overflow_kg
            - allocation.handling_loss_kg)
            .abs()
            < 1e-8
    );
    Ok((cleaning, allocation))
}

fn process_grain(name: &str, harvest: ReproductiveHarvest) -> Result<(), Box<dyn Error>> {
    let (cleaning, allocation) = clean_and_allocate(harvest, 5.0, 28.0)?;
    let cleaned_kg = cleaning.accepted.grain.wet_kg();
    let mut stocks = Settlement {
        grain_kg: allocation.stored_food_kg,
        people: 4,
        bread: vec![PerishableBatch {
            expires_at_tick: 24,
            wet_kg: 0.75,
        }],
        ..Settlement::default()
    };
    let fresh_bread_kg = stocks.bake(24, 1.0)?;
    println!(
        "{name}: cleaned_grain_kg={cleaned_kg:.3}, rejected_kg={:.3}, waiting_kg={:.3}, protected_seed_kg={:.3}, bread_kg={fresh_bread_kg:.3}",
        cleaning.rejected.wet_kg(),
        cleaning.unprocessed.wet_kg(),
        allocation.reserved_seed_kg,
    );
    let meal = stocks.close_day(24, 30)?;
    assert_eq!(meal.expired_kg, 0.75);
    assert_eq!(meal.eaten_kg, fresh_bread_kg);
    assert!(meal.shortage_started);
    println!(
        "{name}: expired_bread_kg={:.3}, served_bread_kg={:.3}, unmet_energy_kcal={:.3}, food_coverage={:.4}",
        meal.expired_kg, meal.eaten_kg, meal.unmet_energy_kcal, meal.coverage
    );
    Ok(())
}

const BREAD_ROOM_KG: f64 = 9.0;

#[derive(Clone, Debug, Default, PartialEq)]
struct Settlement {
    grain_kg: f64,
    flour_kg: f64,
    bread: Vec<PerishableBatch>,
    people: u32,
    supplied_days: u32,
    shortage_days: u32,
}

struct MealClose {
    expired_kg: f64,
    eaten_kg: f64,
    unmet_energy_kcal: f64,
    coverage: f64,
    shortage_started: bool,
}

impl Settlement {
    fn bread_kg(&self) -> f64 {
        self.bread
            .iter()
            .fold(0.0, |total_kg, batch| total_kg + batch.wet_kg)
    }

    fn bake(&mut self, day: u32, fuel_kg: f64) -> Result<f64, Box<dyn Error>> {
        let opening_kg = self.grain_kg + self.flour_kg;
        let milling = allocate_milling(MillingInput {
            grain_kg: self.grain_kg,
            work_grain_kg: 16.0,
            meal_room_kg: 12.0 - self.flour_kg,
            bran_room_kg: 5.0,
            meal_per_grain: 0.75,
            dust_fraction: 0.0,
            wholemeal: false,
        })?;
        let baking = allocate_baking(BakingInput {
            flour_kg: self.flour_kg + milling.meal_kg,
            wholemeal_kg: 0.0,
            fuel_kg,
            bread_room_kg: BREAD_ROOM_KG - self.bread_kg(),
            work_meal_kg: 9.0,
            bread_per_meal: 1.0,
            fuel_per_bread: 0.25,
            water_per_meal: 0.5,
        })?;
        self.grain_kg -= milling.grain_used_kg;
        self.flour_kg += milling.meal_kg - baking.flour_used_kg;
        if baking.bread_kg > 0.0 {
            self.bread.push(PerishableBatch {
                expires_at_tick: u64::from(day) + 2,
                wet_kg: baking.bread_kg,
            });
        }
        let accounted_kg = self.grain_kg
            + self.flour_kg
            + baking.bread_kg
            + milling.bran_kg
            + milling.residue_kg
            + baking.residue_kg;
        assert!((opening_kg + baking.water_kg - accounted_kg).abs() < 1e-8);
        Ok(baking.bread_kg)
    }

    fn close_day(&mut self, day: u32, migration_days: u32) -> Result<MealClose, Box<dyn Error>> {
        let opening_bread_kg = self.bread_kg();
        let needs = Nutrients {
            energy_kcal: f64::from(self.people) * 2_625.0,
            protein_kg: f64::from(self.people) * 0.0625,
            heat_mj: 0.0,
        };
        let meal = plan_pantry_meal(
            PantryInput {
                expiry_through_tick: u64::from(day),
                energy_needed_kcal: needs.energy_kcal,
                protein_needed_kg: needs.protein_kg,
                supplements: [None, None],
                staples: [
                    Some(PantryFood {
                        stock: PantryStock::Dated(&self.bread),
                        energy_kcal_per_kg: 2_500.0,
                        protein_kg_per_kg: 0.075,
                    }),
                    None,
                ],
            },
            RationPolicy {
                supplement_shares: [0.0, 0.0],
                first_staple_share: 0.8,
            },
        )?;
        let servings = meal.allocation;
        let family = decide_household(
            HouseholdInput {
                needs,
                served: Nutrients {
                    energy_kcal: servings.served_energy_kcal,
                    protein_kg: servings.served_protein_kg,
                    heat_mj: 0.0,
                },
                occupants: self.people,
                housing_capacity: 5,
                supplied_days: self.supplied_days,
                shortage_days: self.shortage_days,
            },
            HouseholdPolicy {
                demand_epsilon: 1e-8,
                coverage_floor: 0.99,
                migration_interval_days: migration_days,
            },
        )?;
        let [Some(bread_plan), _] = meal.staples else {
            unreachable!("dated staple")
        };
        let PantryStock::Dated(remaining) = bread_plan.remaining else {
            unreachable!("dated bread")
        };
        self.bread = remaining;
        self.people = self
            .people
            .checked_add_signed(family.migration)
            .ok_or("population")?;
        self.supplied_days = family.supplied_days;
        self.shortage_days = family.shortage_days;
        let eaten_kg = servings.staple_kg[0];
        let expired_kg = bread_plan.expired_wet_kg;
        assert!((opening_bread_kg - eaten_kg - expired_kg - self.bread_kg()).abs() < 1e-8);
        Ok(MealClose {
            expired_kg,
            eaten_kg,
            unmet_energy_kcal: servings.unmet_energy_kcal,
            coverage: family.food_coverage,
            shortage_started: family.shortage_started,
        })
    }
}

const SEED_LOT_KG: f64 = 4.0;
const RAW_ROOM_KG: f64 = 12.0;
const OUTSIDE_BREAD_KG: f64 = 2_150.0;
const DAILY_DELIVERY_KG: f64 = 5.5;
const LAST_DELIVERY_DAY: u32 = 390;

#[derive(Clone, Debug, Default, PartialEq)]
struct BreadLedger {
    closes: u32,
    outside_kg: f64,
    received_kg: f64,
    delivery_overflow_kg: f64,
    baked_kg: f64,
    eaten_kg: f64,
    expired_kg: f64,
}

impl BreadLedger {
    fn close(&mut self, day: u32, stock: &mut Settlement) -> Result<MealClose, Box<dyn Error>> {
        assert_eq!(day, self.closes + 1);
        // Expiry precedes domestic baking and arrival. All admitted bread is then
        // available for the daily close, in earliest-deadline order.
        let tick = u64::from(day);
        let expiry = plan_perishable_prefix(&stock.bread, tick, 0.0)?;
        stock.bread.drain(..expiry.expired);
        self.expired_kg += expiry.expired_wet_kg;
        self.baked_kg += stock.bake(day, 1.5)?;

        if day <= LAST_DELIVERY_DAY {
            let dispatched = self.outside_kg.min(DAILY_DELIVERY_KG);
            let admitted = dispatched.min((BREAD_ROOM_KG - stock.bread_kg()).max(0.0));
            self.outside_kg -= dispatched;
            self.received_kg += admitted;
            self.delivery_overflow_kg += dispatched - admitted;
            if admitted > 0.0 {
                let expires_at_tick = tick + 1;
                let index = stock
                    .bread
                    .partition_point(|batch| batch.expires_at_tick <= expires_at_tick);
                stock.bread.insert(
                    index,
                    PerishableBatch {
                        expires_at_tick,
                        wet_kg: admitted,
                    },
                );
            }
        }
        assert!(stock.bread_kg() <= BREAD_ROOM_KG + 1e-8);
        // Two consecutive days are enough to show migration within this fixture.
        let meal = stock.close_day(day, 2)?;
        assert_eq!(meal.expired_kg, 0.0);
        self.eaten_kg += meal.eaten_kg;
        self.closes = day;
        assert!(
            (OUTSIDE_BREAD_KG - self.outside_kg - self.received_kg - self.delivery_overflow_kg)
                .abs()
                < 1e-8
        );
        assert!(
            (self.received_kg + self.baked_kg - self.expired_kg - self.eaten_kg - stock.bread_kg())
                .abs()
                < 1e-8
        );
        Ok(meal)
    }
}

fn grow_retained_lot(
    lot: &mut GrainLot,
    sow_day: u32,
    curve: SeedSurvivalCurve,
    irrigation: &mut FarmIrrigation,
    available_power_w: f64,
) -> Result<(ReproductiveHarvest, u32, f64, f64), Box<dyn Error>> {
    let age = sow_day
        .checked_sub(lot.available_since_day)
        .ok_or("future seed lot")?;
    let germination = curve.germination_after_days(f64::from(age))?;
    let sowing = allocate_sowing(SowingInput {
        eligible_cells: 256,
        seed_reserve_kg: lot.mass.wet_kg(),
        intake_seed_kg: 0.0,
        seed_kg_per_cell: 0.015625,
        work_credit_hours: 0.0,
        worker_hours: 8.0,
        work_hours_per_cell: 0.03125,
        seed_cell_tolerance: 1e-8,
    })
    .map_err(|error| format!("sowing: {error:?}"))?;
    let debit = plan_grain_withdrawal(
        &[*lot],
        WithdrawalPurpose::Planting,
        sow_day,
        sowing.reserve_debit_kg,
    )?;
    let [movement] = debit.movements.as_slice() else {
        return Err("expected one retained lot withdrawal".into());
    };
    assert_eq!(movement.lot_id, lot.id);
    assert_eq!(movement.withdrawal.withdrawn, lot.mass);
    assert_eq!(movement.withdrawal.remaining.wet_kg(), 0.0);
    assert!(debit.unmet_wet_kg <= 1e-8);
    let sown = movement.withdrawal.withdrawn;
    assert_eq!(sowing.intake_debit_kg, 0.0);
    assert_eq!(sowing.seed_spent_kg, sown.wet_kg());

    let area = f64::from(sowing.sown_cells) * 4.0;
    let mut population = Establishment::new(
        Planting {
            stand_input: SeedStandInput {
                sown_seed: SownSeed::MassEstimate {
                    sown_kg: sown.wet_kg(),
                    thousand_seed_mass_g: 40.0,
                },
                field_area_m2: area,
                normal_germination_fraction: germination,
                field_establishment_fraction: 0.8,
            },
            placement_depth_m: 0.03,
        },
        ThermalParameters {
            base_celsius: 5.0,
            ceiling_celsius: None,
            target_celsius_days: 21.0,
        },
        sow_day + 1,
        sow_day + 3,
    )?;
    for day in sow_day + 1..=sow_day + 3 {
        population.advance(SeedbedDay {
            day,
            soil_mean_celsius_at_placement: 12.0,
            water_allows_germination: true,
        })?;
    }
    let EstablishmentStatus::Emerged { day, stand } = population.status() else {
        return Err("the synthetic seedbed did not establish a stand".into());
    };
    let leaf_g = stand.expected_plants * 0.02;
    let pools = DryMassPools {
        green_leaf_g: leaf_g,
        other_vegetative_g: stand.expected_plants * 0.01,
        ..DryMassPools::default()
    };
    let canopy_dry_kg = pools.total_g() / 1_000.0;
    let seed_remainder = GrainMass::from_parts(sown.dry_kg() - canopy_dry_kg, sown.water_kg())?;
    assert!((sown.wet_kg() - canopy_dry_kg - seed_remainder.wet_kg()).abs() < 1e-8);
    // The remaining seed dry matter and water stay outside the canopy and pantry.
    println!(
        "sow: day={sow_day} lot={} cells={} wet_kg={:.3} seed_remainder_dry_kg={:.3} seed_remainder_water_kg={:.3}",
        lot.id,
        sowing.sown_cells,
        sown.wet_kg(),
        seed_remainder.dry_kg(),
        seed_remainder.water_kg()
    );
    let field = open_field(CanopyStand::new(area, leaf_g * 0.025, pools)?, day + 1)?;
    let harvest_day = day + 24;
    let mut next_irrigation = irrigation.clone();
    let mut ripe = simulate(
        field,
        day + 1..=harvest_day,
        &mut next_irrigation,
        available_power_w,
    )?;
    assert_eq!(ripe.phase(), FieldPhase::Mature);
    let harvest = cut_grain(&mut ripe)?;
    lot.mass = movement.withdrawal.remaining;
    *irrigation = next_irrigation;
    Ok((harvest, harvest_day, germination, stand.expected_plants))
}

fn retained_seasons() -> Result<(), Box<dyn Error>> {
    let mut opening_seed = GrainLot {
        id: 1,
        available_since_day: 1,
        disposition: LotDisposition::PlantableSeed,
        mass: GrainMass::from_wet_kg(SEED_LOT_KG, 0.14)?,
    };
    let mut stock = Settlement {
        people: 4,
        ..Settlement::default()
    };
    let mut bread = BreadLedger {
        outside_kg: OUTSIDE_BREAD_KG,
        ..BreadLedger::default()
    };
    let mut irrigation = FarmIrrigation::new()?;
    let slow = SeedSurvivalCurve::new(2.0, 1000.0)?;
    let (year_one, harvest_day, _, _) =
        grow_retained_lot(&mut opening_seed, 1, slow, &mut irrigation, PUMP_POWER_W)?;
    let (cleaning, allocation) = clean_and_allocate(year_one, SEED_LOT_KG, RAW_ROOM_KG)?;
    let split = cleaning
        .accepted
        .grain
        .withdraw(allocation.reserved_seed_kg)?;
    assert!(
        (split.remaining.wet_kg() - allocation.stored_food_kg - allocation.overflow_kg).abs()
            < 1e-8
    );
    let retained = GrainLot {
        id: 2,
        available_since_day: harvest_day,
        mass: split.withdrawn,
        ..opening_seed
    };
    assert_eq!(retained.mass.wet_kg(), SEED_LOT_KG);
    // Both crops receive supplied opening soil N. Pumped irrigation draws from
    // one finite water and electricity allotment over both years. Oven water and
    // at most 1.5 kg fuel arrive daily. By-products leave the mill and oven. Bulk
    // grain and flour have no decay here. The outside mass is a finite allotment
    // of fresh bread at dispatch. Failed unloading goes to a recorded overflow.
    for day in 1..=365 {
        if day == harvest_day {
            stock.grain_kg += allocation.stored_food_kg;
        }
        bread.close(day, &mut stock)?;
    }
    assert_eq!(bread.closes, 365);
    assert_eq!(bread.baked_kg, 9.0);
    assert!(bread.expired_kg > 0.0);
    println!(
        "retained fixture: synthetic storage slopes 1000/75 days per NED, same initial 2 NED and same lot"
    );
    println!(
        "outside bread: opening_kg={OUTSIDE_BREAD_KG:.3} daily_dispatch_cap_kg={DAILY_DELIVERY_KG:.3} last_arrival_day={LAST_DELIVERY_DAY} pantry_room_kg={BREAD_ROOM_KG:.3} import_life_days=1 domestic_life_days=2"
    );
    println!(
        "year_1: closes={} clean_kg={:.3} grain_overflow_kg={:.3} retained_kg={:.3} imported_kg={:.3} expired_bread_kg={:.3} population={}",
        bread.closes,
        cleaning.accepted.grain.wet_kg(),
        allocation.overflow_kg,
        retained.mass.wet_kg(),
        bread.received_kg,
        bread.expired_kg,
        stock.people
    );

    let opening = (retained, stock, bread, irrigation);
    let checkpoint = opening.clone();
    let sow_day = 366;
    let mut coverage = [0.0; 3];
    let mut people = [0; 3];
    let mut clean_grain = [0.0; 3];
    for (index, (name, curve, available_power_w)) in [
        ("slow_ageing", slow, PUMP_POWER_W),
        (
            "fast_ageing",
            SeedSurvivalCurve::new(2.0, 75.0)?,
            PUMP_POWER_W,
        ),
        ("power_interruption", slow, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        let (mut seed, mut stock, mut bread, mut irrigation) = opening.clone();
        assert_eq!(
            (seed, &stock, &bread, &irrigation),
            (checkpoint.0, &checkpoint.1, &checkpoint.2, &checkpoint.3)
        );
        let (crop, harvest_day, germination, plants) = grow_retained_lot(
            &mut seed,
            sow_day,
            curve,
            &mut irrigation,
            available_power_w,
        )?;
        let applied = irrigation.applied_litres - checkpoint.3.applied_litres;
        let withdrawn =
            checkpoint.3.water.water_remaining_litres() - irrigation.water.water_remaining_litres();
        let used_j = checkpoint.3.electricity.remaining_j() - irrigation.electricity.remaining_j();
        if available_power_w == 0.0 {
            assert_eq!(irrigation, checkpoint.3);
        } else {
            assert!(applied > 0.0 && withdrawn > applied && used_j > 0.0);
        }
        assert_eq!(harvest_day, LAST_DELIVERY_DAY + 3);
        let mut clean_kg = 0.0;
        let mut grain_overflow_kg = 0.0;
        for day in sow_day..harvest_day + 3 {
            if day == harvest_day {
                assert_eq!(stock.grain_kg + stock.flour_kg + stock.bread_kg(), 0.0);
                let (cleaning, allocation) = clean_and_allocate(crop, 0.0, RAW_ROOM_KG)?;
                stock.grain_kg += allocation.stored_food_kg;
                clean_kg = cleaning.accepted.grain.wet_kg();
                grain_overflow_kg = allocation.overflow_kg;
            }
            coverage[index] = bread.close(day, &mut stock)?.coverage;
        }
        assert_eq!(bread.closes, 395);
        assert_eq!(bread.outside_kg, 5.0);
        assert!((bread.received_kg - 2_139.25).abs() < 1e-8);
        assert!((bread.delivery_overflow_kg - 5.75).abs() < 1e-8);
        assert!((bread.expired_kg - 102.85).abs() < 1e-8);
        assert_eq!(stock.bread_kg(), 0.0);
        assert_eq!(opening, checkpoint);
        people[index] = stock.people;
        clean_grain[index] = clean_kg;
        println!(
            "year_2_{name}_irrigation: withdrawn_litres={withdrawn:.0} applied_litres={applied:.0} electricity_kwh={:.3} water_remaining_litres={:.0} electricity_remaining_kwh={:.3}",
            used_j / 3_600_000.0,
            irrigation.water.water_remaining_litres(),
            irrigation.electricity.remaining_j() / 3_600_000.0,
        );
        println!(
            "year_2_{name}: closes={} seed_age_days={} sown_kg={:.3} germination={germination:.4} emerged_plants={plants:.1} clean_kg={clean_kg:.3} grain_overflow_kg={grain_overflow_kg:.3} imported_kg={:.3} delivery_overflow_kg={:.3} outside_left_kg={:.3} expired_bread_kg={:.3} domestic_bread_kg={:.3} eaten_kg={:.3} pantry_kg={:.3} last_coverage={:.4} population={}",
            bread.closes,
            sow_day - retained.available_since_day,
            retained.mass.wet_kg() - seed.mass.wet_kg(),
            bread.received_kg,
            bread.delivery_overflow_kg,
            bread.outside_kg,
            bread.expired_kg,
            bread.baked_kg,
            bread.eaten_kg,
            stock.bread_kg(),
            coverage[index],
            stock.people
        );
    }
    assert!(coverage[0] > coverage[1] && people[0] > people[1]);
    assert!(clean_grain[0] > clean_grain[2] && clean_grain[2] > RAW_ROOM_KG);
    // Both lots saturate local grain storage, so this outage reduces overflow.
    assert_eq!((coverage[0], people[0]), (coverage[2], people[2]));
    Ok(())
}

#[test]
fn retained_seed_age_changes_the_next_harvest_and_household_close() {
    retained_seasons().unwrap();
}

fn simulate(
    mut field: FieldSeason,
    days: RangeInclusive<u32>,
    irrigation: &mut FarmIrrigation,
    available_power_w: f64,
) -> Result<FieldSeason, Box<dyn Error>> {
    for day in days {
        let phase = field.phase();
        let growing = phase != FieldPhase::Mature;
        let opening_dry_g = field.stand().pools().total_g();
        let opening_mineral_n_g = field.soil().mineral_n_g;
        let forcing = FieldDay {
            temperature: DailyMean {
                day,
                mean_celsius: 15.0,
            },
            water: WaterDay {
                potential_crop_et_mm: if growing { 5.0 } else { 0.0 },
                ..WaterDay::default()
            },
            incident_par_mj_per_m2: 10.0,
            // This synthetic case supplies no bare-soil evaporation.
            transpiration_fraction_of_crop_et: 1.0,
            nitrogen: NitrogenSupply::default(),
        };
        let step = if day % 3 == 0 && growing {
            let request = IrrigationRequest {
                field_area_m2: field.stand().snapshot().field_area_m2,
                requested_net_mm: 13.0,
                delivery_efficiency: 0.8,
            };
            let mut pump = ElectricPumpWindow::new(
                PumpParameters {
                    total_dynamic_head_m: 5.0,
                    wire_to_water_efficiency: 0.5,
                    rated_input_power_w: PUMP_POWER_W,
                    max_flow_l_s: 1.5,
                },
                14_400.0,
                available_power_w,
            )?;
            let (step, receipt) = field.advance_pumped(
                forcing,
                &mut pump,
                &mut irrigation.water,
                &mut irrigation.electricity,
                request,
            )?;
            irrigation.record(receipt);
            step
        } else {
            field.advance(forcing)?
        };
        assert_eq!(step.phase, phase);
        let crop = step.stand;
        let produced = crop.growth.vegetative_dry_g + crop.growth.reproductive_dry_g;
        assert!((crop.after.pools().total_g() - opening_dry_g - produced).abs() < 1e-8);
        assert!(
            (opening_mineral_n_g
                - crop.growth.nitrogen.closing.mineral_n_g
                - crop.growth.nitrogen.crop_uptake_n_g)
                .abs()
                < 1e-8
        );
    }
    Ok(field)
}
