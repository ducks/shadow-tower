//! Deterministic departure timing and action transitions.
//!
//! This kernel has no clock, model, storage, or web dependencies. The caller
//! supplies simulation ticks and persists accepted transitions before applying
//! them to the live world.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DepartureState {
    cleared_at: Option<u64>,
    last_tick: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepartureAction {
    GrantTakeoffClearance,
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
    AlreadyCleared,
    StaleTick,
    InvalidStep,
    TimeOverflow,
}

impl DepartureState {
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
        match action {
            DepartureAction::GrantTakeoffClearance if self.is_cleared() => {
                Err(Rejection::AlreadyCleared)
            }
            DepartureAction::GrantTakeoffClearance => Ok((
                Self {
                    cleared_at: Some(tick),
                    last_tick: self.last_tick,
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
}
