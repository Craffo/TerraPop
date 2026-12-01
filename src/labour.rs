//! Account for a crew's work inside one explicitly scheduled window.

use std::{error::Error, fmt};

/// A single, non-overlapping worker group and its shared remaining time.
/// Capability identifiers are defined by the caller. A crew with several
/// capabilities still has one time budget.
#[derive(Clone, Debug)]
pub struct CrewWindow<'a> {
    available_worker_hours: f64,
    capabilities: &'a [u32],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkOrder {
    pub capability: u32,
    /// Calendar, site access and weather checks resolved by the caller.
    pub window_open: bool,
    /// Total person-hours that can be assigned to this operation in the window.
    pub max_worker_hours: f64,
    /// Outstanding task demand, measured in productive person-hours.
    pub remaining_productive_hours: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorkReceipt {
    pub productive_worker_hours: f64,
    pub travel_worker_hours: f64,
    pub maintenance_worker_hours: f64,
    pub interrupted_worker_hours: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkBlock {
    Complete,
    WindowClosed,
    Incompatible,
    NoCrew,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkError {
    Crew,
    Order,
    Receipt,
}

impl fmt::Display for WorkError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Crew => "invalid workforce, participation or scheduled time",
            Self::Order => "work order hours must be finite and nonnegative",
            Self::Receipt => "work receipt exceeds the assignment or productive demand",
        })
    }
}

impl Error for WorkError {}

/// Borrow the shared budget while the host resolves actual outcomes.
/// Dropping a reservation leaves the hours available. Settle even an
/// interrupted assignment if the crew spent time on it.
#[derive(Debug)]
pub struct WorkReservation<'a> {
    available_worker_hours: &'a mut f64,
    assigned_worker_hours: f64,
    remaining_productive_hours: f64,
    block: Option<WorkBlock>,
}

impl<'a> CrewWindow<'a> {
    /// Start with workers eligible under the caller's population and scenario
    /// policy. Counts can be expected cohort counts. Each person belongs to
    /// at most one crew for an overlapping interval.
    pub fn new(
        potential_workers: f64,
        participation: f64,
        scheduled_hours_per_worker: f64,
        capabilities: &'a [u32],
    ) -> Result<Self, WorkError> {
        if !nonnegative(potential_workers)
            || !(0.0..=1.0).contains(&participation)
            || !nonnegative(scheduled_hours_per_worker)
        {
            return Err(WorkError::Crew);
        }
        let available_worker_hours = (potential_workers * participation) * scheduled_hours_per_worker;
        if !available_worker_hours.is_finite() {
            return Err(WorkError::Crew);
        }
        Ok(Self { available_worker_hours, capabilities })
    }

    pub fn available_worker_hours(&self) -> f64 {
        self.available_worker_hours
    }

    /// Reserve an assignment in caller-chosen priority order. The reservation
    /// includes any overhead and can outlast the remaining productive demand.
    pub fn reserve(&mut self, order: WorkOrder) -> Result<WorkReservation<'_>, WorkError> {
        if !nonnegative(order.max_worker_hours) || !nonnegative(order.remaining_productive_hours) {
            return Err(WorkError::Order);
        }
        let block = if order.remaining_productive_hours == 0.0 {
            Some(WorkBlock::Complete)
        } else if !order.window_open || order.max_worker_hours == 0.0 {
            Some(WorkBlock::WindowClosed)
        } else if !self.capabilities.contains(&order.capability) {
            Some(WorkBlock::Incompatible)
        } else if self.available_worker_hours == 0.0 {
            Some(WorkBlock::NoCrew)
        } else {
            None
        };
        let assigned_worker_hours = if block.is_none() {
            self.available_worker_hours.min(order.max_worker_hours)
        } else {
            0.0
        };
        Ok(WorkReservation {
            available_worker_hours: &mut self.available_worker_hours,
            assigned_worker_hours,
            remaining_productive_hours: order.remaining_productive_hours,
            block,
        })
    }
}

impl WorkReservation<'_> {
    pub fn assigned_worker_hours(&self) -> f64 {
        self.assigned_worker_hours
    }

    pub fn block(&self) -> Option<WorkBlock> {
        self.block
    }

    /// Debit only the verified receipt. The host tracks task progress and
    /// receipt identity across assignments. An error leaves the time intact.
    /// Allow a single representable rounding step at a positive limit and
    /// cap the debit at the assigned hours.
    pub fn settle(self, receipt: WorkReceipt) -> Result<(), WorkError> {
        let hours = [
            receipt.productive_worker_hours,
            receipt.travel_worker_hours,
            receipt.maintenance_worker_hours,
            receipt.interrupted_worker_hours,
        ];
        let spent = hours.iter().sum::<f64>();
        if !hours.into_iter().all(nonnegative)
            || !spent.is_finite()
            || exceeds(spent, self.assigned_worker_hours)
            || exceeds(receipt.productive_worker_hours, self.remaining_productive_hours)
        {
            return Err(WorkError::Receipt);
        }
        *self.available_worker_hours -= spent.min(self.assigned_worker_hours);
        Ok(())
    }
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn exceeds(actual: f64, limit: f64) -> bool {
    actual > limit && (limit == 0.0 || actual > limit.next_up())
}
