//! One finite sowing, two seedbed futures, and an explicit opening canopy.

use std::error::Error;

use terrapop::canopy::stand::{CanopyStand, DryMassPools, StandDevelopment, StandForcing};
use terrapop::canopy::{CanopyProfile, NitrogenSupply};
use terrapop::establishment::{
    Establishment, EstablishmentStatus, Planting, SeedStandInput, SeedbedDay, SownSeed,
};
use terrapop::phenology::ThermalParameters;
use terrapop::soil::SoilNitrogen;
use terrapop::sowing::{SowingInput, allocate_sowing};

fn main() -> Result<(), Box<dyn Error>> {
    let reserve_kg = 1.0;
    let sowing = allocate_sowing(SowingInput {
        eligible_cells: 25,
        seed_reserve_kg: reserve_kg,
        intake_seed_kg: 0.0,
        seed_kg_per_cell: 0.024,
        work_credit_hours: 0.0,
        worker_hours: 5.0,
        work_hours_per_cell: 0.2,
        seed_cell_tolerance: 1e-8,
    })
    .map_err(|error| format!("sowing: {error:?}"))?;
    let retained_kg = reserve_kg - sowing.reserve_debit_kg;
    let planted_m2 = f64::from(sowing.sown_cells) * 4.0;
    let mut cohort = Establishment::new(
        Planting {
            stand_input: SeedStandInput {
                sown_seed: SownSeed::MassEstimate {
                    sown_kg: sowing.reserve_debit_kg,
                    thousand_seed_mass_g: 40.0,
                },
                field_area_m2: planted_m2,
                normal_germination_fraction: 0.9,
                field_establishment_fraction: 0.8,
            },
            placement_depth_m: 0.03,
        },
        ThermalParameters {
            base_celsius: 5.0,
            ceiling_celsius: None,
            target_celsius_days: 21.0,
        },
        1,
        5,
    )?;
    cohort.advance(seedbed(1, true))?;
    let checkpoint = cohort.snapshot();
    let mut intermittent = Establishment::restore(checkpoint)?;
    let mut dry = Establishment::restore(checkpoint)?;
    for day in 2..=5 {
        intermittent.advance(seedbed(day, day == 3 || day == 5))?;
        dry.advance(seedbed(day, false))?;
    }
    assert_eq!(cohort.snapshot(), checkpoint);
    assert_eq!(dry.status(), EstablishmentStatus::WindowMissed { day: 5 });
    let EstablishmentStatus::Emerged { day, stand } = intermittent.status() else {
        return Err("intermittent branch missed emergence".into());
    };

    // Explicit synthetic initialization from part of the sown dry mass.
    // Unallocated seed dry matter stays outside the live canopy and food stock.
    let sown_seed_dry_g = sowing.reserve_debit_kg * 0.88 * 1_000.0;
    let initial_leaf_g = stand.expected_plants * 0.02;
    let initial_other_g = stand.expected_plants * 0.01;
    let opening_canopy = CanopyStand::new(
        planted_m2,
        initial_leaf_g * 0.025,
        DryMassPools {
            green_leaf_g: initial_leaf_g,
            other_vegetative_g: initial_other_g,
            ..DryMassPools::default()
        },
    )?;
    let unallocated_seed_dry_g = sown_seed_dry_g - opening_canopy.pools().total_g();
    assert!(unallocated_seed_dry_g >= 0.0);
    let following_day = opening_canopy.advance(
        SoilNitrogen {
            mineral_n_g: 1_000.0,
            other_n_g: 0.0,
        },
        NitrogenSupply::default(),
        StandForcing {
            incident_par_mj_per_m2: 10.0,
            actual_transpiration_mm: 2.0,
        },
        CanopyProfile {
            light_extinction: 0.55,
            dry_g_per_intercepted_par_mj: 2.2,
            dry_g_per_transpired_litre: 2.8,
            demand_n_g_per_dry_g: 0.025,
            reproductive_fraction: 0.0,
        },
        StandDevelopment {
            specific_leaf_area_m2_per_dry_g: 0.025,
            fraction_of_vegetative_gain_to_leaf: 0.65,
            fraction_of_opening_green_leaf_senescing: 0.0,
        },
    )?;
    assert!(following_day.after.pools().total_g() > opening_canopy.pools().total_g());
    assert!((retained_kg + sowing.reserve_debit_kg - reserve_kg).abs() < 1e-12);
    println!("retained_seed_kg={retained_kg:.3} sown_seed_dry_g={sown_seed_dry_g:.3}");
    println!(
        "intermittent: emergence_day={day} expected_plants_m2={:.3} opening_canopy_dry_g={:.3} unallocated_seed_dry_g={unallocated_seed_dry_g:.3} next_day_growth_dry_g={:.3}",
        stand.expected_plants_per_m2,
        opening_canopy.pools().total_g(),
        following_day.growth.vegetative_dry_g
    );
    println!("dry: window_missed=true unallocated_seed_dry_g={sown_seed_dry_g:.3}");
    Ok(())
}

fn seedbed(day: u32, water_allows_germination: bool) -> SeedbedDay {
    SeedbedDay {
        day,
        soil_mean_celsius_at_placement: 12.0,
        water_allows_germination,
    }
}
