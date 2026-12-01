//! Bounded chronological event processing for caller-owned simulation state.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

const MODEL_VERSION: u32 = 1;

/// Earlier ticks and lower phases run first, then events in insertion order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct EventKey {
    pub tick: u64,
    pub phase: u16,
    pub sequence: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EventDraft<E> {
    pub tick: u64,
    pub phase: u16,
    pub payload: E,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduledEvent<E> {
    pub key: EventKey,
    pub payload: E,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventRef<'a, E> {
    pub key: EventKey,
    pub payload: &'a E,
}

/// A state change and follow-up events to accept together.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedEvent<E, U> {
    pub update: U,
    pub followups: Vec<EventDraft<E>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleError {
    Past,
    Capacity,
    SequenceExhausted,
    InvalidState,
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Past => "cannot schedule or advance behind the committed clock",
            Self::Capacity => "pending event limit exceeded",
            Self::SequenceExhausted => "event sequence exhausted",
            Self::InvalidState => "invalid or unsupported scheduler snapshot",
        })
    }
}

impl Error for ScheduleError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdvanceError<A> {
    Queue(ScheduleError),
    Prepare { key: EventKey, error: A },
}

impl<A: fmt::Display> fmt::Display for AdvanceError<A> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Queue(error) => error.fmt(out),
            Self::Prepare { key, error } => write!(
                out,
                "event {} at tick {}, phase {}: {error}",
                key.sequence, key.tick, key.phase
            ),
        }
    }
}

impl<A: Error + 'static> Error for AdvanceError<A> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Queue(error) => Some(error),
            Self::Prepare { error, .. } => Some(error),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdvanceProgress {
    pub events_processed: usize,
    /// There is still a queued event at or before the requested horizon.
    pub waiting_due_events: bool,
    /// Latest fully processed horizon, inclusive.
    pub settled_through: Option<u64>,
    pub paused: bool,
}

/// Persist together with the caller's domain state at the same commit boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduleSnapshot<E> {
    pub model_version: u32,
    pub max_pending_events: usize,
    pub paused: bool,
    pub settled_through: Option<u64>,
    pub last_committed: Option<EventKey>,
    pub next_sequence: u64,
    pub pending: Vec<ScheduledEvent<E>>,
}

pub struct Scheduler<E> {
    max_pending_events: usize,
    paused: bool,
    settled_through: Option<u64>,
    last_committed: Option<EventKey>,
    next_sequence: u64,
    pending: BTreeMap<EventKey, E>,
}

impl<E> Scheduler<E> {
    pub fn new(max_pending_events: usize) -> Self {
        Self {
            max_pending_events,
            paused: false,
            settled_through: None,
            last_committed: None,
            next_sequence: 1,
            pending: BTreeMap::new(),
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn schedule(&mut self, draft: EventDraft<E>) -> Result<EventKey, ScheduleError> {
        self.check_new_event(&draft, self.last_committed)?;
        self.check_new_batch(1, self.pending.len())?;
        Ok(self.insert(draft))
    }

    pub fn snapshot(&self) -> ScheduleSnapshot<E>
    where
        E: Clone,
    {
        ScheduleSnapshot {
            model_version: MODEL_VERSION,
            max_pending_events: self.max_pending_events,
            paused: self.paused,
            settled_through: self.settled_through,
            last_committed: self.last_committed,
            next_sequence: self.next_sequence,
            pending: self
                .pending
                .iter()
                .map(|(&key, payload)| ScheduledEvent {
                    key,
                    payload: payload.clone(),
                })
                .collect(),
        }
    }

    pub fn restore(snapshot: ScheduleSnapshot<E>) -> Result<Self, ScheduleError> {
        let valid_sequence =
            |key: EventKey| key.sequence > 0 && key.sequence < snapshot.next_sequence;
        if snapshot.model_version != MODEL_VERSION
            || snapshot.pending.len() > snapshot.max_pending_events
            || snapshot.next_sequence == 0
            || snapshot
                .last_committed
                .is_some_and(|key| !valid_sequence(key))
        {
            return Err(ScheduleError::InvalidState);
        }
        let mut sequences = BTreeSet::new();
        if let Some(key) = snapshot.last_committed {
            sequences.insert(key.sequence);
        }
        let mut pending = BTreeMap::new();
        for event in snapshot.pending {
            if !valid_sequence(event.key)
                || !sequences.insert(event.key.sequence)
                || snapshot.last_committed.is_some_and(|key| event.key <= key)
                || snapshot
                    .settled_through
                    .is_some_and(|tick| event.key.tick <= tick)
            {
                return Err(ScheduleError::InvalidState);
            }
            pending.insert(event.key, event.payload);
        }
        Ok(Self {
            max_pending_events: snapshot.max_pending_events,
            paused: snapshot.paused,
            settled_through: snapshot.settled_through,
            last_committed: snapshot.last_committed,
            next_sequence: snapshot.next_sequence,
            pending,
        })
    }

    /// Commit at most `max_events` events through `horizon`, including follow-ups.
    ///
    /// Preparation must leave live state untouched. Commit must be infallible
    /// and applies only after the queue accepts every follow-up. On error the
    /// current event stays queued and earlier commits from this call stand.
    /// Capture the domain state and scheduler snapshot together after a call.
    pub fn advance<S, U, A>(
        &mut self,
        horizon: u64,
        max_events: usize,
        live: &mut S,
        mut prepare: impl FnMut(&S, EventRef<'_, E>) -> Result<PreparedEvent<E, U>, A>,
        mut commit: impl FnMut(&mut S, U),
    ) -> Result<AdvanceProgress, AdvanceError<A>> {
        if self.settled_through.is_some_and(|tick| horizon < tick)
            || self.last_committed.is_some_and(|key| horizon < key.tick)
        {
            return Err(AdvanceError::Queue(ScheduleError::Past));
        }
        let mut events_processed = 0;
        while !self.paused && events_processed < max_events {
            let Some((&key, payload)) = self.pending.first_key_value() else {
                break;
            };
            if key.tick > horizon {
                break;
            }
            let transition = prepare(live, EventRef { key, payload })
                .map_err(|error| AdvanceError::Prepare { key, error })?;
            self.check_new_batch(transition.followups.len(), self.pending.len() - 1)
                .map_err(AdvanceError::Queue)?;
            for draft in &transition.followups {
                self.check_new_event(draft, Some(key))
                    .map_err(AdvanceError::Queue)?;
            }
            commit(live, transition.update);
            self.pending.remove(&key);
            self.last_committed = Some(key);
            for draft in transition.followups {
                self.insert(draft);
            }
            events_processed += 1;
        }
        let waiting_due_events = self
            .pending
            .first_key_value()
            .is_some_and(|(key, _)| key.tick <= horizon);
        if !self.paused && !waiting_due_events {
            self.settled_through = Some(horizon);
        }
        Ok(AdvanceProgress {
            events_processed,
            waiting_due_events,
            settled_through: self.settled_through,
            paused: self.paused,
        })
    }

    fn check_new_event(
        &self,
        draft: &EventDraft<E>,
        cursor: Option<EventKey>,
    ) -> Result<(), ScheduleError> {
        if self.settled_through.is_some_and(|tick| draft.tick <= tick)
            || cursor.is_some_and(|key| (draft.tick, draft.phase) < (key.tick, key.phase))
        {
            return Err(ScheduleError::Past);
        }
        Ok(())
    }

    fn check_new_batch(&self, count: usize, retained: usize) -> Result<(), ScheduleError> {
        if count > self.max_pending_events - retained {
            return Err(ScheduleError::Capacity);
        }
        let count = u64::try_from(count).map_err(|_| ScheduleError::SequenceExhausted)?;
        self.next_sequence
            .checked_add(count)
            .ok_or(ScheduleError::SequenceExhausted)?;
        Ok(())
    }

    fn insert(&mut self, draft: EventDraft<E>) -> EventKey {
        let key = EventKey {
            tick: draft.tick,
            phase: draft.phase,
            sequence: self.next_sequence,
        };
        self.next_sequence += 1;
        self.pending.insert(key, draft.payload);
        key
    }
}
