use shadow_sim_core::{Error, Simulation};
use shadow_tower::operations::*;

fn fixture() -> Scenario {
    serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap()
}
fn clear(id: &str, permission: Permission) -> Action {
    Action::Clear {
        flight_id: id.into(),
        permission,
    }
}
fn apply(sim: &mut Simulation<State>, tick: u64, action: Action) {
    *sim = sim.propose::<AirportModel>(tick, action).unwrap().0;
}
fn to_b_return() -> Simulation<State> {
    let mut sim = Simulation::new(State::from_scenario(&fixture()).unwrap());
    apply(&mut sim, 0, clear("FLIGHT_B", Permission::Pushback));
    apply(&mut sim, 2, Action::Advance);
    apply(&mut sim, 2, clear("FLIGHT_B", Permission::TaxiOut));
    apply(&mut sim, 5, Action::Advance);
    apply(&mut sim, 5, clear("FLIGHT_B", Permission::Takeoff));
    apply(&mut sim, 14, Action::Advance);
    sim
}

#[test]
fn two_flights_wait_for_stand_and_runway_then_park_and_replay() {
    let (sim, journal) = run_scripted(fixture(), 1000).unwrap();
    assert!(sim.state().complete());
    assert_eq!(sim.tick(), 44);
    assert_eq!(sim.state().runway_owner(), None);
    assert_eq!(sim.state().surface_owner(), None);
    assert_eq!(sim.state().stand_owner("A"), Ok(Some("FLIGHT_B")));
    assert_eq!(sim.state().stand_owner("B"), Ok(Some("FLIGHT_A")));
    assert!(journal.attempts.iter().any(|a| matches!(a,
        Attempt::Held { tick: 14, reason: Rejection::ResourceBusy { resource, owner }, .. }
        if resource == "stand/A" && owner == "FLIGHT_A")));
    assert!(journal.attempts.iter().any(|a| matches!(a,
        Attempt::Held { tick: 25, reason: Rejection::ResourceBusy { resource, owner }, .. }
        if resource == "runway/SIM_RUNWAY" && owner == "FLIGHT_B")));
    let accepted: Vec<_> = journal
        .attempts
        .iter()
        .filter_map(|a| match a {
            Attempt::Accepted { record } => Some(record.events.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|e| match e.kind {
            EventKind::ClearanceAccepted {
                permission,
                wait_ticks,
            } => Some((&e.flight_id, permission, wait_ticks)),
            _ => None,
        })
        .collect();
    assert_eq!(accepted.len(), 10);
    assert!(accepted.contains(&(&"FLIGHT_B".into(), Permission::Land, 8)));
    assert!(accepted.contains(&(&"FLIGHT_A".into(), Permission::Takeoff, 2)));
    let saved = serde_json::to_string(&journal).unwrap();
    let restored: Journal = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored.replay().unwrap(), sim);
    assert_eq!(run_scripted(fixture(), 1000).unwrap(), (sim, journal));
}

#[test]
fn early_duplicate_wrong_phase_and_unknown_requests_leave_state_unchanged() {
    let sim = Simulation::new(State::from_scenario(&fixture()).unwrap());
    let original = sim.clone();
    assert_eq!(
        sim.propose::<AirportModel>(19, clear("FLIGHT_A", Permission::Pushback)),
        Err(Error::Domain(Rejection::NotReleased { release_tick: 20 }))
    );
    assert!(matches!(
        sim.propose::<AirportModel>(0, clear("FLIGHT_B", Permission::Land)),
        Err(Error::Domain(Rejection::WrongPhase { .. }))
    ));
    assert!(matches!(
        sim.propose::<AirportModel>(0, clear("UNKNOWN", Permission::Pushback)),
        Err(Error::Domain(Rejection::UnknownFlight { .. }))
    ));
    let proposed = sim
        .propose::<AirportModel>(0, clear("FLIGHT_B", Permission::Pushback))
        .unwrap()
        .0;
    // Discarding an unpersisted proposal changes neither phase nor ownership.
    assert_eq!(sim, original);
    assert_eq!(sim.state().surface_owner(), None);
    assert!(matches!(
        proposed.propose::<AirportModel>(0, clear("FLIGHT_B", Permission::Pushback)),
        Err(Error::Domain(Rejection::WrongPhase { .. }))
    ));
    assert_eq!(
        proposed.propose::<AirportModel>(2, clear("FLIGHT_A", Permission::Pushback)),
        Err(Error::Domain(Rejection::AdvanceRequired { tick: 2 }))
    );
}

#[test]
fn landing_reservation_rolls_back_when_runway_is_busy() {
    let mut sim = to_b_return();
    apply(&mut sim, 20, clear("FLIGHT_A", Permission::Pushback));
    apply(&mut sim, 22, Action::Advance);
    apply(&mut sim, 22, clear("FLIGHT_A", Permission::TaxiOut));
    apply(&mut sim, 25, Action::Advance);
    apply(&mut sim, 25, clear("FLIGHT_A", Permission::Takeoff));
    let before = sim.clone();
    assert!(
        matches!(sim.propose::<AirportModel>(25, clear("FLIGHT_B", Permission::Land)),
        Err(Error::Domain(Rejection::ResourceBusy { resource, .. })) if resource == "runway/SIM_RUNWAY")
    );
    assert_eq!(sim, before);
    assert_eq!(sim.state().stand_owner("A"), Ok(None));
    assert_eq!(sim.state().runway_owner(), Some("FLIGHT_A"));
    apply(&mut sim, 28, Action::Advance);
    apply(&mut sim, 28, clear("FLIGHT_B", Permission::Land));
    assert_eq!(sim.state().stand_owner("A"), Ok(Some("FLIGHT_B")));
}

#[test]
fn runway_is_held_through_rollout_waiting_and_exit() {
    let mut sim = to_b_return();
    apply(&mut sim, 20, clear("FLIGHT_A", Permission::Pushback));
    apply(&mut sim, 22, Action::Advance);
    apply(&mut sim, 22, clear("FLIGHT_A", Permission::TaxiOut));
    apply(&mut sim, 22, clear("FLIGHT_B", Permission::Land));
    apply(&mut sim, 25, Action::Advance);
    assert_eq!(
        sim.state().flights()["FLIGHT_B"].phase(),
        Phase::AwaitingTaxiIn
    );
    apply(&mut sim, 100, Action::Advance);
    assert_eq!(sim.state().runway_owner(), Some("FLIGHT_B"));
    apply(&mut sim, 100, clear("FLIGHT_B", Permission::TaxiIn));
    apply(&mut sim, 101, Action::Advance);
    assert_eq!(sim.state().runway_owner(), Some("FLIGHT_B"));
    apply(&mut sim, 102, Action::Advance);
    assert_eq!(sim.state().runway_owner(), None);
    assert_eq!(sim.state().surface_owner(), Some("FLIGHT_B"));
    assert_eq!(sim.state().stand_owner("A"), Ok(Some("FLIGHT_B")));
    assert_eq!(sim.state().flights()["FLIGHT_B"].phase(), Phase::TaxiingIn);
}

#[test]
fn simultaneous_releases_serialize_the_shared_surface() {
    let mut scenario = fixture();
    scenario.flights[0].release_tick = 0;
    let (sim, journal) = run_scripted(scenario.clone(), 100).unwrap();
    assert!(sim.state().complete());
    assert!(matches!(&journal.attempts[2], Attempt::Held { tick: 0,
        reason: Rejection::ResourceBusy { resource, owner }, .. }
        if resource == "surface" && owner == "FLIGHT_A"));
    scenario.flights.reverse();
    assert_eq!(run_scripted(scenario, 100).unwrap().0, sim);
}

#[test]
fn every_committed_transition_has_exactly_the_expected_resource_owners() {
    for release in [0, 1, 5, 8, 14, 20, 40] {
        let mut scenario = fixture();
        scenario.flights[0].release_tick = release;
        let (_, journal) = run_scripted(scenario.clone(), 200).unwrap();
        let mut sim = Simulation::new(State::from_scenario(&scenario).unwrap());
        for attempt in journal.attempts {
            if let Attempt::Accepted { record } = attempt {
                sim = sim.replay::<AirportModel>(&record).unwrap();
            }
            let mut runway = vec![];
            let mut surface = vec![];
            let mut stands = std::collections::BTreeMap::new();
            for (id, f) in sim.state().flights() {
                if matches!(
                    f.phase(),
                    Phase::TakingOff
                        | Phase::Landing
                        | Phase::AwaitingTaxiIn
                        | Phase::ExitingRunway
                ) {
                    runway.push(id.as_str());
                }
                if matches!(
                    f.phase(),
                    Phase::PushingBack
                        | Phase::AwaitingTaxi
                        | Phase::TaxiingOut
                        | Phase::ExitingRunway
                        | Phase::TaxiingIn
                ) {
                    surface.push(id.as_str());
                }
                let stand = match f.phase() {
                    Phase::AtStand | Phase::PushingBack => Some(&f.plan().origin_stand),
                    Phase::Landing
                    | Phase::AwaitingTaxiIn
                    | Phase::ExitingRunway
                    | Phase::TaxiingIn
                    | Phase::Parked => Some(&f.plan().destination_stand),
                    _ => None,
                };
                if let Some(stand) = stand {
                    assert!(
                        stands.insert(stand, id.as_str()).is_none(),
                        "double-booked stand"
                    );
                }
            }
            assert!(runway.len() <= 1 && surface.len() <= 1);
            assert_eq!(sim.state().runway_owner(), runway.first().copied());
            assert_eq!(sim.state().surface_owner(), surface.first().copied());
            for stand in &scenario.stands {
                assert_eq!(
                    sim.state().stand_owner(stand).unwrap(),
                    stands.get(stand).copied()
                );
            }
        }
        assert!(sim.state().complete(), "release tick {release}");
    }
}

#[test]
fn unresolved_stand_contention_and_short_horizons_are_not_success() {
    let mut scenario = fixture();
    scenario.flights[0].destination_stand = "A".into();
    let (sim, journal) = run_scripted(scenario, 1000).unwrap();
    assert!(!sim.state().complete());
    assert_eq!(
        sim.state().flights()["FLIGHT_A"].phase(),
        Phase::AwaitingLanding
    );
    assert_eq!(sim.state().stand_owner("A"), Ok(Some("FLIGHT_B")));
    assert_eq!(journal.replay().unwrap(), sim);
    let (short, journal) = run_scripted(fixture(), 4).unwrap();
    assert_eq!(short.tick(), 4);
    assert!(!short.state().complete());
    assert_eq!(
        short.state().flights()["FLIGHT_B"].phase(),
        Phase::TaxiingOut
    );
    assert_eq!(journal.replay().unwrap(), short);
}

#[test]
fn replay_detects_changed_events_holds_and_attempt_order() {
    let (_, journal) = run_scripted(fixture(), 1000).unwrap();
    let mut changed = journal.clone();
    if let Attempt::Accepted { record } = &mut changed.attempts[1] {
        record.events.clear();
    }
    assert!(changed.replay().is_err());
    let mut changed = journal.clone();
    let held = changed
        .attempts
        .iter_mut()
        .find(|a| matches!(a, Attempt::Held { .. }))
        .unwrap();
    if let Attempt::Held {
        reason: Rejection::ResourceBusy { owner, .. },
        ..
    } = held
    {
        *owner = "WRONG".into();
    }
    assert!(changed.replay().is_err());
    let mut changed = journal;
    changed.attempts.swap(1, 2);
    assert!(changed.replay().is_err());
}

#[test]
fn scenario_validation_time_overflow_and_large_steps_are_atomic() {
    let mut scenario = fixture();
    scenario.flights[1].origin_stand = "A".into();
    assert!(State::from_scenario(&scenario).is_err());
    scenario = fixture();
    scenario.flights[0].durations.circuit = 0;
    assert!(State::from_scenario(&scenario).is_err());
    scenario = fixture();
    scenario.flights[0].destination_stand = "UNKNOWN".into();
    assert!(State::from_scenario(&scenario).is_err());
    scenario = fixture();
    scenario.flights[0].id = scenario.flights[1].id.clone();
    assert!(State::from_scenario(&scenario).is_err());
    let sim = Simulation::new(State::from_scenario(&fixture()).unwrap());
    assert_eq!(
        sim.propose::<AirportModel>(u64::MAX, clear("FLIGHT_A", Permission::Pushback)),
        Err(Error::Domain(Rejection::TimeOverflow))
    );
    assert_eq!(sim.state().surface_owner(), None);
    let mut sim = to_b_return();
    assert_eq!(
        sim.state().flights()["FLIGHT_B"].phase(),
        Phase::AwaitingLanding
    );
    assert_eq!(sim.state().runway_owner(), None);
    assert_eq!(
        sim.propose::<AirportModel>(13, Action::Advance),
        Err(Error::StaleTick)
    );
    apply(&mut sim, 20, clear("FLIGHT_A", Permission::Pushback));
    apply(&mut sim, 100, Action::Advance);
    assert_eq!(
        sim.state().flights()["FLIGHT_A"].phase(),
        Phase::AwaitingTaxi
    );
    assert_eq!(sim.state().surface_owner(), Some("FLIGHT_A"));
}

#[test]
fn scheduled_flights_wait_for_release_and_reuse_a_vacated_stand() {
    let mut scenario = fixture();
    for plan in &mut scenario.flights {
        plan.spawn_on_release = true;
        plan.kind = FlightKind::Departure;
        plan.origin_stand = "A".into();
        plan.release_tick = 5;
    }
    let mut sim = Simulation::new(State::from_scenario(&scenario).unwrap());
    assert_eq!(sim.state().next_activity_tick(0), Some(5));
    apply(&mut sim, 4, Action::Advance);
    assert!(sim
        .state()
        .flights()
        .values()
        .all(|f| f.phase() == Phase::Scheduled));
    apply(&mut sim, 5, Action::Advance);
    assert_eq!(sim.state().stand_owner("A"), Ok(Some("FLIGHT_A")));
    assert_eq!(sim.state().flights()["FLIGHT_B"].phase(), Phase::Scheduled);
    let (finished, journal) = run_resource_aware(scenario, 1000).unwrap();
    assert!(finished.state().complete());
    assert_eq!(finished, journal.replay().unwrap());
}
