use terrapop::food::MillingInput;
use terrapop::watermill::{ReachWindow, WatermillProfile, watermill_rate};

fn profile() -> WatermillProfile {
    WatermillProfile {
        design_flow_m3_s: 0.50, head_m: 1.0, wheel_efficiency: 0.50,
        drive_efficiency: 0.50, idle_kw: 0.100, specific_kwh_per_kg: 0.020,
        feed_limit_kg_h: 45.0,
    }
}

fn mill() -> MillingInput {
    MillingInput {
        grain_kg: 100.0, work_grain_kg: 100.0, meal_room_kg: 100.0,
        bran_room_kg: 100.0, meal_per_grain: 0.75, dust_fraction: 0.02, wholemeal: false,
    }
}

fn close_to(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "{actual} differs from {expected}");
}

#[test]
fn profile_rate_applies_bypass_shaft_idle_and_feed_limits() {
    let result = watermill_rate(profile(), 0.4, 0.1).unwrap();
    close_to(result.grain_kg_h, 31.7749375);
    assert_eq!(watermill_rate(profile(), 0.1, 0.1).unwrap().grain_kg_h, 0.0);
    assert_eq!(watermill_rate(profile(), 0.105, 0.1).unwrap().grain_kg_h, 0.0);
    assert_eq!(watermill_rate(profile(), 1.0, 0.1).unwrap().grain_kg_h, 45.0);
}

#[test]
fn two_operating_mills_cannot_draw_the_same_reach_flow() {
    let mut reach = ReachWindow::new(0.45, 0.10, 1.0).unwrap();
    let machine = WatermillProfile { design_flow_m3_s: 0.20, ..profile() };
    let a = reach.mill(machine, 1.0, mill()).unwrap();
    let b = reach.mill(machine, 1.0, mill()).unwrap();
    close_to(a.allocated_flow_m3_s, 0.20);
    close_to(b.allocated_flow_m3_s, 0.15);
    close_to(reach.remaining_flow_m3_s(), 0.0);
    close_to(reach.bypass_flow_m3_s(), 0.10);
    for run in [a, b] {
        assert!(run.production.grain_used_kg > 0.0);
        close_to(run.production.meal_kg + run.production.bran_kg + run.production.residue_kg,
            run.production.grain_used_kg);
        close_to(run.hydraulic_work_kwh, run.conversion_loss_kwh + run.idle_work_kwh
            + run.milling_work_kwh + run.unused_shaft_work_kwh);
        close_to(run.returned_water_m3, run.allocated_flow_m3_s * 3600.0 * run.active_hours);
    }
    assert_eq!(reach.mill(machine, 1.0, mill()).unwrap().production.grain_used_kg, 0.0);
}

#[test]
fn a_blocked_mill_returns_the_flow_to_competing_work_and_staff_time_is_bounded() {
    let mut reach = ReachWindow::new(0.4, 0.1, 1.0).unwrap();
    let full = MillingInput { meal_room_kg: 0.0, ..mill() };
    let blocked = reach.mill(profile(), 1.0, full).unwrap();
    assert_eq!(blocked.production.grain_used_kg, 0.0);
    assert_eq!(blocked.returned_water_m3, 0.0);
    close_to(reach.remaining_flow_m3_s(), 0.3);
    assert!(reach.mill(profile(), 2.0, mill()).is_err());
    let limited = reach.mill(profile(), 0.5, mill()).unwrap();
    close_to(limited.production.grain_used_kg, 0.5 * 31.7749375);
    close_to(limited.returned_water_m3, 540.0);
    close_to(limited.unused_allocated_water_m3, 540.0);
}

#[test]
fn a_small_positive_shaft_margin_is_consistent_with_the_reported_rate() {
    let profile = WatermillProfile {
        design_flow_m3_s: 1.0, wheel_efficiency: 1.0, drive_efficiency: 1.0,
        idle_kw: 9.80665_f64.next_down(), ..profile()
    };
    let expected_work = (9.80665 - profile.idle_kw) * 1.25;
    let mut reach = ReachWindow::new(1.0, 0.0, 1.25).unwrap();
    let run = reach.mill(profile, 1.25, mill()).unwrap();
    assert!(run.production.grain_used_kg > 0.0);
    assert!((run.milling_work_kwh / expected_work - 1.0).abs() < 1e-9);
}
