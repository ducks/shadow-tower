use shadow_sim_core::Simulation;
use shadow_tower::operations::*;
fn scenario() -> Scenario {
    let mut s: Scenario =
        serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap();
    s.flights.truncate(1);
    let f = &mut s.flights[0];
    f.kind = FlightKind::Arrival;
    f.spawn_on_release = true;
    f.release_tick = 5;
    let mut p: shadow_tower::arrival_flight::Profile =
        serde_json::from_str(include_str!("../config/kpdx-inbound-hold.json")).unwrap();
    p.inbound_seconds = 2;
    p.holding_seconds = 60;
    p.speed_mps = 30.;
    f.durations.circuit = 2;
    f.arrival_profile = Some(p);
    s
}
fn advance(sim: &mut Simulation<State>, tick: u64) {
    *sim = sim
        .propose::<AirportModel>(tick, Action::Advance)
        .unwrap()
        .0;
}
#[test]
fn airborne_spawn_and_mid_loop_clearance_preserve_hold_until_exit() {
    let s = scenario();
    let id = s.flights[0].id.clone();
    let mut sim = Simulation::new(State::from_scenario(&s).unwrap());
    assert!(s
        .stands
        .iter()
        .all(|x| sim.state().stand_owner(x).unwrap().is_none()));
    advance(&mut sim, 5);
    assert_eq!(sim.state().flights()[&id].phase(), Phase::Inbound);
    advance(&mut sim, 7);
    assert_eq!(sim.state().flights()[&id].phase(), Phase::Holding);
    let hold = Action::Clear {
        flight_id: id.clone(),
        permission: Permission::Hold,
    };
    sim = sim.propose::<AirportModel>(17, hold).unwrap().0;
    assert_eq!(sim.state().flights()[&id].phase_started_tick(), 7);
    assert_eq!(sim.state().flights()[&id].due_tick(), Some(67));
    sim = sim
        .propose::<AirportModel>(
            17,
            Action::Clear {
                flight_id: id.clone(),
                permission: Permission::Land,
            },
        )
        .unwrap()
        .0;
    assert_eq!(sim.state().flights()[&id].phase(), Phase::ApproachCleared);
    assert_eq!(sim.state().runway_owner(), Some(id.as_str()));
    advance(&mut sim, 66);
    assert_eq!(sim.state().flights()[&id].phase(), Phase::ApproachCleared);
    advance(&mut sim, 67);
    assert_eq!(sim.state().flights()[&id].phase(), Phase::Landing);
    let (finished, journal) = run_resource_aware(s, 1000).unwrap();
    assert!(finished.state().complete());
    assert_eq!(finished, journal.replay().unwrap());
}
#[test]
fn no_clearance_keeps_aircraft_holding_and_invalid_profiles_fail() {
    let mut s = scenario();
    let id = s.flights[0].id.clone();
    let mut sim = Simulation::new(State::from_scenario(&s).unwrap());
    advance(&mut sim, 5);
    advance(&mut sim, 7);
    advance(&mut sim, 187);
    assert_eq!(sim.state().flights()[&id].phase(), Phase::Holding);
    assert_eq!(sim.state().flights()[&id].due_tick(), Some(247));
    assert!(sim.state().runway_owner().is_none());
    s.flights[0]
        .arrival_profile
        .as_mut()
        .unwrap()
        .holding_seconds = 0;
    assert!(State::from_scenario(&s).is_err());
}
#[test]
fn holding_loop_closes_with_continuous_position_and_heading() {
    let p = scenario().flights.remove(0).arrival_profile.unwrap();
    p.validate().unwrap();
    let entry = p.inbound(2.);
    let a = p.holding(0.);
    let b = p.holding(60.);
    assert_eq!(entry.latitude_deg, a.latitude_deg);
    assert_eq!(entry.longitude_deg, a.longitude_deg);
    assert_eq!(a.latitude_deg, b.latitude_deg);
    assert_eq!(a.longitude_deg, b.longitude_deg);
    assert_eq!(a.heading_deg, b.heading_deg);
    let end = p.holding(59.999);
    let angle = ((a.heading_deg - end.heading_deg + 180.).rem_euclid(360.) - 180.).abs();
    assert!(angle < 0.01);
    assert!(p.bank_deg().abs() < 30.);
}

#[test]
fn busy_runway_rejects_arrival_atomically_without_claiming_the_stand() {
    let mut s = scenario();
    let arrival = s.flights[0].id.clone();
    s.flights[0].release_tick = 0;
    s.flights[0].destination_stand = "A".into();
    let mut departure = s.flights[0].clone();
    departure.id = "DEPARTURE".into();
    departure.kind = FlightKind::Departure;
    departure.arrival_profile = None;
    departure.spawn_on_release = false;
    departure.origin_stand = "A".into();
    departure.durations.pushback = 1;
    departure.durations.taxi_out = 1;
    departure.durations.takeoff = 100;
    s.flights.push(departure);
    let mut sim = Simulation::new(State::from_scenario(&s).unwrap());
    advance(&mut sim, 0);
    for (tick, permission) in [
        (0, Permission::Pushback),
        (1, Permission::TaxiOut),
        (2, Permission::Takeoff),
    ] {
        advance(&mut sim, tick);
        sim = sim
            .propose::<AirportModel>(
                tick,
                Action::Clear {
                    flight_id: "DEPARTURE".into(),
                    permission,
                },
            )
            .unwrap()
            .0;
    }
    let before = sim.clone();
    let rejected = sim.propose::<AirportModel>(
        2,
        Action::Clear {
            flight_id: arrival.clone(),
            permission: Permission::Land,
        },
    );
    assert!(matches!(
        rejected,
        Err(shadow_sim_core::Error::Domain(
            Rejection::ResourceBusy { .. }
        ))
    ));
    assert_eq!(sim, before);
    assert_eq!(sim.state().stand_owner("A").unwrap(), None);
    assert_eq!(sim.state().runway_owner(), Some("DEPARTURE"));
    assert_eq!(sim.state().flights()[&arrival].phase(), Phase::Holding);
}

#[tokio::test]
async fn conflicting_hold_and_land_choices_stop_before_either_executes() {
    let result =
        shadow_tower::operations_benchmark::run(scenario(), 1000, 10, |input| async move {
            assert_eq!(input["pending_requests"].as_array().unwrap().len(), 2);
            Ok(r#"{"order":[0,1],"reason":"deliberately conflicting alternatives"}"#.into())
        })
        .await
        .unwrap();
    assert_eq!(result.stop_reason, "invalid_reply");
    assert_eq!(result.agent.accepted_clearances, 0);
    assert!(!result.agent.complete);
    assert!(result.agent_journal.replay().is_ok());
}

#[test]
fn two_arrivals_cannot_share_a_runway_and_both_eventually_park() {
    let mut s = scenario();
    let first_id = s.flights[0].id.clone();
    s.flights[0].release_tick = 0;
    s.flights[0].destination_stand = "A".into();
    let mut second = s.flights[0].clone();
    second.id = "SECOND_ARRIVAL".into();
    second.destination_stand = "B".into();
    second.arrival_profile.as_mut().unwrap().altitude_m_msl = 900.;
    s.flights.push(second);
    let mut sim = Simulation::new(State::from_scenario(&s).unwrap());
    advance(&mut sim, 0);
    advance(&mut sim, 2);
    sim = sim
        .propose::<AirportModel>(
            2,
            Action::Clear {
                flight_id: first_id.clone(),
                permission: Permission::Land,
            },
        )
        .unwrap()
        .0;
    let before = sim.clone();
    assert!(matches!(
        sim.propose::<AirportModel>(
            2,
            Action::Clear {
                flight_id: "SECOND_ARRIVAL".into(),
                permission: Permission::Land,
            }
        ),
        Err(shadow_sim_core::Error::Domain(
            Rejection::ResourceBusy { .. }
        ))
    ));
    assert_eq!(sim, before);
    assert_eq!(sim.state().stand_owner("B").unwrap(), None);
    assert_eq!(
        sim.state().flights()["SECOND_ARRIVAL"].phase(),
        Phase::Holding
    );
    assert_eq!(sim.state().runway_owner(), Some(first_id.as_str()));
    let (finished, journal) = run_resource_aware(s, 1000).unwrap();
    assert!(finished.state().complete());
    assert_eq!(
        finished.state().stand_owner("A").unwrap(),
        Some(first_id.as_str())
    );
    assert_eq!(
        finished.state().stand_owner("B").unwrap(),
        Some("SECOND_ARRIVAL")
    );
    assert_eq!(finished, journal.replay().unwrap());
}
