use shadow_sim_core::Simulation;
use shadow_tower::taxi_following::{Action, Config, State, Status, TaxiModel};

fn config() -> Config {
    let value: serde_json::Value =
        serde_json::from_str(include_str!("../config/taxi-following-demo.json")).unwrap();
    serde_json::from_value(value["config"].clone()).unwrap()
}
fn start() -> Simulation<State> {
    start_with(config())
}
fn start_with(config: Config) -> Simulation<State> {
    let mut sim = Simulation::new(State::new(config).unwrap());
    for action in [
        Action::Taxi {
            flight_id: "LEAD".into(),
            hold_short: "intermediate".into(),
        },
        Action::Follow {
            flight_id: "SECOND".into(),
            leader_id: "LEAD".into(),
            hold_short: "runway_hold".into(),
        },
        Action::Follow {
            flight_id: "THIRD".into(),
            leader_id: "SECOND".into(),
            hold_short: "runway_hold".into(),
        },
    ] {
        sim = sim.propose::<TaxiModel>(0, action).unwrap().0;
    }
    sim
}
#[test]
fn three_aircraft_share_a_lane_queue_and_advance_without_overlap() {
    let mut sim = start();
    let initial = sim.clone();
    let mut records = vec![];
    let mut max_moving = 0;
    let mut min_gap = f64::INFINITY;
    for tick in 1..=1100 {
        let before = sim.state().snapshot();
        let (next, record) = sim.propose::<TaxiModel>(tick, Action::Advance).unwrap();
        sim = next;
        records.push(record);
        let snapshot = sim.state().snapshot();
        min_gap = min_gap.min(sim.state().minimum_gap_m().unwrap());
        let moving = snapshot
            .aircraft
            .values()
            .filter(|f| f.speed_mps > 0.1)
            .count();
        max_moving = max_moving.max(moving);
        for (id, f) in &snapshot.aircraft {
            assert!(f.position_m >= before.aircraft[id].position_m);
            assert!(f.speed_mps <= 7.0);
            let dv = f.speed_mps - before.aircraft[id].speed_mps;
            assert!(
                (-0.2500001..=0.1250001).contains(&dv),
                "invalid acceleration: {dv}"
            );
            let point = if id == "LEAD" && tick <= 500 {
                350.0
            } else {
                650.0
            };
            assert!(f.position_m + 37.57 / 2.0 + 2.0 <= point + 1e-7);
            let claims = snapshot
                .claims
                .values()
                .filter(|c| c.reserved_by.as_deref() == Some(id))
                .count();
            assert!(claims < 25, "reserved too much lane: {claims}");
        }
        if tick == 499 {
            assert!(snapshot.aircraft.values().all(|f| f.speed_mps == 0.0));
            assert_eq!(snapshot.aircraft["LEAD"].status, Status::HoldingShort);
            assert_eq!(snapshot.aircraft["SECOND"].status, Status::Queued);
            assert_eq!(snapshot.aircraft["THIRD"].status, Status::Queued);
        }
        if tick == 500 {
            let (next, record) = sim
                .propose::<TaxiModel>(
                    tick,
                    Action::Taxi {
                        flight_id: "LEAD".into(),
                        hold_short: "runway_hold".into(),
                    },
                )
                .unwrap();
            sim = next;
            records.push(record);
        }
    }
    assert_eq!(max_moving, 3);
    assert!(min_gap >= 15.0 - 1e-7);
    let end = sim.state().snapshot();
    assert!(end.aircraft.values().all(|f| f.speed_mps == 0.0));
    assert!((end.aircraft["LEAD"].position_m - (650.0 - 37.57 / 2.0 - 2.0)).abs() < 1e-6);
    assert!(end.aircraft["THIRD"].position_m > 500.0);
    let records: Vec<shadow_sim_core::Record<Action, shadow_tower::taxi_following::Event>> =
        serde_json::from_slice(&serde_json::to_vec(&records).unwrap()).unwrap();
    let mut replay = initial;
    for record in records {
        replay = replay.replay::<TaxiModel>(&record).unwrap();
    }
    assert_eq!(replay, sim);
}
#[test]
fn hold_position_brakes_then_continue_preserves_the_limit() {
    let mut sim = start().propose::<TaxiModel>(30, Action::Advance).unwrap().0;
    let before = sim.state().snapshot().aircraft["LEAD"].clone();
    assert!(before.speed_mps > 1.0);
    sim = sim
        .propose::<TaxiModel>(
            30,
            Action::HoldPosition {
                flight_id: "LEAD".into(),
            },
        )
        .unwrap()
        .0;
    assert_eq!(
        sim.state().snapshot().aircraft["LEAD"].speed_mps,
        before.speed_mps
    );
    sim = sim.propose::<TaxiModel>(80, Action::Advance).unwrap().0;
    let stopped = sim.state().snapshot().aircraft["LEAD"].clone();
    assert_eq!(stopped.status, Status::HoldingPosition);
    assert_eq!(stopped.speed_mps, 0.0);
    assert!((stopped.position_m - before.position_m - before.speed_mps.powi(2) / 2.0).abs() < 1e-7);
    sim = sim
        .propose::<TaxiModel>(
            80,
            Action::ContinueTaxi {
                flight_id: "LEAD".into(),
            },
        )
        .unwrap()
        .0;
    sim = sim.propose::<TaxiModel>(400, Action::Advance).unwrap().0;
    let final_plane = sim.state().snapshot().aircraft["LEAD"].clone();
    assert_eq!(final_plane.hold_short.as_deref(), Some("intermediate"));
    assert_eq!(final_plane.status, Status::HoldingShort);
    assert!(final_plane.position_m > stopped.position_m);
}
#[test]
fn rejects_invalid_leaders_limits_and_unrequested_resume_atomically() {
    let sim = start();
    for action in [
        Action::Follow {
            flight_id: "THIRD".into(),
            leader_id: "LEAD".into(),
            hold_short: "runway_hold".into(),
        },
        Action::Follow {
            flight_id: "LEAD".into(),
            leader_id: "LEAD".into(),
            hold_short: "runway_hold".into(),
        },
        Action::Taxi {
            flight_id: "LEAD".into(),
            hold_short: "unknown".into(),
        },
        Action::ContinueTaxi {
            flight_id: "LEAD".into(),
        },
    ] {
        let before = sim.clone();
        assert!(sim.propose::<TaxiModel>(0, action).is_err());
        assert_eq!(sim, before);
    }
    let advanced = sim
        .propose::<TaxiModel>(
            500,
            Action::Taxi {
                flight_id: "LEAD".into(),
                hold_short: "runway_hold".into(),
            },
        )
        .unwrap()
        .0;
    let advanced = advanced
        .propose::<TaxiModel>(650, Action::Advance)
        .unwrap()
        .0;
    assert!(advanced
        .propose::<TaxiModel>(
            650,
            Action::Taxi {
                flight_id: "LEAD".into(),
                hold_short: "intermediate".into()
            }
        )
        .is_err());
}
#[test]
fn time_jumps_match_small_steps_and_invalid_geometry_is_rejected() {
    let initial = start();
    let jumped = initial
        .propose::<TaxiModel>(400, Action::Advance)
        .unwrap()
        .0;
    let mut stepped = initial;
    for tick in 1..=400 {
        stepped = stepped
            .propose::<TaxiModel>(tick, Action::Advance)
            .unwrap()
            .0;
    }
    assert_eq!(jumped.state(), stepped.state());
    let mut c = config();
    c.aircraft[1].start_m = c.aircraft[0].start_m;
    assert!(State::new(c).is_err());
    let mut c = config();
    c.following_gap_m = 0.0;
    assert!(State::new(c).is_err());
    let mut c = config();
    c.braking_mps2 = f64::NAN;
    assert!(State::new(c).is_err());
    let mut c = config();
    c.aircraft[0].dimensions.wingspan_m = 100.0;
    assert!(State::new(c).is_err());
}

#[test]
fn spacing_survives_different_aircraft_lengths_steps_and_braking_rates() {
    for dt in [0.1, 0.25, 1.0] {
        for braking in [0.5, 1.0, 2.0] {
            let mut c = config();
            c.step_seconds = dt;
            c.braking_mps2 = braking;
            c.aircraft[0].dimensions.length_m = 60.0;
            c.aircraft[2].dimensions.length_m = 20.0;
            let mut sim = start_with(c);
            for tick in 1..=1000 {
                let action = match tick {
                    30 => Action::HoldPosition {
                        flight_id: "LEAD".into(),
                    },
                    90 => Action::ContinueTaxi {
                        flight_id: "LEAD".into(),
                    },
                    _ => Action::Advance,
                };
                sim = sim.propose::<TaxiModel>(tick, action).unwrap().0;
                assert!(sim.state().minimum_gap_m().unwrap() >= 15.0 - 1e-7);
            }
            assert!(sim
                .state()
                .snapshot()
                .aircraft
                .values()
                .all(|f| f.speed_mps == 0.0));
        }
    }
}
