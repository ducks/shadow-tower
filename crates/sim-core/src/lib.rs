#![doc = include_str!("../README.md")]
//! Small, synchronous building blocks for deterministic simulations.
//!
//! Implement [`Model`], supply logical ticks and actions, then persist the record
//! returned by [`Simulation::propose`] before replacing the current simulation.
//! No wall clock, executor, storage backend, or domain vocabulary is required.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A domain chooses its tick duration; the core never reads wall time.
pub type Tick = u64;

/// Domain logic receives immutable state and returns a replacement plus events.
/// Implementations must be deterministic and free of external side effects.
/// Put random-generator state and configuration in `State` for reproducible runs.
pub trait Model {
    type State: Clone + PartialEq;
    type Action: Clone + PartialEq;
    type Event: Clone + PartialEq;
    type Error;
    fn transition(
        state: &Self::State,
        tick: Tick,
        action: &Self::Action,
    ) -> TransitionResult<Self::State, Self::Event, Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Simulation<S> {
    state: S,
    tick: Tick,
    revision: u64,
}

/// Accepted action and ordered domain events. Replay requires the same model,
/// initial state, configuration, and run identity (managed by the host).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record<A, E> {
    pub version: u8,
    pub revision: u64,
    pub tick: Tick,
    pub action: A,
    pub events: Vec<E>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error<E> {
    StaleTick,
    RevisionOverflow,
    Domain(E),
    ReplayMismatch,
}

pub type TransitionResult<S, E, R> = Result<(S, Vec<E>), R>;
pub type Proposal<S, A, E> = (Simulation<S>, Record<A, E>);
pub type ProposalResult<M> = Result<
    Proposal<<M as Model>::State, <M as Model>::Action, <M as Model>::Event>,
    Error<<M as Model>::Error>,
>;

impl<S: Clone + PartialEq> Simulation<S> {
    pub fn new(state: S) -> Self {
        Self {
            state,
            tick: 0,
            revision: 0,
        }
    }
    pub fn state(&self) -> &S {
        &self.state
    }
    pub fn tick(&self) -> Tick {
        self.tick
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Pure proposal: neither acceptance nor rejection changes `self`.
    /// Serialize proposal, persistence, and replacement under one host lock.
    /// A returned replacement is only valid for the snapshot it came from.
    pub fn propose<M: Model<State = S>>(&self, tick: Tick, action: M::Action) -> ProposalResult<M> {
        if tick < self.tick {
            return Err(Error::StaleTick);
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(Error::RevisionOverflow)?;
        let (state, events) = M::transition(&self.state, tick, &action).map_err(Error::Domain)?;
        Ok((
            Self {
                state,
                tick,
                revision,
            },
            Record {
                version: 1,
                revision,
                tick,
                action,
                events,
            },
        ))
    }

    /// Recompute an accepted record and verify its sequence and emitted events.
    /// Rejected attempts are not accepted records; log them separately if needed.
    pub fn replay<M: Model<State = S>>(
        &self,
        record: &Record<M::Action, M::Event>,
    ) -> Result<Self, Error<M::Error>> {
        let (next, expected) = self.propose::<M>(record.tick, record.action.clone())?;
        if &expected != record {
            return Err(Error::ReplayMismatch);
        }
        Ok(next)
    }
}

/// Exclusive resources with explicit registration and ownership. Include this
/// in model state; mutate a cloned state so a failed batch remains atomic.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resources(BTreeMap<String, Option<String>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceError {
    Unknown(String),
    Busy { resource: String, owner: String },
    NotOwner(String),
}
impl Resources {
    pub fn new(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self(names.into_iter().map(|name| (name.into(), None)).collect())
    }
    pub fn owner(&self, resource: &str) -> Result<Option<&str>, ResourceError> {
        self.0
            .get(resource)
            .map(|v| v.as_deref())
            .ok_or_else(|| ResourceError::Unknown(resource.into()))
    }
    pub fn acquire(&mut self, resource: &str, owner: &str) -> Result<(), ResourceError> {
        let slot = self
            .0
            .get_mut(resource)
            .ok_or_else(|| ResourceError::Unknown(resource.into()))?;
        if let Some(current) = slot {
            return Err(ResourceError::Busy {
                resource: resource.into(),
                owner: current.clone(),
            });
        }
        *slot = Some(owner.into());
        Ok(())
    }
    pub fn release(&mut self, resource: &str, owner: &str) -> Result<(), ResourceError> {
        let slot = self
            .0
            .get_mut(resource)
            .ok_or_else(|| ResourceError::Unknown(resource.into()))?;
        if slot.as_deref() != Some(owner) {
            return Err(ResourceError::NotOwner(resource.into()));
        }
        *slot = None;
        Ok(())
    }
}

/// Stable FIFO ordering for actions at the same tick. The host decides whether
/// a rejected action is retried and when to advance its simulation.
#[derive(Clone, Debug)]
pub struct Scheduler<A> {
    actions: BTreeMap<(Tick, u64), A>,
    sequence: u64,
    cursor: Tick,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleError {
    PastTick,
    SequenceOverflow,
}
impl<A> Default for Scheduler<A> {
    fn default() -> Self {
        Self {
            actions: BTreeMap::new(),
            sequence: 0,
            cursor: 0,
        }
    }
}
impl<A> Scheduler<A> {
    pub fn schedule(&mut self, tick: Tick, action: A) -> Result<(), ScheduleError> {
        if tick < self.cursor {
            return Err(ScheduleError::PastTick);
        }
        let next = self
            .sequence
            .checked_add(1)
            .ok_or(ScheduleError::SequenceOverflow)?;
        self.actions.insert((tick, self.sequence), action);
        self.sequence = next;
        Ok(())
    }
}
impl<A> Iterator for Scheduler<A> {
    type Item = (Tick, A);
    fn next(&mut self) -> Option<Self::Item> {
        let ((tick, _), action) = self.actions.pop_first()?;
        self.cursor = tick;
        Some((tick, action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Noop;
    impl Model for Noop {
        type State = ();
        type Action = ();
        type Event = ();
        type Error = ();
        fn transition(_: &(), _: Tick, _: &()) -> Result<((), Vec<()>), ()> {
            Ok(((), vec![]))
        }
    }
    #[test]
    fn counters_reject_overflow() {
        let sim = Simulation {
            state: (),
            tick: 0,
            revision: u64::MAX,
        };
        assert_eq!(sim.propose::<Noop>(0, ()), Err(Error::RevisionOverflow));
        let mut queue = Scheduler {
            actions: BTreeMap::new(),
            cursor: 0,
            sequence: u64::MAX,
        };
        assert_eq!(queue.schedule(0, ()), Err(ScheduleError::SequenceOverflow));
        assert_eq!(queue.next(), None);
    }
}
