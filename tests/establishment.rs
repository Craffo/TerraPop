use terrapop::establishment::{
    Establishment, EstablishmentError, EstablishmentStatus, Planting, SeedStandInput, SeedbedDay,
    SownSeed,
};
use terrapop::phenology::ThermalParameters;

const THERMAL: ThermalParameters = ThermalParameters {
    base_celsius: 5.0,
    ceiling_celsius: None,
    target_celsius_days: 21.0,
};

const PLANTING: Planting = Planting {
    stand_input: SeedStandInput {
        sown_seed: SownSeed::MassEstimate {
            sown_kg: 0.6,
            thousand_seed_mass_g: 40.0,
        },
        field_area_m2: 100.0,
        normal_germination_fraction: 0.9,
        field_establishment_fraction: 0.8,
    },
    placement_depth_m: 0.03,
};

fn weather(day: u32, water_allows_germination: bool) -> SeedbedDay {
    SeedbedDay {
        day,
        soil_mean_celsius_at_placement: 12.0,
        water_allows_germination,
    }
}

#[test]
fn wet_thermal_time_and_expected_stand_survive_a_checkpoint() {
    let mut cohort = Establishment::new(PLANTING, THERMAL, 1, 5).unwrap();
    assert_eq!(
        cohort
            .advance(weather(1, true))
            .unwrap()
            .credited_celsius_days,
        7.0
    );
    assert_eq!(
        cohort
            .advance(weather(2, false))
            .unwrap()
            .credited_celsius_days,
        0.0
    );
    assert_eq!(cohort.status(), EstablishmentStatus::Waiting);

    let mut restored = Establishment::restore(cohort.snapshot()).unwrap();
    for (day, wet) in [(3, true), (4, false), (5, true)] {
        assert_eq!(
            restored.advance(weather(day, wet)).unwrap(),
            cohort.advance(weather(day, wet)).unwrap()
        );
    }
    let EstablishmentStatus::Emerged { day, stand } = restored.status() else {
        panic!("wet thermal threshold must cross at the deadline");
    };
    assert_eq!(day, 5);
    assert_eq!(stand.sown_count, 15_000.0);
    assert_eq!(stand.lab_normal_count, 13_500.0);
    assert_eq!(stand.expected_plants, 10_800.0);
    assert_eq!(stand.expected_plants_per_m2, 108.0);
    assert_eq!(
        restored.advance(weather(6, true)),
        Err(EstablishmentError::Closed)
    );
}

#[test]
fn a_dry_window_expires_without_releasing_a_stand() {
    let planting = Planting {
        stand_input: SeedStandInput {
            sown_seed: SownSeed::Counted(1600),
            ..PLANTING.stand_input
        },
        ..PLANTING
    };
    let mut cohort = Establishment::new(planting, THERMAL, 7, 9).unwrap();
    cohort.advance(weather(7, true)).unwrap();
    assert_eq!(
        cohort.advance(weather(9, false)).unwrap_err().to_string(),
        "expected day 8, received day 9"
    );
    cohort.advance(weather(8, false)).unwrap();
    cohort.advance(weather(9, true)).unwrap();
    assert_eq!(
        cohort.status(),
        EstablishmentStatus::WindowMissed { day: 9 }
    );
    assert_eq!(
        Establishment::restore(cohort.snapshot()).unwrap().status(),
        cohort.status()
    );
    assert_eq!(
        cohort.advance(weather(10, true)),
        Err(EstablishmentError::Closed)
    );
}

#[test]
fn rejects_invalid_stock_and_out_of_contract_snapshots() {
    assert!(matches!(
        Establishment::new(
            Planting {
                stand_input: SeedStandInput {
                    sown_seed: SownSeed::MassEstimate {
                        sown_kg: 4.0,
                        thousand_seed_mass_g: 0.0
                    },
                    ..PLANTING.stand_input
                },
                ..PLANTING
            },
            THERMAL,
            1,
            2
        ),
        Err(EstablishmentError::Planting)
    ));
    let initial = Establishment::new(PLANTING, THERMAL, 1, 3).unwrap();
    assert!(matches!(
        Establishment::restore(terrapop::establishment::EstablishmentSnapshot {
            latest_emergence_day: 0,
            ..initial.snapshot()
        }),
        Err(EstablishmentError::Window)
    ));
}

#[test]
fn reaching_the_heat_threshold_does_not_create_plants_without_lab_viability() {
    let planting = Planting {
        stand_input: SeedStandInput {
            normal_germination_fraction: 0.0,
            ..PLANTING.stand_input
        },
        ..PLANTING
    };
    let mut cohort = Establishment::new(planting, THERMAL, 1, 5).unwrap();
    for day in 1..=3 {
        cohort.advance(weather(day, true)).unwrap();
    }
    assert_eq!(cohort.status(), EstablishmentStatus::ZeroStand { day: 3 });
}
