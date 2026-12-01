use terrapop::freight::{CargoLot, Custody, FreightError, FreightLedger, MODEL_VERSION, TransportCapacity};

fn stock(id: u64, grams: u64, deadline: Option<u64>) -> CargoLot {
    CargoLot { id, grams, expires_at_tick: deadline, custody: Custody::Depot(1) }
}

#[test]
fn produced_lot_checks_live_capacity_and_cannot_reappear_after_expiry() {
    let mut freight = FreightLedger::new(&[(1, 5_000)], &[stock(10, 4_000, None)]).unwrap();
    freight.advance_to(3).unwrap();
    let before = freight.snapshot();
    let produced = stock(11, 2_000, Some(5));
    assert_eq!(freight.admit_lot(produced), Err(FreightError::Capacity));
    assert_eq!(
        freight.admit_lot(stock(11, 1_000, Some(3))),
        Err(FreightError::InvalidLot)
    );
    assert_eq!(freight.admit_lot(stock(11, 0, None)), Err(FreightError::InvalidLot));
    assert_eq!(
        freight.admit_lot(CargoLot { custody: Custody::Depot(9), ..produced }),
        Err(FreightError::UnknownDepot)
    );
    assert_eq!(
        freight.admit_lot(CargoLot {
            custody: Custody::Reserved { origin: 1, destination: 9, sequence: 1 },
            ..produced
        }),
        Err(FreightError::InvalidLot)
    );
    assert_eq!(freight.snapshot(), before);

    freight.take_lot(10, 1).unwrap();
    freight.admit_lot(produced).unwrap();
    assert_eq!(freight.available_grams(1).unwrap(), 2_000);
    assert_eq!(freight.admit_lot(produced), Err(FreightError::StaleLot));

    let mut resumed = FreightLedger::restore(freight.snapshot()).unwrap();
    assert_eq!(resumed.advance_to(5).unwrap(), vec![produced]);
    let mut resumed = FreightLedger::restore(resumed.snapshot()).unwrap();
    assert_eq!(resumed.admit_lot(produced), Err(FreightError::StaleLot));
    assert_eq!(resumed.admit_lot(stock(10, 4_000, None)), Err(FreightError::StaleLot));
    assert_eq!(resumed.available_grams(1).unwrap(), 0);
    resumed.admit_lot(stock(12, 5_000, None)).unwrap();
    assert_eq!(resumed.available_grams(1).unwrap(), 5_000);
}

#[test]
fn legacy_freight_restore_keeps_known_lot_ids_and_rejects_an_invalid_watermark() {
    let mut ledger = FreightLedger::new(&[(1, 5_000), (2, 5_000)], &[stock(7, 1_000, None)]).unwrap();
    let ticket = ledger.reserve(7, 2).unwrap();
    let mut old = ledger.snapshot();
    old.model_version = 1;
    old.highest_lot_id = None;
    let mut legacy = FreightLedger::restore(old.clone()).unwrap();
    assert_eq!(legacy.snapshot(), old);
    legacy.dispatch(ticket, 1, &mut TransportCapacity::new(1_000)).unwrap();
    legacy.advance_to(1).unwrap();
    assert_eq!(legacy.arrive(ticket, 0).unwrap(), 1_000);
    assert_eq!(legacy.take_lot(7, 2).unwrap().grams, 1_000);
    let mut legacy = FreightLedger::restore(legacy.snapshot()).unwrap();
    assert_eq!(legacy.admit_lot(stock(8, 1_000, None)), Err(FreightError::MissingLotHistory));

    old.highest_lot_id = Some(10);
    let mut migrated = FreightLedger::restore(old).unwrap();
    assert_eq!(migrated.snapshot().model_version, MODEL_VERSION);
    assert_eq!(migrated.admit_lot(stock(10, 1_000, None)), Err(FreightError::StaleLot));
    migrated.admit_lot(stock(11, 1_000, None)).unwrap();

    let mut invalid = migrated.snapshot();
    invalid.highest_lot_id = Some(10);
    assert!(matches!(FreightLedger::restore(invalid), Err(FreightError::InvalidState)));
}

#[test]
fn expiry_precedes_unloading_after_pause_and_restore() {
    let mut live = FreightLedger::new(&[(1, 12000), (2, 12000)], &[stock(1, 3000, Some(5)), stock(2, 7000, Some(8))]).unwrap();
    let early = live.reserve(1, 2).unwrap();
    let late = live.reserve(2, 2).unwrap();
    assert_eq!(live.available_grams(1).unwrap(), 0);
    let mut carrier = TransportCapacity::new(10000);
    live.dispatch(early, 5, &mut carrier).unwrap();
    live.dispatch(late, 5, &mut carrier).unwrap();
    assert_eq!(carrier.remaining_grams(), 0);
    assert_eq!(live.arrive(late, 0), Err(FreightError::TooEarly));
    let mut restored = FreightLedger::restore(live.snapshot()).unwrap();
    assert_eq!(restored.post_transit_loss(late, 1000).unwrap(), 1000);
    let mut restored = FreightLedger::restore(restored.snapshot()).unwrap();
    assert_eq!(restored.post_transit_loss(late, 1000).unwrap(), 0);
    let lost = restored.advance_to(5).unwrap();
    assert_eq!(lost.len(), 1);
    assert_eq!((lost[0].id, lost[0].grams), (1, 3000));
    assert_eq!(restored.arrive(early, 0), Err(FreightError::StaleShipment));
    assert_eq!(restored.arrive(late, 0).unwrap(), 6000);
    assert_eq!(restored.arrive(late, 0), Err(FreightError::StaleShipment));
    assert_eq!(restored.available_grams(1).unwrap(), 0);
    assert_eq!(restored.available_grams(2).unwrap(), 6000);
    assert_eq!(restored.lot(2).unwrap().expires_at_tick, Some(8));
    assert!(restored.advance_to(5).unwrap().is_empty());
    assert_eq!(live.now_tick(), 0);
    assert_eq!(restored.advance_to(8).unwrap()[0].custody, Custody::Depot(2));
    assert_eq!(restored.available_grams(2).unwrap(), 0);
}

#[test]
fn expired_reservations_release_only_their_own_stock() {
    let mut freight = FreightLedger::new(&[(1, 10000), (2, 10000)], &[stock(1, 4000, Some(2)), stock(2, 4000, None)]).unwrap();
    let stale = freight.reserve(1, 2).unwrap();
    assert_eq!(freight.take_lot(1, 1), Err(FreightError::NotAvailable));
    let removed = freight.advance_to(2).unwrap();
    assert_eq!(removed.len(), 1);
    assert_eq!(freight.available_grams(1).unwrap(), 4000);
    assert_eq!(freight.dispatch(stale, 1, &mut TransportCapacity::new(4000)), Err(FreightError::StaleShipment));
    assert_eq!(freight.take_lot(2, 1).unwrap().grams, 4000);
    assert_eq!(freight.take_lot(2, 1), Err(FreightError::NotAvailable));
    assert_eq!(freight.available_grams(1).unwrap(), 0);
}

#[test]
fn cancellation_and_rerouting_preserve_capacity_and_custody() {
    let mut freight = FreightLedger::new(&[(1, 5000), (2, 2000), (3, 5000)], &[stock(1, 4000, None)]).unwrap();
    let cancelled = freight.reserve(1, 2).unwrap();
    let mut too_small = TransportCapacity::new(3999);
    assert_eq!(freight.dispatch(cancelled, 2, &mut too_small), Err(FreightError::Capacity));
    assert_eq!(too_small.remaining_grams(), 3999);
    freight.cancel(cancelled).unwrap();
    assert_eq!(freight.available_grams(1).unwrap(), 4000);
    let active = freight.reserve(1, 2).unwrap();
    assert_eq!(freight.dispatch(cancelled, 2, &mut TransportCapacity::new(4000)), Err(FreightError::StaleShipment));
    freight.dispatch(active, 2, &mut TransportCapacity::new(4000)).unwrap();
    freight.advance_to(2).unwrap();
    assert_eq!(freight.arrive(active, 0), Err(FreightError::Capacity));
    assert_eq!(freight.available_grams(2).unwrap(), 0);
    let leg = freight.reroute(active, 0, 3, 3).unwrap();
    let mut freight = FreightLedger::restore(freight.snapshot()).unwrap();
    freight.advance_to(3).unwrap();
    assert_eq!(freight.reroute(active, 0, 3, 3), Err(FreightError::StaleShipment));
    assert_eq!(freight.arrive(active, 0), Err(FreightError::StaleShipment));
    assert_eq!(freight.arrive(active, leg), Err(FreightError::TooEarly));
    freight.advance_to(5).unwrap();
    assert_eq!(freight.arrive(active, leg).unwrap(), 4000);
    assert_eq!(freight.available_grams(3).unwrap(), 4000);
    assert_eq!(freight.advance_to(4), Err(FreightError::Time));
}

#[test]
fn a_total_transit_loss_closes_the_ticket_once() {
    let mut freight = FreightLedger::new(&[(1, 5000), (2, 5000)], &[stock(1, 4000, Some(5))]).unwrap();
    let ticket = freight.reserve(1, 2).unwrap();
    freight.dispatch(ticket, 3, &mut TransportCapacity::new(4000)).unwrap();
    assert_eq!(freight.post_transit_loss(ticket, 4000), Ok(4000));
    let mut freight = FreightLedger::restore(freight.snapshot()).unwrap();
    assert_eq!(freight.post_transit_loss(ticket, 4000), Err(FreightError::StaleShipment));
    assert!(freight.advance_to(5).unwrap().is_empty());
    assert_eq!(freight.arrive(ticket, 0), Err(FreightError::StaleShipment));
}

#[test]
fn one_carrier_cannot_spend_its_capacity_once_per_lot() {
    let mut freight = FreightLedger::new(&[(1, 10000), (2, 10000)], &[stock(1, 4000, None), stock(2, 4000, None)]).unwrap();
    let first = freight.reserve(1, 2).unwrap();
    let second = freight.reserve(2, 2).unwrap();
    let mut carrier = TransportCapacity::new(6000);
    freight.dispatch(first, 1, &mut carrier).unwrap();
    assert_eq!(freight.dispatch(second, 1, &mut carrier), Err(FreightError::Capacity));
    assert_eq!(carrier.remaining_grams(), 2000);
    freight.cancel(second).unwrap();
    assert_eq!(freight.available_grams(1).unwrap(), 4000);
}

#[test]
fn restore_rejects_replayed_sequences_and_overfilled_depots() {
    let mut freight = FreightLedger::new(&[(1, 5000), (2, 5000)], &[stock(1, 4000, None)]).unwrap();
    let active = freight.reserve(1, 2).unwrap();
    let mut invalid = freight.snapshot();
    invalid.next_shipment_id = active.sequence;
    assert!(matches!(FreightLedger::restore(invalid), Err(FreightError::InvalidState)));
    let mut invalid = freight.snapshot();
    invalid.depot_capacities[0].1 = 3000;
    assert!(matches!(FreightLedger::restore(invalid), Err(FreightError::Capacity)));
    assert_eq!(freight.available_grams(1).unwrap(), 0);
}
