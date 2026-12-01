use terrapop::freight::{
    CargoLot, Custody, FreightError, FreightLedger, ShipmentTicket, TransportCapacity,
};
use terrapop::scheduler::{
    AdvanceError, EventDraft, EventRef, PreparedEvent, ScheduleError, Scheduler,
};

fn event<E>(tick: u64, phase: u16, payload: E) -> EventDraft<E> {
    EventDraft {
        tick,
        phase,
        payload,
    }
}

#[test]
fn pause_and_budget_do_not_close_a_horizon_with_pending_work() {
    let mut schedule = Scheduler::new(4);
    schedule.schedule(event(2, 20, 3)).unwrap();
    schedule.schedule(event(2, 10, 1)).unwrap();
    schedule.schedule(event(2, 10, 2)).unwrap();
    let prepare = |_: &Vec<u8>, entry: EventRef<'_, u8>| {
        Ok::<_, ()>(PreparedEvent {
            update: *entry.payload,
            followups: Vec::new(),
        })
    };
    let commit = |state: &mut Vec<u8>, update| state.push(update);
    let mut state = Vec::new();
    schedule.set_paused(true);
    let snapshot = schedule.snapshot();
    let paused = schedule
        .advance(20, 4, &mut state, prepare, commit)
        .unwrap();
    assert_eq!(paused.events_processed, 0);
    assert!(paused.paused && paused.waiting_due_events);
    assert_eq!(schedule.snapshot(), snapshot);
    schedule.set_paused(false);
    let partial = schedule
        .advance(20, 1, &mut state, prepare, commit)
        .unwrap();
    assert_eq!(partial.events_processed, 1);
    assert!(partial.waiting_due_events);
    assert_eq!(partial.settled_through, None);
    assert_eq!(schedule.schedule(event(2, 0, 4)), Err(ScheduleError::Past));
    assert_eq!(state, [1]);
    let done = schedule
        .advance(20, 2, &mut state, prepare, commit)
        .unwrap();
    assert!(!done.waiting_due_events);
    assert_eq!(done.settled_through, Some(20));
    assert_eq!(state, [1, 2, 3]);
    assert_eq!(
        schedule.schedule(event(20, 100, 4)),
        Err(ScheduleError::Past)
    );
}

#[test]
fn failed_preparation_and_invalid_followups_leave_the_front_event_untouched() {
    let mut schedule = Scheduler::new(1);
    let key = schedule.schedule(event(3, 5, 1u8)).unwrap();
    let original = schedule.snapshot();
    let mut state = 0;
    let fail = schedule.advance(
        3,
        1,
        &mut state,
        |_, _| Err("unavailable"),
        |_, _: ()| unreachable!(),
    );
    assert_eq!(
        fail,
        Err(AdvanceError::Prepare {
            key,
            error: "unavailable"
        })
    );
    let earlier = schedule.advance(
        3,
        1,
        &mut state,
        |_, _| {
            Ok::<_, ()>(PreparedEvent {
                update: 7,
                followups: vec![event(3, 4, 2)],
            })
        },
        |next, value| *next = value,
    );
    assert_eq!(earlier, Err(AdvanceError::Queue(ScheduleError::Past)));
    let overloaded = schedule.advance(
        3,
        1,
        &mut state,
        |_, _| {
            Ok::<_, ()>(PreparedEvent {
                update: 7,
                followups: vec![event(3, 5, 2), event(4, 0, 3)],
            })
        },
        |next, value| *next = value,
    );
    assert_eq!(
        overloaded,
        Err(AdvanceError::Queue(ScheduleError::Capacity))
    );
    assert_eq!(state, 0);
    assert_eq!(schedule.snapshot(), original);

    let mut invalid = original.clone();
    invalid.pending.push(invalid.pending[0].clone());
    invalid.max_pending_events = 2;
    assert!(matches!(
        Scheduler::restore(invalid),
        Err(ScheduleError::InvalidState)
    ));
}

#[test]
fn retry_after_partial_failure_preserves_prior_commits_and_insertion_order() {
    let mut schedule = Scheduler::new(4);
    schedule.schedule(event(9, 0, 3)).unwrap();
    schedule.schedule(event(2, 0, 1)).unwrap();
    let key = schedule.schedule(event(4, 0, 2)).unwrap();
    let mut state = Vec::new();
    let commit = |values: &mut Vec<u8>, value| values.push(value);
    let prepare = |_: &Vec<u8>, entry: EventRef<'_, u8>| {
        Ok::<_, u8>(PreparedEvent {
            update: *entry.payload,
            followups: Vec::new(),
        })
    };

    let failure = schedule.advance(
        9,
        4,
        &mut state,
        |live, entry| {
            if entry.key == key {
                return Err(2);
            }
            prepare(live, entry)
        },
        commit,
    );
    assert_eq!(failure, Err(AdvanceError::Prepare { key, error: 2 }));
    assert_eq!(state, [1]);

    let mut schedule = Scheduler::restore(schedule.snapshot()).unwrap();
    let progress = schedule.advance(9, 0, &mut state, prepare, commit).unwrap();
    assert!(progress.waiting_due_events);
    assert_eq!(progress.settled_through, None);
    assert_eq!(
        schedule.advance(1, 4, &mut state, prepare, commit),
        Err(AdvanceError::Queue(ScheduleError::Past))
    );

    let done = schedule.advance(9, 4, &mut state, prepare, commit).unwrap();
    assert_eq!(done.settled_through, Some(9));
    assert_eq!(state, [1, 2, 3]);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FreightEvent {
    Arrival(ShipmentTicket),
    CountAvailable,
    Expire,
}

fn evaluate_freight(budget: usize, restore: bool) -> (Vec<(&'static str, u64)>, Option<u64>) {
    let mut ledger = FreightLedger::new(
        &[(1, 10_000), (2, 10_000)],
        &[
            CargoLot {
                id: 1,
                grams: 7_000,
                expires_at_tick: Some(5),
                custody: Custody::Depot(1),
            },
            CargoLot {
                id: 2,
                grams: 3_000,
                expires_at_tick: Some(5),
                custody: Custody::Depot(1),
            },
        ],
    )
    .unwrap();
    let mut carrier = TransportCapacity::new(10_000);
    let soon = ledger.reserve(1, 2).unwrap();
    let late = ledger.reserve(2, 2).unwrap();
    ledger.dispatch(soon, 4, &mut carrier).unwrap();
    ledger.dispatch(late, 5, &mut carrier).unwrap();
    let mut schedule = Scheduler::new(8);
    schedule
        .schedule(event(5, 10, FreightEvent::Arrival(late)))
        .unwrap();
    schedule
        .schedule(event(5, 0, FreightEvent::Expire))
        .unwrap();
    schedule
        .schedule(event(4, 10, FreightEvent::Arrival(soon)))
        .unwrap();
    schedule
        .schedule(event(3, 20, FreightEvent::CountAvailable))
        .unwrap();
    let mut state = (ledger, Vec::new());
    loop {
        let progress = schedule
            .advance(
                5,
                budget,
                &mut state,
                |live, entry| {
                    let mut next = live.clone();
                    for lot in next.0.advance_to(entry.key.tick)? {
                        let source = if lot.custody == Custody::Depot(2) {
                            "expired_depot"
                        } else {
                            "expired_transit"
                        };
                        next.1.push((source, lot.grams));
                    }
                    let mut followups = Vec::new();
                    match *entry.payload {
                        FreightEvent::Arrival(ticket) => match next.0.arrive(ticket, 0) {
                            Ok(grams) => {
                                next.1.push(("arrived", grams));
                                followups.push(event(
                                    entry.key.tick,
                                    20,
                                    FreightEvent::CountAvailable,
                                ));
                            }
                            Err(FreightError::StaleShipment) => {}
                            Err(error) => return Err(error),
                        },
                        FreightEvent::CountAvailable => {
                            next.1.push(("visible", next.0.available_grams(2)?))
                        }
                        FreightEvent::Expire => {}
                    }
                    Ok(PreparedEvent {
                        update: next,
                        followups,
                    })
                },
                |live, next| *live = next,
            )
            .unwrap();
        if !progress.waiting_due_events {
            return (state.1, progress.settled_through);
        }
        if restore {
            schedule = Scheduler::restore(schedule.snapshot()).unwrap();
            state.0 = FreightLedger::restore(state.0.snapshot()).unwrap();
        }
    }
}

#[test]
fn sliced_and_reloaded_freight_preserves_arrival_and_expiry_custody() {
    let full = evaluate_freight(8, false);
    let sliced = evaluate_freight(1, true);
    assert_eq!(full, sliced);
    assert_eq!(full.1, Some(5));
    assert_eq!(
        full.0,
        [
            ("visible", 0),
            ("arrived", 7_000),
            ("visible", 7_000),
            ("expired_depot", 7_000),
            ("expired_transit", 3_000)
        ]
    );
}
