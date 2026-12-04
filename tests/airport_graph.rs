use shadow_sim_core::{Model, Simulation};
use shadow_tower::operations::{
    run_resource_aware, Action, AirportModel, Attempt, Journal, Permission, Rejection, Scenario,
    State,
};
use shadow_tower::operations_graph::RelationKind;
fn scenario() -> Scenario {
    serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap()
}
#[test]
fn graph_relationships_are_not_current_prohibitions() {
    let state = State::from_scenario(&scenario()).unwrap();
    let graph = state.airport_graph();
    assert_eq!(graph.movements.len(), 10);
    assert_eq!(graph.movements["FLIGHT_B/pushback"].path[0], "stand/B");
    assert!(graph.relationships["FLIGHT_B/pushback"]
        .iter()
        .any(|r| r.other_flight == "FLIGHT_A" && r.kind == RelationKind::SharedGround));
    let before = state.clone();
    let report = state.assess_clearance(0, "FLIGHT_B", Permission::Pushback);
    assert!(report.allowed);
    assert!(report.blockers.is_empty());
    assert!(!report.downstream_relationships.is_empty());
    assert_eq!(state, before);
    assert!(matches!(
        state
            .assess_clearance(0, "FLIGHT_A", Permission::Pushback)
            .rejection,
        Some(Rejection::NotReleased { .. })
    ));
    assert!(matches!(
        state
            .assess_clearance(0, "missing", Permission::Pushback)
            .rejection,
        Some(Rejection::UnknownFlight { .. })
    ));
    assert!(matches!(
        state
            .assess_clearance(0, "FLIGHT_B", Permission::Land)
            .rejection,
        Some(Rejection::WrongPhase { .. })
    ));
}
#[test]
fn every_boundary_query_agrees_with_engine_and_does_not_reserve() {
    let (_, journal) = run_resource_aware(scenario(), 1000).unwrap();
    let mut sim = Simulation::new(State::from_scenario(&journal.scenario).unwrap());
    let mut busy = 0;
    for attempt in &journal.attempts {
        if let Attempt::Accepted { record } = attempt {
            sim = sim.replay::<AirportModel>(record).unwrap();
            for id in sim.state().flights().keys() {
                for permission in [
                    Permission::Pushback,
                    Permission::TaxiOut,
                    Permission::Takeoff,
                    Permission::Land,
                    Permission::TaxiIn,
                ] {
                    let before = sim.state().clone();
                    let report = sim.state().assess_clearance(record.tick, id, permission);
                    let result = AirportModel::transition(
                        sim.state(),
                        record.tick,
                        &Action::Clear {
                            flight_id: id.clone(),
                            permission,
                        },
                    );
                    assert_eq!(report.allowed, result.is_ok());
                    assert_eq!(report.rejection, result.err());
                    assert_eq!(sim.state(), &before);
                    if report.allowed {
                        assert!(report.blockers.is_empty());
                    }
                    if matches!(report.rejection, Some(Rejection::ResourceBusy { .. })) {
                        busy += 1;
                        assert!(!report.blockers.is_empty());
                    }
                }
            }
        }
    }
    assert!(busy > 0);
}
#[test]
fn journal_queries_are_historical_bounded_and_roundtrip() {
    let (finished, journal) = run_resource_aware(scenario(), 1000).unwrap();
    let decoded: Journal = serde_json::from_str(&serde_json::to_string(&journal).unwrap()).unwrap();
    let before = decoded.clone();
    let decision = decoded.replay_before_clearances(0).unwrap();
    assert!(
        decision
            .state()
            .assess_clearance(0, "FLIGHT_B", Permission::Pushback)
            .allowed
    );
    let initial = decoded.replay_at(0).unwrap();
    assert!(
        !initial
            .state()
            .assess_clearance(0, "FLIGHT_B", Permission::Pushback)
            .allowed
    );
    assert_eq!(
        initial.state().flights()["FLIGHT_B"].phase(),
        shadow_tower::operations::Phase::PushingBack
    );
    assert!(decoded.replay_at(finished.tick() + 1).is_err());
    assert_eq!(decoded, before);
    assert_eq!(
        decoded.replay_at(finished.tick()).unwrap().state(),
        finished.state()
    );
    assert_eq!(
        serde_json::to_value(initial.state().airport_graph()).unwrap(),
        serde_json::to_value(finished.state().airport_graph()).unwrap()
    );
}
