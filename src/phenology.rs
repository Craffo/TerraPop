//! Crop development stages driven by caller-supplied daily mean air temperature.

use std::{collections::BTreeSet, error::Error, fmt};

pub const MODEL_VERSION: u16 = 1;
pub const TIMELINE_MODEL_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalParameters {
    pub base_celsius: f64,
    /// Optional cap on the daily mean, supplied by the selected formulation.
    pub ceiling_celsius: Option<f64>,
    pub target_celsius_days: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DailyMean {
    /// The caller's contiguous day index, with the same epoch used for the stage.
    pub day: u32,
    pub mean_celsius: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalSnapshot {
    pub model_version: u16,
    pub parameters: ThermalParameters,
    pub first_day: u32,
    pub next_day: u32,
    pub accumulated_celsius_days: f64,
    pub reached_on: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalStep {
    pub credited_celsius_days: f64,
    pub reached_now: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalForecast<'a> {
    pub origin: ThermalSnapshot,
    pub projection: ThermalSnapshot,
    pub forcing: &'a [DailyMean],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThermalError {
    Parameters,
    Snapshot,
    UnexpectedDay { expected: u32, provided: u32 },
    Temperature,
    Overflow,
}

impl fmt::Display for ThermalError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parameters => out.write_str("invalid thermal thresholds or stage requirement"),
            Self::Snapshot => out.write_str("invalid or unsupported thermal snapshot"),
            Self::UnexpectedDay { expected, provided } => {
                write!(out, "expected day {expected}, received day {provided}")
            }
            Self::Temperature => out.write_str("daily mean temperature must be finite"),
            Self::Overflow => out.write_str("thermal time or day index cannot advance"),
        }
    }
}

impl Error for ThermalError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalClock(ThermalSnapshot);

impl ThermalClock {
    pub fn new(parameters: ThermalParameters, first_day: u32) -> Result<Self, ThermalError> {
        Self::restore(ThermalSnapshot {
            model_version: MODEL_VERSION,
            parameters,
            first_day,
            next_day: first_day,
            accumulated_celsius_days: 0.0,
            reached_on: None,
        })
    }

    pub fn restore(snapshot: ThermalSnapshot) -> Result<Self, ThermalError> {
        let parameters = snapshot.parameters;
        if !parameters.base_celsius.is_finite()
            || parameters.ceiling_celsius.is_some_and(|ceiling| {
                let span = ceiling - parameters.base_celsius;
                !span.is_finite() || span <= 0.0
            })
            || !parameters.target_celsius_days.is_finite()
            || parameters.target_celsius_days <= 0.0
        {
            return Err(ThermalError::Parameters);
        }
        let total = snapshot.accumulated_celsius_days;
        if snapshot.model_version != MODEL_VERSION
            || !total.is_finite()
            || total < 0.0
            || snapshot.next_day < snapshot.first_day
            || (snapshot.next_day == snapshot.first_day && total != 0.0)
            || snapshot.reached_on.is_some() != (total >= parameters.target_celsius_days)
            || snapshot.reached_on.is_some_and(|day| {
                !(snapshot.first_day..snapshot.next_day).contains(&day)
            })
        {
            return Err(ThermalError::Snapshot);
        }
        let accrued_days = snapshot.reached_on.map_or(snapshot.next_day - snapshot.first_day, |day| {
            day - snapshot.first_day + 1
        });
        if !possible_accrual(parameters, total, accrued_days) {
            return Err(ThermalError::Snapshot);
        }
        if snapshot.reached_on.is_some()
            && parameters.ceiling_celsius.is_some_and(|ceiling| {
                let maximum_daily_credit = ceiling - parameters.base_celsius;
                total > parameters.target_celsius_days.next_down() + maximum_daily_credit
            })
        {
            return Err(ThermalError::Snapshot);
        }
        Ok(Self(snapshot))
    }

    pub fn snapshot(&self) -> ThermalSnapshot {
        self.0
    }

    /// Accrue the positive difference between daily mean and base, with an
    /// optional cap on the mean, for an unfinished stage.
    /// The first threshold crossing takes effect at this day's close. Later days
    /// advance the clock while preserving the amount and date at crossing.
    pub fn advance(&mut self, weather: DailyMean) -> Result<ThermalStep, ThermalError> {
        let snapshot = self.0;
        if weather.day != snapshot.next_day {
            return Err(ThermalError::UnexpectedDay {
                expected: snapshot.next_day,
                provided: weather.day,
            });
        }
        if !weather.mean_celsius.is_finite() {
            return Err(ThermalError::Temperature);
        }
        let next_day = weather.day.checked_add(1).ok_or(ThermalError::Overflow)?;
        let parameters = snapshot.parameters;
        let credited = if snapshot.reached_on.is_some() {
            0.0
        } else {
            let mean = parameters.ceiling_celsius.map_or(weather.mean_celsius, |ceiling| {
                weather.mean_celsius.min(ceiling)
            });
            let above_base = mean - parameters.base_celsius;
            if !above_base.is_finite() {
                return Err(ThermalError::Overflow);
            }
            above_base.max(0.0)
        };
        let accumulated = snapshot.accumulated_celsius_days + credited;
        if !accumulated.is_finite() {
            return Err(ThermalError::Overflow);
        }
        let reached_now =
            snapshot.reached_on.is_none() && accumulated >= parameters.target_celsius_days;
        self.0 = ThermalSnapshot {
            next_day,
            accumulated_celsius_days: accumulated,
            reached_on: snapshot.reached_on.or(reached_now.then_some(weather.day)),
            ..snapshot
        };
        Ok(ThermalStep {
            credited_celsius_days: credited,
            reached_now,
        })
    }

    /// Advance a copy using the production step. The result retains its exact forcing.
    pub fn forecast<'a>(&self, forcing: &'a [DailyMean]) -> Result<ThermalForecast<'a>, ThermalError> {
        let mut branch = *self;
        for &day in forcing {
            branch.advance(day)?;
        }
        Ok(ThermalForecast {
            origin: self.snapshot(),
            projection: branch.snapshot(),
            forcing,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalTarget {
    /// Stable caller-defined stage ID. The order follows the thermal thresholds.
    pub stage_id: u32,
    pub cumulative_celsius_days: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalStageProgress {
    pub target: ThermalTarget,
    pub reached_on: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThermalTimelineSnapshot {
    pub model_version: u16,
    pub thermal: ThermalSnapshot,
    pub stages: Vec<ThermalStageProgress>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalTimelineStep<'a> {
    pub credited_celsius_days: f64,
    pub crossings: &'a [ThermalStageProgress],
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThermalTimelineForecast<'a> {
    pub origin: ThermalTimelineSnapshot,
    pub projection: ThermalTimelineSnapshot,
    pub forcing: &'a [DailyMean],
}

/// Observe several calibrated thresholds on the same thermal clock. All
/// stages share one declared biological start and one temperature formulation.
/// Multiple crossings on the same day share its closing date.
#[derive(Clone, Debug, PartialEq)]
pub struct ThermalTimeline {
    clock: ThermalClock,
    stages: Vec<ThermalStageProgress>,
    next_stage: usize,
}

impl ThermalTimeline {
    pub fn new(
        base_celsius: f64, ceiling_celsius: Option<f64>, first_day: u32, targets: &[ThermalTarget],
    ) -> Result<Self, ThermalError> {
        let last = targets.last().ok_or(ThermalError::Parameters)?;
        let clock = ThermalClock::new(ThermalParameters {
            base_celsius, ceiling_celsius, target_celsius_days: last.cumulative_celsius_days,
        }, first_day)?;
        Self::restore(ThermalTimelineSnapshot {
            model_version: TIMELINE_MODEL_VERSION,
            thermal: clock.snapshot(),
            stages: targets.iter().map(|&target| ThermalStageProgress { target, reached_on: None }).collect(),
        })
    }

    pub fn restore(snapshot: ThermalTimelineSnapshot) -> Result<Self, ThermalError> {
        let thermal = snapshot.thermal;
        let last = snapshot.stages.last().ok_or(ThermalError::Snapshot)?;
        if snapshot.model_version != TIMELINE_MODEL_VERSION
            || last.target.cumulative_celsius_days != thermal.parameters.target_celsius_days
            || last.reached_on != thermal.reached_on
        {
            return Err(ThermalError::Snapshot);
        }
        let clock = ThermalClock::restore(thermal)?;
        let mut ids = BTreeSet::new();
        let mut lower_threshold = 0.0;
        let mut previous_day = thermal.first_day;
        let mut next_stage = 0;
        let daily_cap = thermal.parameters.ceiling_celsius
            .map(|ceiling| ceiling - thermal.parameters.base_celsius);
        let mut upper_at_crossing = None;
        for stage in &snapshot.stages {
            let threshold = stage.target.cumulative_celsius_days;
            if !ids.insert(stage.target.stage_id) || !threshold.is_finite() || threshold <= lower_threshold
                || stage.reached_on.is_some() != (thermal.accumulated_celsius_days >= threshold)
            {
                return Err(ThermalError::Snapshot);
            }
            lower_threshold = threshold;
            if let Some(day) = stage.reached_on {
                if !(previous_day..thermal.next_day).contains(&day) {
                    return Err(ThermalError::Snapshot);
                }
                if let Some(cap) = daily_cap {
                    // This stage had not reached its threshold before the crossing day.
                    let by_date = match upper_at_crossing {
                        Some(previous_upper) => {
                            capped_accrual_bound(previous_upper, cap, day - previous_day)
                        }
                        None => capped_accrual_bound(0.0, cap, day - thermal.first_day + 1),
                    };
                    let upper = (threshold.next_down() + cap).min(by_date);
                    if threshold > upper {
                        return Err(ThermalError::Snapshot);
                    }
                    upper_at_crossing = Some(upper);
                }
                previous_day = day;
                next_stage += 1;
            }
        }
        if let (Some(cap), Some(upper)) = (daily_cap, upper_at_crossing) {
            let final_day = thermal.reached_on.unwrap_or(thermal.next_day - 1);
            if thermal.accumulated_celsius_days
                > capped_accrual_bound(upper, cap, final_day - previous_day)
            {
                return Err(ThermalError::Snapshot);
            }
        }
        Ok(Self { clock, stages: snapshot.stages, next_stage })
    }

    pub fn snapshot(&self) -> ThermalTimelineSnapshot {
        ThermalTimelineSnapshot {
            model_version: TIMELINE_MODEL_VERSION,
            thermal: self.clock.snapshot(),
            stages: self.stages.clone(),
        }
    }

    /// Current stage progress in threshold order, without copying the timeline.
    pub fn stages(&self) -> &[ThermalStageProgress] {
        &self.stages
    }

    /// Advance the shared clock once and report newly crossed stages in
    /// threshold order without allocating a separate event list.
    pub fn advance(&mut self, weather: DailyMean) -> Result<ThermalTimelineStep<'_>, ThermalError> {
        let step = self.clock.advance(weather)?;
        let total = self.clock.snapshot().accumulated_celsius_days;
        let first = self.next_stage;
        for stage in &mut self.stages[first..] {
            if stage.target.cumulative_celsius_days > total {
                break;
            }
            stage.reached_on = Some(weather.day);
            self.next_stage += 1;
        }
        Ok(ThermalTimelineStep { credited_celsius_days: step.credited_celsius_days, crossings: &self.stages[first..self.next_stage] })
    }

    pub fn forecast<'a>(&self, forcing: &'a [DailyMean]) -> Result<ThermalTimelineForecast<'a>, ThermalError> {
        let mut branch = self.clone();
        for &day in forcing {
            branch.advance(day)?;
        }
        Ok(ThermalTimelineForecast {
            origin: self.snapshot(), projection: branch.snapshot(), forcing,
        })
    }
}

fn capped_accrual_bound(opening: f64, daily_cap: f64, days: u32) -> f64 {
    match days {
        0 => opening,
        1 => opening + daily_cap,
        _ => {
            // An upper bound for sequential binary64 additions over a gap.
            // For a u32 day count, n·epsilon exceeds the cumulative rounding bound.
            let count = f64::from(days);
            let subtotal = opening + daily_cap * count;
            (subtotal + subtotal * (count * f64::EPSILON)).next_up()
        }
    }
}

fn possible_accrual(parameters: ThermalParameters, total: f64, elapsed_days: u32) -> bool {
    parameters.ceiling_celsius.is_none_or(|ceiling| {
        total <= capped_accrual_bound(0.0, ceiling - parameters.base_celsius, elapsed_days)
    })
}
