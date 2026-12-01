use terrapop::phenology::{
    DailyMean, ThermalClock, ThermalError, ThermalParameters, ThermalSnapshot,
    ThermalTarget, ThermalTimeline,
};

const PARAMETERS: ThermalParameters = ThermalParameters {
    base_celsius: 5.0,
    ceiling_celsius: Some(25.0),
    target_celsius_days: 25.0,
};

fn weather(day: u32, mean_celsius: f64) -> DailyMean {
    DailyMean { day, mean_celsius }
}

const STAGES: [ThermalTarget; 3] = [
    ThermalTarget { stage_id: 1, cumulative_celsius_days: 3.0 },
    ThermalTarget { stage_id: 2, cumulative_celsius_days: 7.0 },
    ThermalTarget { stage_id: 3, cumulative_celsius_days: 12.0 },
];

#[test]
fn staged_development_shares_single_clock_accrual_and_keeps_each_crossing() {
    let mut timeline = ThermalTimeline::new(5.0, Some(15.0), 10, &STAGES).unwrap();
    assert!(timeline.advance(weather(10, 4.0)).unwrap().crossings.is_empty());
    let warm_day = timeline.advance(weather(11, 20.0)).unwrap();
    assert_eq!(warm_day.credited_celsius_days, 10.0);
    assert_eq!(warm_day.crossings.iter().map(|stage| stage.reached_on).collect::<Vec<_>>(), [Some(11), Some(11)]);
    let opening = timeline.snapshot();
    let forcing = [weather(12, 9.0), weather(13, 30.0)];
    let prediction = timeline.forecast(&forcing).unwrap();
    assert_eq!(timeline.snapshot(), opening);
    assert_eq!(prediction.projection.stages[2].reached_on, Some(12));
    assert_eq!(prediction.projection.thermal.accumulated_celsius_days, 14.0);
    assert_eq!(prediction.forcing, &forcing);

    let mut single = ThermalClock::restore(opening.thermal).unwrap();
    let mut reloaded = ThermalTimeline::restore(opening).unwrap();
    for day in forcing {
        single.advance(day).unwrap();
        reloaded.advance(day).unwrap();
    }
    assert_eq!(single.snapshot(), prediction.projection.thermal);
    assert_eq!(reloaded.snapshot(), prediction.projection);
}

#[test]
fn staged_snapshot_rejects_duplicate_impossible_and_out_of_order_crossings() {
    let mut timeline = ThermalTimeline::new(5.0, None, 10, &STAGES).unwrap();
    timeline.advance(weather(10, 9.0)).unwrap();
    timeline.advance(weather(11, 14.0)).unwrap();
    let snapshot = timeline.snapshot();
    let mut duplicated = snapshot.clone();
    duplicated.stages[0].target.stage_id = duplicated.stages[1].target.stage_id;
    assert!(matches!(ThermalTimeline::restore(duplicated), Err(ThermalError::Snapshot)));
    let mut out_of_order = snapshot.clone();
    out_of_order.stages[0].reached_on = Some(11);
    out_of_order.stages[1].reached_on = Some(10);
    assert!(matches!(ThermalTimeline::restore(out_of_order), Err(ThermalError::Snapshot)));
    let mut impossible = snapshot.clone();
    impossible.stages[2].reached_on = Some(12);
    assert!(matches!(ThermalTimeline::restore(impossible), Err(ThermalError::Snapshot)));
    assert!(timeline.advance(weather(13, 18.0)).is_err());
    assert_eq!(timeline.snapshot(), snapshot);
}

#[test]
fn capped_snapshots_cannot_put_a_threshold_before_enough_accrual_days() {
    let mut timeline = ThermalTimeline::new(5.0, Some(15.0), 10, &STAGES).unwrap();
    timeline.advance(weather(10, 15.0)).unwrap();
    timeline.advance(weather(11, 9.0)).unwrap();
    let valid = timeline.snapshot();
    assert!(ThermalTimeline::restore(valid.clone()).is_ok());

    let mut forged = valid.clone();
    for stage in &mut forged.stages {
        stage.reached_on = Some(10);
    }
    forged.thermal.reached_on = Some(10);
    assert_eq!(ThermalClock::restore(forged.thermal), Err(ThermalError::Snapshot));
    assert!(matches!(ThermalTimeline::restore(forged), Err(ThermalError::Snapshot)));

    let mut delayed = ThermalTimeline::new(5.0, Some(15.0), 10, &[
        ThermalTarget { stage_id: 1, cumulative_celsius_days: 11.0 }, STAGES[2],
    ]).unwrap();
    delayed.advance(weather(10, 15.0)).unwrap();
    delayed.advance(weather(11, 9.0)).unwrap();
    let mut forged_early_stage = delayed.snapshot();
    forged_early_stage.stages[0].reached_on = Some(10);
    assert!(matches!(ThermalTimeline::restore(forged_early_stage), Err(ThermalError::Snapshot)));
}

#[test]
fn caps_thermal_input_and_reports_the_first_threshold_crossing_once() {
    let mut clock = ThermalClock::new(PARAMETERS, 1).unwrap();
    for (day, mean, expected, reaches) in [
        (1, -3.0, 0.0, false),
        (2, 5.0, 0.0, false),
        (3, 30.0, 20.0, false),
        (4, 10.0, 5.0, true),
        (5, 15.0, 0.0, false),
    ] {
        let step = clock.advance(weather(day, mean)).unwrap();
        assert_eq!(
            (step.credited_celsius_days, step.reached_now),
            (expected, reaches),
        );
    }
    let state = clock.snapshot();
    assert_eq!(state.accumulated_celsius_days, 25.0);
    assert_eq!(state.reached_on, Some(4));
    assert_eq!(state.next_day, 6);
}

#[test]
fn forecasts_and_restored_steps_match_without_advancing_the_origin() {
    let mut live = ThermalClock::new(PARAMETERS, 100).unwrap();
    live.advance(weather(100, 19.0)).unwrap();
    let before = live.snapshot();
    let forcing = [weather(101, 2.0), weather(102, 17.0), weather(103, 27.0)];
    let forecast = live.forecast(&forcing).unwrap();
    assert_eq!(forecast.origin, before);
    assert_eq!(forecast.forcing, &forcing);
    assert_eq!(live.snapshot(), before);
    assert_eq!(forecast.projection.reached_on, Some(102));
    let mut restored = ThermalClock::restore(before).unwrap();
    for day in forcing {
        restored.advance(day).unwrap();
    }
    assert_eq!(restored.snapshot(), forecast.projection);
    assert_eq!(restored.snapshot().accumulated_celsius_days, 26.0);
}

#[test]
fn uncapped_mean_uses_the_declared_temperature_directly() {
    let mut clock = ThermalClock::new(
        ThermalParameters { ceiling_celsius: None, ..PARAMETERS },
        1,
    ).unwrap();
    let step = clock.advance(weather(1, 31.0)).unwrap();
    assert_eq!(step.credited_celsius_days, 26.0);
    assert!(step.reached_now);
}

#[test]
fn invalid_weather_and_snapshots_cannot_change_live_state() {
    let mut clock = ThermalClock::new(PARAMETERS, 10).unwrap();
    let before = clock.snapshot();
    assert_eq!(
        clock.advance(weather(11, 12.0)),
        Err(ThermalError::UnexpectedDay { expected: 10, provided: 11 }),
    );
    assert_eq!(
        clock.advance(weather(10, f64::NAN)),
        Err(ThermalError::Temperature),
    );
    assert!(matches!(
        clock.forecast(&[weather(10, 15.0), weather(10, 20.0)]),
        Err(ThermalError::UnexpectedDay { .. }),
    ));
    assert_eq!(clock.snapshot(), before);
    assert_eq!(
        ThermalClock::restore(ThermalSnapshot { reached_on: Some(9), ..before }),
        Err(ThermalError::Snapshot),
    );
    assert_eq!(
        ThermalClock::restore(ThermalSnapshot { model_version: 99, ..before }),
        Err(ThermalError::Snapshot),
    );

    let mut final_day = ThermalClock::new(PARAMETERS, u32::MAX).unwrap();
    assert_eq!(
        final_day.advance(weather(u32::MAX, 15.0)),
        Err(ThermalError::Overflow),
    );
    assert_eq!(final_day.snapshot().accumulated_celsius_days, 0.0);
}
