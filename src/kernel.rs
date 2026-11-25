//! Deterministic departure timing and action transitions.
//!
//! This kernel has no clock, model, storage, or web dependencies. The caller
//! supplies simulation ticks and persists accepted transitions before applying
//! them to the live world.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DepartureState {
    release_tick: u64,
    ready_tick: u64,
    cleared_at: Option<u64>,
    last_tick: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepartureAction {
    GrantTakeoffClearance,
}

/// Versioned accepted action for reconstructing departure timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecordedAction {
    pub version: u8,
    pub tick: u64,
    pub action: DepartureAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepartureEvent {
    TakeoffClearanceAccepted {
        tick: u64,
    },
    Stepped {
        tick: u64,
        elapsed_seconds: u64,
        cleared: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    NotScheduled,
    TaxiInProgress,
    MissingTaxiRoute,
    AlreadyCleared,
    StaleTick,
    InvalidStep,
    TimeOverflow,
}

impl DepartureState {
    /// A flight is eligible to depart at or after this simulation tick.
    pub fn scheduled(release_tick: u64) -> Self {
        Self {
            release_tick,
            ready_tick: release_tick,
            ..Self::default()
        }
    }
    pub fn with_ready_tick(release_tick: u64, ready_tick: u64) -> Option<Self> {
        (ready_tick >= release_tick).then_some(Self {
            release_tick,
            ready_tick,
            ..Self::default()
        })
    }
    pub fn is_ready(self, tick: u64) -> bool {
        tick >= self.ready_tick
    }
    pub fn since_release(self, tick: u64, seconds_per_tick: u64) -> Result<u64, Rejection> {
        if !self.is_due(tick) {
            return Err(Rejection::NotScheduled);
        }
        (tick - self.release_tick)
            .checked_mul(seconds_per_tick)
            .ok_or(Rejection::TimeOverflow)
    }
    pub fn is_due(self, tick: u64) -> bool {
        tick >= self.release_tick
    }
    pub fn is_cleared(self) -> bool {
        self.cleared_at.is_some()
    }

    /// Compute a proposed action's result without mutating the current state.
    pub fn propose(
        self,
        tick: u64,
        action: DepartureAction,
    ) -> Result<(Self, DepartureEvent), Rejection> {
        if self.last_tick.is_some_and(|last| tick < last) {
            return Err(Rejection::StaleTick);
        }
        if !self.is_due(tick) {
            return Err(Rejection::NotScheduled);
        }
        if !self.is_ready(tick) {
            return Err(Rejection::TaxiInProgress);
        }
        match action {
            DepartureAction::GrantTakeoffClearance if self.is_cleared() => {
                Err(Rejection::AlreadyCleared)
            }
            DepartureAction::GrantTakeoffClearance => Ok((
                Self {
                    cleared_at: Some(tick),
                    last_tick: self.last_tick,
                    release_tick: self.release_tick,
                    ready_tick: self.ready_tick,
                },
                DepartureEvent::TakeoffClearanceAccepted { tick },
            )),
        }
    }

    /// Advance to an explicit tick and calculate elapsed scenario seconds.
    /// Returning a new state allows the caller to commit it only after storage succeeds.
    pub fn step(
        self,
        tick: u64,
        seconds_per_tick: u64,
    ) -> Result<(Self, DepartureEvent), Rejection> {
        if seconds_per_tick == 0 {
            return Err(Rejection::InvalidStep);
        }
        if self.last_tick.is_some_and(|last| tick < last)
            || self.cleared_at.is_some_and(|start| tick < start)
        {
            return Err(Rejection::StaleTick);
        }
        let elapsed_seconds = match self.cleared_at {
            Some(start) => (tick - start)
                .checked_mul(seconds_per_tick)
                .ok_or(Rejection::TimeOverflow)?,
            None => 0,
        };
        Ok((
            Self {
                last_tick: Some(tick),
                ..self
            },
            DepartureEvent::Stepped {
                tick,
                elapsed_seconds,
                cleared: self.is_cleared(),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheduled_departure_cannot_be_cleared_early() {
        let state = DepartureState::scheduled(5);
        assert!(!state.is_due(4));
        assert_eq!(
            state.propose(4, DepartureAction::GrantTakeoffClearance),
            Err(Rejection::NotScheduled)
        );
        assert!(state.is_due(5));
        assert!(state
            .propose(5, DepartureAction::GrantTakeoffClearance)
            .unwrap()
            .0
            .is_cleared());
    }
    #[test]
    fn clearance_and_steps_are_deterministic() {
        let initial = DepartureState::default();
        let (held, event) = initial.step(7, 15).unwrap();
        assert_eq!(
            event,
            DepartureEvent::Stepped {
                tick: 7,
                elapsed_seconds: 0,
                cleared: false
            }
        );
        let (cleared, event) = held
            .propose(8, DepartureAction::GrantTakeoffClearance)
            .unwrap();
        assert_eq!(event, DepartureEvent::TakeoffClearanceAccepted { tick: 8 });
        let expected = cleared.step(10, 15).unwrap();
        assert_eq!(
            expected.1,
            DepartureEvent::Stepped {
                tick: 10,
                elapsed_seconds: 30,
                cleared: true
            }
        );
        assert_eq!(cleared.step(10, 15).unwrap(), expected);
        assert!(!initial.is_cleared());
    }
    #[test]
    fn rejected_actions_and_invalid_steps_do_not_change_state() {
        let state = DepartureState::default().step(10, 1).unwrap().0;
        assert_eq!(
            state.propose(9, DepartureAction::GrantTakeoffClearance),
            Err(Rejection::StaleTick)
        );
        assert_eq!(state.step(10, 0), Err(Rejection::InvalidStep));
        let cleared = state
            .propose(10, DepartureAction::GrantTakeoffClearance)
            .unwrap()
            .0;
        assert_eq!(
            cleared.propose(10, DepartureAction::GrantTakeoffClearance),
            Err(Rejection::AlreadyCleared)
        );
        assert_eq!(cleared.step(9, 1), Err(Rejection::StaleTick));
        assert_eq!(cleared.step(u64::MAX, 2), Err(Rejection::TimeOverflow));
        assert!(cleared.is_cleared());
    }
    #[test]
    fn recorded_action_roundtrips_and_reconstructs_timing() {
        let action = RecordedAction {
            version: 1,
            tick: 8,
            action: DepartureAction::GrantTakeoffClearance,
        };
        let json = serde_json::to_string(&action).unwrap();
        let decoded: RecordedAction = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, action);
        let state = DepartureState::default()
            .propose(decoded.tick, decoded.action)
            .unwrap()
            .0;
        assert_eq!(
            state.step(10, 15).unwrap().1,
            DepartureEvent::Stepped {
                tick: 10,
                elapsed_seconds: 30,
                cleared: true
            }
        );
    }
}
