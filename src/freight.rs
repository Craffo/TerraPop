//! Deterministic custody ledger for whole lots moved between bounded depots.

use std::{collections::{BTreeMap, BTreeSet}, error::Error, fmt};

pub const MODEL_VERSION: u16 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Custody {
    Depot(u64),
    Reserved { origin: u64, destination: u64, sequence: u64 },
    InTransit {
        origin: u64,
        destination: u64,
        sequence: u64,
        leg: u64,
        due_tick: u64,
        lost_grams: u64,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CargoLot {
    pub id: u64,
    pub grams: u64,
    pub expires_at_tick: Option<u64>,
    pub custody: Custody,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShipmentTicket {
    pub lot_id: u64,
    pub sequence: u64,
}

/// Loading budget for one carrier departure. Reuse it for every lot loaded
/// onto that departure. A caller saving during loading preserves this value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransportCapacity(u64);

impl TransportCapacity {
    pub fn new(available_grams: u64) -> Self {
        Self(available_grams)
    }

    pub fn remaining_grams(&self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FreightSnapshot {
    pub model_version: u16,
    pub now_tick: u64,
    pub next_shipment_id: u64,
    /// Highest lot ID ever issued, including lots no longer present.
    /// Version 1 with no recorded watermark cannot admit production.
    pub highest_lot_id: Option<u64>,
    /// Depot ID and total storage capacity in grams.
    pub depot_capacities: Vec<(u64, u64)>,
    pub lots: Vec<CargoLot>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FreightError {
    InvalidState,
    InvalidLot,
    StaleLot,
    MissingLotHistory,
    UnknownDepot,
    NotAvailable,
    Capacity,
    StaleShipment,
    Time,
    TooEarly,
    Loss,
}

impl fmt::Display for FreightError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InvalidState => "invalid freight snapshot or exhausted shipment identifiers",
            Self::InvalidLot => "new cargo must have positive unexpired stock at a depot",
            Self::StaleLot => "new cargo identifier must exceed the highest issued lot ID",
            Self::MissingLotHistory => "new cargo requires the last issued lot ID for legacy freight",
            Self::UnknownDepot => "unknown freight depot",
            Self::NotAvailable => "lot is unavailable for the requested operation",
            Self::Capacity => "lot exceeds available storage or transport capacity",
            Self::StaleShipment => "shipment ticket no longer authorizes this transition",
            Self::Time => "freight time cannot move backward or use a zero or overflowing journey",
            Self::TooEarly => "shipment has not reached the arrival boundary",
            Self::Loss => "reported transit loss exceeds the live cargo",
        })
    }
}

impl Error for FreightError {}

#[derive(Clone, Copy, Debug, Default)]
struct Depot {
    capacity: u64,
    on_hand: u64,
    reserved: u64,
}

#[derive(Clone, Debug)]
pub struct FreightLedger {
    model_version: u16,
    now_tick: u64,
    next_shipment_id: u64,
    highest_lot_id: Option<u64>,
    depots: BTreeMap<u64, Depot>,
    lots: BTreeMap<u64, CargoLot>,
    expiries: BTreeSet<(u64, u64)>,
}

impl FreightLedger {
    /// Start at tick zero with whole, separately identified lots at depots.
    pub fn new(depots: &[(u64, u64)], lots: &[CargoLot]) -> Result<Self, FreightError> {
        Self::restore(FreightSnapshot {
            model_version: MODEL_VERSION,
            now_tick: 0,
            next_shipment_id: 1,
            highest_lot_id: lots.iter().map(|lot| lot.id).max(),
            depot_capacities: depots.to_vec(),
            lots: lots.to_vec(),
        })
    }

    pub fn snapshot(&self) -> FreightSnapshot {
        FreightSnapshot {
            model_version: self.model_version,
            now_tick: self.now_tick,
            next_shipment_id: self.next_shipment_id,
            highest_lot_id: self.highest_lot_id,
            depot_capacities: self.depots.iter().map(|(&id, depot)| (id, depot.capacity)).collect(),
            lots: self.lots.values().copied().collect(),
        }
    }

    /// Rebuild the occupancy and expiry indexes from physical lot custody.
    /// Version 1 continues to support existing cargo operations. To enable
    /// admission, provide the last issued lot ID from the host's records as
    /// `highest_lot_id`. The surviving stock alone cannot establish that ID.
    pub fn restore(snapshot: FreightSnapshot) -> Result<Self, FreightError> {
        if snapshot.next_shipment_id == 0 {
            return Err(FreightError::InvalidState);
        }
        let model_version = match (snapshot.model_version, snapshot.highest_lot_id) {
            (1, None) => 1,
            (1, Some(_)) | (MODEL_VERSION, _) => MODEL_VERSION,
            _ => return Err(FreightError::InvalidState),
        };
        let mut book = Self {
            model_version,
            now_tick: snapshot.now_tick,
            next_shipment_id: snapshot.next_shipment_id,
            highest_lot_id: snapshot.highest_lot_id,
            depots: BTreeMap::new(),
            lots: BTreeMap::new(),
            expiries: BTreeSet::new(),
        };
        for (id, capacity) in snapshot.depot_capacities {
            if book.depots.insert(id, Depot { capacity, ..Depot::default() }).is_some() {
                return Err(FreightError::InvalidState);
            }
        }
        let mut active_sequences = BTreeSet::new();
        for lot in snapshot.lots {
            let invalid_id = model_version == MODEL_VERSION
                && book.highest_lot_id.is_none_or(|id| lot.id > id);
            if lot.grams == 0 || invalid_id || book.lots.insert(lot.id, lot).is_some() {
                return Err(FreightError::InvalidState);
            }
            if let Some(deadline) = lot.expires_at_tick {
                if deadline <= book.now_tick {
                    return Err(FreightError::InvalidState);
                }
                book.expiries.insert((deadline, lot.id));
            }
            match lot.custody {
                Custody::Depot(id) => book.credit_depot(id, lot.grams)?,
                Custody::Reserved { origin, destination, sequence } => {
                    if origin == destination {
                        return Err(FreightError::InvalidState);
                    }
                    book.check_shipment(origin, destination, sequence, &mut active_sequences)?;
                    book.credit_depot(origin, lot.grams)?;
                    book.depot_mut(origin)?.reserved += lot.grams;
                }
                Custody::InTransit { origin, destination, sequence, due_tick, lost_grams, .. } => {
                    if due_tick == 0 || lot.grams.checked_add(lost_grams).is_none() {
                        return Err(FreightError::InvalidState);
                    }
                    book.check_shipment(origin, destination, sequence, &mut active_sequences)?;
                }
            }
        }
        Ok(book)
    }

    pub fn now_tick(&self) -> u64 { self.now_tick }

    pub fn lot(&self, id: u64) -> Option<CargoLot> { self.lots.get(&id).copied() }

    pub fn available_grams(&self, depot: u64) -> Result<u64, FreightError> {
        let depot = self.depot(depot)?;
        Ok(depot.on_hand - depot.reserved)
    }

    /// Admit physical output issued by the host after its production checks.
    /// Issue IDs in strictly increasing order across depots. Keep the same ID
    /// on a retry. The watermark rejects previously issued IDs, including after
    /// local use, expiry, or restore. A rejection changes no state. Use the host
    /// journal to distinguish a committed retry from an out-of-order command.
    pub fn admit_lot(&mut self, lot: CargoLot) -> Result<(), FreightError> {
        if self.model_version != MODEL_VERSION {
            return Err(FreightError::MissingLotHistory);
        }
        let Custody::Depot(depot) = lot.custody else {
            return Err(FreightError::InvalidLot);
        };
        if self.highest_lot_id.is_some_and(|id| lot.id <= id) {
            return Err(FreightError::StaleLot);
        }
        if lot.grams == 0 || lot.expires_at_tick.is_some_and(|tick| tick <= self.now_tick) {
            return Err(FreightError::InvalidLot);
        }
        self.credit_depot(depot, lot.grams)?;
        if let Some(deadline) = lot.expires_at_tick {
            self.expiries.insert((deadline, lot.id));
        }
        self.lots.insert(lot.id, lot);
        self.highest_lot_id = Some(lot.id);
        Ok(())
    }

    /// Advance the shared clock, processing due expiries before any arrival
    /// or use on this tick. Returns each expired lot in deadline and ID order.
    pub fn advance_to(&mut self, tick: u64) -> Result<Vec<CargoLot>, FreightError> {
        if tick < self.now_tick {
            return Err(FreightError::Time);
        }
        let mut expired = Vec::new();
        while let Some(&(due, id)) = self.expiries.first() {
            if due > tick {
                break;
            }
            let lot = self.lots[&id];
            self.remove(lot);
            expired.push(lot);
        }
        self.now_tick = tick;
        Ok(expired)
    }

    /// Make a whole lot unavailable to local consumers while still at origin.
    pub fn reserve(&mut self, lot_id: u64, destination: u64) -> Result<ShipmentTicket, FreightError> {
        self.depot(destination)?;
        let lot = self.lot(lot_id).ok_or(FreightError::NotAvailable)?;
        let Custody::Depot(origin) = lot.custody else { return Err(FreightError::NotAvailable) };
        if origin == destination {
            return Err(FreightError::NotAvailable);
        }
        let sequence = self.next_shipment_id;
        self.next_shipment_id = sequence.checked_add(1).ok_or(FreightError::InvalidState)?;
        self.depot_mut(origin)?.reserved += lot.grams;
        self.set_custody(lot_id, Custody::Reserved { origin, destination, sequence });
        Ok(ShipmentTicket { lot_id, sequence })
    }

    pub fn cancel(&mut self, ticket: ShipmentTicket) -> Result<(), FreightError> {
        let lot = self.shipment_lot(ticket)?;
        let Custody::Reserved { origin, .. } = lot.custody else { return Err(FreightError::StaleShipment) };
        self.depot_mut(origin)?.reserved -= lot.grams;
        self.set_custody(lot.id, Custody::Depot(origin));
        Ok(())
    }

    /// Spend the shared loading budget and transfer custody from the depot.
    /// The caller resolves the route and travel time.
    pub fn dispatch(&mut self, ticket: ShipmentTicket, travel_ticks: u64, carrier: &mut TransportCapacity) -> Result<(), FreightError> {
        let lot = self.shipment_lot(ticket)?;
        let Custody::Reserved { origin, destination, sequence } = lot.custody else { return Err(FreightError::StaleShipment) };
        if lot.grams > carrier.0 {
            return Err(FreightError::Capacity);
        }
        let due_tick = self.due_after(travel_ticks)?;
        let depot = self.depot_mut(origin)?;
        depot.reserved -= lot.grams;
        depot.on_hand -= lot.grams;
        carrier.0 -= lot.grams;
        self.set_custody(lot.id, Custody::InTransit { origin, destination, sequence, leg: 0, due_tick, lost_grams: 0 });
        Ok(())
    }

    /// Begin a new leg from the transport's current position and return its
    /// revision. The first dispatched leg is zero. Rerouting preserves custody,
    /// cargo age and the ticket. An obsolete leg cannot be rerouted again.
    pub fn reroute(
        &mut self, ticket: ShipmentTicket, expected_leg: u64, destination: u64, travel_ticks: u64,
    ) -> Result<u64, FreightError> {
        let lot = self.shipment_lot(ticket)?;
        let Custody::InTransit { origin, sequence, leg, lost_grams, .. } = lot.custody else { return Err(FreightError::StaleShipment) };
        if leg != expected_leg {
            return Err(FreightError::StaleShipment);
        }
        self.depot(destination)?;
        let due_tick = self.due_after(travel_ticks)?;
        let leg = leg.checked_add(1).ok_or(FreightError::InvalidState)?;
        self.set_custody(lot.id, Custody::InTransit { origin, destination, sequence, leg, due_tick, lost_grams });
        Ok(leg)
    }

    /// Post a cumulative loss for this shipment, including prior legs.
    /// Returns only the new debit. Repeating the total for an active shipment
    /// posts zero. A fully lost lot closes the shipment and its ticket.
    pub fn post_transit_loss(&mut self, ticket: ShipmentTicket, cumulative_grams: u64) -> Result<u64, FreightError> {
        let lot = self.shipment_lot(ticket)?;
        let Custody::InTransit { origin, destination, sequence, leg, due_tick, lost_grams } = lot.custody else {
            return Err(FreightError::StaleShipment);
        };
        let grams = cumulative_grams.checked_sub(lost_grams).ok_or(FreightError::Loss)?;
        if grams > lot.grams {
            return Err(FreightError::Loss);
        }
        if grams == lot.grams {
            self.remove(lot);
        } else {
            let live = self.lots.get_mut(&lot.id).unwrap();
            live.grams -= grams;
            live.custody = Custody::InTransit { origin, destination, sequence, leg, due_tick, lost_grams: cumulative_grams };
        }
        Ok(grams)
    }

    /// Unload the whole surviving lot when due and space is available. If the
    /// depot is full, the cargo stays in transit with its original expiry.
    pub fn arrive(&mut self, ticket: ShipmentTicket, expected_leg: u64) -> Result<u64, FreightError> {
        let lot = self.shipment_lot(ticket)?;
        let Custody::InTransit { destination, leg, due_tick, .. } = lot.custody else { return Err(FreightError::StaleShipment) };
        if leg != expected_leg {
            return Err(FreightError::StaleShipment);
        }
        if due_tick > self.now_tick {
            return Err(FreightError::TooEarly);
        }
        self.credit_depot(destination, lot.grams)?;
        self.set_custody(lot.id, Custody::Depot(destination));
        Ok(lot.grams)
    }

    /// Remove an available lot for locally committed processing or consumption.
    pub fn take_lot(&mut self, lot_id: u64, depot: u64) -> Result<CargoLot, FreightError> {
        let lot = self.lot(lot_id).ok_or(FreightError::NotAvailable)?;
        if lot.custody != Custody::Depot(depot) {
            return Err(FreightError::NotAvailable);
        }
        self.remove(lot);
        Ok(lot)
    }

    fn check_shipment(&self, origin: u64, destination: u64, sequence: u64, active: &mut BTreeSet<u64>) -> Result<(), FreightError> {
        self.depot(origin)?;
        self.depot(destination)?;
        if sequence == 0 || sequence >= self.next_shipment_id || !active.insert(sequence) {
            return Err(FreightError::InvalidState);
        }
        Ok(())
    }

    fn due_after(&self, travel_ticks: u64) -> Result<u64, FreightError> {
        if travel_ticks == 0 {
            return Err(FreightError::Time);
        }
        self.now_tick.checked_add(travel_ticks).ok_or(FreightError::Time)
    }

    fn shipment_lot(&self, ticket: ShipmentTicket) -> Result<CargoLot, FreightError> {
        let lot = self.lot(ticket.lot_id).ok_or(FreightError::StaleShipment)?;
        match lot.custody {
            Custody::Reserved { sequence, .. } | Custody::InTransit { sequence, .. }
                if sequence == ticket.sequence => Ok(lot),
            _ => Err(FreightError::StaleShipment),
        }
    }

    fn set_custody(&mut self, id: u64, custody: Custody) {
        self.lots.get_mut(&id).unwrap().custody = custody;
    }

    fn remove(&mut self, lot: CargoLot) {
        match lot.custody {
            Custody::Depot(id) => self.depots.get_mut(&id).unwrap().on_hand -= lot.grams,
            Custody::Reserved { origin, .. } => {
                let depot = self.depots.get_mut(&origin).unwrap();
                depot.on_hand -= lot.grams;
                depot.reserved -= lot.grams;
            }
            Custody::InTransit { .. } => {}
        }
        if let Some(deadline) = lot.expires_at_tick {
            self.expiries.remove(&(deadline, lot.id));
        }
        self.lots.remove(&lot.id);
    }

    fn depot(&self, id: u64) -> Result<&Depot, FreightError> {
        self.depots.get(&id).ok_or(FreightError::UnknownDepot)
    }

    fn depot_mut(&mut self, id: u64) -> Result<&mut Depot, FreightError> {
        self.depots.get_mut(&id).ok_or(FreightError::UnknownDepot)
    }

    fn credit_depot(&mut self, id: u64, grams: u64) -> Result<(), FreightError> {
        let depot = self.depot_mut(id)?;
        if grams > depot.capacity - depot.on_hand {
            return Err(FreightError::Capacity);
        }
        depot.on_hand += grams;
        Ok(())
    }
}
