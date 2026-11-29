//! Run with: cargo run -p shadow-sim-core --example workshop
use shadow_sim_core::{Model, ResourceError, Resources, Scheduler, Simulation};

struct Workshop;
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Start(String),
    Finish(String),
}
impl Model for Workshop {
    type State = Resources;
    type Action = Action;
    type Event = String;
    type Error = ResourceError;
    fn transition(
        state: &Resources,
        _: u64,
        action: &Action,
    ) -> Result<(Resources, Vec<String>), ResourceError> {
        let mut next = state.clone();
        let event = match action {
            Action::Start(job) => {
                next.acquire("lathe", job)?;
                format!("{job} started")
            }
            Action::Finish(job) => {
                next.release("lathe", job)?;
                format!("{job} finished")
            }
        };
        Ok((next, vec![event]))
    }
}
fn main() {
    let initial = Simulation::new(Resources::new(["lathe"]));
    let mut sim = initial.clone();
    let mut queue = Scheduler::default();
    for (tick, action) in [
        (0, Action::Start("job-a".into())),
        (0, Action::Start("job-b".into())),
        (5, Action::Finish("job-a".into())),
        (5, Action::Start("job-b".into())),
        (10, Action::Finish("job-b".into())),
    ] {
        queue.schedule(tick, action).unwrap();
    }
    let mut records = Vec::new();
    for (tick, action) in queue {
        match sim.propose::<Workshop>(tick, action) {
            Ok((next, record)) => {
                println!("tick {tick}: {:?}", record.events);
                records.push(record); // Replace with durable storage if needed.
                sim = next; // Only install after storage succeeds.
            }
            Err(error) => println!("tick {tick}: rejected {error:?}"),
        }
    }
    let replay = records.iter().fold(initial, |state, record| {
        state.replay::<Workshop>(record).unwrap()
    });
    assert_eq!(replay, sim);
    assert_eq!(sim.revision(), 4);
    assert_eq!(sim.state().owner("lathe"), Ok(None));
}

#[test]
fn scenario_completes_and_replays() {
    main();
}
