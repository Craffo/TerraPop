use terrapop::labour::{CrewWindow, WorkBlock, WorkError, WorkOrder, WorkReceipt};

const FIELD: u32 = 1;
const MILL: u32 = 2;

fn order(capability: u32) -> WorkOrder {
    WorkOrder { capability, window_open: true, max_worker_hours: 4.0, remaining_productive_hours: 3.0 }
}

#[test]
fn two_capabilities_draw_once_from_the_same_crew() {
    let mut crew = CrewWindow::new(4.0, 0.5, 3.0, &[FIELD, MILL]).unwrap();
    let field = crew.reserve(order(FIELD)).unwrap();
    assert_eq!(field.assigned_worker_hours(), 4.0);
    field.settle(WorkReceipt {
        productive_worker_hours: 1.5,
        travel_worker_hours: 1.0,
        maintenance_worker_hours: 0.5,
        interrupted_worker_hours: 0.5,
    }).unwrap();
    assert_eq!(crew.available_worker_hours(), 2.5);
    let mill = crew.reserve(order(MILL)).unwrap();
    assert_eq!(mill.assigned_worker_hours(), 2.5);
    mill.settle(WorkReceipt { productive_worker_hours: 2.0, ..WorkReceipt::default() }).unwrap();
    assert_eq!(crew.available_worker_hours(), 0.5);
}

#[test]
fn blocked_cancelled_or_invalid_work_keeps_available_hours() {
    let mut crew = CrewWindow::new(1.0, 1.0, 5.0, &[FIELD]).unwrap();
    let closed = crew.reserve(WorkOrder { window_open: false, ..order(FIELD) }).unwrap();
    assert_eq!(closed.block(), Some(WorkBlock::WindowClosed));
    assert_eq!(closed.assigned_worker_hours(), 0.0);
    assert_eq!(closed.settle(WorkReceipt::default()), Ok(()));
    assert_eq!(crew.reserve(order(MILL)).unwrap().block(), Some(WorkBlock::Incompatible));
    assert_eq!(crew.reserve(order(FIELD)).unwrap().assigned_worker_hours(), 4.0);
    let field = crew.reserve(order(FIELD)).unwrap();
    assert_eq!(field.settle(WorkReceipt {
        productive_worker_hours: 3.5,
        ..WorkReceipt::default()
    }), Err(WorkError::Receipt));
    assert_eq!(crew.available_worker_hours(), 5.0);
    let field = crew.reserve(order(FIELD)).unwrap();
    assert_eq!(field.settle(WorkReceipt {
        productive_worker_hours: 3.0,
        travel_worker_hours: 1.5,
        ..WorkReceipt::default()
    }), Err(WorkError::Receipt));
    assert_eq!(crew.available_worker_hours(), 5.0);
}

#[test]
fn decimal_receipts_can_close_the_assignment_without_a_negative_balance() {
    let mut crew = CrewWindow::new(1.0, 1.0, 0.3, &[FIELD]).unwrap();
    let job = crew.reserve(order(FIELD)).unwrap();
    assert_eq!(job.settle(WorkReceipt {
        productive_worker_hours: 0.1,
        travel_worker_hours: 0.2,
        ..WorkReceipt::default()
    }), Ok(()));
    assert_eq!(crew.available_worker_hours(), 0.0);

    let exhausted = crew.reserve(order(FIELD)).unwrap();
    assert_eq!(exhausted.settle(WorkReceipt {
        interrupted_worker_hours: 0.0_f64.next_up(),
        ..WorkReceipt::default()
    }), Err(WorkError::Receipt));
}

#[test]
fn exhausted_and_forecast_crews_keep_distinct_budgets() {
    let crew = CrewWindow::new(0.5, 1.0, 2.0, &[FIELD]).unwrap();
    let mut forecast = crew.clone();
    let field = forecast.reserve(order(FIELD)).unwrap();
    field.settle(WorkReceipt { interrupted_worker_hours: 1.0, ..WorkReceipt::default() }).unwrap();
    assert_eq!(forecast.reserve(order(FIELD)).unwrap().block(), Some(WorkBlock::NoCrew));
    assert_eq!(crew.available_worker_hours(), 1.0);
    assert!(matches!(CrewWindow::new(1.0, f64::NAN, 1.0, &[FIELD]), Err(WorkError::Crew)));
    assert!(matches!(CrewWindow::new(f64::MAX, 1.0, 2.0, &[FIELD]), Err(WorkError::Crew)));
}
