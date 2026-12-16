use shadow_sim_core::Simulation;
use shadow_tower::{
    operations::*,
    operations_surface::{Following, Paths, Plan, Route},
    surface::{Dimensions, Section},
};
use std::collections::{BTreeMap, BTreeSet};

// Two arrivals share a long taxi lane, then branch to separate stands. A
// departure occupies a downstream crossing until explicitly released.
fn scenario() -> Scenario {
    let mut s: Scenario =
        serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap();
    let template = s.flights[0].clone();
    s.version = 2;
    s.stands = vec!["A".into(), "B".into(), "C".into()];
    s.flights.clear();
    let mut paths = BTreeMap::new();
    for (id, stand) in [("ARRIVAL_A", "A"), ("ARRIVAL_B", "B"), ("BLOCKER", "C")] {
        let mut f = template.clone();
        f.id = id.into();
        f.origin_stand = stand.into();
        f.destination_stand = stand.into();
        f.release_tick = 0;
        f.kind = if id == "BLOCKER" {
            FlightKind::Departure
        } else {
            FlightKind::Arrival
        };
        f.spawn_on_release = f.kind == FlightKind::Arrival;
        f.durations = Durations {
            pushback: 2,
            taxi_out: 2,
            takeoff: 2,
            circuit: 2,
            landing: 2,
            runway_exit: 2,
            taxi_in: 2,
        };
        if f.kind == FlightKind::Arrival {
            let mut p: shadow_tower::arrival_flight::Profile =
                serde_json::from_str(include_str!("../config/kpdx-inbound-hold.json")).unwrap();
            p.inbound_seconds = 2;
            f.arrival_profile = Some(p);
        }
        let departure = Route {
            anchors: vec![],
            spans: vec![
                (
                    if id == "BLOCKER" {
                        "lane/100".into()
                    } else {
                        format!("{id}/origin")
                    },
                    -10.,
                    10.,
                ),
                (format!("{id}/departure"), 10., 210.),
            ],
            stages: vec![vec![0., 50., 100.], vec![100., 150., 200.]],
        };
        let arrival = Route {
            anchors: vec![],
            spans: (-2..202)
                .map(|i| {
                    (
                        if i < 160 {
                            format!("lane/{i}")
                        } else {
                            format!("{id}/stand/{i}")
                        },
                        i as f64 * 5.,
                        (i + 1) as f64 * 5.,
                    )
                })
                .collect(),
            stages: vec![vec![0., 50., 100.], vec![100., 550., 1000.]],
        };
        paths.insert(id.into(), Paths { departure, arrival });
        s.flights.push(f);
    }
    let sections: BTreeSet<_> = paths
        .values()
        .flat_map(|p| {
            p.departure
                .spans
                .iter()
                .chain(&p.arrival.spans)
                .map(|(id, _, _)| id.clone())
        })
        .collect();
    s.surface = Some(Plan {
        following: Some(Following {
            gap_m: 15.,
            speed_limit_mps: 7.,
            acceleration_mps2: 0.5,
            braking_mps2: 1.,
        }),
        dimensions: Dimensions {
            length_m: 10.,
            wingspan_m: 10.,
        },
        margin_m: 1.,
        sections: sections
            .into_iter()
            .map(|id| Section {
                id,
                clearance_width_m: 12.,
            })
            .collect(),
        flights: paths,
    });
    s
}

#[test]
fn arrivals_queue_behind_traffic_resume_and_replay() {
    let scenario = scenario();
    let mut sim = Simulation::new(State::from_scenario(&scenario).unwrap());
    let mut journal = Journal {
        version: 1,
        scenario,
        attempts: vec![],
    };
    let mut queued = BTreeSet::new();
    let mut resumed = BTreeSet::new();
    let mut previous = BTreeMap::new();
    let mut simultaneous = false;
    for tick in 0..1500 {
        let (next, record) = sim.propose::<AirportModel>(tick, Action::Advance).unwrap();
        sim = next;
        journal.attempts.push(Attempt::Accepted { record });
        let requests: Vec<_> = sim
            .state()
            .flights()
            .iter()
            .filter_map(|(id, f)| {
                if id == "BLOCKER" && tick < 500 {
                    return None;
                }
                f.pending_permission(tick).map(|p| (id.clone(), p))
            })
            .collect();
        for (id, permission) in requests {
            let check = sim.state().assess_clearance(tick, &id, permission);
            let action = Action::Clear {
                flight_id: id.clone(),
                permission,
            };
            if !check.allowed {
                let before = sim.clone();
                assert!(sim.propose::<AirportModel>(tick, action).is_err());
                assert_eq!(sim, before);
                continue;
            }
            // The downstream crossing must not be falsely reported as a
            // landing blocker, nor reserved by landing clearance.
            if permission == Permission::Land && tick < 500 {
                assert!(check.blockers.is_empty());
            }
            let (next, record) = sim.propose::<AirportModel>(tick, action).unwrap();
            sim = next;
            journal.attempts.push(Attempt::Accepted { record });
        }
        assert!(sim.state().taxi_deadlock().is_none());
        let mut taxi = 0;
        for (id, f) in sim.state().flights() {
            if f.plan().kind != FlightKind::Arrival {
                continue;
            }
            if f.phase() == Phase::ExitingRunway {
                assert_eq!(sim.state().runway_owner(), Some(id.as_str()));
            }
            if f.phase() != Phase::TaxiingIn {
                continue;
            }
            taxi += 1;
            assert_ne!(sim.state().runway_owner(), Some(id.as_str()));
            let m = f.taxi_motion().unwrap();
            if tick < 500 && m.speed_mps == 0. && m.progress_m > 100. {
                queued.insert(id.clone());
                if let Some(p) = previous.get(id) {
                    assert_eq!(m.progress_m, *p);
                }
                previous.insert(id.clone(), m.progress_m);
            }
            if tick > 500 && m.speed_mps > 0. && queued.contains(id) {
                resumed.insert(id.clone());
            }
        }
        simultaneous |= taxi == 2;
        if tick < 500 {
            assert_eq!(
                sim.state().surface_claims()["lane/100"]
                    .occupied_by
                    .as_deref(),
                Some("BLOCKER")
            );
        }
        if sim.state().complete() {
            break;
        }
    }
    assert!(sim.state().complete());
    assert!(simultaneous);
    assert_eq!(queued.len(), 2);
    assert_eq!(queued, resumed);
    for id in ["ARRIVAL_A", "ARRIVAL_B"] {
        let f = &sim.state().flights()[id];
        assert_eq!(f.phase(), Phase::Parked);
        assert_eq!(f.taxi_motion().unwrap().speed_mps, 0.);
        assert!((f.taxi_motion().unwrap().progress_m - 1000.).abs() < 1e-6);
    }
    let decoded: Journal = serde_json::from_slice(&serde_json::to_vec(&journal).unwrap()).unwrap();
    assert_eq!(decoded.replay().unwrap(), sim);
}

#[test]
fn blocked_exit_rejects_landing_atomically_and_reports_owner() {
    let mut s = scenario();
    s.surface
        .as_mut()
        .unwrap()
        .flights
        .get_mut("BLOCKER")
        .unwrap()
        .departure
        .spans[0]
        .0 = "lane/10".into();
    let mut sim = Simulation::new(State::from_scenario(&s).unwrap());
    for tick in 0..=2 {
        sim = sim
            .propose::<AirportModel>(tick, Action::Advance)
            .unwrap()
            .0;
    }
    let check = sim
        .state()
        .assess_clearance(2, "ARRIVAL_A", Permission::Land);
    assert!(!check.allowed);
    assert!(check.blockers.iter().any(|b| b.owner == "BLOCKER"));
    let before = sim.clone();
    assert!(sim
        .propose::<AirportModel>(
            2,
            Action::Clear {
                flight_id: "ARRIVAL_A".into(),
                permission: Permission::Land
            }
        )
        .is_err());
    assert_eq!(sim, before);
    assert!(sim.state().runway_owner().is_none());
    assert!(sim.state().stand_owner("A").unwrap().is_none());
    assert!(sim
        .state()
        .surface_claims()
        .values()
        .all(|c| c.reserved_by.as_deref() != Some("ARRIVAL_A")));
}

#[tokio::test]
async fn rolling_opposition_stops_before_horizon_and_replays_blockers() {
    let s: Scenario =
        serde_json::from_str(include_str!("../config/rolling-opposing.json")).unwrap();
    let result = shadow_tower::operations_benchmark::run(s, 500, 10, |obs| async move {
        let count = obs["pending_requests"].as_array().unwrap().len();
        Ok(
            serde_json::json!({"order":(0..count).collect::<Vec<_>>(),"reason":"Approve all"})
                .to_string(),
        )
    })
    .await
    .unwrap();
    assert_eq!(result.stop_reason, "resource_deadlock");
    let report = result.taxi_deadlock.unwrap();
    assert_eq!(report.cycles, vec![vec!["FLIGHT_A", "FLIGHT_B"]]);
    assert_eq!(report.waits[0].section, "east");
    assert_eq!(report.waits[1].section, "west");
    for journal in [
        &result.agent_journal,
        &result.baseline_journal,
        &result.resource_aware_journal,
    ] {
        let sim = journal.replay().unwrap();
        assert!(sim.tick() < 500);
        assert_eq!(sim.state().taxi_deadlock().as_ref(), Some(&report));
        let later = sim
            .propose::<AirportModel>(sim.tick() + 50, Action::Advance)
            .unwrap()
            .0;
        assert_eq!(later.state().surface_claims(), sim.state().surface_claims());
        assert_eq!(later.state().flights(), sim.state().flights());
    }
}
