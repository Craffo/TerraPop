use terrapop::freight::{CargoLot, Custody, FreightError, ShipmentTicket, TransportCapacity};
use terrapop::trade::{CashAccount, TradeBook, TradeDepot, TradeError};

const ORIGIN: u64 = 10;
const DESTINATION: u64 = 20;
const SELLER: u64 = 100;
const BUYER: u64 = 200;
const DEPOTS: [TradeDepot; 2] = [
    TradeDepot {
        depot_id: ORIGIN,
        capacity_grams: 100,
        account_id: SELLER,
    },
    TradeDepot {
        depot_id: DESTINATION,
        capacity_grams: 100,
        account_id: BUYER,
    },
];

fn stock(id: u64, grams: u64, deadline: Option<u64>) -> CargoLot {
    CargoLot {
        id,
        grams,
        expires_at_tick: deadline,
        custody: Custody::Depot(ORIGIN),
    }
}

fn cash(account_id: u64, available: u64, held: u64) -> CashAccount {
    CashAccount {
        account_id,
        available,
        held,
    }
}

fn opening(lots: &[CargoLot], seller: u64, buyer: u64) -> TradeBook {
    TradeBook::new(
        &DEPOTS,
        lots,
        &[cash(SELLER, seller, 0), cash(BUYER, buyer, 0)],
    )
    .unwrap()
}

fn assert_cash(book: &TradeBook, seller: u64, buyer: u64, held: u64) {
    assert_eq!(book.account(SELLER), Some(cash(SELLER, seller, 0)));
    assert_eq!(book.account(BUYER), Some(cash(BUYER, buyer, held)));
}

fn total_cash(book: &TradeBook) -> u128 {
    [SELLER, BUYER]
        .into_iter()
        .map(|id| {
            let account = book.account(id).unwrap();
            u128::from(account.available) + u128::from(account.held)
        })
        .sum()
}

#[test]
fn a_delivered_production_receipt_cannot_refill_stock_after_restore() {
    let mut book = opening(&[], 0, 40);
    let produced = stock(1, 25, Some(4));
    book.admit_lot(produced).unwrap();
    assert_cash(&book, 0, 40, 0);
    let order = book.reserve(produced.id, DESTINATION, 10).unwrap();
    book.dispatch(order, 2, &mut TransportCapacity::new(25))
        .unwrap();
    book.advance_to(2).unwrap();
    assert_eq!(book.deliver(order, 0).unwrap().delivered_grams, 25);
    assert_eq!(book.take_lot(produced.id, DESTINATION).unwrap().grams, 25);

    let mut resumed = TradeBook::restore(book.snapshot()).unwrap();
    let closed = resumed.snapshot();
    assert_eq!(
        resumed.admit_lot(produced),
        Err(TradeError::Freight(FreightError::StaleLot))
    );
    assert_eq!(resumed.snapshot(), closed);
    assert_cash(&resumed, 10, 30, 0);
}

#[test]
fn restore_cannot_redirect_a_live_quote_to_another_seller_or_depot() {
    let another_depot = 30;
    let another_seller = 300;
    let mut book = TradeBook::new(
        &[
            DEPOTS[0],
            DEPOTS[1],
            TradeDepot {
                depot_id: another_depot,
                capacity_grams: 100,
                account_id: BUYER,
            },
        ],
        &[stock(1, 4, None)],
        &[
            cash(SELLER, 7, 0),
            cash(BUYER, 40, 0),
            cash(another_seller, 3, 0),
        ],
    )
    .unwrap();
    let ticket = book.reserve(1, DESTINATION, 12).unwrap();
    let snapshot = book.snapshot();

    let mut changed_seller = snapshot.clone();
    changed_seller
        .depots
        .iter_mut()
        .find(|depot| depot.depot_id == ORIGIN)
        .unwrap()
        .account_id = another_seller;
    assert!(matches!(
        TradeBook::restore(changed_seller),
        Err(TradeError::InvalidSnapshot)
    ));

    let mut changed_destination = snapshot;
    changed_destination.freight.lots[0].custody = Custody::Reserved {
        origin: ORIGIN,
        destination: another_depot,
        sequence: ticket.sequence,
    };
    assert!(matches!(
        TradeBook::restore(changed_destination),
        Err(TradeError::InvalidSnapshot)
    ));
}

#[test]
fn a_full_depot_preserves_the_quote_until_space_is_available() {
    let occupied = CargoLot {
        custody: Custody::Depot(DESTINATION),
        ..stock(2, 98, None)
    };
    let mut book = opening(&[stock(1, 4, Some(4)), occupied], 7, 40);
    let ticket = book.reserve(1, DESTINATION, 12).unwrap();
    book.dispatch(ticket, 1, &mut TransportCapacity::new(4))
        .unwrap();
    book.advance_to(1).unwrap();
    let before = book.snapshot();
    assert_eq!(
        book.deliver(ticket, 0),
        Err(TradeError::Freight(FreightError::Capacity))
    );
    assert_eq!(book.snapshot(), before);
    assert_cash(&book, 7, 28, 12);
    let mut resumed = TradeBook::restore(before).unwrap();
    assert_eq!(resumed.take_lot(2, DESTINATION).unwrap(), occupied);
    let delivery = resumed.deliver(ticket, 0).unwrap();
    assert_eq!(
        (delivery.delivered_grams, delivery.paid, delivery.refunded),
        (4, 12, 0)
    );
    assert_cash(&resumed, 19, 28, 0);
}

#[test]
fn cancellation_releases_escrow_and_failed_reserve_and_dispatch_are_atomic() {
    let lot = stock(1, 4, None);
    let mut book = opening(&[lot], 7, 40);
    let original = book.snapshot();
    assert!(matches!(
        book.reserve(lot.id, DESTINATION, 41),
        Err(TradeError::InsufficientFunds)
    ));
    assert_eq!(book.snapshot(), original);

    let ticket = book.reserve(lot.id, DESTINATION, 35).unwrap();
    assert_cash(&book, 7, 5, 35);
    let reserved = book.snapshot();
    assert!(book.take_lot(lot.id, ORIGIN).is_err());
    let mut carrier = TransportCapacity::new(3);
    assert!(matches!(
        book.dispatch(ticket, 2, &mut carrier),
        Err(TradeError::Freight(FreightError::Capacity))
    ));
    assert_eq!(carrier.remaining_grams(), 3);
    assert_eq!(book.snapshot(), reserved);
    assert_eq!(book.cancel(ticket).unwrap(), 35);
    assert_cash(&book, 7, 40, 0);

    let replacement = book.reserve(lot.id, DESTINATION, 13).unwrap();
    assert_ne!(replacement, ticket);
    let reserved_again = book.snapshot();
    assert!(matches!(book.cancel(ticket), Err(TradeError::MissingOrder)));
    assert_eq!(book.snapshot(), reserved_again);
    assert_eq!(book.cancel(replacement).unwrap(), 13);
    assert_eq!(book.take_lot(lot.id, ORIGIN).unwrap(), lot);
    assert_eq!(total_cash(&book), 47);
}

#[test]
fn expiry_precedes_same_tick_delivery_and_refunds_the_remaining_orders_separately() {
    let mut book = opening(&[stock(1, 7, Some(5)), stock(2, 3, Some(8))], 7, 40);
    let expiring = book.reserve(1, DESTINATION, 11).unwrap();
    let arriving = book.reserve(2, DESTINATION, 10).unwrap();
    let mut carrier = TransportCapacity::new(10);
    book.dispatch(expiring, 5, &mut carrier).unwrap();
    book.dispatch(arriving, 5, &mut carrier).unwrap();
    assert_eq!(carrier.remaining_grams(), 0);
    let loss = book.post_transit_loss(expiring, 2).unwrap();
    assert_eq!((loss.lost_grams, loss.refund), (2, 0));
    assert_cash(&book, 7, 19, 21);
    assert!(book.advance_to(4).unwrap().is_empty());
    let checkpoint = book.snapshot();
    let mut book = TradeBook::restore(checkpoint.clone()).unwrap();
    assert_eq!(book.snapshot(), checkpoint);
    assert_cash(&book, 7, 19, 21);
    assert!(matches!(
        book.deliver(expiring, 0),
        Err(TradeError::Freight(FreightError::TooEarly))
    ));
    assert_eq!(book.snapshot(), checkpoint);

    let expired = book.advance_to(5).unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!((expired[0].lot.id, expired[0].lot.grams), (1, 5));
    assert_eq!(expired[0].lot.expires_at_tick, Some(5));
    assert_eq!(expired[0].refund, 11);
    assert_cash(&book, 7, 30, 10);
    let after_expiry = book.snapshot();
    assert!(matches!(
        book.deliver(expiring, 0),
        Err(TradeError::MissingOrder)
    ));
    assert!(book.advance_to(5).unwrap().is_empty());
    assert_eq!(book.snapshot(), after_expiry);

    let settled = book.deliver(arriving, 0).unwrap();
    assert_eq!(
        (settled.delivered_grams, settled.paid, settled.refunded),
        (3, 10, 0)
    );
    assert_eq!(book.take_lot(2, DESTINATION).unwrap().grams, 3);
    assert_cash(&book, 17, 30, 0);
    assert_eq!(total_cash(&book), 47);
}

#[test]
fn partial_loss_keeps_the_hold_across_save_and_settles_at_the_current_leg() {
    let mut book = opening(&[stock(1, 6, None)], 7, 40);
    let ticket = book.reserve(1, DESTINATION, 10).unwrap();
    book.dispatch(ticket, 3, &mut TransportCapacity::new(6))
        .unwrap();
    let first = book.post_transit_loss(ticket, 1).unwrap();
    assert_eq!((first.lost_grams, first.refund), (1, 0));
    assert_cash(&book, 7, 30, 10);
    book.advance_to(1).unwrap();
    let new_leg = book.reroute(ticket, 0, 3).unwrap();
    assert_eq!(new_leg, 1);
    let checkpoint = book.snapshot();
    let mut book = TradeBook::restore(checkpoint.clone()).unwrap();
    let repeated = book.post_transit_loss(ticket, 1).unwrap();
    assert_eq!((repeated.lost_grams, repeated.refund), (0, 0));
    assert_eq!(book.snapshot(), checkpoint);
    let second = book.post_transit_loss(ticket, 2).unwrap();
    assert_eq!((second.lost_grams, second.refund), (1, 0));
    assert_cash(&book, 7, 30, 10);
    book.advance_to(4).unwrap();
    let pending = book.snapshot();
    assert!(matches!(
        book.deliver(ticket, 0),
        Err(TradeError::Freight(FreightError::StaleShipment))
    ));
    assert!(matches!(
        book.reroute(ticket, 0, 2),
        Err(TradeError::Freight(FreightError::StaleShipment))
    ));
    assert_eq!(book.snapshot(), pending);

    let settled = book.deliver(ticket, new_leg).unwrap();
    assert_eq!(
        (settled.delivered_grams, settled.paid, settled.refunded),
        (4, 6, 4)
    );
    assert_cash(&book, 13, 34, 0);
    assert_eq!(total_cash(&book), 47);
    let closed = book.snapshot();
    assert!(matches!(
        book.deliver(ticket, new_leg),
        Err(TradeError::MissingOrder)
    ));
    assert_eq!(book.snapshot(), closed);
    assert_eq!(book.take_lot(1, DESTINATION).unwrap().grams, 4);
}

#[test]
fn total_transit_loss_releases_full_hold_once() {
    let mut book = opening(&[stock(1, 6, Some(5))], 7, 40);
    let ticket = book.reserve(1, DESTINATION, 10).unwrap();
    book.dispatch(ticket, 3, &mut TransportCapacity::new(6))
        .unwrap();
    let closed = book.post_transit_loss(ticket, 6).unwrap();
    assert_eq!((closed.lost_grams, closed.refund), (6, 10));
    assert_cash(&book, 7, 40, 0);
    let checkpoint = book.snapshot();
    let mut book = TradeBook::restore(checkpoint.clone()).unwrap();
    assert!(matches!(
        book.post_transit_loss(ticket, 6),
        Err(TradeError::MissingOrder)
    ));
    assert_eq!(book.snapshot(), checkpoint);
    assert!(book.advance_to(5).unwrap().is_empty());
}

#[test]
fn seller_overflow_does_not_finalize_cash_or_unload_cargo() {
    let mut book = opening(&[stock(1, 2, None)], u64::MAX - 3, 9);
    let ticket = book.reserve(1, DESTINATION, 4).unwrap();
    book.dispatch(ticket, 1, &mut TransportCapacity::new(2))
        .unwrap();
    book.advance_to(1).unwrap();
    let pending = book.snapshot();
    assert!(matches!(
        book.deliver(ticket, 0),
        Err(TradeError::CashOverflow)
    ));
    assert!(book.take_lot(1, DESTINATION).is_err());
    assert_eq!(book.snapshot(), pending);
    assert_cash(&book, u64::MAX - 3, 5, 4);
    assert_eq!(total_cash(&book), u128::from(u64::MAX) + 6);
}

#[test]
fn restore_requires_escrow_to_match_active_orders() {
    let lot = stock(1, 6, None);
    assert!(TradeBook::new(&DEPOTS, &[lot], &[cash(SELLER, 7, 0), cash(BUYER, 39, 1)]).is_err());
    let mut book = opening(&[lot], 7, 40);
    let ticket = book.reserve(1, DESTINATION, 10).unwrap();
    let pending = book.snapshot();
    assert_eq!(
        TradeBook::restore(pending.clone()).unwrap().snapshot(),
        pending
    );
    let mut wrong_hold = pending.clone();
    let buyer = wrong_hold
        .accounts
        .iter_mut()
        .find(|row| row.account_id == BUYER)
        .unwrap();
    buyer.available += 1;
    buyer.held -= 1;
    assert!(matches!(
        TradeBook::restore(wrong_hold),
        Err(TradeError::InvalidSnapshot)
    ));
    let mut missing_order = pending.clone();
    missing_order.orders.clear();
    assert!(matches!(
        TradeBook::restore(missing_order),
        Err(TradeError::InvalidSnapshot)
    ));

    assert!(matches!(
        book.cancel(ShipmentTicket {
            sequence: ticket.sequence + 1,
            ..ticket
        }),
        Err(TradeError::MissingOrder)
    ));
    assert_eq!(book.snapshot(), pending);
}
