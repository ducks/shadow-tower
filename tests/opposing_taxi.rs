use shadow_sim_core::Simulation;
use shadow_tower::surface_traffic::{Action, Config, State, TrafficModel};
fn config() -> Config {
    let value: serde_json::Value =
        serde_json::from_str(include_str!("../config/opposing-taxi.json")).unwrap();
    serde_json::from_value(value["config"].clone()).unwrap()
}
fn advance(sim: &mut Simulation<State>) {
    *sim = sim
        .propose::<TrafficModel>(sim.tick() + 1, Action::Advance)
        .unwrap()
        .0;
}
fn blocked() -> Simulation<State> {
    let mut sim = Simulation::new(State::new(config()).unwrap());
    for _ in 0..7 {
        advance(&mut sim);
    }
    sim
}
fn escape() -> Action {
    Action::Reroute {
        flight_id: "EASTBOUND".into(),
        route_id: "via_bay".into(),
    }
}
#[test]
fn circular_wait_is_reported_and_persists_without_intervention() {
    let mut sim = blocked();
    let report = sim.state().report().unwrap();
    assert_eq!(report.cycles, vec![vec!["EASTBOUND", "WESTBOUND"]]);
    assert_eq!(report.waits.len(), 2);
    assert_eq!(report.waits[0].section, "east_lane");
    assert_eq!(report.waits[1].section, "west_lane");
    let surface = sim.state().snapshot().unwrap().surface;
    for _ in 0..20 {
        advance(&mut sim);
    }
    assert_eq!(sim.state().snapshot().unwrap().surface, surface);
    assert_eq!(sim.state().report().unwrap(), report);
}
#[test]
fn configured_escape_preserves_occupancy_completes_and_replays() {
    let initial = Simulation::new(State::new(config()).unwrap());
    let mut sim = initial.clone();
    let mut records = vec![];
    for tick in 1..=7 {
        let (next, record) = sim.propose::<TrafficModel>(tick, Action::Advance).unwrap();
        sim = next;
        records.push(record);
    }
    let before = sim.state().snapshot().unwrap().surface;
    let (next, record) = sim.propose::<TrafficModel>(sim.tick(), escape()).unwrap();
    assert_eq!(
        before.aircraft,
        next.state().snapshot().unwrap().surface.aircraft
    );
    assert!(next.state().report().unwrap().cycles.is_empty());
    sim = next;
    records.push(record);
    while !sim.state().report().unwrap().complete && sim.tick() < 100 {
        let (next, record) = sim
            .propose::<TrafficModel>(sim.tick() + 1, Action::Advance)
            .unwrap();
        sim = next;
        records.push(record);
    }
    assert!(sim.state().report().unwrap().complete);
    assert!(sim
        .state()
        .snapshot()
        .unwrap()
        .surface
        .sections
        .values()
        .all(|c| c.reserved_by.is_none() && c.occupied_by.is_none()));
    let encoded = serde_json::to_string(&records).unwrap();
    let records: Vec<shadow_sim_core::Record<Action, shadow_tower::surface_traffic::Event>> =
        serde_json::from_str(&encoded).unwrap();
    let mut replay = initial;
    for record in records {
        replay = replay.replay::<TrafficModel>(&record).unwrap();
    }
    assert_eq!(replay, sim);
}
#[test]
fn ordinary_wait_is_not_a_deadlock() {
    let mut config = config();
    config.aircraft[1]
        .routes
        .get_mut("direct")
        .unwrap()
        .remove(1);
    config
        .connections
        .push(["east_lane".into(), "west_exit".into()]);
    let mut sim = Simulation::new(State::new(config).unwrap());
    for _ in 0..7 {
        advance(&mut sim);
    }
    let report = sim.state().report().unwrap();
    assert_eq!(report.waits.len(), 1);
    assert!(report.cycles.is_empty());
    for _ in 0..60 {
        advance(&mut sim);
    }
    assert!(sim.state().report().unwrap().complete);
}
#[test]
fn invalid_actions_are_atomic() {
    let sim = blocked();
    let before = sim.clone();
    for (tick, action) in [
        (sim.tick() + 1, escape()),
        (sim.tick(), Action::Advance),
        (
            sim.tick(),
            Action::Reroute {
                flight_id: "EASTBOUND".into(),
                route_id: "missing".into(),
            },
        ),
        (
            sim.tick(),
            Action::Reroute {
                flight_id: "WESTBOUND".into(),
                route_id: "direct".into(),
            },
        ),
    ] {
        assert!(sim.propose::<TrafficModel>(tick, action).is_err());
        assert_eq!(sim, before);
    }
    let initial = Simulation::new(State::new(config()).unwrap());
    assert!(initial.propose::<TrafficModel>(0, escape()).is_err());
}
#[test]
fn malformed_or_disconnected_routes_rejected() {
    let mut cfg = config();
    cfg.connections.retain(|c| c[1] != "passing_bay");
    assert!(State::new(cfg).is_err());
    let mut cfg = config();
    cfg.sections
        .iter_mut()
        .find(|s| s.id == "passing_bay")
        .unwrap()
        .clearance_width_m = 35.0;
    assert!(State::new(cfg).is_err());
}

#[test]
fn blocked_bay_and_teleporting_escape_are_rejected_without_changes() {
    let mut cfg = config();
    let mut third = cfg.aircraft[1].clone();
    third.id = "BAY_OCCUPANT".into();
    third.routes.get_mut("direct").unwrap()[0].section = "passing_bay".into();
    cfg.connections
        .push(["passing_bay".into(), "west_lane".into()]);
    cfg.aircraft.push(third);
    let mut sim = Simulation::new(State::new(cfg).unwrap());
    for _ in 0..7 {
        advance(&mut sim);
    }
    let before = sim.clone();
    assert!(sim.propose::<TrafficModel>(sim.tick(), escape()).is_err());
    assert_eq!(sim, before);

    let mut cfg = config();
    cfg.aircraft[0].routes.get_mut("via_bay").unwrap()[0].length_m = 90.0;
    let mut sim = Simulation::new(State::new(cfg).unwrap());
    for _ in 0..7 {
        advance(&mut sim);
    }
    let before = sim.clone();
    assert!(sim.propose::<TrafficModel>(sim.tick(), escape()).is_err());
    assert_eq!(sim, before);
}

#[test]
fn three_aircraft_cycle_is_detected_once_in_stable_order() {
    use shadow_tower::surface::{Leg, Section};
    let mut cfg = config();
    let template = cfg.aircraft[0].clone();
    cfg.aircraft.clear();
    cfg.sections = ["x", "y", "z"]
        .iter()
        .map(|id| Section {
            id: (*id).into(),
            clearance_width_m: 60.0,
        })
        .collect();
    cfg.connections = vec![
        ["x".into(), "y".into()],
        ["y".into(), "z".into()],
        ["z".into(), "x".into()],
    ];
    for (id, from, to) in [("A", "x", "y"), ("B", "y", "z"), ("C", "z", "x")] {
        let mut plane = template.clone();
        plane.id = id.into();
        plane.routes = [(
            "direct".into(),
            vec![
                Leg {
                    section: from.into(),
                    length_m: 100.0,
                },
                Leg {
                    section: to.into(),
                    length_m: 100.0,
                },
            ],
        )]
        .into();
        cfg.aircraft.push(plane);
    }
    let mut sim = Simulation::new(State::new(cfg.clone()).unwrap());
    for _ in 0..7 {
        advance(&mut sim);
    }
    assert_eq!(
        sim.state().report().unwrap().cycles,
        vec![vec!["A", "B", "C"]]
    );
    cfg.aircraft.reverse();
    let mut reversed = Simulation::new(State::new(cfg).unwrap());
    for _ in 0..7 {
        advance(&mut reversed);
    }
    assert_eq!(
        sim.state().report().unwrap(),
        reversed.state().report().unwrap()
    );
}
