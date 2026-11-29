//! Headless resource-ownership demonstration, not a separation/physics model.
use shadow_sim_core::{Model, Resources, Scheduler, Simulation};
use std::collections::BTreeMap;
#[derive(Clone, Debug, PartialEq)]
struct Airport {
    runway: Resources,
    aircraft: BTreeMap<String, Phase>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Holding,
    Departing,
    Airborne,
}
#[derive(Clone, Debug, PartialEq)]
enum Action {
    ClearTakeoff(String),
    Vacate(String),
}
struct Tower;
impl Model for Tower {
    type State = Airport;
    type Action = Action;
    type Event = String;
    type Error = String;
    fn transition(
        state: &Airport,
        _: u64,
        action: &Action,
    ) -> Result<(Airport, Vec<String>), String> {
        let mut next = state.clone();
        let (id, required, phase) = match action {
            Action::ClearTakeoff(id) => (id, Phase::Holding, Phase::Departing),
            Action::Vacate(id) => (id, Phase::Departing, Phase::Airborne),
        };
        if next.aircraft.get(id) != Some(&required) {
            return Err("aircraft not eligible".into());
        }
        match action {
            Action::ClearTakeoff(_) => next.runway.acquire("10L", id),
            Action::Vacate(_) => next.runway.release("10L", id),
        }
        .map_err(|e| format!("{e:?}"))?;
        next.aircraft.insert(id.clone(), phase);
        Ok((next, vec![format!("{id}: {phase:?}")]))
    }
}
fn main() {
    let initial = Simulation::new(Airport {
        runway: Resources::new(["10L"]),
        aircraft: ["TEST1", "TEST2"]
            .into_iter()
            .map(|id| (id.into(), Phase::Holding))
            .collect(),
    });
    let mut sim = initial.clone();
    let mut queue = Scheduler::default();
    for (tick, action) in [
        (0, Action::ClearTakeoff("TEST1".into())),
        (0, Action::ClearTakeoff("TEST2".into())),
        (30, Action::Vacate("TEST1".into())),
        (30, Action::ClearTakeoff("TEST2".into())),
        (60, Action::Vacate("TEST2".into())),
    ] {
        queue.schedule(tick, action).unwrap();
    }
    let mut records = Vec::new();
    let mut rejected = 0;
    for (tick, action) in queue {
        match sim.propose::<Tower>(tick, action) {
            Ok((next, record)) => {
                println!("tick {tick}: {:?}", record.events);
                records.push(record);
                sim = next;
            }
            Err(error) => {
                rejected += 1;
                println!("tick {tick}: rejected {error:?}");
            }
        }
    }
    assert_eq!(rejected, 1);
    assert!(sim
        .state()
        .aircraft
        .values()
        .all(|phase| *phase == Phase::Airborne));
    assert_eq!(sim.state().runway.owner("10L"), Ok(None));
    let replay = records.iter().fold(initial, |state, record| {
        state.replay::<Tower>(record).unwrap()
    });
    assert_eq!(replay, sim);
}

#[test]
fn scenario_completes_and_replays() {
    main();
}
