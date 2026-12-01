//! Optional pay-on-delivery accounting for funded whole-lot purchases.

use std::{collections::BTreeMap, error::Error, fmt};

use crate::freight::{
    CargoLot, Custody, FreightError, FreightLedger, FreightSnapshot, ShipmentTicket,
    TransportCapacity,
};

const MODEL_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TradeDepot {
    pub depot_id: u64,
    pub capacity_grams: u64,
    pub account_id: u64,
}

/// Amounts use the host's smallest accounting unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CashAccount {
    pub account_id: u64,
    pub available: u64,
    pub held: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TradeOrderSnapshot {
    pub ticket: ShipmentTicket,
    pub origin_depot_id: u64,
    pub destination_depot_id: u64,
    pub buyer_account_id: u64,
    pub seller_account_id: u64,
    pub quoted_grams: u64,
    pub quoted_minor_units: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TradeSnapshot {
    pub version: u16,
    pub freight: FreightSnapshot,
    pub depots: Vec<TradeDepot>,
    pub accounts: Vec<CashAccount>,
    pub orders: Vec<TradeOrderSnapshot>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TradeSettlement {
    pub ticket: ShipmentTicket,
    pub delivered_grams: u64,
    pub paid: u64,
    pub refunded: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TradeExpiry {
    pub lot: CargoLot,
    pub refund: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TradeLoss {
    pub lost_grams: u64,
    /// Full lost shipment refunds its hold. A partial loss leaves it held.
    pub refund: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TradeError {
    InvalidSnapshot,
    InsufficientFunds,
    MissingOrder,
    SameAccount,
    CashOverflow,
    Freight(FreightError),
}

impl fmt::Display for TradeError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSnapshot => {
                out.write_str("trade snapshot has inconsistent custody, ownership or held cash")
            }
            Self::InsufficientFunds => out.write_str("buyer cannot fund the quoted amount"),
            Self::MissingOrder => out.write_str("shipment ticket has no active purchase"),
            Self::SameAccount => out.write_str("a purchase requires two separate accounts"),
            Self::CashOverflow => out
                .write_str("seller cannot accept payment and retain room for its pending refunds"),
            Self::Freight(error) => error.fmt(out),
        }
    }
}

impl Error for TradeError {}

impl From<FreightError> for TradeError {
    fn from(error: FreightError) -> Self {
        Self::Freight(error)
    }
}

/// Owns both the physical freight state and its payment holds. The host
/// supplies quotes, currency, route access, agreement, and departure budgets.
#[derive(Clone, Debug)]
pub struct TradeBook {
    freight: FreightLedger,
    depots: BTreeMap<u64, TradeDepot>,
    accounts: BTreeMap<u64, CashAccount>,
    orders: BTreeMap<u64, TradeOrderSnapshot>,
}

impl TradeBook {
    /// Start with free cash and on-hand physical lots.
    pub fn new(
        depots: &[TradeDepot],
        lots: &[CargoLot],
        accounts: &[CashAccount],
    ) -> Result<Self, TradeError> {
        let capacities: Vec<_> = depots
            .iter()
            .map(|depot| (depot.depot_id, depot.capacity_grams))
            .collect();
        Self::restore(TradeSnapshot {
            version: MODEL_VERSION,
            freight: FreightLedger::new(&capacities, lots)?.snapshot(),
            depots: depots.to_vec(),
            accounts: accounts.to_vec(),
            orders: Vec::new(),
        })
    }

    pub fn restore(snapshot: TradeSnapshot) -> Result<Self, TradeError> {
        if snapshot.version != MODEL_VERSION {
            return Err(TradeError::InvalidSnapshot);
        }
        let active = snapshot
            .freight
            .lots
            .iter()
            .filter(|lot| !matches!(lot.custody, Custody::Depot(_)))
            .count();
        if active != snapshot.orders.len()
            || snapshot.depots.len() != snapshot.freight.depot_capacities.len()
        {
            return Err(TradeError::InvalidSnapshot);
        }
        let capacities: BTreeMap<_, _> =
            snapshot.freight.depot_capacities.iter().copied().collect();
        let mut book = Self {
            freight: FreightLedger::restore(snapshot.freight)?,
            depots: BTreeMap::new(),
            accounts: BTreeMap::new(),
            orders: BTreeMap::new(),
        };
        for account in snapshot.accounts {
            if account.available.checked_add(account.held).is_none()
                || book.accounts.insert(account.account_id, account).is_some()
            {
                return Err(TradeError::InvalidSnapshot);
            }
        }
        for depot in snapshot.depots {
            if capacities.get(&depot.depot_id) != Some(&depot.capacity_grams)
                || !book.accounts.contains_key(&depot.account_id)
                || book.depots.insert(depot.depot_id, depot).is_some()
            {
                return Err(TradeError::InvalidSnapshot);
            }
        }
        let mut expected_holds = BTreeMap::<u64, u64>::new();
        for quote in snapshot.orders {
            let lot = book
                .freight
                .lot(quote.ticket.lot_id)
                .ok_or(TradeError::InvalidSnapshot)?;
            let (origin, destination, sequence, lost) = match lot.custody {
                Custody::Reserved {
                    origin,
                    destination,
                    sequence,
                } => (origin, destination, sequence, 0),
                Custody::InTransit {
                    origin,
                    destination,
                    sequence,
                    lost_grams,
                    ..
                } => (origin, destination, sequence, lost_grams),
                Custody::Depot(_) => return Err(TradeError::InvalidSnapshot),
            };
            if quote.ticket.sequence != sequence
                || lot.grams.checked_add(lost) != Some(quote.quoted_grams)
                || quote.origin_depot_id != origin
                || quote.destination_depot_id != destination
            {
                return Err(TradeError::InvalidSnapshot);
            }
            let buyer = book.depots[&destination].account_id;
            let seller = book.depots[&origin].account_id;
            if buyer == seller
                || quote.buyer_account_id != buyer
                || quote.seller_account_id != seller
                || book.orders.insert(lot.id, quote).is_some()
            {
                return Err(TradeError::InvalidSnapshot);
            }
            let held = expected_holds.entry(buyer).or_default();
            *held = held
                .checked_add(quote.quoted_minor_units)
                .ok_or(TradeError::InvalidSnapshot)?;
        }
        if book.accounts.values().any(|account| {
            account.held
                != expected_holds
                    .get(&account.account_id)
                    .copied()
                    .unwrap_or(0)
        }) {
            return Err(TradeError::InvalidSnapshot);
        }
        Ok(book)
    }

    pub fn snapshot(&self) -> TradeSnapshot {
        TradeSnapshot {
            version: MODEL_VERSION,
            freight: self.freight.snapshot(),
            depots: self.depots.values().copied().collect(),
            accounts: self.accounts.values().copied().collect(),
            orders: self.orders.values().copied().collect(),
        }
    }

    pub fn account(&self, account_id: u64) -> Option<CashAccount> {
        self.accounts.get(&account_id).copied()
    }

    pub fn freight(&self) -> &FreightLedger {
        &self.freight
    }

    /// Admit physical output into the owning ledger before any funded order.
    pub fn admit_lot(&mut self, lot: CargoLot) -> Result<(), TradeError> {
        self.freight.admit_lot(lot)?;
        Ok(())
    }

    /// Lock the whole quote and reserve the lot at its origin.
    pub fn reserve(
        &mut self,
        lot_id: u64,
        destination: u64,
        quoted_minor_units: u64,
    ) -> Result<ShipmentTicket, TradeError> {
        let lot = self.freight.lot(lot_id).ok_or(FreightError::NotAvailable)?;
        let Custody::Depot(origin) = lot.custody else {
            return Err(FreightError::NotAvailable.into());
        };
        let buyer = self
            .depots
            .get(&destination)
            .ok_or(FreightError::UnknownDepot)?
            .account_id;
        let seller = self.depots[&origin].account_id;
        if buyer == seller {
            return Err(TradeError::SameAccount);
        }
        if self.accounts[&buyer].available < quoted_minor_units {
            return Err(TradeError::InsufficientFunds);
        }
        let ticket = self.freight.reserve(lot_id, destination)?;
        let account = self.accounts.get_mut(&buyer).unwrap();
        account.available -= quoted_minor_units;
        account.held += quoted_minor_units;
        self.orders.insert(
            lot_id,
            TradeOrderSnapshot {
                ticket,
                origin_depot_id: origin,
                destination_depot_id: destination,
                buyer_account_id: buyer,
                seller_account_id: seller,
                quoted_grams: lot.grams,
                quoted_minor_units,
            },
        );
        Ok(ticket)
    }

    /// A valid cancellation before dispatch releases the entire hold.
    pub fn cancel(&mut self, ticket: ShipmentTicket) -> Result<u64, TradeError> {
        let order = self.order(ticket)?;
        self.freight.cancel(ticket)?;
        Ok(self.close(order, 0))
    }

    pub fn dispatch(
        &mut self,
        ticket: ShipmentTicket,
        travel_ticks: u64,
        carrier: &mut TransportCapacity,
    ) -> Result<(), TradeError> {
        self.order(ticket)?;
        self.freight.dispatch(ticket, travel_ticks, carrier)?;
        Ok(())
    }

    /// Begin a revised leg without changing the contracted destination.
    pub fn reroute(
        &mut self,
        ticket: ShipmentTicket,
        expected_leg: u64,
        travel_ticks: u64,
    ) -> Result<u64, TradeError> {
        let order = self.order(ticket)?;
        Ok(self.freight.reroute(
            ticket,
            expected_leg,
            order.destination_depot_id,
            travel_ticks,
        )?)
    }

    /// Process inclusive expiry on the freight clock before attempting arrival.
    pub fn advance_to(&mut self, tick: u64) -> Result<Vec<TradeExpiry>, TradeError> {
        let expired = self.freight.advance_to(tick)?;
        Ok(expired
            .into_iter()
            .map(|lot| {
                let order = self.orders.get(&lot.id).copied();
                let refund = order.map_or(0, |order| self.close(order, 0));
                TradeExpiry { lot, refund }
            })
            .collect())
    }

    pub fn post_transit_loss(
        &mut self,
        ticket: ShipmentTicket,
        cumulative_grams: u64,
    ) -> Result<TradeLoss, TradeError> {
        let order = self.order(ticket)?;
        let lost_grams = self.freight.post_transit_loss(ticket, cumulative_grams)?;
        let refund = if self.freight.lot(ticket.lot_id).is_none() {
            self.close(order, 0)
        } else {
            0
        };
        Ok(TradeLoss { lost_grams, refund })
    }

    /// Pay the rounded-down share of the quote for the mass actually accepted.
    /// Failed unloading leaves the money held and the lot in its prior custody.
    pub fn deliver(
        &mut self,
        ticket: ShipmentTicket,
        expected_leg: u64,
    ) -> Result<TradeSettlement, TradeError> {
        let order = self.order(ticket)?;
        let lot = self
            .freight
            .lot(ticket.lot_id)
            .ok_or(TradeError::MissingOrder)?;
        let total_price = u128::from(order.quoted_minor_units);
        let paid = (total_price * u128::from(lot.grams) / u128::from(order.quoted_grams)) as u64;
        let seller = self.accounts[&order.seller_account_id];
        if (seller.available + seller.held).checked_add(paid).is_none() {
            return Err(TradeError::CashOverflow);
        }
        let delivered_grams = self.freight.arrive(ticket, expected_leg)?;
        let refunded = self.close(order, paid);
        Ok(TradeSettlement {
            ticket,
            delivered_grams,
            paid,
            refunded,
        })
    }

    pub fn take_lot(&mut self, lot_id: u64, depot: u64) -> Result<CargoLot, TradeError> {
        Ok(self.freight.take_lot(lot_id, depot)?)
    }

    fn order(&self, ticket: ShipmentTicket) -> Result<TradeOrderSnapshot, TradeError> {
        self.orders
            .get(&ticket.lot_id)
            .copied()
            .filter(|order| order.ticket == ticket)
            .ok_or(TradeError::MissingOrder)
    }

    fn close(&mut self, order: TradeOrderSnapshot, paid: u64) -> u64 {
        self.orders.remove(&order.ticket.lot_id);
        let refund = order.quoted_minor_units - paid;
        let buyer = self.accounts.get_mut(&order.buyer_account_id).unwrap();
        buyer.held -= order.quoted_minor_units;
        buyer.available += refund;
        self.accounts
            .get_mut(&order.seller_account_id)
            .unwrap()
            .available += paid;
        refund
    }
}
