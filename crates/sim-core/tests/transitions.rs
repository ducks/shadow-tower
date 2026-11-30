use shadow_sim_core::*;
struct Allocation;
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Acquire(&'static str, &'static str),
    Release(&'static str, &'static str),
    Batch,
}
impl Model for Allocation {
    type State = Resources;
    type Action = Action;
    type Event = String;
    type Error = ResourceError;
    fn transition(
        state: &Resources,
        _: Tick,
        action: &Action,
    ) -> Result<(Resources, Vec<String>), ResourceError> {
        let mut next = state.clone();
        match action {
            Action::Acquire(resource, owner) => next.acquire(resource, owner)?,
            Action::Release(resource, owner) => next.release(resource, owner)?,
            Action::Batch => {
                next.acquire("one", "a")?;
                next.acquire("missing", "a")?;
            }
        }
        Ok((next, vec![format!("{action:?}")]))
    }
}
#[test]
fn contention_wrong_owner_and_failed_batch_preserve_snapshot() {
    let initial = Simulation::new(Resources::new(["one"]));
    assert!(initial.propose::<Allocation>(0, Action::Batch).is_err());
    assert_eq!(initial.state().owner("one"), Ok(None));
    let (held, _) = initial
        .propose::<Allocation>(3, Action::Acquire("one", "a"))
        .unwrap();
    assert_eq!(initial.revision(), 0); // An unpersisted proposal has no effect.
    for action in [
        Action::Acquire("one", "b"),
        Action::Acquire("one", "a"),
        Action::Release("one", "b"),
    ] {
        assert!(held.propose::<Allocation>(3, action).is_err());
    }
    assert_eq!(held.state().owner("one"), Ok(Some("a")));
    assert_eq!(held.revision(), 1);
    assert!(matches!(
        held.propose::<Allocation>(2, Action::Release("one", "a")),
        Err(Error::StaleTick)
    ));
    let (free, _) = held
        .propose::<Allocation>(4, Action::Release("one", "a"))
        .unwrap();
    assert_eq!(free.state().owner("one"), Ok(None));
}
#[test]
fn replay_checks_order_version_and_events() {
    let initial = Simulation::new(Resources::new(["one"]));
    let (held, first) = initial
        .propose::<Allocation>(2, Action::Acquire("one", "a"))
        .unwrap();
    let (done, second) = held
        .propose::<Allocation>(4, Action::Release("one", "a"))
        .unwrap();
    assert_eq!(
        initial
            .replay::<Allocation>(&first)
            .unwrap()
            .replay::<Allocation>(&second)
            .unwrap(),
        done
    );
    assert!(initial.replay::<Allocation>(&second).is_err());
    assert!(held.replay::<Allocation>(&first).is_err());
    for changed in 0..3 {
        let mut bad = first.clone();
        match changed {
            0 => bad.version += 1,
            1 => bad.revision += 1,
            _ => bad.events.clear(),
        }
        assert_eq!(
            initial.replay::<Allocation>(&bad),
            Err(Error::ReplayMismatch)
        );
    }
    assert_eq!(initial.revision(), 0);
}
#[test]
fn scheduling_orders_ticks_and_preserves_fifo_ties() {
    let mut queue = Scheduler::default();
    queue.schedule(10, "later").unwrap();
    queue.schedule(2, "first").unwrap();
    queue.schedule(2, "second").unwrap();
    assert_eq!(queue.next(), Some((2, "first")));
    assert_eq!(queue.schedule(1, "past"), Err(ScheduleError::PastTick));
    queue.schedule(2, "third").unwrap();
    assert_eq!(
        queue.collect::<Vec<_>>(),
        vec![(2, "second"), (2, "third"), (10, "later")]
    );
}
