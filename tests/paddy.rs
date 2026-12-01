use terrapop::hydrology::paddy::{Paddy, PaddyError, PaddyEvent, PaddySnapshot};
use terrapop::hydrology::{IrrigationRequest, IrrigationWindow};

#[test]
fn paddy_captures_rain_and_posts_separate_outflows() {
    let mut field = Paddy::new(60.0, 12.0).unwrap();
    let result = field
        .advance(&[
            PaddyEvent::Rain(50.0),
            PaddyEvent::SurfaceEvaporation(3.0),
            PaddyEvent::LateralSeepage(2.0),
            PaddyEvent::SoilIntake(5.0),
            PaddyEvent::OutletDischarge(25.0),
        ])
        .unwrap();
    assert_eq!(result.rain_mm, 50.0);
    assert_eq!(result.spill_mm, 2.0);
    assert_eq!(result.evaporation.served_mm, 3.0);
    assert_eq!(result.seepage.served_mm, 2.0);
    assert_eq!(result.soil_transfer.served_mm, 5.0);
    assert_eq!(result.drainage.served_mm, 25.0);
    assert_eq!(field.ponded_depth_mm(), 25.0);
    assert_eq!(
        result.opening_mm + result.rain_mm,
        result.closing_mm
            + result.spill_mm
            + result.evaporation.served_mm
            + result.seepage.served_mm
            + result.soil_transfer.served_mm
            + result.drainage.served_mm
    );
}

#[test]
fn dry_close_preserves_unserved_flux_and_reflood_requires_a_source() {
    let mut field = Paddy::new(30.0, 8.0).unwrap();
    let dry = field
        .advance(&[
            PaddyEvent::OutletDischarge(5.0),
            PaddyEvent::SurfaceEvaporation(6.0),
            PaddyEvent::SoilIntake(2.0),
        ])
        .unwrap();
    assert_eq!(dry.closing_mm, 0.0);
    assert_eq!(
        (dry.evaporation.served_mm, dry.evaporation.unserved_mm),
        (3.0, 3.0)
    );
    assert_eq!(
        (dry.soil_transfer.served_mm, dry.soil_transfer.unserved_mm),
        (0.0, 2.0)
    );
    let mut restored = Paddy::restore(field.snapshot()).unwrap();

    let mut source = IrrigationWindow::new(2_000.0, 1_000.0).unwrap();
    let delivered = source
        .deliver(IrrigationRequest {
            field_area_m2: 100.0,
            requested_net_mm: 15.0,
            delivery_efficiency: 0.8,
        })
        .unwrap();
    let event = [PaddyEvent::Irrigation(delivered.applied_mm)];
    assert_eq!(
        restored.advance(&event).unwrap(),
        field.advance(&event).unwrap()
    );
    assert_eq!(source.water_remaining_litres(), 1_000.0);
    assert_eq!(restored.ponded_depth_mm(), 8.0);
}

#[test]
fn ordering_preserves_overflow_and_invalid_batches_do_not_change_state() {
    let mut field = Paddy::new(20.0, 18.0).unwrap();
    let initial = field.snapshot();
    let mut alternate = Paddy::restore(initial).unwrap();
    let first = field
        .advance(&[PaddyEvent::Rain(10.0), PaddyEvent::SoilIntake(10.0)])
        .unwrap();
    let second = alternate
        .advance(&[PaddyEvent::SoilIntake(10.0), PaddyEvent::Rain(10.0)])
        .unwrap();
    assert_eq!((first.spill_mm, first.closing_mm), (8.0, 10.0));
    assert_eq!((second.spill_mm, second.closing_mm), (0.0, 18.0));

    assert_eq!(
        alternate.advance(&[PaddyEvent::Rain(2.0), PaddyEvent::RunOn(f64::NAN)]),
        Err(PaddyError::Flux)
    );
    assert_eq!(
        alternate.advance(&[PaddyEvent::Rain(f64::MAX), PaddyEvent::Rain(f64::MAX)]),
        Err(PaddyError::Unrepresentable)
    );
    assert_eq!(alternate.snapshot(), initial);
    assert!(matches!(
        Paddy::restore(PaddySnapshot {
            ponded_depth_mm: 20.1,
            ..initial
        }),
        Err(PaddyError::InvalidState)
    ));
}
